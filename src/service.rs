use crate::{clash::Api, config::Config, monitor::Control};
use anyhow::{Context, Result, ensure};
use clash_node_watch::{
    paths::Paths,
    protocol::{self, Request, Response, Snapshot},
    store::{Db, Record, now},
};
use std::{fs, path::Path, sync::Arc, sync::atomic::Ordering::SeqCst, time::Duration};
use tokio::{io::AsyncReadExt, net::windows::named_pipe::NamedPipeServer, time::timeout};

pub struct Service {
    pub pipe: Option<NamedPipeServer>,
    pub view: Snapshot,
    db: Option<Db>,
    last_clean: i64,
    off: bool,
    history: Arc<Vec<Record>>,
    last_switch: Option<Record>,
    alerts: Vec<Record>,
}

pub fn save(home: &Path, old: &Config, c: &Config) -> Result<()> {
    ensure!(old.clash == c.clash, "禁止更改管理范围");
    let file = home.join("config.toml");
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
    let tmp = home.join("config.toml.next");
    fs::write(&tmp, content)?;
    ensure!(
        fs::read_to_string(&file)? == raw,
        "配置同时被修改，已取消保存"
    );
    fs::write(home.join("config.toml.bak"), raw)?;
    fs::rename(tmp, file)?;
    Ok(())
}
impl Service {
    pub fn new(home: &Paths, off: bool) -> Self {
        let mut s = Self {
            pipe: None,
            view: Snapshot::default(),
            db: None,
            last_clean: 0,
            off,
            history: Default::default(),
            last_switch: None,
            alerts: Vec::new(),
        };
        if !off {
            s.pipe = protocol::listen(&home.app).ok();
            s.db = Db::open(&home.data, true)
                .map_err(|e| s.view.issue = format!("{e}"))
                .ok();
            if let Ok(c) = Config::load(&home.data)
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
                && let Err(e) = db.cleanup(c.strategy.retention)
            {
                self.view.issue = e.to_string();
            }
        }
    }

    async fn command(&mut self, home: &Path, ctrl: &Control, req: Request) -> Result<String> {
        if matches!(req, Request::Read) {
            return Ok(String::new());
        }
        let c = Config::load(home)?;
        ensure!(!c.needs_profile(), "请在 data/config.toml 填写订阅 ID");
        match req {
            Request::Read => Ok(String::new()),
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
                self.view.locked = val;
                ctrl.wake();
                let msg = if val {
                    "已锁定，继续测速，暂停自动切换"
                } else {
                    "已恢复自动切换"
                };
                self.event(&c, "控制", msg);
                Ok(msg.into())
            }
            Request::Save { old, new } => {
                ensure!(*old == c, "配置已更新，请重新加载");
                if c.nodes != new.nodes {
                    let names = Api::connect(&c).await?.nodes(&c).await?;
                    ensure!(new.names().all(|n| names.contains(n)), "请先移除已失效节点");
                }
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
                        !ctrl.quit.load(SeqCst) && Config::load(home).is_ok_and(|x| x == c)
                    })
                    .await;
                ctrl.wake();
                if let Err(e) = result {
                    record.kind = "切换未确认".into();
                    record.reason = format!("{e}");
                    self.record(record);
                    return Err(e);
                }
                self.view.current = to.clone();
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
                self.record(r);
                Ok("测速完成 · 未增加异常次数".into())
            }
        }
    }

    pub async fn wait(&mut self, home: &Paths, ctrl: &Control, duration: Duration) {
        // The tray and pipe are serialized by the same worker. The window thread never does I/O with Clash.
        let pending = ctrl.local.lock().unwrap().pending.take();
        if let Some(req) = pending {
            let answer = self.command(&home.data, ctrl, req).await;
            let mut q = ctrl.local.lock().unwrap();
            q.busy = false;
            q.result = Some((answer.is_ok(), answer.unwrap_or_else(|e| format!("{e:#}"))));
            return;
        }
        if self.pipe.is_none() && !self.off {
            self.pipe = protocol::listen(&home.app).ok();
        }
        let Some(mut pipe) = self.pipe.take() else {
            tokio::select! {_=tokio::time::sleep(duration)=>{},_=ctrl.signal.notified()=>{}}
            return;
        };
        let incoming = tokio::select! {
            _=tokio::time::sleep(duration)=>None,
            _=ctrl.signal.notified()=>None,
            r=protocol::accept(&home.app,&mut pipe)=>Some(r)
        };
        if let Some(Ok(req)) = incoming {
            let result = self.command(&home.data, ctrl, req).await;
            self.view.paused = ctrl.paused.load(SeqCst);
            let response = Response {
                state: self.view.clone(),
                ok: result.is_ok(),
                reply: result.unwrap_or_else(|e| format!("{e:#}")),
            };
            let _ = timeout(Duration::from_millis(800), async {
                protocol::send(&mut pipe, &response)
                    .await
                    .context("消息传输失败")?;
                pipe.read_u8().await?;
                Ok::<_, anyhow::Error>(())
            })
            .await;
        }
        let _ = pipe.disconnect();
        self.pipe = Some(pipe);
    }
}
#[cfg(test)]
mod tests {
    use super::*;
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
