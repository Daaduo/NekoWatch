use crate::{clash::Api, config::Config, monitor::Control};
use anyhow::{Result, ensure};
use clash_node_watch::{
    paths::Paths,
    protocol::{self, Request, Response, Snapshot},
    store::{Db, Record, now},
};
use std::{fs, path::Path, sync::Arc, sync::atomic::Ordering::SeqCst, time::Duration};
use tokio::{
    io::AsyncReadExt,
    sync::{mpsc, oneshot},
    time::timeout,
};

type Incoming = (Request, oneshot::Sender<Response>);
pub struct Service {
    inbox: Option<mpsc::Receiver<Incoming>>,
    pub view: Snapshot,
    db: Option<Db>,
    last_clean: i64,
    off: bool,
    pub(crate) history: Arc<Vec<Record>>,
    last_switch: Option<Record>,
    alerts: Vec<Record>,
}

pub fn save(home: &Path, old: &Config, c: &Config) -> Result<()> {
    ensure!(old.clash == c.clash, "禁止更改管理范围");
    let file = Config::file_for(home, &old.clash.profile)?;
    let raw = fs::read_to_string(&file)?;
    ensure!(Config::parse(&raw)? == *old, "配置已在外部更新，请重新加载");
    let mut doc = raw
        .trim_start_matches('\u{feff}')
        .parse::<toml_edit::DocumentMut>()?;
    let next = toml::to_string_pretty(c)?;
    ensure!(Config::parse(&next)? == *c, "配置未通过校验");
    let fields = next.parse::<toml_edit::DocumentMut>()?;
    for (section, table) in fields.iter() {
        let Some(t) = table.as_table() else { continue };
        if !doc.contains_key(section) {
            doc[section] = table.clone();
            continue;
        }
        for (k, v) in t.iter() {
            let mut v = v.clone();
            if let Some(decor) = doc[section]
                .get(k)
                .and_then(|x| x.as_value())
                .map(|x| x.decor().clone())
                && let Some(value) = v.as_value_mut()
            {
                *value.decor_mut() = decor;
            }
            doc[section][k] = v;
        }
    }
    let content = doc.to_string();
    ensure!(Config::parse(&content)? == *c, "配置校验失败");
    let tmp = file.with_extension("toml.next");
    fs::write(&tmp, content)?;
    ensure!(
        fs::read_to_string(&file)? == raw,
        "配置同时被修改，已取消保存"
    );
    fs::write(file.with_extension("toml.bak"), raw)?;
    fs::rename(tmp, file)?;
    Ok(())
}
impl Service {
    pub fn bind(&mut self, id: &str, name: String, pending: bool) {
        self.view = Snapshot {
            profile: id.to_owned(),
            profile_name: name,
            needs_setup: pending,
            revision: self.view.revision + 1,
            issue: std::mem::take(&mut self.view.issue),
            ..Default::default()
        };
        self.last_clean = 0;
        self.history = Default::default();
        self.last_switch = None;
        self.alerts.clear();
    }
    pub fn unlock_if_due(&mut self, ctrl: &Control, cfg: Option<&Config>, at: i64) {
        if self.view.locked && self.view.lock_until > 0 && at >= self.view.lock_until {
            self.view.locked = false;
            self.view.lock_until = 0;
            ctrl.wake();
            if let Some(c) = cfg {
                self.event(c, "控制", "定时锁定到期，重新开始判断")
            }
        }
    }
    pub fn new(home: &Paths, off: bool) -> Self {
        let mut s = Self {
            inbox: None,
            view: Snapshot::default(),
            db: None,
            last_clean: 0,
            off,
            history: Default::default(),
            last_switch: None,
            alerts: Vec::new(),
        };
        if !off {
            s.db = Db::open(&home.data, true)
                .map_err(|e| s.view.issue = format!("{e}"))
                .ok();
            if let Ok(c) = Config::active(&home.data)
                && !c.needs_profile()
            {
                s.event(&c, "系统", "后台启动");
            }
        }
        s
    }
    pub fn event(&mut self, c: &Config, kind: &str, why: &str) {
        self.record(Record::new(c, kind, why));
    }
    pub fn record(&mut self, r: Record) {
        if self.off {
            return;
        }
        self.view.comparison.observe(&r);
        if r.sample() {
            self.view.last = Some(r.clone());
            let h = Arc::make_mut(&mut self.history);
            let start = h.partition_point(|v| v.at < r.at - 3610);
            h.drain(..start);
            h.push(r.clone());
        }
        if r.switched() {
            self.last_switch = Some(r.clone());
        }
        if r.switched()
            || (r.kind == "控制" && r.reason.starts_with("定时锁定到期"))
            || matches!(
                r.kind.as_str(),
                "切换未确认" | "检测异常" | "全组异常" | "无健康备选"
            )
        {
            self.alerts.push(r.clone());
        }
        if let Some(db) = &self.db
            && let Err(e) = db.add(&r)
        {
            self.view.issue = e.to_string();
        }
        self.view.revision += 1;
    }
    pub fn last_switch_text(&self) -> String {
        self.last_switch.as_ref().map_or_else(
            || "本次运行尚未切换".into(),
            |r| {
                format!(
                    "{}  {} → {}",
                    clash_node_watch::store::dt(r.at, "%Y-%m-%d %H:%M:%S"),
                    r.before,
                    r.current
                )
            },
        )
    }
    pub fn publish(&mut self, ctrl: &Control, cfg: Option<Config>, bad: u32) {
        self.view.paused = ctrl.paused.load(SeqCst);
        let mut state = ctrl.display.lock().unwrap();
        state.snapshot = self.view.clone();
        state.config = cfg;
        state.history = self.history.clone();
        state.bad = bad;
        state.last_switch = self.last_switch.clone();
        drop(state);
        if !self.alerts.is_empty() {
            let mut q = ctrl.local.lock().unwrap();
            for r in self.alerts.drain(..) {
                if q.alerts.len() >= 16 {
                    q.alerts.pop_front();
                }
                q.alerts.push_back(r);
            }
        }
    }
    pub fn changed(&mut self, c: &Config) {
        self.view.comparison = Default::default();
        if c.strategy.trial_until > 0
            && let Some(db) = &self.db
        {
            let until = c.strategy.trial_until;
            if let Ok(rows) = db.rows(
                &c.clash.profile,
                until - clash_node_watch::protection::WEEK,
                until,
                false,
            ) {
                for r in rows {
                    self.view.comparison.observe(&r)
                }
            }
        }
        let records = self
            .db
            .as_ref()
            .and_then(|db| {
                db.rows(&c.clash.profile, now() - 3600, now() + 1, false)
                    .ok()
            })
            .unwrap_or_default();
        self.history = Arc::new(records.into_iter().filter(Record::sample).collect());
        if let Some(db) = &self.db
            && let Err(e) = db.config_changed(c)
        {
            self.view.issue = e.to_string();
        }
        self.view.revision += 1;
    }
    pub fn cleanup(&mut self, c: &Config) {
        if now() - self.last_clean > 3600 {
            self.last_clean = now();
            if let Some(db) = &self.db
                && let Err(e) = db.cleanup(&c.clash.profile, c.strategy.retention)
            {
                self.view.issue = e.to_string();
            }
        }
    }

    fn lock_target(&self) -> &str {
        if self.view.current.is_empty() {
            "（节点待回读）"
        } else {
            &self.view.current
        }
    }
    async fn command(&mut self, home: &Path, ctrl: &Control, req: Request) -> Result<String> {
        if matches!(req, Request::Read) {
            return Ok(String::new());
        }
        let c = if self.off {
            Config::load(home)?
        } else {
            Config::active(home)?
        };
        let req = match req {
            Request::Scoped { target, action } => {
                ensure!(
                    target == c.clash
                        && self.view.profile == target.profile
                        && !self.view.needs_setup,
                    "订阅或策略组已改变，请重新操作"
                );
                *action
            }
            other if self.off => other,
            _ => anyhow::bail!("请使用同版本管理端重新操作"),
        };
        ensure!(!c.needs_profile(), "请在 data/config.toml 填写订阅 ID");
        match req {
            Request::Read | Request::Scoped { .. } => anyhow::bail!("无效操作"),
            Request::Pause(val) => {
                if ctrl.paused.load(SeqCst) != val {
                    ctrl.toggle();
                }
                Ok(if val {
                    "监测已暂停"
                } else {
                    "已恢复监测"
                }
                .into())
            }
            Request::Lock(val) => {
                self.view.lock_until = 0;
                self.view.locked = val;
                ctrl.wake();
                let msg = if val {
                    format!("已锁定 {}，暂停自动切换", self.lock_target())
                } else {
                    "已解除锁定".into()
                };
                self.event(&c, "控制", &msg);
                Ok(msg)
            }
            Request::LockFor(minutes) => {
                ensure!(matches!(minutes, 15 | 30 | 60), "请选择 15、30 或 60 分钟");
                self.view.locked = true;
                self.view.lock_until = now() + i64::from(minutes) * 60;
                ctrl.wake();
                let msg = format!(
                    "已锁定 {} · {minutes} 分钟，到期自动恢复",
                    self.lock_target()
                );
                self.event(&c, "控制", &msg);
                Ok(msg)
            }
            Request::Save { old, new } => {
                ensure!(*old == c, "配置已更新，请重新加载");
                if c.nodes != new.nodes {
                    let names = Api::connect(&c).await?.nodes(&c).await?;
                    ensure!(new.names().all(|n| names.contains(n)), "请先移除已失效节点");
                }
                ensure!(
                    Config::active(home)? == *old,
                    "订阅或配置已变更，请重新加载"
                );
                save(home, &old, &new)?;
                ctrl.wake();
                Ok("配置已保存，后台正在应用".into())
            }
            Request::Switch { from, to } => {
                let api = Api::connect(&c).await?;
                let state = api.state(&c).await?;
                ensure!(
                    state.current == from
                        && from != to
                        && state.available.contains(&from)
                        && state.available.contains(&to),
                    "当前选择已变化或目标不可用"
                );
                let mut record = Record::new(&c, "手动切换", "用户已确认手动切换");
                record.before = from;
                record.current = to.clone();
                if let Some(last) = self
                    .view
                    .last
                    .as_ref()
                    .filter(|r| now() - r.at <= c.monitor.interval as i64 + 10)
                {
                    record.values = last.values.clone();
                    record.errors = last.errors.clone();
                }
                let result = api
                    .change(&c, &state, &to, || {
                        !ctrl.quit.load(SeqCst) && Config::active(home).is_ok_and(|x| x == c)
                    })
                    .await;
                ctrl.wake();
                if let Err(e) = result {
                    if e.is::<clash_node_watch::clash::Cancelled>() {
                        return Err(e);
                    }
                    self.view.current.clear();
                    record.kind = "切换未确认".into();
                    record.reason = format!("{e}");
                    self.record(record);
                    return Err(e);
                }
                self.view.current = to.clone();
                self.view.recommendation.clear();
                self.view.follows_group = None;
                self.record(record);
                Ok(format!("已切换并回读确认 · {to}"))
            }
            Request::Measure => {
                let api = Api::connect(&c).await?;
                let state = api.state(&c).await?;
                ensure!(!state.available.is_empty(), "没有可测速节点");
                let (samples, errors) =
                    api.measure(&state, &c.probe.url, c.monitor.timeout).await?;
                ensure!(api.state(&c).await? == state, "选择已变更，请重新测速");
                let mut r = Record::new(&c, "手动测速", "不计入自动切换");
                r.bad = ctrl.display.lock().unwrap().bad;
                r.values = samples;
                r.errors = errors;
                r.current = state.current.clone();
                r.before = state.current.clone();
                self.view.current = state.current;
                self.view.available = state.available;
                self.view.follows_group = state.follows_group;
                self.view.quality =
                    clash_node_watch::protection::live_ratings(&c, &self.history, &r.values);
                self.view.recommendation = clash_node_watch::protection::suggest(
                    &c,
                    &r.current,
                    &r.values,
                    &self.view.quality,
                )
                .unwrap_or_default();
                self.record(r);
                Ok("测速完成 · 未增加异常次数".into())
            }
        }
    }

    // Keep accepting verified requests while a probe awaits Clash. Reads use the
    // last published snapshot. Only the worker can apply a command or write SQLite.
    pub fn listen(&mut self, app: std::path::PathBuf, ctrl: Arc<Control>) {
        let (tx, rx) = mpsc::channel(1);
        self.inbox = Some(rx);
        tokio::spawn(async move {
            while !ctrl.quit.load(SeqCst) {
                let Ok(mut pipe) = protocol::listen(&app) else {
                    tokio::time::sleep(Duration::from_secs(1)).await;
                    continue;
                };
                loop {
                    if let Ok(req) = protocol::accept(&app, &mut pipe).await {
                        let response = if matches!(req, Request::Read) {
                            let state = ctrl.display.lock().unwrap().snapshot.clone();
                            Response {
                                state,
                                ok: true,
                                reply: String::new(),
                            }
                        } else {
                            let (answer, rx) = oneshot::channel();
                            ctrl.remote_lock.store(req.locks(), SeqCst);
                            if tx.send((req, answer)).await.is_err() {
                                return;
                            }
                            let Ok(result) = rx.await else { return };
                            result
                        };
                        let _ = timeout(Duration::from_millis(800), async {
                            protocol::send(&mut pipe, &response).await?;
                            pipe.read_u8().await?;
                            Ok::<_, anyhow::Error>(())
                        })
                        .await;
                    }
                    if pipe.disconnect().is_err() {
                        break;
                    }
                }
            }
        });
    }

    pub async fn wait(&mut self, home: &Paths, ctrl: &Control, duration: Duration) {
        // The tray and pipe are serialized by the same worker. The window thread never does I/O with Clash.
        let pending = ctrl.local.lock().unwrap().pending.take();
        if let Some(req) = pending {
            let answer = self.command(&home.data, ctrl, req).await;
            self.view.paused = ctrl.paused.load(SeqCst);
            ctrl.display.lock().unwrap().snapshot = self.view.clone();
            let mut q = ctrl.local.lock().unwrap();
            q.busy = false;
            q.result = Some((answer.is_ok(), answer.unwrap_or_else(|e| format!("{e:#}"))));
            return;
        }
        let Some(inbox) = &mut self.inbox else {
            tokio::select! {_=tokio::time::sleep(duration)=>{},_=ctrl.signal.notified()=>{}}
            return;
        };
        let incoming = tokio::select! {
            biased;
            r=inbox.recv()=>r,
            _=ctrl.signal.notified()=>None,
            _=tokio::time::sleep(duration)=>None,
        };
        if let Some((req, answer)) = incoming {
            let result = self.command(&home.data, ctrl, req).await;
            ctrl.remote_lock.store(false, SeqCst);
            self.view.paused = ctrl.paused.load(SeqCst);
            ctrl.display.lock().unwrap().snapshot = self.view.clone();
            let _ = answer.send(Response {
                state: self.view.clone(),
                ok: result.is_ok(),
                reply: result.unwrap_or_else(|e| format!("{e:#}")),
            });
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    // Run the test executable under each of the two real peer filenames so
    // the operating system pipe verification stays enabled during this test.
    #[tokio::test]
    async fn verified_lock_ipc() {
        let exe = std::env::current_exe().unwrap();
        let app = exe.parent().unwrap();
        let run = |path: &Path| {
            std::process::Command::new(path)
                .args([
                    "--exact",
                    "service::tests::verified_lock_ipc",
                    "--nocapture",
                ])
                .spawn()
                .unwrap()
        };
        if app.file_name().is_some_and(|name| name == "app") {
            let root = app.parent().unwrap();
            assert_eq!(
                root.parent().unwrap().canonicalize().unwrap(),
                std::env::temp_dir().canonicalize().unwrap()
            );
            assert!(
                root.file_name()
                    .unwrap()
                    .to_string_lossy()
                    .starts_with("neko-pipe-")
            );
        }
        match exe.file_name().unwrap().to_str().unwrap() {
            "ClashNodeWatchUI.exe" => {
                let reply = protocol::client(app, &Request::LockFor(30)).await.unwrap();
                assert!(reply.ok && reply.state.locked && reply.reply.contains("B"));
                let snap = protocol::client(app, &Request::Read).await.unwrap();
                assert!(snap.state.locked);
            }
            "ClashNodeWatchRust.exe" => {
                let home = Paths::for_app(app);
                assert!(!home.data.exists());
                home.prepare().unwrap();
                let cfg = crate::config::EXAMPLE.replace("REPLACE_ME", "test_profile");
                fs::write(home.data.join("config.toml"), cfg).unwrap();
                let ctrl = Arc::new(Control::default());
                let mut s = Service::new(&home, true);
                s.listen(app.to_owned(), ctrl.clone());
                tokio::task::yield_now().await;
                let mut child = run(&app.join("ClashNodeWatchUI.exe"));
                timeout(Duration::from_secs(8), async {
                    while !ctrl.remote_lock.load(SeqCst) {
                        tokio::time::sleep(Duration::from_millis(10)).await;
                    }
                })
                .await
                .unwrap();
                // A pending controller readback completes before we acknowledge the lock.
                s.view.current = "B".into();
                s.wait(&home, &ctrl, Duration::from_secs(1)).await;
                assert!(s.view.locked && !ctrl.remote_lock.load(SeqCst));
                timeout(Duration::from_secs(8), async {
                    loop {
                        if let Some(status) = child.try_wait().unwrap() {
                            assert!(status.success());
                            break;
                        }
                        tokio::time::sleep(Duration::from_millis(10)).await;
                    }
                })
                .await
                .unwrap();
            }
            _ => {
                let root = std::env::temp_dir().join(format!(
                    "neko-pipe-{}-{}",
                    std::process::id(),
                    now()
                ));
                fs::create_dir(&root).unwrap();
                let bin = root.join("app");
                fs::create_dir(&bin).unwrap();
                let server = bin.join("ClashNodeWatchRust.exe");
                fs::copy(&exe, &server).unwrap();
                fs::copy(&exe, bin.join("ClashNodeWatchUI.exe")).unwrap();
                let ok = run(&server).wait().unwrap().success();
                let _ = fs::remove_dir_all(&root);
                assert!(ok);
            }
        }
    }
    #[test]
    fn timed_lock_expires_without_resuming_pause() {
        let ctrl = Control::default();
        ctrl.paused.store(true, SeqCst);
        let mut s = Service::new(&Paths::for_app(Path::new("example/app")), true);
        s.view.locked = true;
        s.unlock_if_due(&ctrl, None, 100);
        assert!(s.view.locked);
        s.view.lock_until = 200;
        s.unlock_if_due(&ctrl, None, 199);
        assert!(s.view.locked);
        s.unlock_if_due(&ctrl, None, 200);
        assert!(!s.view.locked && ctrl.paused.load(SeqCst));
        assert_eq!(s.view.lock_until, 0);
        assert_eq!(ctrl.generation.load(SeqCst), 1);
    }
    #[test]
    fn saves_safely() {
        let tmp = std::env::temp_dir().join(format!("cnw-edit-{}", std::process::id()));
        fs::create_dir_all(&tmp).unwrap();
        let old = crate::config::defaults();
        let mut new = old.clone();
        fs::write(
            tmp.join("config.toml"),
            crate::config::EXAMPLE.split("[strategy]").next().unwrap(),
        )
        .unwrap();
        new.monitor.interval = 15;
        new.strategy.mode = crate::config::Mode::Fastest;
        save(&tmp, &old, &new).unwrap();
        assert_eq!(Config::load(&tmp).unwrap(), new);
        assert!(save(&tmp, &old, &old).is_err());
        let mut bad = new.clone();
        bad.monitor.interval = 0;
        assert!(save(&tmp, &new, &bad).is_err());
        assert_eq!(Config::load(&tmp).unwrap(), new);
        for f in ["config.toml", "config.toml.bak"] {
            let _ = fs::remove_file(tmp.join(f));
        }
        let _ = fs::remove_dir(tmp);
    }
}
