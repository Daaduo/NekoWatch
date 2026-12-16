use crate::{
    config::defaults,
    policy::{Action, Policy},
};
use std::time::Duration;

// An optional legacy log lets a developer compare the two implementations offline.
#[test]
fn replay_legacy_decisions() {
    let real = std::env::var_os("CLASH_WATCH_REPLAY").filter(|v| !v.is_empty());
    let rows=match real {
        Some(file)=>std::fs::read_to_string(file).unwrap(),
        None=>concat!(
          "10:49:41  节点选择 = 美国 2  |  异常 1/2，等待下一轮  |  美国 1 887 ms  美国 2 1760 ms  美国 3 436 ms  美国 4 394 ms\n",
          "10:50:11  节点选择 = 美国 1  |  连续两轮异常，已切换并回读确认 美国 2 → 美国 1  |  美国 1 225 ms  美国 2 531 ms  美国 3 211 ms  美国 4 632 ms\n"
        ).into(),
    };
    let c = defaults();
    let mut policy = Policy::default();
    let (mut n, mut switches) = (0, 0);
    for line in rows.lines() {
        let Some((_, data)) = line.split_once("节点选择 = ") else {
            continue;
        };
        let parts: Vec<_> = data.split("  |  ").collect();
        if parts.len() != 3 {
            continue;
        }
        let (current, expected) = if let Some((_, pair)) = parts[1].split_once("回读确认 ") {
            let (old, new) = pair.split_once(" → ").unwrap();
            switches += 1;
            (old, Action::Switch(new.to_owned()))
        } else if parts[1].starts_with("异常 1/") {
            (parts[0], Action::Wait(1))
        } else if parts[1].starts_with("正常") {
            (parts[0], Action::Keep)
        } else if parts[1].contains("没有健康") {
            (parts[0], Action::NoCandidate)
        } else {
            policy = Policy::default();
            continue;
        };
        let samples = parts[2]
            .split("  ")
            .map(|s| {
                let s = s.trim_end_matches(" ms");
                let (node, v) = s.rsplit_once(' ').unwrap();
                (
                    node.to_owned(),
                    if v == "错误或超时" {
                        0
                    } else {
                        v.parse().unwrap()
                    },
                )
            })
            .collect();
        assert_eq!(
            policy.assess(&c, current, &samples, Duration::from_secs(n * 30)),
            expected,
            "{line}"
        );
        n += 1;
    }
    assert!(n > 0);
    println!("Replay {n} legacy samples, {switches} verified switches, no differences");
}

// Local verification only. Use the read-only database connection, never start the
// worker or contact Clash. Only aggregate counters are written to stdout.
#[test]
fn compare_local_history_if_requested() {
    use crate::{
        config::Config,
        protection::{Comparison, Trial},
        store::{Db, now},
    };
    let Some(dir) = std::env::var_os("NEKOWATCH_REPLAY_DATA") else {
        return;
    };
    let home = std::path::Path::new(&dir);
    let mut c = Config::load(home).unwrap();
    assert!(!c.guard());
    let end = std::env::var("NEKOWATCH_REPLAY_END")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or_else(now);
    c.strategy.trial_until = end + 1;
    let rows = Db::open(home, false)
        .unwrap()
        .rows(&c.clash.profile, end - 86400, end, false)
        .unwrap();
    let mut trial = Trial::default();
    let mut totals = Comparison::default();
    let mut intervals = std::collections::BTreeMap::<u64, usize>::new();
    let mut skipped = 0;
    for mut r in rows {
        if r.sample()
            && r.kind != "手动测速"
            && (r.limit != c.monitor.max_latency
                || !c.names().all(|name| r.values.contains_key(name))
                || !c.names().any(|name| name == &r.before)
                || r.reason.contains("锁定")
                || !r.check.is_empty())
        {
            skipped += 1;
            r.values.clear();
        }
        if r.interval > 0 {
            c.monitor.interval = r.interval;
        }
        trial.observe(&c, &mut r);
        if !r.trial_node.is_empty() {
            *intervals.entry(r.interval).or_default() += 1;
        }
        totals.observe(&r);
    }
    assert!(totals.n > 0);
    println!("History intervals={intervals:?}, skipped={skipped} end={end}");
    println!("Comparison {}", serde_json::to_string(&totals).unwrap());
}
