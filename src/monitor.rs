use crate::service::Service;
use crate::{
    clash::Api,
    config::Config,
    policy::{Action, History, Policy, Samples},
};
use anyhow::{Context, Result, ensure};
use clash_node_watch::paths::Paths;
use clash_node_watch::protection::{Trial, suggest};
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
    pub remote_lock: AtomicBool,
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
    fn can_auto_switch(&self, id: u64) -> bool {
        self.active(id)
            && !self.remote_lock.load(SeqCst)
            && !self
                .local
                .lock()
                .unwrap()
                .pending
                .as_ref()
                .is_some_and(Request::locks)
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
    trial: Trial,
    next: Option<(&'static str, u64)>,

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

fn followup(c: &Config, action: &Action, failed: u32) -> Option<(&'static str, u64)> {
    if !c.guard() {
        return None;
    }
    match action {
        Action::Switch(_) => Some(("切后复核", 5)),
        Action::Wait(_) | Action::Keep | Action::NoCandidate
            if failed > 0 && failed < c.monitor.failure_threshold =>
        {
            Some(("失败复核", c.strategy.recheck_secs))
        }
        _ => None,
    }
}

#[test]
fn extra_probes_require_an_active_guard() {
    let cfg = crate::config::defaults();
    let candidate = Action::Switch("b".into());
    assert!(followup(&cfg, &candidate, 0).is_none());
    assert!(followup(&cfg, &Action::Wait(1), 1).is_none());
    let cfg = cfg.protection();
    assert_eq!(followup(&cfg, &candidate, 0), Some(("切后复核", 5)));
    assert_eq!(followup(&cfg, &Action::Wait(1), 1), Some(("失败复核", 8)));
    assert_eq!(followup(&cfg, &Action::Keep, 1), Some(("失败复核", 8)));
    assert!(followup(&cfg, &Action::Wait(1), 0).is_none());
    assert!(followup(&cfg, &Action::NoCandidate, 2).is_none());
}
impl Worker {
    async fn round(&mut self, c: &Config, id: u64) -> Result<View> {
        let api = Api::connect(c).await?;
        let state = api.state(c).await?;
        self.service.view.follows_group = state.follows_group;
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
                self.policy = Policy::default();
                self.trial = Trial::default();
                self.next = None;
            }
            self.service.view.current = now.clone();
            self.service.view.available = state.available.clone();
        }
        let mut v = View {
            title: format!("{} · {now}", c.clash.group),

            level: 1,
            ..Default::default()
        };
        if !state.available.contains(&now) {
            v.status = "手动选择或节点不在名单中，暂停干预".into();
            self.policy = Policy::default();
            self.trial = Trial::default();
            self.next = None;
            self.service.view.quality.clear();
            self.service.view.recommendation.clear();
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
            self.control.active(id) && Config::active(&self.home.data).is_ok_and(|x| x == *c),
            "设置已变化，放弃本轮测量"
        );
        ensure!(
            api.state(c).await? == state,
            "测速过程中选择已变化，重新计数"
        );
        self.history.add(&samples);
        let clock = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH)?;
        let mut r = Record::new(c, "测速", "");
        if let Some((label, seconds)) = self.next.take()
            && self
                .service
                .history
                .iter()
                .rev()
                .find(|x| x.kind != "手动测速")
                .is_some_and(|previous| {
                    r.at >= previous.at && r.at - previous.at <= seconds as i64 + 20
                })
        {
            r.check = label.into()
        }
        r.values = samples.clone();
        r.errors = errors;
        r.before = now.clone();
        r.current = now.clone();
        let locked = self.service.view.locked || !self.control.can_auto_switch(id);
        let action = if locked || all_failed {
            if c.guard() {
                self.policy.clear_streak()
            } else {
                self.policy = Policy::default();
            }
            Action::Keep
        } else {
            self.policy
                .evaluate(c, &now, &samples, clock, !r.check.is_empty())
        };
        if !locked && !self.shadow {
            self.trial.observe(c, &mut r);
        }
        self.service.view.bad_limit = self.policy.limit;
        self.service.view.failed = self.policy.failed;
        self.service.view.quality = if c.guard() && !locked && !all_failed {
            self.policy.ratings(c)
        } else {
            clash_node_watch::protection::live_ratings(c, &self.service.history, &samples)
        };
        if c.guard() && !locked && !all_failed && self.control.active(id) {
            self.next = followup(c, &action, self.policy.failed);
        }
        r.bad = self.policy.bad;
        r.reason = self.policy.reason.clone();
        v.status = match action {
            Action::Keep if locked => if self.service.view.locked {
                "锁定中，只测速"
            } else {
                "操作待确认，本轮不切换"
            }
            .into(),
            Action::Keep if !self.policy.reason.is_empty() => self.policy.reason.clone(),
            Action::Keep => {
                v.level = 0;
                "正常，保持当前节点".into()
            }
            Action::Wait(_) if c.guard() => format!(
                "{} · {}",
                r.reason,
                if self.next.is_some() {
                    "等待快速复核"
                } else {
                    "继续观察"
                }
            ),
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
                let note = self.policy.selection_note(c, &now, &to, &samples);
                r.reason.push_str(&format!(" · {note}"));
                let before = now;
                let result = api
                    .change(c, &state, &to, || {
                        Config::active(&self.home.data).is_ok_and(|x| x == *c)
                            && self.control.can_auto_switch(id)
                    })
                    .await;
                if let Err(e) = &result
                    && e.is::<clash_node_watch::clash::Cancelled>()
                {
                    self.policy = Policy::default();
                    self.trial = Trial::default();
                    self.next = None;
                    r.trial_node.clear();
                    r.trial_to.clear();
                    r.reason = "操作状态已变化，自动切换未发出".into();
                    v.status = r.reason.clone();
                    v.rows = describe(c, &samples, &before);
                    self.service.record(r);
                    return Ok(v);
                }
                r.current = to.clone();
                if let Err(e) = result {
                    self.service.view.current.clear();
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
            if c.guard() {
                self.policy.clear_streak()
            } else {
                self.policy = Policy::default();
            }
        }
        if r.reason.is_empty() {
            r.reason = v.status.clone();
        }
        if r.shared_bad() > 1 && !all_failed {
            let msg = format!(" · {} 个节点同时异常", r.shared_bad());
            v.status.push_str(&msg);
            r.reason.push_str(&msg);
        }
        self.service.view.recommendation =
            suggest(c, &now, &samples, &self.service.view.quality).unwrap_or_default();
        self.service.view.current = now.clone();
        self.service.record(r);
        v.title = format!("{} · {now}  ·  {}", c.clash.group, &stamp()[11..]);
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
    let mut service = Service::new(&home, shadow);
    if !shadow {
        service.listen(home.app.clone(), ctrl.clone());
    }
    let mut w = Worker {
        service,
        home,
        control: ctrl.clone(),
        history: History::default(),
        policy: Policy::default(),
        trial: Trial::default(),
        next: None,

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
        "监测启动  |  自动跟随 Clash 订阅"
    };
    let _ = log(
        &file,
        5,
        &format!("NekoWatch {}  {mode}", clash_node_watch::VERSION),
    );
    while !ctrl.quit.load(SeqCst) {
        // Resolve before each scheduler turn, not only on the (possibly hourly) probe.
        let current = crate::clash::current_profile();
        let profile = current.as_deref().unwrap_or_default().to_owned();
        let resolved = current.and_then(|id| Config::for_profile(&w.home.data, &id));
        let pending = matches!(resolved, Ok(None));
        let loaded = resolved.and_then(|cfg| cfg.context("新订阅待配置，请打开管理窗口"));
        let changed_group = previous
            .as_ref()
            .zip(loaded.as_ref().ok())
            .is_some_and(|(a, b)| a.clash != b.clash);
        if profile != w.service.view.profile
            || pending != w.service.view.needs_setup
            || changed_group
        {
            let label = if profile.is_empty() {
                String::new()
            } else {
                crate::clash::profile_name(&profile)
            };
            w.service.bind(&profile, label, pending);
            w.policy = Policy::default();
            w.history = History::default();
            w.trial = Trial::default();
            w.next = None;
            previous = None;
            last_notice.clear();
            due = Instant::now();
            let mut local = ctrl.local.lock().unwrap();
            local.alerts.clear();
            local.result = None;
            drop(local);
            // Publish immediately, even if the upcoming probe is slow.
            if !shadow {
                w.service.view.status = "正在读取当前订阅".into();
                w.service.publish(&ctrl, loaded.as_ref().ok().cloned(), 0);
            }
        }
        w.service.unlock_if_due(&ctrl, loaded.as_ref().ok(), unix());
        let id = ctrl.generation.load(SeqCst);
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
            w.trial = Trial::default();
            w.next = None;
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
                w.trial = Trial::default();
                w.next = None;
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
                        w.trial = Trial::default();
                        w.next = None;
                        w.service.view.recommendation.clear();
                        w.service.view.quality.clear();
                        w.service.view.follows_group = None;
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
                if let Some((_, secs)) = w.next {
                    due = Instant::now() + Duration::from_secs(secs.min(m.interval));
                } else if due <= Instant::now() {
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
        w.service.view.next_check = w.next.map_or(String::new(), |(s, _)| s.to_owned());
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

#[tokio::test]
async fn queued_locks_block_automatic_dispatch_during_probe() {
    for remote in [true, false] {
        let ctrl = Control::default();
        assert!(ctrl.can_auto_switch(0));
        let probe = async {
            tokio::time::sleep(Duration::from_millis(15)).await;
            ctrl.can_auto_switch(0)
        };
        let intent = async {
            if remote {
                ctrl.remote_lock.store(Request::LockFor(15).locks(), SeqCst);
            } else {
                assert!(ctrl.submit(Request::Lock(true)));
            }
        };
        assert!(!tokio::join!(probe, intent).0);
    }
}

// Use a separate process so the test cannot change the user's or other tests'
// APPDATA. There is deliberately no Mihomo pipe in the fixture.
#[tokio::test]
async fn follows_active_subscription_and_rejects_stale_actions() {
    let Some(path) = std::env::var_os("NEKO_FOLLOW_TEST") else {
        let root = std::env::temp_dir().join(format!("watch-follow-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let result = std::process::Command::new(std::env::current_exe().unwrap())
            .env("APPDATA", &root)
            .env(
                "NEKOWATCH_CLASH_DIR",
                root.join("io.github.clash-verge-rev.clash-verge-rev"),
            )
            .env("NEKO_FOLLOW_TEST", &root)
            .args([
                "--exact",
                "monitor::follows_active_subscription_and_rejects_stale_actions",
                "--nocapture",
            ])
            .status()
            .unwrap();
        fs::remove_dir_all(&root).unwrap();
        assert!(result.success());
        return;
    };
    let root = Path::new(&path);
    assert!(
        root.starts_with(std::env::temp_dir())
            && root
                .file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("watch-follow-")
    );
    assert_eq!(std::env::var_os("APPDATA").unwrap(), path);
    let dir = root.join("io.github.clash-verge-rev.clash-verge-rev");
    fs::create_dir(&dir).unwrap();
    let home = Paths::for_app(&root.join("app"));
    home.prepare().unwrap();
    let mut a = crate::config::defaults();
    a.clash.profile = "alpha".into();
    a.monitor.enabled = true;
    let mut b = a.clone();
    b.clash.profile = "beta".into();
    b.clash.group = "🚀节点选择".into();
    b.monitor.interval = 120;
    b.nodes.primary = vec!["X".into()];
    b.nodes.backup = vec!["Y".into()];
    fs::write(home.data.join("config.toml"), toml::to_string(&a).unwrap()).unwrap();
    let ctrl = Arc::new(Control::default());
    let select = |id: &str| {
        fs::write(
            dir.join("profiles.yaml"),
            format!(
                "current: {id}\nitems:\n- uid: alpha\n  name: 第一份\n- uid: beta\n  name: 第二份\n"
            ),
        )
        .unwrap();
        ctrl.wake();
    };
    select("alpha");
    let exercise = async {
        let wait_for = |id: &'static str, pending: bool| {
            let ctrl = ctrl.clone();
            async move {
                loop {
                    let state = ctrl.display.lock().unwrap().clone();
                    if state.snapshot.profile == id
                        && state.snapshot.needs_setup == pending
                        && state.snapshot.status != "正在读取当前订阅"
                    {
                        return state;
                    }
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
            }
        };
        let lock = || Request::Scoped {
            target: a.clash.clone(),
            action: Box::new(Request::Lock(true)),
        };
        let first = wait_for("alpha", false).await;
        assert_eq!(first.config, Some(a.clone()));
        assert_eq!(first.snapshot.profile_name, "第一份");
        assert!(ctrl.submit(lock()));
        while !ctrl.display.lock().unwrap().snapshot.locked {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        select("beta");
        let pending = wait_for("beta", true).await;
        assert!(pending.config.is_none() && pending.history.is_empty() && !pending.snapshot.locked);
        fs::create_dir(home.data.join("profiles")).unwrap();
        let target = Config::file_for(&home.data, "beta").unwrap();
        fs::write(&target, toml::to_string(&b).unwrap()).unwrap();
        ctrl.wake();
        assert_eq!(wait_for("beta", false).await.config, Some(b.clone()));
        assert!(ctrl.submit(lock()));
        while ctrl.local.lock().unwrap().busy {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert!(!ctrl.local.lock().unwrap().result.as_ref().unwrap().0);
        let mut next = b.clone();
        next.monitor.interval = 180;
        crate::service::save(&home.data, &b, &next).unwrap();
        assert_eq!(Config::active(&home.data).unwrap(), next);
        select("alpha");
        assert_eq!(wait_for("alpha", false).await.config, Some(a.clone()));
        select("beta");
        assert_eq!(wait_for("beta", false).await.config, Some(next));
        ctrl.stop();
    };
    let (worker, ()) = tokio::time::timeout(Duration::from_secs(8), async {
        tokio::join!(run(home.clone(), ctrl.clone(), None), exercise)
    })
    .await
    .unwrap();
    worker.unwrap();
}
