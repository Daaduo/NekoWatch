use anyhow::Result;
use clash_node_watch::{
    config::Config,
    policy::{Action, Policy},
    protocol::{self, Request, Snapshot},
    store::{Db, Record, dt, now},
};
use std::{
    fmt::Write,
    fs,
    path::{Path, PathBuf},
    sync::{
        Arc,
        mpsc::{self, Receiver, Sender},
    },
    time::Duration,
};
pub enum Cmd {
    Call(Request),
    Span(i64, i64),
    Refresh,
}
pub enum Update {
    Status(Box<Snapshot>, Option<Box<Config>>),
    Problem(String),
    Message(bool, String),
    Data(Arc<Vec<Record>>, Arc<Vec<Record>>),
    Storage(String),
}
// A background probe can temporarily occupy the single local pipe. Only retry a
// status poll if the pipe was busy before connecting. Never replay an action.
fn busy_poll(req: &Request, e: &anyhow::Error) -> bool {
    const ERROR_PIPE_BUSY: i32 = 231;
    matches!(req, Request::Read)
        && e.downcast_ref::<std::io::Error>()
            .and_then(|io| io.raw_os_error())
            == Some(ERROR_PIPE_BUSY)
}
pub fn connect(
    home: clash_node_watch::paths::Paths,
    ctx: eframe::egui::Context,
    preview: bool,
) -> (Sender<Cmd>, Receiver<Update>) {
    let (sender, rx) = mpsc::channel();
    let (tx, receiver) = mpsc::channel();
    std::thread::spawn(move || {
        let Ok(rt) = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
        else {
            return;
        };
        let mut key = None;
        let mut span = (86400i64, 0i64);
        let mut rev = 0;
        let mut offline = false;
        loop {
            let command = if key.is_none() && !offline {
                Cmd::Refresh
            } else {
                match rx.recv_timeout(Duration::from_millis(1350)) {
                    Ok(x) => x,
                    Err(mpsc::RecvTimeoutError::Disconnected) => break,
                    Err(_) => Cmd::Call(Request::Read),
                }
            };
            let req = match command {
                Cmd::Span(a, b) => {
                    span = (a, b);
                    key = None;
                    Request::Read
                }
                Cmd::Call(req) => req,
                Cmd::Refresh => {
                    key = None;
                    Request::Read
                }
            };
            let mut current = None;
            if !preview {
                let mut reply = rt.block_on(protocol::client(&home.app, &req));
                // Each attempt already waits about a second for a free pipe.
                // Bound the total backoff and keep waiting off the render thread.
                for _ in 0..4 {
                    if !reply.as_ref().is_err_and(|e| busy_poll(&req, e)) {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(65));
                    reply = rt.block_on(protocol::client(&home.app, &req));
                }
                match reply {
                    Ok(r) => {
                        if offline {
                            key = None;
                        }
                        offline = false;
                        rev = r.state.revision;
                        current = if r.state.needs_setup {
                            Some(clash_node_watch::config::defaults())
                        } else {
                            Config::for_profile(&home.data, &r.state.profile)
                                .ok()
                                .flatten()
                        };
                        if !matches!(req, Request::Read) {
                            let _ = tx.send(Update::Message(r.ok, r.reply));
                        }
                        if tx
                            .send(Update::Status(
                                Box::new(r.state),
                                current.clone().map(Box::new),
                            ))
                            .is_err()
                        {
                            break;
                        }
                    }
                    Err(e) => {
                        offline = true;
                        if tx.send(Update::Problem(format!("{e}"))).is_err() {
                            break;
                        }
                    }
                }
            } else {
                offline = true;
            }
            let c = if preview {
                Config::load(&home.data).unwrap_or_else(|_| clash_node_watch::config::defaults())
            } else if let Some(c) = current.filter(|c| !c.needs_profile()) {
                c
            } else {
                key = Some((span, rev, now() / 60, String::new()));
                ctx.request_repaint();
                continue;
            };
            let new_key = (span, rev, now() / 60, c.clash.profile.clone());
            if key.as_ref() != Some(&new_key) {
                let read = || -> Result<_> {
                    let db = Db::open(&home.data, false)?;
                    let end = if span.1 == 0 { now() + 2 } else { span.1 };
                    let start = if span.1 == 0 {
                        end - span.0.max(86400)
                    } else {
                        span.0
                    };
                    let rows = db.rows(&c.clash.profile, start, end, false)?;
                    let events = db.rows(&c.clash.profile, 0, now() + 10, true)?;
                    Ok((rows, events))
                };
                match read() {
                    Ok((rows, events)) => {
                        if preview && let Some(i) = rows.iter().rposition(|x| x.sample()) {
                            let r = &rows[i];
                            let quality = clash_node_watch::protection::live_ratings(
                                &c,
                                &rows[..i],
                                &r.values,
                            );
                            let recommendation = clash_node_watch::protection::suggest(
                                &c, &r.current, &r.values, &quality,
                            )
                            .unwrap_or_default();
                            let snap = Snapshot {
                                quality,
                                recommendation,
                                current: r.current.clone(),
                                last: Some(r.clone()),
                                all: c.names().cloned().collect(),
                                available: c.names().cloned().collect(),
                                status: "离线历史预览".into(),
                                ..Default::default()
                            };
                            let _ = tx.send(Update::Status(Box::new(snap), Some(Box::new(c))));
                        }
                        if tx
                            .send(Update::Data(Arc::new(rows), Arc::new(events)))
                            .is_err()
                        {
                            break;
                        }
                    }
                    Err(e) => {
                        let _ = tx.send(Update::Storage(format!("{e}")));
                    }
                }
                key = Some(new_key);
            }
            ctx.request_repaint();
        }
    });
    (sender, receiver)
}
pub use clash_node_watch::display::{Stats, rate, stats};
#[derive(Default)]
pub struct ResultSet {
    pub n: usize,
    pub changes: usize,
    pub bad: usize,
    pub failures: usize,
    pub slowest: i64,
    pub good_ms: u64,
}
pub fn simulate(rows: &[Record], cfg: &Config) -> ResultSet {
    let mut out = ResultSet::default();
    let mut p = Policy::default();
    let mut exit = String::new();
    let mut streak = 0;
    let mut last = None;
    let mut was_bad = false;
    for r in rows {
        if r.kind == "手动测速" || !r.check.is_empty() {
            continue;
        }
        if !r.sample() || !cfg.names().all(|v| r.values.contains_key(v)) || r.kind == "切换未确认"
        {
            last = None;
            continue;
        }
        let dt = last.and_then(|at| r.elapsed_since(at));
        if dt.is_none() {
            p = Policy::default();
            streak = 0;
            was_bad = false;
            exit = if cfg.names().any(|x| *x == r.before) {
                r.before.clone()
            } else {
                cfg.nodes.primary[0].clone()
            };
        }
        if was_bad {
            streak += dt.unwrap_or_default();
            out.slowest = out.slowest.max(streak);
        }
        last = Some(r.at);
        out.n += 1;
        let ms = r.values[&exit];
        if cfg.names().all(|n| r.values[n] == 0) {
            p.clear_streak();
        } else if let Action::Switch(to) = p.evaluate(
            cfg,
            &exit,
            &r.values,
            Duration::from_secs(r.at.max(0) as u64),
            false,
        ) {
            exit = to;
            out.changes += 1;
        }
        if ms == 0 {
            out.failures += 1;
        } else {
            out.good_ms += ms as u64;
        }
        was_bad = ms == 0 || ms > cfg.monitor.max_latency;
        if was_bad {
            out.bad += 1;
        } else {
            streak = 0;
        }
    }
    out
}
fn safe(value: &str) -> String {
    let prefix = if value.trim_start().starts_with(['=', '+', '-', '@']) {
        "'"
    } else {
        ""
    };
    format!("\"{}{}\"", prefix, value.replace('"', "\"\""))
}
pub fn export(home: &Path, rows: &[Record]) -> Result<PathBuf> {
    let dir = home.join("exports");
    fs::create_dir_all(&dir)?;
    let path = dir.join(format!("节点明细-{}.csv", dt(now(), "%Y%m%d-%H%M%S")));
    let mut text = String::from(
        "\u{feff}时间,类型,原节点,选择或目标,采样节点,延迟ms,异常,阈值ms,原因,数据来源,复核类型,模拟在用,模拟建议切至\r\n",
    );
    for r in rows {
        let mut add = |n: &str, ms: &str, e: &str| {
            let _ = writeln!(
                text,
                "{},{},{},{},{},{},{},{},{},{},{},{},{}\r",
                dt(r.at, "%Y-%m-%d %H:%M:%S"),
                safe(&r.kind),
                safe(&r.before),
                safe(&r.current),
                safe(n),
                ms,
                safe(e),
                r.limit,
                safe(&r.reason),
                safe(&r.source),
                safe(&r.check),
                safe(&r.trial_node),
                safe(&r.trial_to)
            );
        };
        if r.values.is_empty() {
            add("", "", "");
        }
        for (n, v) in &r.values {
            add(
                n,
                &if *v > 0 { v.to_string() } else { String::new() },
                r.errors.get(n).map_or("", String::as_str),
            );
        }
    }
    fs::write(&path, text)?;
    Ok(path)
}
#[cfg(test)]
mod tests {
    #[test]
    fn pipe_contention_only_retries_reads() {
        let busy =
            anyhow::Error::new(std::io::Error::from_raw_os_error(231)).context("监测端未连接");
        assert!(busy_poll(&Request::Read, &busy));
        for cmd in [
            Request::Lock(true),
            Request::Pause(false),
            Request::Measure,
            Request::Switch {
                from: "美国 1".into(),
                to: "美国 2".into(),
            },
        ] {
            assert!(!busy_poll(&cmd, &busy));
        }
        for code in [2, 5, 109] {
            assert!(!busy_poll(
                &Request::Read,
                &std::io::Error::from_raw_os_error(code).into()
            ));
        }
        assert!(!busy_poll(&Request::Read, &anyhow::anyhow!("请求超时")));
    }
    use super::*;
    #[test]
    fn simulation_respects_streaks_and_ignores_manual_samples() {
        let c = clash_node_watch::config::defaults();
        let mut rows = vec![];
        for (i, kind) in ["测速", "手动测速", "测速"].iter().enumerate() {
            let mut r = Record::new(&c, kind, "");
            r.at = 1800000000 + i as i64 * 15;
            r.before = c.nodes.primary[0].clone();
            for n in c.names() {
                r.values
                    .insert(n.clone(), if *n == r.before { 610 } else { 210 });
            }
            rows.push(r);
        }
        assert_eq!(simulate(&rows[..2], &c).changes, 0);
        let out = simulate(&rows, &c);
        // The first two probes measured 610 on the selected node. The 210 ms
        // candidate only carries traffic after the second decision.
        assert_eq!((out.n, out.changes, out.bad, out.good_ms), (2, 1, 2, 1220));
        let mut third = rows.last().unwrap().clone();
        third.at += 60;
        rows.push(third);
        let out = simulate(&rows, &c);
        assert_eq!((out.n, out.changes, out.bad, out.good_ms), (3, 1, 2, 1430));
        assert_eq!(safe("  =1+2"), "\"'  =1+2\"");
        assert_eq!(safe("a,b\""), "\"a,b\"\"\"");
    }
    #[test]
    fn honest_kpis() {
        let c = clash_node_watch::config::defaults();
        let rows = [200, 500, 0, 650].map(|v| {
            let mut r = Record::new(&c, "测速", "");
            r.values.insert("美国 1".to_string(), v);
            r
        });
        let s = stats(&rows, "美国 1");
        assert_eq!((s.count, s.good, s.ok, s.p95), (4, 2, 3, 650));
        assert_eq!(s.hours.iter().map(|h| h.0).sum::<usize>(), 4);
        assert_eq!(s.hours.iter().map(|h| h.1).sum::<usize>(), 2);
        assert_eq!(s.mean, 450.);
        assert_eq!(s.jitter, Some(225.));
        assert_eq!(s.bins, [1, 1, 1, 0, 1]);
        assert_eq!(rate(0, 0), "—");
        assert_eq!(rate(2, 4), "50.0%");
    }
}
