use super::*;
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Tone {
    Neutral,
    Attention,
    Fault,
}
pub(super) fn summary(s: &DisplayState) -> (String, Tone) {
    let v = &s.snapshot;
    let h = health(s);
    let Some(c) = &s.config else {
        return (
            if v.status.is_empty() {
                "正在连接后台".into()
            } else {
                v.status.clone()
            },
            Tone::Fault,
        );
    };
    if c.needs_profile() {
        return ("请先在配置中填写订阅 ID".into(), Tone::Attention);
    }
    if h == Health::Paused {
        return (
            if v.paused {
                "监测已暂停，显示上次采样"
            } else {
                "配置已停用监测"
            }
            .into(),
            Tone::Neutral,
        );
    }
    if h == Health::Fault {
        return (
            if v.status.is_empty() {
                "当前没有达标节点".into()
            } else {
                v.status.clone()
            },
            Tone::Fault,
        );
    }
    if !v.current.is_empty() && !v.available.contains(&v.current) {
        return ("当前节点不在名单内，已停止干预".into(), Tone::Attention);
    }
    if stale(s) {
        return ("采样已过期，等待更新".into(), Tone::Attention);
    }
    if v.locked {
        if v.lock_until > 0 {
            return (
                format!(
                    "锁定剩余 {} 分钟 · 仅测速",
                    ((v.lock_until - now()).max(0) + 59) / 60
                ),
                Tone::Neutral,
            );
        }
        return ("已锁定，继续测速但不自动切换".into(), Tone::Neutral);
    }
    if !v.next_check.is_empty() {
        return (
            if v.failed > 0 {
                format!("连续失败 {} 次 · 待复核", v.failed)
            } else {
                v.next_check.clone()
            },
            Tone::Attention,
        );
    }
    if s.bad > 0 {
        let limit = if v.bad_limit > 0 {
            v.bad_limit
        } else {
            c.monitor.failure_threshold
        };
        let next = if s.bad < limit {
            "等待下一轮检测"
        } else if v.status.contains("冷却") {
            "切换冷却中"
        } else {
            "检查可用节点"
        };
        return (
            format!("连续异常 {}/{}  ·  {next}", s.bad, limit),
            Tone::Attention,
        );
    }
    if sole_healthy(s) {
        return ("暂无达标备选，当前节点正常".into(), Tone::Attention);
    }
    if v.level > 0 && !v.status.is_empty() {
        return (v.status.clone(), Tone::Attention);
    }
    if h == Health::Attention {
        return ("测量未达标，等待定时检测".into(), Tone::Attention);
    }
    if let Some(last) = &s.last_switch
        && now() - last.at <= 180
    {
        return (
            format!(
                "{}  {} → {}",
                dt(last.at, "%H:%M"),
                last.before,
                last.current
            ),
            Tone::Neutral,
        );
    }
    let hourly = stats(
        &s.history[s.history.partition_point(|r| r.at < now() - 3600)..],
        &v.current,
    );
    (
        format!(
            "保持当前节点  ·  近 1 小时达标 {}",
            rate(hourly.good, hourly.count)
        ),
        Tone::Neutral,
    )
}
pub(super) fn compact(text: &str, width: usize) -> String {
    let cleaned: String = text
        .chars()
        .map(|ch| if ch.is_control() { ' ' } else { ch })
        .collect();
    let weight = |ch: char| if ch.is_ascii() { 1 } else { 2 };
    if cleaned.chars().map(weight).sum::<usize>() <= width {
        return cleaned;
    }
    let mut budget = width.saturating_sub(2);
    let mut out = String::new();
    for ch in cleaned.chars() {
        let used = weight(ch);
        if budget < used {
            break;
        }
        out.push(ch);
        budget -= used;
    }
    out.push('…');
    out
}
pub(super) fn can_switch(s: &DisplayState, from: &str, to: &str) -> bool {
    let v = &s.snapshot;
    let exists = |n: &str| {
        v.available.iter().any(|x| x == n)
            && s.config
                .as_ref()
                .is_some_and(|cfg| cfg.names().any(|x| x == n))
    };
    from != to && from == v.current && exists(from) && exists(to)
}
pub(super) fn details(s: &DisplayState, n: &str) -> [String; 3] {
    let since = now() - 3600;
    let m = stats(&s.history[s.history.partition_point(|r| r.at < since)..], n);
    [
        rate(m.good, m.count),
        if m.ok > 0 {
            format!("{} ms", m.p95)
        } else {
            "—".into()
        },
        if m.count > 0 {
            format!("{} 次", m.count - m.ok)
        } else {
            "—".into()
        },
    ]
}
pub(super) fn notice(s: &DisplayState, n: &str) -> (String, Tone) {
    let v = &s.snapshot;
    if !v.available.iter().any(|x| x == n) {
        return ("该节点当前不可用".into(), Tone::Fault);
    }
    if !fresh(s) {
        return ("显示的是历史采样，请检查节点状态".into(), Tone::Attention);
    }
    match latency(s, n) {
        None => ("还没有该节点的采样".into(), Tone::Attention),
        Some(0) => {
            let why = v
                .last
                .as_ref()
                .and_then(|r| r.errors.get(n))
                .map_or("探测失败", String::as_str);
            (format!("最近一次{}，请谨慎切换", why), Tone::Fault)
        }
        Some(ms)
            if s.config
                .as_ref()
                .is_some_and(|c| ms > c.monitor.max_latency) =>
        {
            ("最近一次延迟超过当前阈值".into(), Tone::Attention)
        }
        _ if v.follows_group == Some(true) => {
            ("OpenAI 跟随此组，新连接也可能换线".into(), Tone::Attention)
        }
        _ => ("仅更改已配置的策略组，保留现有连接".into(), Tone::Neutral),
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn summary_prioritizes_live_warnings_and_sessions() {
        let mut s = crate::tray::tests::state();
        assert!(summary(&s).0.contains("保持"));
        s.bad = 1;
        s.snapshot
            .last
            .as_mut()
            .unwrap()
            .values
            .insert(s.snapshot.current.clone(), 650);
        assert!(summary(&s).0.contains("异常"));
        s.snapshot.next_check = "失败复核".into();
        assert!(summary(&s).0.contains("复核"));
        s.snapshot.locked = true;
        assert!(summary(&s).0.contains("锁定"));
        s.config = None;
        s.snapshot.status.clear();
        assert!(summary(&s).0.contains("连接后台"));
    }
    #[test]
    fn truncation_keeps_unicode_and_single_lines() {
        assert_eq!(compact("美国 1", 6), "美国 1");
        assert_eq!(compact("AB\nC", 6), "AB C");
        assert_eq!(compact("美国 123", 6), "美国…");
        assert_eq!(compact("📍📍📍📍", 6), "📍📍…");
    }
    #[test]
    fn switch_requires_unchanged_source_and_configured_targets() {
        let mut s = crate::tray::tests::state();
        assert!(can_switch(&s, "美国 2", "美国 4"));
        assert!(!can_switch(&s, "美国 2", "美国 2"));
        s.snapshot.available.push("其他线路".into());
        assert!(!can_switch(&s, "美国 2", "其他线路"));
        s.snapshot.available.retain(|n| n != "美国 4");
        assert!(!can_switch(&s, "美国 2", "美国 4"));
        s.snapshot.current = "美国 1".into();
        assert!(!can_switch(&s, "美国 2", "美国 3"));
    }
}
