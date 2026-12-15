use crate::config::{Config, Mode};
use std::{
    collections::{BTreeMap, VecDeque},
    time::Duration,
};

// Missing keys are unavailable members. Zero is an explicit failed probe.
// Transport and API errors never become zero-delay samples.
pub type Samples = BTreeMap<String, u32>;

#[derive(Default)]
pub struct Policy {
    previous: Option<(String, Duration)>,
    pub bad: u32,
    changed: Option<Duration>,
    better: Option<(String, u32)>,
    recent: BTreeMap<String, VecDeque<u32>>,
    pub reason: String,
}

#[derive(Debug, PartialEq)]
pub enum Action {
    Outside,
    Keep,
    Wait(u32),
    NoCandidate,
    Switch(String),
}

impl Policy {
    fn cost(&self, n: &str, c: &Config) -> u64 {
        let Some(q) = self.recent.get(n) else {
            return u64::MAX;
        };
        let values: Vec<u64> = q
            .iter()
            .map(|&v| {
                if v == 0 {
                    c.monitor.timeout
                } else {
                    u64::from(v)
                }
            })
            .collect();
        let avg = values.iter().sum::<u64>() / values.len() as u64;
        let jitter = values.windows(2).map(|x| x[0].abs_diff(x[1])).sum::<u64>()
            / values.len().saturating_sub(1).max(1) as u64;
        avg + jitter / 2
    }
    pub fn assess(
        &mut self,
        cfg: &Config,
        current: &str,
        samples: &Samples,
        now: Duration,
    ) -> Action {
        if !cfg.names().any(|n| n == current) || !samples.contains_key(current) {
            *self = Self::default();
            return Action::Outside;
        }
        let m = &cfg.monitor;
        self.reason.clear();
        if let Some((name, last)) = &self.previous
            && (name != current
                || now < *last
                || now.saturating_sub(*last)
                    > Duration::from_millis(m.interval * 1000 + (m.interval * 650).min(20000)))
        {
            *self = Self::default();
        }
        for name in cfg.names() {
            let q = self.recent.entry(name.clone()).or_default();
            if let Some(&v) = samples.get(name) {
                if q.len() >= 10 {
                    q.pop_front();
                }
                q.push_back(v);
            } else {
                q.clear();
            }
        }
        self.previous = Some((current.to_owned(), now));
        let ok = |n: &str| samples.get(n).is_some_and(|&v| v > 0 && v <= m.max_latency);
        let s = &cfg.strategy;
        let failed = samples[current] == 0;
        let need = failed || (s.mode != Mode::Failover && !ok(current));
        let good = |n: &&String| n.as_str() != current && ok(n);
        let by_tier = || {
            [&cfg.nodes.primary, &cfg.nodes.backup]
                .into_iter()
                .find_map(|tier| tier.iter().filter(good).min_by_key(|n| samples[*n]))
        };
        let candidate = match s.mode {
            Mode::Fastest => cfg.names().filter(good).min_by_key(|n| samples[*n]),
            Mode::Score => cfg.names().filter(good).min_by_key(|n| self.cost(n, cfg)),
            _ => by_tier(),
        };
        let cooldown = self
            .changed
            .is_some_and(|t| now.saturating_sub(t) < Duration::from_secs(s.cooldown));
        if need {
            self.better = None;
            self.bad = (self.bad + 1).min(m.failure_threshold);
            self.reason = if failed {
                "测速失败".into()
            } else {
                format!("延迟 {} ms 超过 {} ms", samples[current], m.max_latency)
            };
            if self.bad < m.failure_threshold {
                return Action::Wait(self.bad);
            }
            if cooldown && !failed {
                self.reason = "切换冷却中".into();
                return Action::Keep;
            }
            if candidate.is_none() {
                return Action::NoCandidate;
            }
            self.reason = format!("连续 {} 轮异常 · {}", m.failure_threshold, self.reason);
        } else {
            self.bad = 0;
            let Some(n) = candidate else {
                self.better = None;
                return Action::Keep;
            };
            let improved = match s.mode {
                Mode::Primary => {
                    cfg.nodes.backup.iter().any(|x| x == current) && cfg.nodes.primary.contains(n)
                }
                Mode::Fastest => {
                    samples[n] < samples[current] && samples[current] - samples[n] >= s.margin
                }
                Mode::Score => {
                    self.cost(n, cfg) < self.cost(current, cfg)
                        && self.cost(current, cfg) - self.cost(n, cfg) >= s.margin as u64
                }
                _ => false,
            };
            if !improved || cooldown {
                self.better = None;
                return Action::Keep;
            }
            let hits = self
                .better
                .take()
                .filter(|(a, _)| a == n)
                .map_or(1, |(_, v)| v + 1);
            self.better = Some((n.clone(), hits));
            self.reason = format!(
                "{} · {} 连续达标 {}/{}",
                s.mode.title(),
                n,
                hits,
                s.recovery
            );
            if hits < s.recovery {
                return Action::Keep;
            }
        }
        let Some(node) = candidate.cloned() else {
            return Action::NoCandidate;
        };
        self.previous = Some((node.clone(), now));
        self.changed = Some(now);
        self.bad = 0;
        self.better = None;
        Action::Switch(node)
    }
}

#[derive(Default)]
pub struct History(BTreeMap<String, VecDeque<u32>>);
impl History {
    pub fn add(&mut self, s: &Samples) {
        for (k, v) in s {
            let q = self.0.entry(k.clone()).or_default();
            if q.len() >= 120 {
                q.pop_front();
            }
            q.push_back(*v);
        }
    }
    pub fn report(&self, cfg: &Config) -> String {
        let mut lines = vec![
            "每个节点最近 120 次以内的测速统计（毫秒）".to_string(),
            "均值、P95、抖动只含成功响应。抖动为相邻成功样本延迟差的绝对值均值。".to_string(),
            format!(
                "达标指成功且不超过 {} ms。重启或变更配置会清空窗口。",
                cfg.monitor.max_latency
            ),
            String::new(),
        ];
        for name in cfg.names() {
            let Some(q) = self.0.get(name) else { continue };
            let mut ok: Vec<_> = q.iter().copied().filter(|n| *n > 0).collect();
            let rate = |n: usize| 100.0 * n as f64 / q.len() as f64;
            let good = ok.iter().filter(|&&n| n <= cfg.monitor.max_latency).count();
            let mut line = format!(
                "{name}    {} 次    响应 {:.1}%    达标 {:.1}%",
                q.len(),
                rate(ok.len()),
                rate(good)
            );
            if !ok.is_empty() {
                let jitter = if ok.len() < 2 {
                    "—".to_string()
                } else {
                    let diffs = ok
                        .windows(2)
                        .map(|w| u64::from(w[0].abs_diff(w[1])))
                        .sum::<u64>();
                    format!("{:.0}", diffs as f64 / (ok.len() - 1) as f64)
                };
                let avg = ok.iter().map(|&v| f64::from(v)).sum::<f64>() / ok.len() as f64;
                ok.sort_unstable();
                let p95 = ok[(ok.len() * 95).div_ceil(100) - 1];
                line += &format!("    均值 {avg:.0}    P95 {p95}    抖动 {jitter}");
            }
            lines.push(line);
        }
        lines.join("\r\n")
    }
}

#[cfg(test)]
mod tests {
    use super::{Action::*, *};
    use crate::config::defaults;
    fn round(p: &mut Policy, t: u64, i: usize, a: [u32; 4]) -> Action {
        let c = defaults();
        let s = c.names().cloned().zip(a).collect();
        p.assess(&c, &format!("美国 {i}"), &s, Duration::from_secs(t))
    }
    #[test]
    fn mixed_failures_and_boundary() {
        let mut p = Policy::default();
        assert_eq!(round(&mut p, 0, 2, [400, 501, 51, 80]), Wait(1));
        assert_eq!(round(&mut p, 30, 2, [400, 500, 51, 80]), Keep);
        assert_eq!(round(&mut p, 60, 2, [400, 0, 51, 80]), Wait(1));
        assert_eq!(
            round(&mut p, 90, 2, [400, 530, 51, 80]),
            Switch("美国 1".into())
        );
    }
    #[test]
    fn backup_and_no_preemption() {
        let mut p = Policy::default();
        assert_eq!(round(&mut p, 0, 1, [0, 700, 351, 80]), Wait(1));
        assert_eq!(
            round(&mut p, 30, 1, [0, 700, 351, 80]),
            Switch("美国 4".into())
        );
        assert_eq!(round(&mut p, 60, 4, [10, 11, 30, 400]), Keep);
        assert_eq!(round(&mut p, 90, 4, [300, 200, 30, 0]), Wait(1));
        assert_eq!(
            round(&mut p, 120, 4, [300, 200, 30, 0]),
            Switch("美国 2".into())
        );
    }
    #[test]
    fn no_healthy_and_recovery() {
        let mut p = Policy::default();
        assert_eq!(round(&mut p, 0, 1, [0; 4]), Wait(1));
        assert_eq!(round(&mut p, 30, 1, [0; 4]), NoCandidate);
        assert_eq!(
            round(&mut p, 60, 1, [600, 0, 50, 50]),
            Switch("美国 3".into())
        );
    }
    #[test]
    fn manual_sleep_and_missing() {
        let mut p = Policy::default();
        for (t, i) in [(0, 1), (30, 2), (120, 2), (10, 2)] {
            assert_eq!(round(&mut p, t, i, [700, 700, 30, 20]), Wait(1));
        }
        assert_eq!(round(&mut p, 40, 9, [1; 4]), Outside);
        assert_eq!(
            p.assess(&defaults(), "美国 1", &Samples::new(), Duration::ZERO),
            Outside
        );
    }
    #[test]
    fn jitter_needs_two_measurements() {
        let mut h = History::default();
        let s = Samples::from([("美国 1".into(), 211)]);
        h.add(&s);
        assert!(h.report(&defaults()).contains("抖动 —"));
        h.add(&s);
        assert!(h.report(&defaults()).contains("抖动 0"));
    }
    #[test]
    fn history_is_bounded() {
        let mut h = History::default();
        for i in 0..125 {
            h.add(&Samples::from([("美国 1".into(), i)]));
        }
        let report = h.report(&defaults());
        assert!(
            report.contains("120 次") && report.contains("P95 118") && report.contains("抖动 1")
        );
    }
}

#[cfg(test)]
mod modes {
    use super::*;
    use crate::config::defaults;
    fn check(policy: &mut Policy, c: &Config, index: usize, t: u64, values: [u32; 4]) -> Action {
        let s = c.names().cloned().zip(values).collect();
        policy.assess(c, &format!("美国 {index}"), &s, Duration::from_secs(t))
    }
    #[test]
    fn failover_only_switches_on_failure() {
        let mut c = defaults();
        c.strategy.mode = Mode::Failover;
        let mut p = Policy::default();
        for t in [0, 30] {
            assert_eq!(check(&mut p, &c, 1, t, [900, 220, 80, 70]), Action::Keep);
        }
        assert_eq!(check(&mut p, &c, 1, 60, [0, 220, 80, 70]), Action::Wait(1));
        assert_eq!(
            check(&mut p, &c, 1, 90, [0, 220, 80, 70]),
            Action::Switch("美国 2".into())
        );
    }
    #[test]
    fn improvement_streak_and_tiers() {
        let mut c = defaults();
        c.strategy.recovery = 2;
        for mode in [Mode::Fastest, Mode::Score, Mode::Primary] {
            c.strategy.mode = mode;
            let mut p = Policy::default();
            assert_eq!(check(&mut p, &c, 3, 0, [250, 260, 410, 120]), Action::Keep);
            assert_eq!(
                check(&mut p, &c, 3, 30, [250, 260, 410, 120]),
                Action::Switch(
                    if mode == Mode::Primary {
                        "美国 1"
                    } else {
                        "美国 4"
                    }
                    .into()
                )
            );
        }
    }
    #[test]
    fn cooldown_bypassed_by_outage() {
        let mut c = defaults();
        c.strategy.cooldown = 180;
        c.monitor.failure_threshold = 1;
        let mut p = Policy::default();
        assert_eq!(
            check(&mut p, &c, 1, 0, [600, 220, 80, 70]),
            Action::Switch("美国 2".into())
        );
        assert_eq!(check(&mut p, &c, 2, 30, [190, 820, 80, 70]), Action::Keep);
        assert_eq!(
            check(&mut p, &c, 2, 60, [190, 0, 80, 70]),
            Action::Switch("美国 1".into())
        );
    }
}
