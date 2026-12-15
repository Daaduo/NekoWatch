use crate::service::Service;
use crate::{
    clash::Api,
    config::Config,
    policy::{Action, History, Policy, Samples},
};
use anyhow::{Context, Result, ensure};
use clash_node_watch::paths::Paths;
use clash_node_watch::protocol::{Request, Snapshot};
use clash_node_watch::store::{Record, now as unix};
use std::collections::VecDeque;
use std::{
    fs::{self, OpenOptions},
    io::Write,
    path::Path,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering::SeqCst},
    },
    time::{Duration, SystemTime},
};
use tokio::{sync::Notify, time::Instant};
use windows_sys::Win32::System::SystemInformation::GetLocalTime;

pub fn stamp() -> String {
    let mut t = Default::default();
    unsafe { GetLocalTime(&mut t) };
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
        t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond
    )
}

pub fn log(file: &Path, limit: u64, msg: &str) -> Result<()> {
    if file
        .metadata()
        .is_ok_and(|m| m.len() >= limit * 1024 * 1024)
    {
        fs::copy(file, file.with_extension("log.1"))?;
        fs::write(file, [])?;
    }
    let mut f = OpenOptions::new().append(true).create(true).open(file)?;
    writeln!(f, "{}  {}\r", stamp(), msg.replace(['\r', '\n'], " "))?;
    Ok(())
}

#[derive(Clone, Default)]
pub struct View {
    pub title: String,
    pub status: String,
    pub rows: Vec<String>,

    pub level: usize,
}

#[derive(Clone, Default)]
pub struct DisplayState {
    pub snapshot: Snapshot,
    pub config: Option<Config>,
    pub history: Arc<Vec<Record>>,
    pub last_switch: Option<Record>,
    pub bad: u32,
}
#[derive(Default)]
pub struct LocalCommands {
    pub pending: Option<Request>,
    pub busy: bool,
    pub result: Option<(bool, String)>,
    pub alerts: VecDeque<Record>,
}
#[derive(Default)]
pub struct Control {
    pub paused: AtomicBool,
    pub quit: AtomicBool,
    pub generation: AtomicU64,
    pub signal: Notify,
    pub display: Mutex<DisplayState>,
    pub local: Mutex<LocalCommands>,
}
impl Control {
    pub fn submit(&self, cmd: Request) -> bool {
        let mut q = self.local.lock().unwrap();
        if q.busy || self.quit.load(SeqCst) {
            return false;
        }
        q.pending = Some(cmd);
        q.busy = true;
        self.signal.notify_one();
        true
    }
    pub fn wake(&self) {
        self.generation.fetch_add(1, SeqCst);
        self.signal.notify_one();
    }
    pub fn toggle(&self) {
        self.paused.fetch_xor(true, SeqCst);
        self.wake();
    }
    pub fn stop(&self) {
        self.quit.store(true, SeqCst);
        self.wake();
    }
    fn active(&self, id: u64) -> bool {
        !self.paused.load(SeqCst) && !self.quit.load(SeqCst) && self.generation.load(SeqCst) == id
    }
}

struct Worker {
    service: Service,
    home: Paths,
    control: Arc<Control>,
    history: History,
    policy: Policy,

    shadow: bool,
}

fn describe(cfg: &Config, s: &Samples, now: &str) -> Vec<String> {
    cfg.names()
        .map(|n| {
            let tier = if cfg.nodes.primary.contains(n) {
                "优先"
            } else {
                "备用"
            };
            let value = match s.get(n) {
                None => "不可用".into(),
                Some(0) => "错误或超时".into(),
                Some(x) => format!("{x} ms"),
            };
            let mark = if n == now { "●" } else { "  " };
            format!("{mark}   {tier}    {n}      {value}")
        })
        .collect()
}

impl Worker {
    async fn round(&mut self, c: &Config, id: u64) -> Result<View> {
        let api = Api::connect(c).await?;
        let state = api.state(c).await?;
        let mut now = state.current.clone();
        if !self.shadow {
            if let Ok(nodes) = api.nodes(c).await {
                self.service.view.all = nodes;
            }
            let prev = self.service.view.current.clone();
            if !prev.is_empty() && prev != now {
                let mut observed = Record::new(c, "外部变更", "在 Clash 中观察到选择变化");
                observed.before = prev;
                observed.current = now.clone();
                self.service.record(observed);
            }
            self.service.view.current = now.clone();
            self.service.view.available = state.available.clone();
        }
        let mut v = View {
            title: format!("节点选择 · {now}"),

            level: 1,
            ..Default::default()
        };
        if !state.available.contains(&now) {
            v.status = "手动选择或节点不在名单中，暂停干预".into();
            self.policy = Policy::default();
            return Ok(v);
        }
        let ms = c.monitor.timeout;
        let (samples, errors) = api.measure(&state, &c.probe.url, ms).await?;
        let all_failed = samples.values().all(|&v| v == 0);
        let diag = if all_failed {
            let result = api.samples(&state, &c.probe.fallback_url, ms).await?;
            if result.values().any(|&v| v != 0) {
                "备用网址可达，主测速目标可能异常"
            } else {
                "两处测速均失败，检查整体网络"
            }
        } else {
            ""
        };
        ensure!(
            self.control.active(id) && Config::load(&self.home.data).is_ok_and(|x| x == *c),
            "设置已变化，放弃本轮测量"
        );
        ensure!(
            api.state(c).await? == state,
            "测速过程中选择已变化，重新计数"
        );
        self.history.add(&samples);
        let clock = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH)?;
        let mut r = Record::new(c, "测速", "");
        r.values = samples.clone();
        r.errors = errors;
        r.before = now.clone();
        r.current = now.clone();
        let locked = self.service.view.locked;
        let action = if locked || all_failed {
            self.policy = Policy::default();
            Action::Keep
        } else {
            self.policy.assess(c, &now, &samples, clock)
        };
        r.bad = self.policy.bad;
        r.reason = self.policy.reason.clone();
        v.status = match action {
            Action::Keep if locked => "锁定中，只测速".into(),
            Action::Keep if !self.policy.reason.is_empty() => self.policy.reason.clone(),
            Action::Keep => {
                v.level = 0;
                "正常，保持当前节点".into()
            }
            Action::Wait(count) => {
                format!("异常 {count}/{}，等待下一轮", c.monitor.failure_threshold)
            }
            Action::Outside => "当前节点不在名单中".into(),
            Action::NoCandidate => {
                r.kind = "无健康备选".into();
                "无健康备选，保留当前节点".into()
            }
            Action::Switch(to) if self.shadow => format!("只读建议 {now} → {to}"),
            Action::Switch(to) => {
                let before = now;
                let result = api
                    .change(c, &state, &to, || {
                        self.control.active(id)
                            && Config::load(&self.home.data).is_ok_and(|x| x == *c)
                    })
                    .await;
                r.current = to.clone();
                if let Err(e) = result {
                    r.kind = "切换未确认".into();
                    r.reason = format!("{} · {e}", r.reason);
                    self.service.record(r);
                    return Err(e);
                }
                r.kind = "自动切换".into();

                now = to;
                v.level = 0;
                format!("已切换并回读确认 {before} → {now}")
            }
        };
        if all_failed {
            r.kind = "全组异常".into();
            v.level = 1;
            v.status = format!("全组异常 · {diag}");
            // Never carry a common outage into an otherwise isolated failure.
            self.policy = Policy::default();
        }
        if r.reason.is_empty() {
            r.reason = v.status.clone();
        }
        self.service.view.current = now.clone();
        self.service.record(r);
        v.title = format!("节点选择 · {now}  ·  {}", &stamp()[11..]);
        v.rows = describe(c, &samples, &now);
        let stat = format!(
            "\u{feff}更新时间  {}\r\n上次切换  {}\r\n\r\n{}\r\n",
            stamp(),
            self.service.last_switch_text(),
            self.history.report(c)
        );
        if fs::write(
            self.home.logs.join(if self.shadow {
                "shadow-stats.txt"
            } else {
                "stats.txt"
            }),
            stat,
        )
        .is_err()
        {
            v.status += " · 统计写入失败";
        }
        Ok(v)
    }
}

pub async fn run(home: Paths, ctrl: Arc<Control>, shadow_rounds: Option<usize>) -> Result<()> {
    let shadow = shadow_rounds.is_some();
    let file = home
        .logs
        .join(if shadow { "shadow.log" } else { "monitor.log" });
    let service = Service::new(&home, shadow);
    let mut w = Worker {
        service,
        home,
        control: ctrl.clone(),
        history: History::default(),
        policy: Policy::default(),

        shadow,
    };
    let mut previous: Option<Config> = None;
    let mut seen = 0;
    let mut done = 0;
    let mut due = Instant::now();
    let mut last_notice = String::new();
    let mode = if shadow {
        "只读验证启动"
    } else {
        "监测启动  |  仅管理节点选择"
    };
    let _ = log(
        &file,
        5,
        &format!("NekoWatch {}  {mode}", clash_node_watch::VERSION),
    );
    while !ctrl.quit.load(SeqCst) {
        let id = ctrl.generation.load(SeqCst);
        let loaded = Config::load(&w.home.data);
        let active_cfg = loaded.as_ref().ok().cloned();
        let notice = match &loaded {
            Err(e) => Some(format!("{e}，已暂停")),
            Ok(c) if c.needs_profile() => {
                Some("请在 data/config.toml 填写订阅 ID，监测未启用".to_string())
            }
            Ok(c) if !c.monitor.enabled => Some("配置已关闭监测".to_string()),
            _ if ctrl.paused.load(SeqCst) => Some("监测已暂停".to_string()),
            _ => None,
        };
        if let Some(msg) = notice {
            if shadow {
                anyhow::bail!("{msg}")
            }
            if msg != last_notice {
                let _ = log(&file, 5, &msg);
                w.service.view.status = msg.clone();
                w.service.view.level = 3;
                w.service.view.due = 0;
                if let Ok(c) = &loaded
                    && !c.needs_profile()
                {
                    w.service.event(c, "系统", &msg);
                }
                last_notice = msg;
            }
            w.policy = Policy::default();
            due = Instant::now();
        } else {
            let cfg = loaded?;
            let m = &cfg.monitor;
            if previous.as_ref() != Some(&cfg) || seen != id || !last_notice.is_empty() {
                if previous.as_ref() != Some(&cfg) {
                    w.history = History::default();
                    w.service.changed(&cfg);
                    w.service.view.last = None;
                    let _ = log(
                        &file,
                        cfg.log.max_size_mb,
                        &format!(
                            "配置生效  |  每 {} 秒 · {} ms · {} 次 · {} 节点",
                            m.interval,
                            m.max_latency,
                            m.failure_threshold,
                            cfg.names().count()
                        ),
                    );
                }
                if !last_notice.is_empty() {
                    w.service.event(&cfg, "系统", "监测恢复");
                }
                w.policy = Policy::default();
                previous = Some(cfg.clone());
                seen = id;
                last_notice.clear();
                due = Instant::now();
            }
            if Instant::now() >= due {
                due = Instant::now() + Duration::from_secs(m.interval);
                w.service.cleanup(&cfg);
                let mut v = match w.round(&cfg, id).await {
                    Ok(view) => view,
                    Err(e) => {
                        w.policy = Policy::default();
                        if shadow {
                            return Err(e.context("只读检测未完成"));
                        }
                        w.service.event(&cfg, "检测异常", &format!("{e}"));
                        View {
                            title: "Clash 节点监测".into(),
                            status: format!("{e}"),
                            level: 2,

                            ..Default::default()
                        }
                    }
                };
                w.service.view.level = v.level;
                let out = format!("{}  |  {}  |  {}", v.title, v.status, v.rows.join("  "));
                if log(&file, cfg.log.max_size_mb, &out).is_err() {
                    v.status += " · 日志写入失败";
                }
                w.service.view.status = v.status;

                done += 1;
                if shadow_rounds == Some(done) {
                    break;
                }
                if due <= Instant::now() {
                    due = Instant::now() + Duration::from_secs(m.interval);
                }
            }
        }
        let wait = if due > Instant::now() {
            due.saturating_duration_since(Instant::now())
                .min(Duration::from_secs(2))
        } else {
            Duration::from_secs(2)
        };
        if last_notice.is_empty() {
            w.service.view.due =
                unix() + due.saturating_duration_since(Instant::now()).as_secs() as i64;
        }
        if !shadow {
            w.service.publish(&ctrl, active_cfg, w.policy.bad);
        }
        w.service.wait(&w.home, &ctrl, wait).await;
    }
    log(&file, previous.map_or(5, |c| c.log.max_size_mb), "监测退出").context("无法写入日志")?;
    Ok(())
}
