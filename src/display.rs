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
pub fn node_index(name: &str) -> usize {
    match name {
        "美国 1" => 1,
        "美国 2" => 0,
        "美国 3" => 2,
        "美国 4" => 5,
        other => {
            other.bytes().fold(2166136261u32, |h, b| {
                (h ^ u32::from(b)).wrapping_mul(16777619)
            }) as usize
                % 6
        }
    }
}
#[derive(Default, Clone, Debug)]
pub struct Stats {
    pub count: usize,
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
    for r in rows.iter().filter(|r| r.sample()) {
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
            if r.before == n && r.kind != "手动测速" {
                st.active += r.interval as i64;
            }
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
