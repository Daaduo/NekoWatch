use super::*;
use clash_node_watch::VERSION;
use serde::Deserialize;
use std::{
    io::{BufRead, BufReader, Write},
    os::windows::process::CommandExt,
    process::{Child, Command, Stdio},
    sync::mpsc,
};
use windows_sys::Win32::{
    System::Threading::CREATE_NO_WINDOW,
    UI::WindowsAndMessaging::{GetWindowThreadProcessId, PostMessageW, WM_CLOSE},
};

const FETCH: &str = include_str!("update/fetch.ps1");
const APPLY: &str = include_str!("update/apply.ps1");
const INVALID: &str = "发布信息不完整或校验失败，未安装。";
type Outcome<T> = Result<T, &'static str>;

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    draft: bool,
    prerelease: bool,
    assets: Vec<Asset>,
}
#[derive(Deserialize, Clone)]
struct Asset {
    id: u64,
    name: String,
    size: u64,
    digest: Option<String>,
    state: String,
}
#[derive(Clone)]
struct Package {
    version: String,
    id: u64,
    size: u64,
    hash: String,
    setup: bool,
}
fn version(input: &str) -> Outcome<[u16; 3]> {
    let mut parts = input.split('.');
    let mut values = [0; 3];
    for value in &mut values {
        let part = parts.next().ok_or(INVALID)?;
        *value = part.parse().map_err(|_| INVALID)?;
        if part != value.to_string() {
            return Err(INVALID);
        }
    }
    if parts.next().is_some() {
        return Err(INVALID);
    }
    Ok(values)
}
fn select(data: &[u8], current: &str, setup: bool) -> Outcome<Option<Package>> {
    let release: Release = serde_json::from_slice(data).map_err(|_| INVALID)?;
    let tag = release.tag_name.strip_prefix('v').ok_or(INVALID)?;
    if release.draft || release.prerelease {
        return Err(INVALID);
    }
    if version(tag)? <= version(current)? {
        return Ok(None);
    }
    let suffix = if setup {
        "Setup-x64.exe"
    } else {
        "Portable-x64.zip"
    };
    let name = format!("NekoWatch-{tag}-{suffix}");
    let mut list = release.assets.into_iter().filter(|a| a.name == name);
    let asset = list.next().ok_or(INVALID)?;
    if list.next().is_some()
        || asset.id == 0
        || asset.state != "uploaded"
        || !(1..=67_108_864).contains(&asset.size)
    {
        return Err(INVALID);
    }
    let hash = asset
        .digest
        .as_deref()
        .and_then(|s| s.strip_prefix("sha256:"))
        .ok_or(INVALID)?;
    if hash.len() != 64 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(INVALID);
    }
    Ok(Some(Package {
        version: tag.into(),
        id: asset.id,
        size: asset.size,
        hash: hash.to_ascii_lowercase(),
        setup,
    }))
}

fn message(code: i32) -> &'static str {
    match code {
        0 => "升级完成，已重新启动。",
        11 => "无法使用 Git for Windows 登录。请检查 Git Credential Manager 中的 Daaduo 账号。",
        12 => INVALID,
        13 => "未找到稳定版，或仓库为私有。可勾选下方的 Git 登录选项重试。",
        14 => "GitHub 拒绝访问或达到请求上限，请检查权限或稍后重试。",
        15 => "无法写入更新目录，请检查空间和权限。",
        16 => "升级条件已变化或文件仍被占用，未替换程序。",
        17 => "升级失败，已恢复原程序。请检查 updates 目录。",
        18 => "自动恢复不完整，请从 updates 目录恢复备份。",
        _ => "更新请求失败，请检查网络、GitHub 和 Windows PowerShell 后重试。",
    }
}
fn helper(home: &Paths, script: &str, pkg: Option<&Package>, private: bool) -> Outcome<Command> {
    let system = std::env::var_os("SystemRoot").ok_or(message(10))?;
    let mut cmd =
        Command::new(Path::new(&system).join(r"System32\WindowsPowerShell\v1.0\powershell.exe"));
    cmd.args([
        "-NoLogo",
        "-NoProfile",
        "-NonInteractive",
        "-Command",
        script,
    ])
    .current_dir(home.app.parent().ok_or(INVALID)?)
    .creation_flags(CREATE_NO_WINDOW)
    .env(
        "PSModulePath",
        Path::new(&system).join(r"System32\WindowsPowerShell\v1.0\Modules"),
    )
    .env("NW_PRIVATE", if private { "1" } else { "0" })
    .env("NW_ID", "0")
    .stdin(Stdio::null())
    .stdout(Stdio::piped())
    .stderr(Stdio::null());
    if let Some(p) = pkg {
        cmd.env("NW_ID", p.id.to_string())
            .env("NW_HASH", &p.hash)
            .env("NW_VERSION", &p.version)
            .env("NW_SIZE", p.size.to_string())
            .env("NW_SETUP", if p.setup { "1" } else { "0" });
    }
    Ok(cmd)
}
fn fetch(home: &Paths, package: Option<&Package>, private: bool) -> Outcome<Vec<u8>> {
    let out = helper(home, FETCH, package, private)?
        .output()
        .map_err(|_| message(10))?;
    if !out.status.success() {
        return Err(message(out.status.code().unwrap_or(-1)));
    }
    Ok(out.stdout)
}
fn monitor() -> (isize, u32) {
    let name = wide("ClashNodeWatchRust");
    let mut pid = 0;
    unsafe {
        let win = FindWindowW(name.as_ptr(), name.as_ptr());
        if !win.is_null() {
            GetWindowThreadProcessId(win, &mut pid);
        }
        (win as isize, pid)
    }
}
struct Handoff {
    child: Child,
    pid: u32,
}
impl Handoff {
    fn prepare(home: &Paths, pkg: &Package) -> Outcome<Self> {
        let (_, pid) = monitor();
        let mut child = helper(home, APPLY, Some(pkg), false)?
            .env("NW_UI", std::process::id().to_string())
            .env("NW_MONITOR", pid.to_string())
            .stdin(Stdio::piped())
            .spawn()
            .map_err(|_| message(16))?;
        let mut line = String::new();
        let output = child.stdout.take().ok_or(message(16))?;
        if BufReader::new(output).read_line(&mut line).is_err() || line.trim() != "READY" {
            drop(child.stdin.take());
            let code = child
                .wait()
                .ok()
                .and_then(|s| s.code())
                .filter(|c| *c != 0)
                .unwrap_or(16);
            return Err(message(code));
        }
        Ok(Self { child, pid })
    }
    fn accept(mut self) -> Outcome<()> {
        let (win, pid) = monitor();
        if pid != self.pid || (win != 0 && pid == 0) {
            return Err(message(16));
        }
        let mut input = self.child.stdin.take().ok_or(message(16))?;
        // The helper independently verified both process paths and waits for both exits.
        input.write_all(b"APPLY\r\n").map_err(|_| message(16))?;
        if pid != 0 {
            unsafe {
                PostMessageW(win as _, WM_CLOSE, 0, 0);
            }
        }
        Ok(())
    }
}

enum Task {
    Check,
    Download(Package),
    Prepare(Package),
}
enum Reply {
    Checked(Option<Package>),
    Downloaded,
    Ready(Handoff),
}
#[derive(Default)]
pub(super) struct Updater {
    disabled: bool,
    private: bool,
    setup: bool,
    status: String,
    error: bool,
    package: Option<Package>,
    downloaded: bool,
    confirm: bool,
    worker: Option<Receiver<Outcome<Reply>>>,
    exiting: bool,
}
impl Updater {
    pub(super) fn new(home: &Paths, disabled: bool) -> Self {
        let layout = home
            .app
            .file_name()
            .is_some_and(|p| p.eq_ignore_ascii_case("app"));
        let root = home.app.parent().unwrap_or(&home.app);
        let disabled = disabled || !layout;
        let mut this = Self {
            disabled,
            setup: root.join(r"uninstall\unins000.dat").is_file(),
            ..Default::default()
        };
        let result = root.join("updates/result.txt");
        if !disabled
            && let Ok(text) = fs::read_to_string(&result)
            && let Ok(code) = text.parse::<i32>()
        {
            this.status = message(code).into();
            this.error = code != 0;
            let _ = fs::remove_file(result);
        }
        this
    }
    fn start(&mut self, home: &Paths, ctx: &Context, task: Task) {
        if self.disabled || self.worker.is_some() || self.exiting {
            return;
        }
        self.status = match &task {
            Task::Check => "正在检查 GitHub 稳定版…",
            Task::Download(_) => "正在下载并核对 SHA-256…",
            Task::Prepare(_) => "正在复核文件和安装目录…",
        }
        .into();
        self.error = false;
        let home = home.clone();
        let ctx = ctx.clone();
        let private = self.private;
        let setup = self.setup;
        let (tx, rx) = mpsc::channel();
        self.worker = Some(rx);
        std::thread::spawn(move || {
            let result = match task {
                Task::Check => fetch(&home, None, private)
                    .and_then(|raw| select(&raw, VERSION, setup))
                    .map(Reply::Checked),
                Task::Download(pkg) => fetch(&home, Some(&pkg), private).map(|_| Reply::Downloaded),
                Task::Prepare(pkg) => Handoff::prepare(&home, &pkg).map(Reply::Ready),
            };
            let _ = tx.send(result);
            ctx.request_repaint();
        });
    }
    pub(super) fn poll(&mut self, ctx: &Context, safe: bool) {
        let Some(rx) = &self.worker else { return };
        let result = match rx.try_recv() {
            Ok(value) => value,
            Err(mpsc::TryRecvError::Empty) => return,
            Err(_) => Err(message(10)),
        };
        self.worker = None;
        match result {
            Ok(Reply::Checked(found)) => {
                self.status = found.as_ref().map_or_else(
                    || "已是最新稳定版。".into(),
                    |p| {
                        format!(
                            "可升级到 {}  ·  {:.1} MiB",
                            p.version,
                            p.size as f64 / 1048576.
                        )
                    },
                );
                self.package = found;
                self.downloaded = false;
            }
            Ok(Reply::Downloaded) => {
                self.downloaded = true;
                self.status = "下载完成，SHA-256 校验通过。".into();
            }
            Ok(Reply::Ready(handoff)) if safe => {
                if let Err(err) = handoff.accept() {
                    self.fail(err)
                } else {
                    self.exiting = true;
                    ctx.send_viewport_cmd(ViewportCommand::Close);
                }
            }
            Ok(Reply::Ready(_)) => self.fail("请先完成或取消未保存的修改，再重新安装。"),
            Err(err) => self.fail(err),
        }
    }
    fn fail(&mut self, msg: &str) {
        self.status = msg.into();
        self.error = true;
        self.downloaded = false;
    }
    pub(super) fn show(
        &mut self,
        ui: &mut Ui,
        c: Colors,
        home: &Paths,
        safe: bool,
        logo: TextureId,
    ) {
        let busy = self.worker.is_some() || self.exiting;
        ui.scope(|ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                let edition = if self.setup { "安装版" } else { "便携版" };
                ui.image((logo, Vec2::splat(52.)));
                ui.vertical(|ui| {
                    title(ui, &format!("NekoWatch {VERSION}"));
                    small(ui, c, format!("Windows x64  ·  {edition}  ·  稳定版"));
                });
                if busy {
                    super::style::pending(ui, c);
                }
                ui.add_enabled_ui(!self.disabled && !busy, |ui| {
                    if button(ui, c, "检查更新", false) {
                        self.package = None;
                        self.downloaded = false;
                        self.start(home, ui.ctx(), Task::Check);
                    }
                    if let Some(pkg) = self.package.clone() {
                        if self.downloaded {
                            if ui
                                .add_enabled_ui(safe, |ui| button(ui, c, "安装并重启", true))
                                .inner
                            {
                                self.confirm = true
                            }
                        } else if button(ui, c, "下载更新", true) {
                            self.start(home, ui.ctx(), Task::Download(pkg));
                        }
                    }
                });
            });
            rule(ui, c);
            title(ui, "软件更新");
            if self.status.is_empty() {
                small(ui, c, "点击检查更新，查看是否有新版本。");
            } else {
                ui.colored_label(if self.error { c.warn } else { c.blue }, &self.status);
            }
            if self.downloaded && !safe {
                small(ui, c, "请先保存或放弃策略草稿，并等待当前操作结束。");
            }
            if let Some(p) = &self.package
                && self.downloaded
            {
                small(
                    ui,
                    c,
                    format!(
                        "目标版本 {}   ·   SHA-256  {}…{}",
                        p.version,
                        &p.hash[..12],
                        &p.hash[56..]
                    ),
                );
            }
            ui.add_enabled_ui(!self.disabled && !busy, |ui| {
                rule(ui, c);
                if switch_row(
                    ui,
                    c,
                    "使用本机 Git 登录访问私有仓库",
                    "仅本次会话访问 Daaduo 的私有仓库。",
                    &mut self.private,
                ) {
                    self.status.clear();
                    self.package = None;
                    self.downloaded = false;
                }
            });
            small(
                ui,
                c,
                "仅在点击时访问 GitHub。下载期间监测继续，安装前会备份程序并请求确认。",
            );
        });
        if self.confirm
            && let Some(pkg) = self.package.clone()
        {
            let modal=Modal::new(Id::new("update-confirm")).frame(c.card().inner_margin(20)).show(ui.ctx(),|ui|{
                ui.set_width(422.);
                if dialog_title(ui,c,"确认安装更新"){self.confirm=false;}
                ui.strong(format!("NekoWatch {VERSION}  →  {}",pkg.version));
                ui.label("将暂时关闭管理界面和托盘，升级后自动重启。配置、历史与登录启动项保留，临时暂停和锁定状态会重置。");
                small(ui,c,"来源 GitHub · Daaduo/NekoWatch。安装包未做 Windows 代码签名。");
                rule(ui,c);ui.with_layout(Layout::right_to_left(Align::Center),|ui|{
                    if ui.add_enabled_ui(safe,|ui|button(ui,c,"确认安装并重启",true)).inner{
                        self.confirm=false;
                        self.start(home,ui.ctx(),Task::Prepare(pkg));
                    }
                    if button(ui,c,"取消",false){self.confirm=false;}
                });
            });
            if modal.should_close() {
                self.confirm = false;
            }
        }
    }
}

#[cfg(test)]
mod tests;
