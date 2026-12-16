use crate::store::Record;
use serde::{Deserialize, Serialize};
use std::{fs, path::Path};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Preferences {
    pub theme: u8,
    pub dynamic: bool,
    pub trends: bool,
    pub countdown: bool,
    pub middle: bool,
    pub switches: bool,
    pub errors: bool,
    pub recovered: bool,
    pub sound: bool,
}
impl Default for Preferences {
    fn default() -> Self {
        Self {
            theme: 0,
            dynamic: true,
            trends: true,
            countdown: true,
            middle: false,
            switches: true,
            errors: true,
            recovered: true,
            sound: false,
        }
    }
}
impl Preferences {
    pub fn load(home: &Path) -> Self {
        fs::read_to_string(home.join("tray.toml"))
            .ok()
            .and_then(|s| toml::from_str(&s).ok())
            .unwrap_or_default()
    }
    pub fn save(&self, home: &Path) -> anyhow::Result<()> {
        let file = home.join("tray.toml");
        let temp = home.join("tray.toml.next");
        fs::write(&temp, toml::to_string_pretty(self)?)?;
        fs::rename(temp, file)?;
        Ok(())
    }
}
#[derive(Copy, Clone)]
pub struct Palette {
    pub bg: u32,
    pub card: u32,
    pub soft: u32,
    pub fg: u32,
    pub muted: u32,
    pub accent: u32,
    pub on: u32,
    pub tint: u32,
    pub edge: u32,
    pub good: u32,
    pub bad: u32,
    pub warn: u32,
    pub nav: u32,
}
impl Palette {
    pub fn new(dark: bool) -> Self {
        let p = |light, night| if dark { night } else { light };
        Self {
            bg: p(0xfefefe, 0x1c1d1f),
            card: p(0xfefefe, 0x1c1d1f),
            nav: p(0xf4f4f5, 0x17181a),
            soft: p(0xf5f5f6, 0x27282b),
            fg: p(0x21232a, 0xf0f0f1),
            muted: p(0x5b606c, 0xb2b5bf),
            accent: p(0x6049bc, 0xb6a5ff),
            on: p(0xffffff, 0x1b1532),
            tint: p(0xefecfa, 0x302c40),
            edge: p(0xdedfe4, 0x35363a),
            good: p(0x227050, 0x82c8a5),
            bad: p(0xb32933, 0xff898c),
            warn: p(0x964508, 0xffbd76),
        }
    }
}
#[derive(Default, Clone, Debug)]
pub struct Stats {
    pub count: usize,
    pub rechecks: usize,
    pub manual: usize,
    pub missing: usize,
    pub gaps: usize,
    pub ok: usize,
    pub good: usize,
    pub mean: f64,
    pub p95: u32,
    pub min: u32,
    pub max: u32,
    pub jitter: Option<f64>,
    pub bins: [usize; 5],
    pub active: i64,
    pub hours: [(usize, usize); 24],
}
pub fn stats(rows: &[Record], n: &str) -> Stats {
    let mut st = Stats::default();
    let mut vals = vec![];
    let mut minute = i64::MIN;
    let mut hour = 0;
    let mut prev: Option<&Record> = None;
    for r in rows {
        if r.kind == "手动测速" {
            st.manual += usize::from(r.values.contains_key(n));
            continue;
        }
        if !r.sample() || r.kind == "切换未确认" {
            prev = None;
        } else {
            if let Some(last) = prev {
                if let Some(dt) = r.elapsed_since(last.at) {
                    if last.current == n
                        && r.before == n
                        && last.values.contains_key(n)
                        && r.values.contains_key(n)
                    {
                        st.active += dt;
                    }
                } else {
                    st.gaps += 1;
                }
            }
            prev = Some(r);
        }
        if !r.regular() {
            st.rechecks +=
                usize::from(r.sample() && !r.check.is_empty() && r.values.contains_key(n));
            continue;
        }
        st.missing += usize::from(!r.values.contains_key(n));
        if let Some(&v) = r.values.get(n) {
            st.count += 1;
            if minute != r.at.div_euclid(60) {
                use chrono::{TimeZone, Timelike};
                minute = r.at.div_euclid(60);
                hour = chrono::Local
                    .timestamp_opt(r.at, 0)
                    .single()
                    .map_or(0, |t| t.hour() as usize);
            }
            st.hours[hour].0 += 1;
            st.hours[hour].1 += usize::from(v > 0 && v <= r.limit);
            st.bins[match v {
                0 => 4,
                1..=250 => 0,
                251..=500 => 1,
                501..=1000 => 2,
                _ => 3,
            }] += 1;
            if v != 0 {
                st.ok += 1;
                st.good += usize::from(v <= r.limit);
                vals.push(v);
            }
        }
    }
    if !vals.is_empty() {
        if vals.len() > 1 {
            st.jitter = Some(
                vals.windows(2)
                    .map(|w| w[0].abs_diff(w[1]) as f64)
                    .sum::<f64>()
                    / (vals.len() - 1) as f64,
            );
        }
        st.mean = vals.iter().map(|&x| x as f64).sum::<f64>() / st.ok as f64;
        vals.sort_unstable();
        st.p95 = vals[(st.ok * 95).div_ceil(100) - 1];
        st.min = vals[0];
        st.max = vals[st.ok - 1];
    }
    st
}
pub fn rate(a: usize, b: usize) -> String {
    if b == 0 {
        "—".into()
    } else {
        format!("{:.1}%", 100. * a as f64 / b as f64)
    }
}
