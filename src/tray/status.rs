use super::*;
use clash_node_watch::store::{Record, dt, now};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Health {
    Good,
    Attention,
    Fault,
    Paused,
    Locked,
    Starting,
}
impl Health {
    pub fn label(self) -> &'static str {
        match self {
            Self::Good => "监测中",
            Self::Attention => "需关注",
            Self::Fault => "检测异常",
            Self::Paused => "已暂停",
            Self::Locked => "已锁定",
            Self::Starting => "正在连接",
        }
    }
}
pub fn latency(s: &DisplayState, n: &str) -> Option<u32> {
    s.snapshot.last.as_ref()?.values.get(n).copied()
}
pub fn reading(v: Option<u32>) -> String {
    match v {
        None => "暂无".into(),
        Some(0) => "失败".into(),
        Some(ms) => format!("{ms} ms"),
    }
}
pub fn stale(s: &DisplayState) -> bool {
    s.snapshot
        .last
        .as_ref()
        .is_none_or(|r| now() - r.at > 2 * r.interval as i64 + 10)
}
pub fn health(s: &DisplayState) -> Health {
    let v = &s.snapshot;
    let Some(c) = &s.config else {
        return if v.status.is_empty() {
            Health::Starting
        } else {
            Health::Fault
        };
    };
    if !c.monitor.enabled || v.paused {
        return Health::Paused;
    }
    if v.level >= 2
        || v.last
            .as_ref()
            .is_some_and(|r| matches!(r.kind.as_str(), "全组异常" | "无健康备选"))
    {
        return Health::Fault;
    }
    if v.locked {
        return Health::Locked;
    }
    if v.level == 1
        || stale(s)
        || latency(s, &v.current).is_none_or(|ms| ms == 0 || ms > c.monitor.max_latency)
    {
        Health::Attention
    } else {
        Health::Good
    }
}
pub fn pass_count(s: &DisplayState) -> (usize, usize) {
    let Some(c) = &s.config else { return (0, 0) };
    (
        c.names()
            .filter(|n| latency(s, n).is_some_and(|ms| ms > 0 && ms <= c.monitor.max_latency))
            .count(),
        c.names().count(),
    )
}
pub fn measured(s: &DisplayState, n: &str) -> String {
    match latency(s, n) {
        Some(0)
            if s.snapshot
                .last
                .as_ref()
                .and_then(|r| r.errors.get(n))
                .is_some_and(|e| e == "超时") =>
        {
            "超时".to_owned()
        }
        other => reading(other),
    }
}
pub fn fresh(s: &DisplayState) -> bool {
    let v = &s.snapshot;
    !stale(s)
        && v.level < 2
        && !v.paused
        && s.config.as_ref().is_some_and(|c| c.monitor.enabled)
        && v.available.contains(&v.current)
}
pub fn sole_healthy(s: &DisplayState) -> bool {
    fresh(s)
        && s.config.as_ref().is_some_and(|c| {
            latency(s, &s.snapshot.current).is_some_and(|ms| ms > 0 && ms <= c.monitor.max_latency)
        })
        && pass_count(s).0 == 1
}
pub fn tip(s: &DisplayState) -> String {
    let h = health(s);
    let v = &s.snapshot;
    let mut tip = format!("NekoWatch · {}", h.label());
    if let Some(c) = &s.config
        && !v.current.is_empty()
    {
        let (good, total) = pass_count(s);
        let history = !fresh(s);
        tip += &format!(
            "\n{}  {}{}   ·   {good}/{total} 达标",
            short(&v.current, 20),
            if history { "上次 " } else { "" },
            measured(s, &v.current)
        );
        if sole_healthy(s) {
            tip += "\n暂无达标备选";
        }
        if s.bad > 0 {
            tip += &format!(
                "\n连续异常 {}/{}",
                s.bad,
                if v.bad_limit > 0 {
                    v.bad_limit
                } else {
                    c.monitor.failure_threshold
                }
            );
        }
        if v.locked && v.lock_until > 0 {
            tip += &format!("\n锁定至 {}", dt(v.lock_until, "%T"));
        }
        if !v.next_check.is_empty() {
            tip += &format!("\n{}", v.next_check);
        }
        tip += &format!(
            "\n{}  ·  每 {} 秒",
            c.strategy.mode.title(),
            c.monitor.interval
        );
        if let Some(last) = &v.last {
            tip += &format!("  ·  {} 采样", dt(last.at, "%T"));
        }
    }
    if matches!(h, Health::Fault | Health::Paused | Health::Attention)
        && !v.status.is_empty()
        && v.level != 0
    {
        tip += &format!("\n{}", short(&v.status, 39));
    }
    tip
}
pub fn short(s: &str, n: usize) -> String {
    if s.chars().count() > n {
        format!(
            "{}…",
            s.chars().take(n.saturating_sub(1)).collect::<String>()
        )
    } else {
        s.to_owned()
    }
}
pub fn copy_utf16(dest: &mut [u16], s: &str) {
    dest.fill(0);
    let mut at = 0;
    for ch in s.chars() {
        if at + ch.len_utf16() >= dest.len() {
            break;
        }
        at += ch.encode_utf16(&mut dest[at..]).len();
    }
}
pub struct Notice(pub &'static str, pub String, pub bool);
#[derive(Default)]
pub struct Alerts {
    fault: Option<String>,
    last_warning: i64,
    last_unconfirmed: Option<i64>,
}
impl Alerts {
    pub fn event(&mut self, r: &Record, p: &Preferences) -> Option<Notice> {
        if r.kind == "控制" && r.reason.starts_with("定时锁定到期") {
            return p
                .switches
                .then(|| Notice("NekoWatch · 锁定到期", r.reason.clone(), false));
        }
        if r.switched() {
            self.fault = None;
            self.last_unconfirmed = None;
            if r.kind == "自动切换" && p.switches {
                return Some(Notice(
                    "NekoWatch · 已自动切换",
                    format!(
                        "{} → {}   {}\n{}",
                        r.before,
                        r.current,
                        reading(r.values.get(&r.current).copied()),
                        r.reason
                    ),
                    false,
                ));
            }
            return None;
        }
        if r.kind == "切换未确认" {
            if self.last_unconfirmed.is_some_and(|at| r.at - at < 120) {
                return None;
            }
            self.last_unconfirmed = Some(r.at);
            return p.errors.then(|| {
                Notice(
                    "NekoWatch · 切换未确认",
                    format!("{} → {}\n{}", r.before, r.current, r.reason),
                    true,
                )
            });
        }
        let repeated = self.fault.as_ref() == Some(&r.kind);
        self.fault = Some(r.kind.clone());
        if !p.errors || repeated || r.at - self.last_warning < 120 {
            return None;
        }
        self.last_warning = r.at;
        Some(Notice(
            "NekoWatch · 检测异常",
            format!("{}\n{}", r.kind, r.reason),
            true,
        ))
    }
    pub fn recover(&mut self, state: &DisplayState, p: &Preferences) -> Option<Notice> {
        if health(state) == Health::Good && self.fault.take().is_some() && p.recovered {
            return Some(Notice(
                "NekoWatch · 监测恢复",
                format!(
                    "{}   {}\n当前节点已恢复正常",
                    state.snapshot.current,
                    reading(latency(state, &state.snapshot.current))
                ),
                false,
            ));
        }
        None
    }
}
