use crate::store::Record;
use serde::{Deserialize, Serialize};
use std::{fs, path::Path};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Preferences {
    /// Mini: 0 follows desktop, 1 mist, 2 night, 3 ivory.
    pub theme: u8,
    /// Desktop: 0 imports legacy flags, 1 mist, 2 night, 3 ivory, 4 OS.
    pub desktop: u8,
    pub layout: u8,
    pub digits: u8,
    /// 0 = static, 1 = subtle, 2 = full.
    pub motion: u8,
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
            desktop: 0,
            layout: 0,
            digits: 0,
            motion: 1,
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
    pub fn desktop_choice(&self, home: &Path) -> u8 {
        match self.desktop {
            1..=4 => self.desktop,
            _ if home.join("system.theme").is_file() => 4,
            _ if home.join("dark.theme").is_file() => 2,
            _ => 3,
        }
    }
    pub fn mini_choice(&self, desktop: u8) -> u8 {
        match self.theme {
            1..=3 => self.theme,
            _ => desktop,
        }
    }
    pub fn motion_level(&self) -> u8 {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            SPI_GETCLIENTAREAANIMATION, SystemParametersInfoW,
        };
        let mut enabled: i32 = 1;
        // SPI_GETCLIENTAREAANIMATION writes one BOOL. Respect Windows accessibility settings.
        unsafe {
            SystemParametersInfoW(
                SPI_GETCLIENTAREAANIMATION,
                0,
                (&mut enabled as *mut i32).cast(),
                0,
            );
        }
        if enabled == 0 { 0 } else { self.motion.min(2) }
    }
    pub fn load(home: &Path) -> Self {
        fs::read_to_string(home.join("tray.toml"))
            .ok()
            .and_then(|s| toml::from_str(&s).ok())
            .unwrap_or_default()
    }
    pub fn save(&self, home: &Path) -> anyhow::Result<()> {
        let file = home.join("tray.toml");
        let temp = home.join(format!("tray.toml.{}.next", std::process::id()));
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
        Self::theme(if dark { 2 } else { 3 })
    }
    pub fn theme(id: u8) -> Self {
        let p = |mist, night, ivory| match id {
            1 => mist,
            2 => night,
            _ => ivory,
        };
        Self {
            bg: p(0xf6f8ff, 0x101a20, 0xfcfbf7),
            card: p(0xfbfcff, 0x132027, 0xfffefa),
            nav: p(0xeff2fc, 0x18272e, 0xf3f0e9),
            soft: p(0xedf1ff, 0x1d3036, 0xf4f1eb),
            fg: p(0x1b2848, 0xeff7f6, 0x292823),
            muted: p(0x576987, 0xa5b9c2, 0x756e63),
            accent: p(0x4558cb, 0x60edc3, 0xbb482c),
            on: p(0xffffff, 0x10221e, 0xffffff),
            tint: p(0xe6ecff, 0x193e39, 0xfae5d9),
            edge: p(0xd8e0f4, 0x2a4048, 0xded9d0),
            good: p(0x147860, 0x64ddb3, 0x267b60),
            bad: p(0xab2837, 0xff9289, 0xac302b),
            warn: p(0xa85b1e, 0xffb76c, 0x9d591b),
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

/// The outside arc is a clock. It never encodes success rate or latency.
pub fn interval_fraction(remaining: i64, interval: u64) -> f32 {
    (1. - remaining as f32 / interval.max(1) as f32).clamp(0., 1.)
}

#[cfg(test)]
mod appearance_tests {
    use super::*;
    #[test]
    fn previous_tray_options_keep_user_choices() {
        let p: Preferences = toml::from_str("theme = 2\ntrends = false").unwrap();
        assert_eq!(p.motion, 1);
        assert_eq!(p.theme, 2);
        assert!(!p.trends);
        for motion in 0..=2 {
            let p = Preferences {
                motion,
                ..p.clone()
            };
            assert_eq!(
                toml::from_str::<Preferences>(&toml::to_string(&p).unwrap()).unwrap(),
                p
            );
        }
    }
    #[test]
    fn desktop_and_mini_resolve_new_and_legacy_choices() {
        let dir = std::env::temp_dir().join(format!(
            "nekowatch-appearance-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&dir).unwrap();
        let mut p = Preferences::load(&dir);
        assert_eq!(p.desktop_choice(&dir), 3);
        assert_eq!(p.mini_choice(3), 3);
        fs::write(dir.join("dark.theme"), "").unwrap();
        assert_eq!(p.desktop_choice(&dir), 2);
        fs::write(dir.join("system.theme"), "").unwrap();
        assert_eq!(p.desktop_choice(&dir), 4);
        p.desktop = 3;
        p.theme = 1;
        p.digits = 2;
        p.save(&dir).unwrap();
        let saved = Preferences::load(&dir);
        assert_eq!(saved, p);
        assert_eq!(saved.desktop_choice(&dir), 3);
        assert_eq!(saved.mini_choice(3), 1);
        for name in ["dark.theme", "system.theme", "tray.toml"] {
            fs::remove_file(dir.join(name)).unwrap();
        }
        fs::remove_dir(dir).unwrap();
    }
    #[test]
    fn interval_progress_is_bounded() {
        assert_eq!(interval_fraction(61, 60), 0.);
        assert_eq!(interval_fraction(30, 60), 0.5);
        assert_eq!(interval_fraction(-1, 60), 1.);
    }
    #[test]
    fn surfaces_have_distinct_levels() {
        for dark in [true, false] {
            let c = Palette::new(dark);
            assert_ne!(c.card, c.bg);
            assert_ne!(c.nav, c.bg);
            assert_ne!(c.edge, c.card);
        }
    }
}
