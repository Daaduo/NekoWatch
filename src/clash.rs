use crate::{config::Config, policy::Samples};
use anyhow::{Context, Result, anyhow, bail, ensure};
use http_body_util::{BodyExt, Full, Limited};
use hyper::{Request, StatusCode, body::Bytes, client::conn::http1};
use hyper_util::rt::TokioIo;
use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};
use serde::Deserialize;
use std::{
    collections::HashMap,
    fs::File,
    io::{BufRead, BufReader},
    net::SocketAddr,
    os::windows::io::AsRawHandle,
    sync::Arc,
    time::Duration,
};
use tokio::{
    net::windows::named_pipe::{ClientOptions, NamedPipeClient},
    task::JoinSet,
    time::timeout,
};
use windows_sys::Win32::System::Pipes::GetNamedPipeServerProcessId;
mod discovery;
mod windows;
use discovery::{Location, Settings, locate, loopback, pipe_options};

pub fn current_profile() -> Result<String> {
    locate(false)?.profile()
}

// Only read a short display label, never the subscription URL or options.
pub fn profile_name(id: &str) -> String {
    let name = || -> Option<String> {
        let file = File::open(locate(false).ok()?.profiles).ok()?;
        let mut matched = None;
        for line in BufReader::new(file).lines() {
            let line = line.ok()?;
            let indent = line.len() - line.trim_start().len();
            let line = line.trim_start();
            let clean = |s: &str| discovery::scalar(s.trim()).unwrap_or_default();
            if let Some(uid) = line.strip_prefix("- uid:") {
                matched = (clean(uid) == id).then_some(indent + 2);
            } else if matched == Some(indent)
                && let Some(label) = line.strip_prefix("name:")
            {
                let label = clean(label);
                if !label.is_empty()
                    && !label.contains("://")
                    && !label.contains('?')
                    && !label.chars().any(char::is_control)
                {
                    return Some(label.chars().take(48).collect());
                }
                return None;
            }
        }
        None
    };
    name().unwrap_or_else(|| {
        format!(
            "订阅 · {}",
            id.chars()
                .rev()
                .take(5)
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
                .collect::<String>()
        )
    })
}
// Mihomo only has a small number of listening instances ready at a time.
// Retry the open, never a partially written request or a selection change.
async fn when_ready<T>(mut open: impl FnMut() -> std::io::Result<T>) -> std::io::Result<T> {
    for pause in [8, 16, 32, 64, 100, 120, 140, 160, 180, 200] {
        match open() {
            Err(e)
                if e.raw_os_error()
                    == Some(windows_sys::Win32::Foundation::ERROR_PIPE_BUSY as i32) =>
            {
                tokio::time::sleep(Duration::from_millis(pause)).await
            }
            other => return other,
        }
    }
    open()
}

fn server_pid(pipe: &NamedPipeClient) -> Result<u32> {
    let mut pid = 0;
    // SAFETY: the borrowed pipe handle and the output DWORD live for the call.
    ensure!(
        unsafe { GetNamedPipeServerProcessId(pipe.as_raw_handle(), &mut pid) } != 0,
        "无法确认管道服务进程，请重启 Clash 内核后重新检测"
    );
    Ok(pid)
}

#[derive(Clone)]
enum Endpoint {
    Pipe(String),
    Http(SocketAddr),
}
#[derive(Clone)]
pub struct Api {
    endpoint: Endpoint,
    pid: u32,
    kernel: String,
    location: Location,
    settings: Arc<Settings>,
}

async fn tcp(addr: SocketAddr) -> Result<(tokio::net::TcpStream, u32)> {
    let stream = timeout(Duration::from_secs(2), tokio::net::TcpStream::connect(addr))
        .await
        .context("本机控制器连接超时，请检查 Clash 内核运行状态和控制端口")?
        .context("无法连接本机控制端口，请确认 Clash 内核已启动并启用外部控制器")?;
    let client = stream.local_addr()?;
    let pid = windows::tcp_owner(addr, client)
        .context("无法核实本机控制端口所属进程，已停止连接，请重启 Clash 内核")?;
    Ok((stream, pid))
}

fn pipe_error(e: &std::io::Error) -> anyhow::Error {
    match e.raw_os_error() {
        Some(5) => anyhow!("控制管道拒绝访问，请检查两端是否以同一账户和权限运行"),
        Some(231) => anyhow!("内核控制管道正忙，请稍后重试或重启内核"),
        Some(2 | 3) if !windows::processes().iter().any(|(_, n)| windows::core(n)) => anyhow!(
            "已找到订阅，未发现受支持的 Clash 内核。请在客户端启动 Mihomo 或切换到稳定版内核"
        ),
        Some(2 | 3) => anyhow!("内核正在运行，但配置中的控制管道不存在。请重新应用订阅并重启内核"),
        _ => anyhow!(
            "连接控制管道失败（Windows {}），请重启 Clash 并重新检测",
            e.raw_os_error().unwrap_or_default()
        ),
    }
}

#[derive(Deserialize)]
struct Listing {
    proxies: HashMap<String, Proxy>,
}
#[derive(Deserialize)]
struct Proxy {
    #[serde(rename = "type", default)]
    kind: String,
    #[serde(default)]
    now: String,
    all: Option<Vec<String>>,
}
#[derive(Deserialize)]
struct Mode {
    mode: String,
}
#[derive(Deserialize)]
struct Probe {
    delay: u32,
}

#[derive(Clone, PartialEq, Debug)]
pub struct State {
    pub current: String,
    pub available: Vec<String>,
    pub follows_group: Option<bool>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Discovery {
    pub controller: String,
    pub profile: String,
    pub label: String,
    pub groups: Vec<Selector>,
    pub group: String,
    pub current: String,
    pub nodes: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Selector {
    pub name: String,
    pub nodes: Vec<String>,
    pub current: String,
}

impl Discovery {
    pub fn select(&mut self, name: &str) -> Result<()> {
        let found = self
            .groups
            .iter()
            .find(|g| g.name == name)
            .context("策略组已失效，请重新检测")?;
        self.current.clone_from(&found.current);
        self.group.clone_from(&found.name);
        self.nodes.clone_from(&found.nodes);
        Ok(())
    }
}

fn candidates(list: &Listing, name: &str) -> Result<Vec<String>> {
    let group = list
        .proxies
        .get(name)
        .context("当前订阅没有这个策略组，请在节点页重新选择")?;
    ensure!(group.kind == "Selector", "需要手动选择组");
    let mut seen = std::collections::HashSet::new();
    let names = group
        .all
        .as_ref()
        .context("无法获取节点列表")?
        .iter()
        .filter(|name| {
            let n = name.as_str();
            !n.is_empty()
                && n.len() <= 150
                && n.trim() == n
                && !n.chars().any(char::is_control)
                && !matches!(n, "OpenAI" | "节点选择" | "自动选择" | "DIRECT" | "REJECT")
                && list.proxies.get(n).is_some_and(|p| {
                    p.all.is_none()
                        && !matches!(
                            p.kind.as_str(),
                            "Direct" | "Reject" | "Compatible" | "Pass" | "RejectDrop" | ""
                        )
                })
                && seen.insert(n)
        })
        .cloned()
        .collect();
    Ok(names)
}
fn selectors(list: &Listing) -> Vec<Selector> {
    let mut groups = Vec::new();
    for (name, p) in &list.proxies {
        if p.kind != "Selector" || !crate::config::valid_group(name) {
            continue;
        }
        if let Ok(nodes) = candidates(list, name)
            && nodes.len() >= 2
        {
            groups.push(Selector {
                name: name.clone(),
                nodes,
                current: p.now.clone(),
            })
        }
    }
    groups.sort_by_key(|g| {
        let rank = if g.name == "节点选择" {
            0
        } else if g.name.contains("节点选择") {
            1
        } else if g.name.contains("代理") || g.name.to_lowercase().contains("proxy") {
            2
        } else {
            3
        };
        (rank, std::cmp::Reverse(g.nodes.len()), g.name.clone())
    });
    groups
}

pub async fn discover() -> Result<Discovery> {
    let mut cfg = crate::config::defaults();
    cfg.clash.profile = locate(true)?.profile()?;
    Config::parse(&toml::to_string(&cfg)?)?;
    let api = Api::connect(&cfg).await?;
    ensure!(
        api.get::<Mode>("/configs")
            .await?
            .mode
            .eq_ignore_ascii_case("rule"),
        "请将 Clash 切换到规则模式，再重新检测"
    );
    let list: Listing = api.get("/proxies").await?;
    let groups = selectors(&list);
    let first = groups.first().context(
        "已连接内核，但没有可监测的策略组。请选择含至少两个实际节点的手动选择组，或切换订阅",
    )?;
    #[derive(Deserialize)]
    struct Version {
        version: String,
    }
    // Some older controllers do not implement /version.
    let version = timeout(Duration::from_millis(600), api.get::<Version>("/version"))
        .await
        .ok()
        .and_then(Result::ok)
        .map(|v| v.version)
        .filter(|v| {
            !v.is_empty()
                && v.len() <= 40
                && v.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b".-+_".contains(&b))
        })
        .map(|v| format!(" {v}"))
        .unwrap_or_default();
    ensure!(
        api.still_current(&cfg.clash.profile),
        "内核配置或订阅已切换，请重新检测"
    );
    Ok(Discovery {
        controller: format!(
            "{}{version} · {}",
            api.kernel.trim_end_matches(".exe"),
            match api.endpoint {
                Endpoint::Pipe(_) => "本机管道",
                Endpoint::Http(_) => "本机 HTTP",
            }
        ),
        label: profile_name(&cfg.clash.profile),
        profile: cfg.clash.profile,
        group: first.name.clone(),
        current: first.current.clone(),
        nodes: first.nodes.clone(),
        groups,
    })
}
fn follows_group(list: &Listing, group: &str) -> Option<bool> {
    let mut at = "OpenAI";
    for _ in 0..=list.proxies.len().min(32) {
        if at == group {
            return Some(true);
        }
        let proxy = list.proxies.get(at)?;
        if proxy.all.is_none() {
            return Some(false);
        }
        if proxy.now.is_empty() {
            return None;
        }
        at = &proxy.now;
    }
    None
}
fn group(list: Listing, cfg: &Config) -> Result<State> {
    let selector = list
        .proxies
        .get(&cfg.clash.group)
        .context("找不到已配置的策略组，请在节点页重新选择")?;
    ensure!(selector.kind == "Selector", "受控组已不是手动选择组");
    let all = selector.all.as_ref().context("无法获取节点列表")?;
    let available = cfg
        .names()
        .filter(|n| {
            all.contains(n)
                && list.proxies.get(*n).is_some_and(|p| {
                    p.all.is_none()
                        && !matches!(
                            p.kind.as_str(),
                            "Direct" | "Reject" | "Compatible" | "Pass" | "RejectDrop" | ""
                        )
                })
        })
        .cloned()
        .collect();
    Ok(State {
        follows_group: follows_group(&list, &cfg.clash.group),
        current: selector.now.clone(),
        available,
    })
}

fn enc(name: &str) -> String {
    utf8_percent_encode(name, NON_ALPHANUMERIC).to_string()
}

#[derive(Debug)]
pub struct Cancelled;
impl std::fmt::Display for Cancelled {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("运行状态已改变，未发送切换请求")
    }
}
impl std::error::Error for Cancelled {}

async fn exchange<T>(
    pipe: T,
    secret: &str,
    path: &str,
    data: Option<Vec<u8>>,
    allowed: impl Fn() -> bool,
) -> Result<(StatusCode, Bytes)>
where
    T: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send + 'static,
{
    let (mut tx, driver) = http1::handshake(TokioIo::new(pipe)).await?;
    // Closing or timing out a request must also drop its pipe, even if no reply arrives.
    let task = tokio::spawn(driver);
    struct Driver(tokio::task::JoinHandle<hyper::Result<()>>);
    impl Drop for Driver {
        fn drop(&mut self) {
            self.0.abort();
        }
    }
    let _driver = Driver(task);
    let mut req = Request::builder()
        .uri(path)
        .method(if data.is_some() { "PUT" } else { "GET" })
        .header("Host", "localhost")
        .header("Connection", "close")
        .header("Content-Type", "application/json")
        .body(Full::new(Bytes::from(data.unwrap_or_default())))?;
    if !secret.is_empty() {
        let mut value = hyper::header::HeaderValue::from_str(&format!("Bearer {secret}"))
            .context("控制器密钥格式无效，请在 Clash 设置中重新生成")?;
        value.set_sensitive(true);
        req.headers_mut()
            .insert(hyper::header::AUTHORIZATION, value);
    }
    // Last check after connecting and handshaking. Once dispatched, always read back.
    ensure!(allowed(), Cancelled);
    let res = tx.send_request(req).await?;
    let code = res.status();
    let body = Limited::new(res.into_body(), 4 * 1024 * 1024)
        .collect()
        .await
        .map_err(|_| anyhow!("内核响应超限或不完整，请检查订阅规模并重启内核"))?
        .to_bytes();
    Ok((code, body))
}

impl Api {
    pub async fn connect(cfg: &Config) -> Result<Self> {
        let location = locate(false)?;
        ensure!(
            location.profile()? == cfg.clash.profile,
            "当前订阅已更改，暂停干预"
        );
        let settings = Arc::new(location.settings()?);
        let bind = |endpoint, pid| -> Result<Self> {
            let kernel = windows::core_name(pid).context(
                "控制接口由未识别的进程占用，已拒绝连接。请检查端口冲突或使用 Clash 自带内核",
            )?;
            ensure!(
                location.pid.is_none_or(|expected| expected == pid),
                "控制接口与当前内核进程不一致，请关闭多余实例后重新检测"
            );
            Ok(Self {
                endpoint,
                pid,
                kernel,
                location: location.clone(),
                settings: settings.clone(),
            })
        };
        let mut failure = None;
        if !settings.pipe.is_empty() {
            match pipe_options(&settings.pipe) {
                Ok(options) => {
                    for pipe in options {
                        match when_ready(|| ClientOptions::new().open(&pipe)).await {
                            Ok(client) => return bind(Endpoint::Pipe(pipe), server_pid(&client)?),
                            Err(e) if matches!(e.raw_os_error(), Some(2 | 3)) => {
                                failure = Some(pipe_error(&e))
                            }
                            Err(e) => return Err(pipe_error(&e)),
                        }
                    }
                }
                Err(e) => failure = Some(e),
            }
        }
        if !settings.http.is_empty() {
            let addr = match loopback(&settings.http) {
                Ok(addr) => addr,
                Err(e) => return Err(failure.unwrap_or(e)),
            };
            let (_, pid) = tcp(addr).await?;
            return bind(Endpoint::Http(addr), pid);
        }
        Err(failure.unwrap_or_else(|| {
            anyhow!(
                "配置中没有可用的控制接口。请在 Clash 启用本机控制管道或仅绑定回环地址的外部控制器"
            )
        }))
    }

    fn still_current(&self, profile: &str) -> bool {
        locate(true).is_ok_and(|loc| {
            loc == self.location
                && loc.profile().is_ok_and(|id| id == profile)
                && loc
                    .settings()
                    .is_ok_and(|settings| settings == *self.settings)
        })
    }

    async fn call(
        &self,
        path: &str,
        body: Option<Vec<u8>>,
        ms: u64,
        allowed: impl Fn() -> bool,
    ) -> Result<(StatusCode, Bytes)> {
        timeout(Duration::from_millis(ms), async {
            match &self.endpoint {
                Endpoint::Pipe(name) => {
                    let pipe = when_ready(|| ClientOptions::new().open(name))
                        .await
                        .map_err(|e| pipe_error(&e))?;
                    ensure!(
                        server_pid(&pipe)? == self.pid,
                        "内核已重启，本轮取消，请重新检测"
                    );
                    exchange(pipe, "", path, body, allowed).await
                }
                Endpoint::Http(addr) => {
                    let (stream, pid) = tcp(*addr).await?;
                    ensure!(
                        pid == self.pid,
                        "控制端口所属进程变化，本轮取消，请重新检测"
                    );
                    exchange(stream, &self.settings.secret, path, body, allowed).await
                }
            }
        })
        .await
        .context("内核响应超时，请重启 Clash 内核后重新检测")?
    }
    async fn get<T: serde::de::DeserializeOwned>(&self, path: &str) -> Result<T> {
        let (status, body) = self.call(path, None, 3000, || true).await.map_err(|e| {
            if e.is::<hyper::Error>() {
                anyhow!("控制接口未正常响应，请检查内核类型和控制器设置")
            } else {
                e
            }
        })?;
        ensure!(
            !matches!(status.as_u16(), 401 | 403),
            "控制器拒绝认证，请在 Clash 检查控制密钥并重启内核，猫哨会自动重读"
        );
        ensure!(
            status.is_success(),
            "读取内核状态失败 HTTP {status}，请检查内核是否支持 Clash 控制接口"
        );
        serde_json::from_slice(&body)
            .context("内核返回的状态格式不兼容，请切换到 Mihomo 稳定版后重新检测")
    }
    pub async fn nodes(&self, cfg: &Config) -> Result<Vec<String>> {
        ensure!(
            current_profile()? == cfg.clash.profile,
            "订阅已变化，暂停干预"
        );
        candidates(&self.get("/proxies").await?, &cfg.clash.group)
    }
    pub async fn state(&self, cfg: &Config) -> Result<State> {
        ensure!(
            current_profile()? == cfg.clash.profile,
            "订阅已变化，暂停干预"
        );
        ensure!(
            self.get::<Mode>("/configs")
                .await?
                .mode
                .eq_ignore_ascii_case("rule"),
            "等待切回规则模式"
        );
        let state = group(self.get("/proxies").await?, cfg)?;
        ensure!(
            current_profile()? == cfg.clash.profile,
            "订阅已变化，暂停干预"
        );
        Ok(state)
    }
    async fn probe(&self, n: &str, url: &str, ms: u64) -> Result<(u32, String)> {
        let path = format!(
            "/proxies/{}/delay?timeout={ms}&expected=204&url={}",
            enc(n),
            enc(url)
        );
        let (status, b) = self.call(&path, None, ms + 2500, || true).await?;
        match status.as_u16() {
            200 => Ok((serde_json::from_slice::<Probe>(&b)?.delay, String::new())),
            408 | 504 => Ok((0, "超时".into())),
            503 => Ok((0, "探测失败 (503)".into())),
            _ => bail!("测速接口异常 HTTP {status}"),
        }
    }
    pub async fn samples(&self, state: &State, url: &str, ms: u64) -> Result<Samples> {
        Ok(self.measure(state, url, ms).await?.0)
    }
    pub async fn measure(
        &self,
        state: &State,
        url: &str,
        ms: u64,
    ) -> Result<(Samples, std::collections::BTreeMap<String, String>)> {
        let mut tasks = JoinSet::new();
        for n in &state.available {
            let (api, n, url) = (self.clone(), n.clone(), url.to_owned());
            tasks.spawn(async move {
                let x = api.probe(&n, &url, ms).await?;
                Ok::<_, anyhow::Error>((n, x))
            });
        }
        let mut values = Samples::new();
        let mut errors = std::collections::BTreeMap::new();
        while let Some(result) = tasks.join_next().await {
            let (name, (v, why)) = result??;
            if v == 0 {
                errors.insert(
                    name.clone(),
                    if why.is_empty() {
                        "探测失败".to_string()
                    } else {
                        why
                    },
                );
            }
            values.insert(name, v);
        }
        Ok((values, errors))
    }
    pub async fn change(
        &self,
        cfg: &Config,
        old: &State,
        target: &str,
        allowed: impl Fn() -> bool,
    ) -> Result<()> {
        let new_state = self.state(cfg).await?;
        ensure!(
            authorized(cfg, old, &new_state, target),
            "手动选择、配置或运行状态已改变，取消切换"
        );
        let path = format!("/proxies/{}", enc(&cfg.clash.group));
        let body = serde_json::to_vec(&serde_json::json!({"name":target}))?;
        let (status, _) = self
            .call(&path, Some(body), 3500, || {
                allowed() && self.still_current(&cfg.clash.profile) && allowed()
            })
            .await
            .context("写入结果未知，等待下轮回读")?;
        ensure!(status.is_success(), "切换被内核拒绝 HTTP {status}");
        let actual = self
            .state(cfg)
            .await
            .context("切换后暂时无法确认，等待下轮回读")?;
        ensure!(actual.current == target, "切换回读不一致，等待下轮确认");
        Ok(())
    }
}

fn authorized(c: &Config, old: &State, fresh: &State, next: &str) -> bool {
    c.monitor.enabled
        && !c.needs_profile()
        && crate::config::valid_group(&c.clash.group)
        && old == fresh
        && old.current != next
        && [&old.current[..], next]
            .iter()
            .all(|&n| c.names().any(|x| x == n) && fresh.available.iter().any(|x| x == n))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn openai_chain_is_read_only_and_cannot_loop() {
        let list:Listing=serde_json::from_str(r#"{"proxies":{"OpenAI":{"all":["a"],"now":"a"},"a":{"all":["节点选择"],"now":"节点选择"}}}"#).unwrap();
        assert_eq!(follows_group(&list, "节点选择"), Some(true));
        let mut list = list;
        list.proxies.get_mut("a").unwrap().now = "OpenAI".into();
        assert_eq!(follows_group(&list, "节点选择"), None);
        list.proxies.get_mut("a").unwrap().all = None;
        assert_eq!(follows_group(&list, "节点选择"), Some(false));
        list.proxies.remove("OpenAI");
        assert_eq!(follows_group(&list, "节点选择"), None);
    }
    use crate::config::defaults;
    #[tokio::test]
    async fn busy_instances_retry_only_before_request() {
        let mut attempts = 0;
        let result = when_ready(|| {
            attempts += 1;
            if attempts < 3 {
                Err(std::io::Error::from_raw_os_error(231))
            } else {
                Ok(9)
            }
        })
        .await
        .unwrap();
        assert_eq!((result, attempts), (9, 3));
        let mut attempts = 0;
        let _: std::io::Result<()> = when_ready(|| {
            attempts += 1;
            Err(std::io::Error::from_raw_os_error(5))
        })
        .await;
        assert_eq!(attempts, 1);
    }
    #[test]
    fn only_known_local_pipe() {
        assert!(pipe_options(r"\\remote\pipe\test").is_err());
        let h = "a".repeat(64);
        assert_eq!(
            pipe_options(&format!(r"\\.\pipe\verge-mihomo-sidecar-release-{h}"))
                .unwrap()
                .len(),
            2
        );
    }
    #[test]
    fn whitelist_and_manual_change() {
        let mut c = defaults();
        let x = State {
            current: "美国 2".into(),
            available: c.names().cloned().collect(),
            follows_group: None,
        };
        assert!(!authorized(&c, &x, &x, "美国 1"));
        c.monitor.enabled = true;
        assert!(!authorized(&c, &x, &x, "美国 1"));
        c.clash.profile = "test_profile".into();
        assert!(authorized(&c, &x, &x, "美国 1"));
        assert!(!authorized(&c, &x, &x, "OpenAI"));
        let mut y = x.clone();
        y.current = "美国 4".into();
        assert!(!authorized(&c, &x, &y, "美国 1"));
        y = x.clone();
        y.available.remove(0);
        assert!(!authorized(&c, &y, &y, "美国 1"));
    }
    #[test]
    fn automatic_group_ranking_keeps_exact_unicode_and_excludes_reserved_groups() {
        let list:Listing=serde_json::from_value(serde_json::json!({"proxies":{
            "🚀节点选择":{"type":"Selector","all":["A","B","自动选择","DIRECT"],"now":"A"},
            "地区":{"type":"Selector","all":["B","C"],"now":"C"},
            "GLOBAL":{"type":"Selector","all":["A","B"]},
            "OpenAI":{"type":"Selector","all":["A","B"]},
            "自动选择":{"type":"URLTest","all":["A","B"]},
            "A":{"type":"Vless"},"B":{"type":"Vless"},"C":{"type":"Trojan"},"DIRECT":{"type":"Direct"}
        }})).unwrap();
        let choices = selectors(&list);
        assert_eq!(choices.len(), 2);
        assert_eq!(choices[0].name, "🚀节点选择");
        assert_eq!(choices[0].nodes, ["A", "B"]);
        let mut c = defaults();
        c.clash.profile = "other".into();
        c.clash.group = choices[0].name.clone();
        c.nodes.primary = choices[0].nodes.clone();
        c.nodes.backup.clear();
        c.monitor.enabled = true;
        let state = group(list, &c).unwrap();
        assert!(authorized(&c, &state, &state, "B"));
        assert!(enc(&c.clash.group).starts_with("%F0%9F%9A%80"));
        assert!(!authorized(&c, &state, &state, "C"));
    }
    #[test]
    fn nested_selectors_are_excluded() {
        let list = serde_json::from_value(serde_json::json!({"proxies":{
            "节点选择":{"type":"Selector","all":["美国 1","美国 2"],"now":"美国 1"},
            "美国 1":{"type":"Vless"},"美国 2":{"type":"Selector","all":["OpenAI"]}
        }}))
        .unwrap();
        assert_eq!(candidates(&list, "节点选择").unwrap(), ["美国 1"]);
        let s = group(list, &defaults()).unwrap();
        assert_eq!(s.available, ["美国 1"]);
    }
    #[tokio::test]
    async fn mock_write_and_chunk_response() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let (a, mut b) = tokio::io::duplex(4096);
        let body = serde_json::to_vec(&serde_json::json!({"name":"美国 4"})).unwrap();
        let path = format!("/proxies/{}", enc("节点选择"));
        let task = tokio::spawn(async move {
            let mut buf = [0; 4096];
            let n = b.read(&mut buf).await.unwrap();
            let got = String::from_utf8_lossy(&buf[..n]);
            assert!(got.starts_with("PUT /proxies/%E8%8A%82%E7%82%B9%E9%80%89%E6%8B%A9 HTTP/1.1"));
            assert!(got.ends_with(r#"{"name":"美国 4"}"#));
            b.write_all(
                b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n2\r\n{}\r\n0\r\n\r\n",
            )
            .await
            .unwrap();
        });
        let (code, out) = exchange(a, "", &path, Some(body), || true).await.unwrap();
        assert_eq!(code, StatusCode::OK);
        assert_eq!(out, "{}");
        task.await.unwrap();
    }
}

#[tokio::test]
async fn cancelled_switch_writes_no_bytes() {
    use tokio::io::AsyncReadExt;
    let (client, mut controller) = tokio::io::duplex(1024);
    let e = exchange(client, "", "/fixture", Some(vec![]), || false)
        .await
        .unwrap_err();
    assert!(e.is::<Cancelled>());
    let mut bytes = Vec::new();
    controller.read_to_end(&mut bytes).await.unwrap();
    assert!(bytes.is_empty());
}
