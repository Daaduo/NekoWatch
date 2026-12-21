use super::windows;
use anyhow::{Context, Result, anyhow, bail, ensure};
use std::{
    env,
    fs::{self, File},
    io::{BufRead, BufReader, ErrorKind},
    net::SocketAddr,
    path::{Path, PathBuf},
    sync::Mutex,
    time::{Duration, Instant},
};

const OVERRIDE: &str = "NEKOWATCH_CLASH_DIR";
#[derive(Clone, PartialEq, Eq, Debug)]
pub(super) struct Location {
    pub profiles: PathBuf,
    pub runtime: PathBuf,
    pub pid: Option<u32>,
    pipe: Option<String>,
}

fn yaml(dir: &Path, stems: &[&str]) -> Result<Option<PathBuf>> {
    for stem in stems {
        for ext in ["yaml", "yml"] {
            let path = dir.join(format!("{stem}.{ext}"));
            match path.try_exists() {
                Ok(true) => return Ok(Some(path)),
                Ok(false) => (),
                Err(e) if e.kind() == ErrorKind::PermissionDenied => {
                    bail!("无法访问 Clash 配置目录，请用相同 Windows 账户运行并检查读取权限")
                }
                Err(_) => bail!("Clash 配置目录不可用，请检查便携版所在磁盘或重新打开 Clash"),
            }
        }
    }
    Ok(None)
}
fn location(dir: &Path, pid: Option<u32>) -> Result<Option<Location>> {
    let Some(profiles) = yaml(dir, &["profiles"])? else {
        return Ok(None);
    };
    Ok(Some(Location {
        profiles,
        runtime: yaml(dir, &["clash-verge", "clash", "config"])?
            .unwrap_or_else(|| dir.join("clash-verge.yaml")),
        pid,
        pipe: None,
    }))
}

fn folders(base: &Path, dirs: &mut Vec<PathBuf>) {
    if let Ok(entries) = fs::read_dir(base) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
            if name.contains("clash")
                && name.contains("verge")
                && entry.file_type().is_ok_and(|t| t.is_dir())
            {
                dirs.push(entry.path());
                dirs.push(entry.path().join("data"));
            }
        }
    }
}

// Service-mode cores may hide their command line. Only disambiguate stale
// installs when exactly one candidate has a verified local controller.
fn live(loc: &Location) -> Option<u32> {
    use std::os::windows::{fs::OpenOptionsExt, io::AsRawHandle};
    use windows_sys::Win32::{
        Storage::FileSystem::SECURITY_IDENTIFICATION, System::Pipes::GetNamedPipeServerProcessId,
    };
    let settings = loc.settings().ok()?;
    for path in pipe_options(&settings.pipe).unwrap_or_default() {
        if let Ok(pipe) = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .security_qos_flags(SECURITY_IDENTIFICATION)
            .open(path)
        {
            let mut pid = 0;
            // SAFETY: the owned pipe and output DWORD live through the query.
            if unsafe { GetNamedPipeServerProcessId(pipe.as_raw_handle(), &mut pid) } != 0 {
                return windows::core_name(pid).map(|_| pid);
            }
        }
    }
    let addr = loopback(&settings.http).ok()?;
    let stream = std::net::TcpStream::connect_timeout(&addr, Duration::from_millis(100)).ok()?;
    let pid = windows::tcp_owner(addr, stream.local_addr().ok()?)?;
    windows::core_name(pid).map(|_| pid)
}

fn choose(mut found: Vec<Location>) -> Result<Option<Location>> {
    found.sort_by_key(|l| (l.profiles.clone(), l.pid));
    found.dedup();
    if found.len() > 1 && found.iter().all(|l| l.pid.is_none()) {
        let mut active = found.iter().filter_map(|loc| {
            live(loc).map(|pid| Location {
                pid: Some(pid),
                ..loc.clone()
            })
        });
        if let Some(loc) = active.next()
            && active.next().is_none()
        {
            return Ok(Some(loc));
        }
    }
    ensure!(
        found.len() <= 1,
        "发现多份 Clash 配置，无法确认当前实例。请只运行一个客户端，或用 NEKOWATCH_CLASH_DIR 指定配置目录"
    );
    Ok(found.pop())
}

fn search() -> Result<Location> {
    if let Some(path) = env::var_os(OVERRIDE) {
        let dir = PathBuf::from(path);
        ensure!(
            dir.is_absolute(),
            "请将 NEKOWATCH_CLASH_DIR 设为 Clash 配置文件夹的绝对路径"
        );
        return location(&dir, None)?.context(
            "指定目录缺少 profiles.yaml 或 profiles.yml，请修正 NEKOWATCH_CLASH_DIR 后重启猫哨",
        );
    }
    let running = windows::processes();
    let mut active = vec![];
    let mut dirs = vec![];
    for (pid, name) in &running {
        let core = windows::core(name);
        let hints = windows::paths(*pid, core);
        for dir in hints.dirs {
            if core {
                if let Some(mut loc) = location(&dir, Some(*pid))? {
                    if let Some(file) = &hints.runtime
                        && file.parent() == Some(dir.as_path())
                    {
                        loc.runtime = file.clone();
                    }
                    loc.pipe = hints.pipe.clone();
                    active.push(loc);
                }
            } else {
                for child in [
                    "",
                    "data",
                    "config",
                    "resources",
                    "resources/data",
                    "data/config",
                    ".config",
                    "portable",
                ] {
                    let base = dir.join(child);
                    if !child.is_empty() {
                        folders(&base, &mut dirs);
                    }
                    dirs.push(base);
                }
            }
        }
    }
    if let Some(loc) = choose(active)? {
        return Ok(loc);
    }
    for var in ["APPDATA", "LOCALAPPDATA", "XDG_CONFIG_HOME"] {
        if let Some(base) = env::var_os(var) {
            folders(Path::new(&base), &mut dirs);
        }
    }
    if let Some(home) = env::var_os("USERPROFILE") {
        folders(&PathBuf::from(home).join(".config"), &mut dirs);
    }
    let mut found = vec![];
    for dir in dirs {
        if let Some(loc) = location(&dir, None)? {
            found.push(loc);
        }
    }
    if let Some(loc) = choose(found)? {
        return Ok(loc);
    }
    if running.is_empty() {
        bail!("没有找到 Clash Verge 进程或订阅配置，请启动客户端并选中一个订阅，再重新检测");
    }
    bail!(
        "已发现 Clash 进程，但找不到 profiles.yaml。请打开 Clash 配置目录，检查订阅，或设置 NEKOWATCH_CLASH_DIR 后重启猫哨"
    )
}

// Cache only the location. Never cache the subscription or controller settings.
static CACHE: Mutex<Option<(Instant, Location)>> = Mutex::new(None);
pub(super) fn locate(refresh: bool) -> Result<Location> {
    let mut cache = CACHE.lock().unwrap();
    if !refresh
        && let Some((at, loc)) = &*cache
        && at.elapsed() < Duration::from_secs(2)
        && loc.profiles.is_file()
    {
        return Ok(loc.clone());
    }
    *cache = None;
    let loc = search()?;
    *cache = Some((Instant::now(), loc.clone()));
    Ok(loc)
}

fn open(path: &Path, kind: &str) -> Result<BufReader<File>> {
    File::open(path)
        .map(BufReader::new)
        .map_err(|e| match e.kind() {
            ErrorKind::PermissionDenied => {
                anyhow!("无法读取{kind}，请检查文件权限，并用同一 Windows 账户运行两端")
            }
            ErrorKind::NotFound => anyhow!("缺少{kind}，请在 Clash Verge 中重新应用订阅并重启内核"),
            _ => anyhow!("{kind}暂时无法读取，请等 Clash 完成更新后重新检测"),
        })
}

// Only the generated top-level scalar fields are relevant. Ignore nested
// proxy settings, subscription content and comments, including quoted '#'.
fn field(line: &str) -> Option<(&str, &str)> {
    let (key, value) = line.trim_start_matches('\u{feff}').split_once(':')?;
    Some((key.trim_end().trim_matches(['\'', '"']), value.trim()))
}
pub(super) fn scalar(s: &str) -> Result<String> {
    let bad = || anyhow!("Clash 配置中的引号或转义无法解析，请在客户端重新应用配置");
    if s.starts_with('"') {
        let mut iter = serde_json::Deserializer::from_str(s).into_iter::<String>();
        let value = iter.next().ok_or_else(bad)?.map_err(|_| bad())?;
        let tail = s[iter.byte_offset()..].trim();
        ensure!(tail.is_empty() || tail.starts_with('#'), bad());
        return Ok(value);
    }
    if let Some(s) = s.strip_prefix('\'') {
        let mut result = String::new();
        let mut rest = s;
        loop {
            let (part, tail) = rest.split_once('\'').ok_or_else(bad)?;
            result.push_str(part);
            if let Some(next) = tail.strip_prefix('\'') {
                result.push('\'');
                rest = next;
            } else {
                ensure!(
                    tail.trim().is_empty() || tail.trim().starts_with('#'),
                    bad()
                );
                return Ok(result);
            }
        }
    }
    let value = s.split_once(" #").map_or(s, |v| v.0).trim();
    if value.starts_with('#') || matches!(value, "null" | "~" | "Null" | "NULL") {
        return Ok(String::new());
    }
    Ok(value.into())
}

impl Location {
    pub fn profile(&self) -> Result<String> {
        for line in open(&self.profiles, "订阅索引 profiles.yaml")?.lines() {
            let line = line.context("订阅索引编码异常，请在 Clash 中重新保存订阅")?;
            if let Some(("current", v)) = field(&line) {
                let id = scalar(v)?;
                ensure!(
                    !id.is_empty() && id != crate::config::PROFILE_PLACEHOLDER,
                    "尚未启用订阅，请在 Clash 的订阅页选中一个配置"
                );
                ensure!(
                    crate::config::valid_id(&id),
                    "无法识别当前订阅标识，请在 Clash Verge 中切换订阅后重新检测"
                );
                return Ok(id);
            }
        }
        bail!("订阅索引缺少 current，请在 Clash Verge 中选中订阅并等待加载完成")
    }
    pub fn settings(&self) -> Result<Settings> {
        let mut settings = Settings::default();
        for line in open(&self.runtime, "内核运行配置")?.lines() {
            let line = line.context("内核运行配置无法读取，请在 Clash Verge 中重启内核")?;
            match field(&line) {
                Some(("external-controller-pipe", v)) => settings.pipe = scalar(v)?,
                Some(("external-controller", v)) => settings.http = scalar(v)?,
                Some(("secret", v)) => settings.secret = scalar(v)?,
                _ => (),
            }
        }
        if let Some(pipe) = &self.pipe {
            settings.pipe.clone_from(pipe);
        }
        Ok(settings)
    }
}

#[derive(Default, PartialEq, Eq)]
pub(super) struct Settings {
    pub pipe: String,
    pub http: String,
    pub secret: String,
}

pub(super) fn loopback(value: &str) -> Result<SocketAddr> {
    let addr = value.to_ascii_lowercase();
    let addr = addr
        .strip_prefix("localhost:")
        .map(|port| format!("127.0.0.1:{port}"))
        .unwrap_or(addr);
    let addr: SocketAddr = addr
        .parse()
        .context("控制器地址格式不支持，请在 Clash 设置本机地址 127.0.0.1 和有效端口")?;
    ensure!(
        addr.ip().is_loopback() && addr.port() != 0,
        "已拒绝非本机或无效控制地址，请将外部控制器绑定到 127.0.0.1 并指定有效端口"
    );
    Ok(addr)
}

pub(super) fn pipe_options(key: &str) -> Result<Vec<String>> {
    let prefix = r"\\.\pipe\";
    let lower = key.to_ascii_lowercase();
    let name = lower
        .strip_prefix(prefix)
        .context("已拒绝远程或无效管道，请恢复 Clash 的本机控制管道")?;
    ensure!(
        key.len() <= 256
            && name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
            && [
                "verge-mihomo",
                "verge-clash",
                "mihomo",
                "clash",
                "clash-verge"
            ]
            .iter()
            .any(|p| name == *p
                || name
                    .strip_prefix(p)
                    .is_some_and(|tail| tail.starts_with(['-', '_', '.']))),
        "无法识别控制管道名称，请恢复 Clash 默认管道或启用本机控制器"
    );
    let mut options = vec![];
    for kind in ["sidecar-release-", "sidecar-alpha-", "sidecar-beta-"] {
        if let Some(suffix) = name
            .strip_prefix("verge-mihomo-")
            .and_then(|n| n.strip_prefix(kind))
            && !suffix.is_empty()
        {
            options.push(format!("{prefix}verge-mihomo-production-{suffix}"));
        }
    }
    options.push(key.to_owned());
    Ok(options)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn different_pipe_generations_stay_local() {
        for name in [
            "mihomo",
            "clash-verge",
            "verge-mihomo-alpha-89",
            "clash_meta_01",
        ] {
            let pipe = format!(r"\\.\pipe\{name}");
            assert_eq!(pipe_options(&pipe).unwrap(), [pipe]);
        }
        assert_eq!(
            pipe_options(r"\\.\pipe\verge-mihomo-sidecar-release-v2").unwrap()[0],
            r"\\.\pipe\verge-mihomo-production-v2"
        );
        for bad in [
            r"\\server\pipe\mihomo",
            r"\\.\pipe\unrelated",
            r"\\.\pipe\mihomo-..\x",
            r"\\.\pipe\clash-/x",
        ] {
            assert!(pipe_options(bad).is_err());
        }
    }

    #[test]
    fn local_controllers_only() {
        for addr in ["127.0.0.1:3000", "localhost:9090", "[::1]:12345"] {
            assert!(loopback(addr).unwrap().ip().is_loopback());
        }
        for addr in [
            "127.0.0.1:0",
            "example.com:80",
            "0.0.0.0:9090",
            "[::]:9090",
            "192.0.2.5:8080",
            "localhost:80/path",
        ] {
            assert!(loopback(addr).is_err());
        }
    }

    #[test]
    fn kernel_names_exclude_gui_and_similar_binaries() {
        for name in [
            "verge-mihomo.exe",
            "verge-mihomo-alpha.exe",
            "verge-mihomo-x86_64-pc-windows-msvc.exe",
            "mihomo.exe",
            "clash-meta.exe",
            "clash.exe",
        ] {
            assert!(windows::core(name));
        }
        for name in [
            "clash-verge.exe",
            "mihomo-helper.exe",
            "clash-verge-service.exe",
            "not-mihomo.exe",
        ] {
            assert!(!windows::core(name));
        }
    }

    #[test]
    fn quoted_yaml_and_comments_preserve_values() {
        let pipe = r"\\.\pipe\verge-mihomo-12";
        assert_eq!(
            scalar(&format!(
                "{} # comment",
                serde_json::to_string(pipe).unwrap()
            ))
            .unwrap(),
            pipe
        );
        assert_eq!(scalar("'value # ''x''' # comment").unwrap(), "value # 'x'");
        assert_eq!(scalar("id_2 # selected").unwrap(), "id_2");
        assert!(
            !scalar("\"private")
                .unwrap_err()
                .to_string()
                .contains("private")
        );
        assert!(field("  current: nested").is_some_and(|(key, _)| key != "current"));
    }

    #[test]
    fn relocated_profiles_are_reread_and_ambiguous_installs_stop() {
        let root = std::env::temp_dir().join(format!("neko-discovery-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let mut paths = Vec::new();
        for name in [
            "io.github.zzzgydi.clash-verge",
            "io.github.clash-verge-rev.clash-verge-rev",
            "Clash Verge 自定义",
        ] {
            let base = root.join(name);
            fs::create_dir(&base).unwrap();
            fs::write(
                base.join("profiles.yml"),
                "\u{feff}current: 'a' # selected\n",
            )
            .unwrap();
            fs::write(base.join("config.yaml"), "external-controller: ''\n").unwrap();
            fs::write(
                base.join("clash-verge.yml"),
                "secret: 'a # b'\nproxies:\n  secret: private\n",
            )
            .unwrap();
        }
        folders(&root, &mut paths);
        let locations = paths
            .iter()
            .filter_map(|p| location(p, None).unwrap())
            .collect::<Vec<_>>();
        assert_eq!(locations.len(), 3);
        let loc = locations[0].clone();
        assert_eq!(loc.profile().unwrap(), "a");
        assert_eq!(loc.settings().unwrap().secret, "a # b");
        fs::write(&loc.profiles, "current: b").unwrap();
        assert_eq!(loc.profile().unwrap(), "b");
        fs::write(&loc.profiles, "current: null").unwrap();
        assert!(loc.profile().unwrap_err().to_string().contains("尚未启用"));
        assert_eq!(choose(vec![loc.clone(), loc.clone()]).unwrap(), Some(loc));
        assert!(
            choose(locations)
                .unwrap_err()
                .to_string()
                .contains(OVERRIDE)
        );
        fs::remove_dir_all(&root).unwrap();
    }
}
