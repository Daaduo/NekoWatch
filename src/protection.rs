//! Shared scoring and observation. This module has no access to the Clash controller.
use crate::{
    config::Config,
    policy::{Action, Policy, Samples},
    store::Record,
};
use std::{
    collections::{BTreeMap, VecDeque},
    time::Duration,
};

pub fn in_return_window(from: i64, at: i64) -> bool {
    (0..600).contains(&at.saturating_sub(from))
}

#[derive(Default, Clone, Debug, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Paired {
    pub count: usize,
    pub only_new: usize,
    pub only_old: usize,
    pub old_failed: usize,
    pub new_failed: usize,
    pub median_gain: Option<f64>,
    #[serde(skip)]
    gains: Vec<i64>,
}
impl Paired {
    pub fn add(&mut self, row: &Record, old: &str, new: &str) {
        let (Some(&a), Some(&b)) = (row.values.get(old), row.values.get(new)) else {
            return;
        };
        let pass = |x| x > 0 && x <= row.limit;
        self.count += 1;
        self.only_new += usize::from(pass(b) && !pass(a));
        self.only_old += usize::from(pass(a) && !pass(b));
        self.old_failed += usize::from(a == 0);
        self.new_failed += usize::from(b == 0);
        if a > 0 && b > 0 {
            let gain = i64::from(a) - i64::from(b);
            let i = self.gains.partition_point(|&x| x < gain);
            self.gains.insert(i, gain);
            let n = self.gains.len();
            self.median_gain = Some((self.gains[(n - 1) / 2] + self.gains[n / 2]) as f64 / 2.);
        }
    }
    pub fn summary(&self, total: usize) -> String {
        let gain = self
            .median_gain
            .map_or("—".to_owned(), |x| format!("{x:+.1} ms"));
        format!(
            "仅新达标 {} · 仅旧达标 {} · 失败 旧 {} / 新 {} · 中位改善 {gain} · 未覆盖 {}",
            self.only_new,
            self.only_old,
            self.old_failed,
            self.new_failed,
            total.saturating_sub(self.count)
        )
    }
}

pub const WEEK: i64 = 7 * 86400;
#[cfg(test)]
mod tests;
pub type Ratings = BTreeMap<String, u32>;
pub fn live_ratings(c: &Config, rows: &[Record], current: &Samples) -> Ratings {
    current
        .iter()
        .map(|(name, &val)| {
            let mut q = VecDeque::from([val]);
            for row in rows
                .iter()
                .rev()
                .filter(|r| r.sample() && r.kind != "手动测速")
                .take(9)
            {
                let Some(&ms) = row.values.get(name) else {
                    break;
                };
                q.push_front(ms);
            }
            (name.clone(), rating(&q, c.monitor.max_latency))
        })
        .collect()
}

// Clamp the speed contributions to the active threshold. A failed probe is never fast.
pub fn rating(values: &VecDeque<u32>, limit: u32) -> u32 {
    if values.is_empty() {
        return 0;
    }
    let mut ok = 0;
    let mut valid = 0;
    let mut sum = 0_f64;
    let mut jitter = 0_f64;
    let mut prev: Option<u32> = None;
    for &v in values.iter().filter(|&&v| v > 0) {
        ok += usize::from(v <= limit);
        valid += 1;
        sum += v as f64;
        if let Some(last) = prev {
            jitter += v.abs_diff(last) as f64;
        }
        prev = Some(v);
    }
    if valid == 0 {
        return 0;
    }
    let len = values.len() as f64;
    let speed = |ms: f64| (1. - ms / limit.max(1) as f64).clamp(0., 1.);
    let last = values[values.len() - 1];
    let live = if last == 0 { 0. } else { speed(last as f64) };
    let smooth = if valid == 1 {
        0.5
    } else {
        speed(jitter / (valid - 1) as f64)
    };
    (35. * ok as f64 / len
        + 25. * live
        + 15. * speed(sum / valid as f64)
        + 15. * smooth
        + 10. * valid as f64 / len)
        .round() as u32
}
pub fn suggest(c: &Config, cur: &str, v: &Samples, ratings: &Ratings) -> Option<String> {
    [&c.nodes.primary, &c.nodes.backup]
        .into_iter()
        .find_map(|tier| {
            tier.iter()
                .filter(|n| {
                    n.as_str() != cur
                        && v.get(*n)
                            .is_some_and(|&x| x > 0 && x <= c.monitor.max_latency)
                })
                .min_by_key(|n| {
                    (
                        std::cmp::Reverse(ratings.get(*n).copied().unwrap_or_default()),
                        v[*n],
                    )
                })
                .cloned()
        })
}

#[derive(Default)]
pub struct Trial {
    policy: Policy,
    selected: String,
    last: i64,
}
impl Trial {
    // Record the path the alternate policy would have taken, never a switch command.
    pub fn observe(&mut self, c: &Config, r: &mut Record) {
        r.trial_node.clear();
        r.trial_to.clear();
        if r.kind == "手动测速" {
            return;
        }
        if c.guard() || r.at >= c.strategy.trial_until || !r.sample() || r.kind == "切换未确认"
        {
            *self = Self::default();
            return;
        }
        if !r.values.contains_key(&self.selected)
            || r.at < self.last
            || r.at - self.last > r.interval as i64 + 20
        {
            self.selected = r.before.clone();
            self.policy = Policy::default();
        }
        self.last = r.at;
        r.trial_node = self.selected.clone();
        if r.values.values().all(|&x| x == 0) {
            self.policy.clear_streak();
            return;
        }
        if let Action::Switch(to) = self.policy.assess(
            &c.protection(),
            &self.selected,
            &r.values,
            Duration::from_secs(r.at.max(0) as u64),
        ) {
            r.trial_to = to.clone();
            self.selected = to;
        }
    }
}
#[derive(Default, Clone, Debug, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Outcomes {
    pub pairs: [Paired; 2],
    #[serde(skip)]
    failing: bool,
    pub reversals: usize,
    pub worst_failure_secs: u64,
    pub follow: [[usize; 2]; 2],
    #[serde(skip)]
    pending: Option<(i64, String, String, u8)>,
    #[serde(skip)]
    failure_secs: u64,
}
impl Outcomes {
    fn update(&mut self, r: &Record, before: &str, to: &str, v: u32, elapsed: u64) {
        if self.failing {
            self.failure_secs += elapsed;
            self.worst_failure_secs = self.worst_failure_secs.max(self.failure_secs);
        }
        self.failing = v == 0;
        if !self.failing {
            self.failure_secs = 0;
        }
        if self
            .pending
            .as_ref()
            .is_some_and(|(_, _, target, _)| target != before)
        {
            self.pending = None;
        }
        if let Some((at, from, _, step)) = &mut self.pending {
            *step = step.saturating_add(1);
            if matches!(*step, 1 | 3) {
                let entry = &mut self.follow[usize::from(*step == 3)];
                entry[0] += usize::from(v > 0 && v <= r.limit);
                entry[1] += 1;
                self.pairs[usize::from(*step == 3)].add(r, from, before);
            }
            if !to.is_empty() && to == from && in_return_window(*at, r.at) {
                self.reversals += 1;
            }
        }
        if !to.is_empty() {
            self.pending = Some((r.at, before.into(), to.into(), 0));
        }
    }
}
#[derive(Default, Clone, Debug, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Comparison {
    pub real: Outcomes,
    pub proposed: Outcomes,
    #[serde(skip)]
    last: Option<i64>,
    pub n: usize,
    pub real_changes: usize,
    pub proposed_changes: usize,
    pub real_bad: usize,
    pub proposed_bad: usize,
    pub real_failed: usize,
    pub proposed_failed: usize,
    pub seconds: u64,
}
impl Comparison {
    fn split(&mut self) {
        self.last = None;
        for x in [&mut self.real, &mut self.proposed] {
            x.pending = None;
            x.failure_secs = 0;
            x.failing = false;
        }
    }
    pub fn observe(&mut self, r: &Record) {
        if r.kind == "手动测速" {
            return;
        }
        if r.trial_node.is_empty() || r.kind == "切换未确认" || !r.regular() {
            self.split();
            return;
        }
        let elapsed = self
            .last
            .and_then(|last| r.elapsed_since(last))
            .unwrap_or_else(|| {
                self.split();
                0
            }) as u64;
        if let (Some(a), Some(b)) = (r.values.get(&r.before), r.values.get(&r.trial_node)) {
            self.last = Some(r.at);
            self.real.update(
                r,
                &r.before,
                if r.kind == "自动切换" {
                    &r.current
                } else {
                    ""
                },
                *a,
                elapsed,
            );
            self.proposed
                .update(r, &r.trial_node, &r.trial_to, *b, elapsed);
            self.n += 1;
            self.seconds += elapsed;
            self.real_changes += usize::from(r.kind == "自动切换");
            self.proposed_changes += usize::from(!r.trial_to.is_empty());
            self.real_bad += usize::from(*a == 0 || *a > r.limit);
            self.proposed_bad += usize::from(*b == 0 || *b > r.limit);
            self.real_failed += usize::from(*a == 0);
            self.proposed_failed += usize::from(*b == 0);
        } else {
            self.split();
        }
    }
}
