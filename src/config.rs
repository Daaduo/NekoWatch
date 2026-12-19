use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
};

#[derive(Clone, Serialize, Deserialize, PartialEq, Debug)]
#[serde(deny_unknown_fields)]
pub struct Config {
    pub monitor: Monitor,
    pub clash: Clash,
    pub nodes: Nodes,
    pub probe: Probe,
    pub log: Log,
    #[serde(default)]
    pub strategy: Strategy,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    #[default]
    Stable,
    Guard,
    Fastest,
    Failover,
    Primary,
    Score,
}
impl Mode {
    pub fn title(self) -> &'static str {
        match self {
            Self::Stable => "稳定优先",
            Self::Guard => "连接保护",
            Self::Fastest => "最低延迟",
            Self::Failover => "故障转移",
            Self::Primary => "主备回切",
            Self::Score => "综合评分",
        }
    }
}
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Strategy {
    pub mode: Mode,
    pub slow_rounds: u32,
    pub recheck_secs: u64,
    pub trial_until: i64,
    pub cooldown: u64,
    pub margin: u32,
    pub recovery: u32,
    pub retention: u32,
}
impl Default for Strategy {
    fn default() -> Self {
        Self {
            mode: Mode::Stable,
            slow_rounds: 3,
            recheck_secs: 8,
            trial_until: 0,
            cooldown: 0,
            margin: 100,
            recovery: 3,
            retention: 30,
        }
    }
}
macro_rules! section {
    ($name:ident { $($field:ident: $ty:ty),+ }) => {
        #[derive(Clone, Serialize, Deserialize, PartialEq, Debug)]
        #[serde(deny_unknown_fields)]
        pub struct $name { $(pub $field:$ty),+ }
    };
}
section!(Monitor {
    enabled: bool,
    interval: u64,
    timeout: u64,
    max_latency: u32,
    failure_threshold: u32
});
section!(Clash {
    profile: String,
    group: String
});
section!(Nodes {primary:Vec<String>, backup:Vec<String>});
section!(Probe {
    url: String,
    fallback_url: String
});
section!(Log { max_size_mb: u64 });

pub const EXAMPLE: &str = include_str!("../config.example.toml");
pub const PROFILE_PLACEHOLDER: &str = "REPLACE_ME";

pub fn valid_group(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 200
        && name.trim() == name
        && !name.chars().any(char::is_control)
        && !matches!(
            name.to_ascii_uppercase().as_str(),
            "GLOBAL" | "DIRECT" | "REJECT" | "PASS" | "COMPATIBLE" | "自动选择" | "." | ".."
        )
        && !name.to_ascii_lowercase().contains("openai")
}
pub fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 100
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}
impl Config {
    // The first subscription keeps its original file. Encode additional IDs so
    // Windows cannot fold case or interpret a reserved device name.
    pub fn file_for(home: &Path, id: &str) -> Result<PathBuf> {
        ensure!(valid_id(id), "无效订阅 ID");
        let key: String = id.bytes().map(|b| format!("{b:02x}")).collect();
        let extra = home.join("profiles").join(format!("{key}.toml"));
        if extra.try_exists()? {
            return Ok(extra);
        }
        let base = Self::load(home)?;
        if base.clash.profile == id || base.needs_profile() {
            Ok(home.join("config.toml"))
        } else {
            Ok(extra)
        }
    }

    pub fn for_profile(home: &Path, id: &str) -> Result<Option<Self>> {
        let file = Self::file_for(home, id)?;
        if !file.try_exists()? {
            return Ok(None);
        }
        let cfg = Self::parse(&fs::read_to_string(&file).context("订阅配置无法读取")?)?;
        if cfg.needs_profile() && file == home.join("config.toml") {
            return Ok(None);
        }
        ensure!(cfg.clash.profile == id, "订阅配置与标识不一致");
        Ok(Some(cfg))
    }

    pub fn active(home: &Path) -> Result<Self> {
        Self::for_profile(home, &crate::clash::current_profile()?)?
            .context("新订阅待配置，请打开管理窗口")
    }

    pub fn needs_profile(&self) -> bool {
        self.clash.profile == PROFILE_PLACEHOLDER
    }

    pub fn load(home: &Path) -> Result<Self> {
        let text = fs::read_to_string(home.join("config.toml")).context("无法读取 config.toml")?;
        Self::parse(&text)
    }

    pub fn parse(text: &str) -> Result<Self> {
        let cfg: Self = toml::from_str(text.trim_start_matches('\u{feff}')).map_err(|e| {
            anyhow::anyhow!(
                "配置格式错误，检查 config.toml 第 {} 行",
                e.span().map_or(1, |r| text
                    .as_bytes()
                    .iter()
                    .take(r.start)
                    .filter(|b| **b == b'\n')
                    .count()
                    + 1)
            )
        })?;
        let s = &cfg.strategy;
        ensure!(
            s.cooldown <= 86400
                && (2..=20).contains(&s.slow_rounds)
                && (5..=10).contains(&s.recheck_secs)
                && s.trial_until >= 0
                && (s.trial_until == 0 || s.mode != Mode::Guard)
                && s.margin <= 30000
                && (1..=100).contains(&s.recovery)
                && (1..=365).contains(&s.retention),
            "请检查复核秒数、异常轮次、对照期限、冷却、改善幅度、恢复轮次和保留天数"
        );
        let m = &cfg.monitor;
        ensure!(
            (10..=3600).contains(&m.interval)
                && (500..=30000).contains(&m.timeout)
                && m.timeout < m.interval * 1000
                && m.max_latency > 0
                && u64::from(m.max_latency) <= m.timeout
                && (1..=20).contains(&m.failure_threshold),
            "配置错误，检查时间、延迟阈值与连续次数"
        );
        ensure!(valid_group(&cfg.clash.group), "无效或保留的策略组");
        if s.mode == Mode::Guard {
            ensure!(
                m.failure_threshold >= 2 && m.failure_threshold <= s.slow_rounds,
                "连接保护需要至少两轮失败，且失败轮数不能超过异常轮数"
            );
        }
        ensure!(valid_id(&cfg.clash.profile), "无效订阅 ID");
        ensure!(
            (1..=50).contains(&cfg.log.max_size_mb),
            "日志大小应为 1–50 MiB"
        );
        ensure!(
            !cfg.needs_profile() || !cfg.monitor.enabled,
            "请先在 data/config.toml 中填写本机订阅 ID"
        );
        let mut set = HashSet::new();
        for n in cfg.names() {
            ensure!(
                n.len() <= 150
                    && !n.trim().is_empty()
                    && n == n.trim()
                    && !n.chars().any(char::is_control)
                    && set.insert(n)
                    && n != "OpenAI"
                    && n != &cfg.clash.group
                    && n != "节点选择"
                    && n != "自动选择"
                    && n != "DIRECT"
                    && n != "REJECT",
                "节点名称重复或无效"
            );
        }
        ensure!(
            !cfg.nodes.primary.is_empty() && (2..=16).contains(&set.len()),
            "需要 2–16 个节点，至少一个优先节点"
        );
        for url in [&cfg.probe.url, &cfg.probe.fallback_url] {
            let uri = url.parse::<hyper::Uri>().context("测速地址无效")?;
            ensure!(
                uri.scheme_str() == Some("https")
                    && uri.host().is_some()
                    && url.len() < 512
                    && !url.contains('@')
                    && !url.contains('#'),
                "仅使用无凭证的 HTTPS 测速地址"
            );
        }
        Ok(cfg)
    }

    pub fn names(&self) -> impl Iterator<Item = &String> {
        self.nodes.primary.iter().chain(&self.nodes.backup)
    }
    pub fn guard(&self) -> bool {
        self.strategy.mode == Mode::Guard
    }
    pub fn protection(&self) -> Self {
        let mut c = self.clone();
        c.strategy.mode = Mode::Guard;
        c.monitor.failure_threshold = 2;
        c.strategy.slow_rounds = 3;
        c.strategy.recheck_secs = 8;
        c.strategy.cooldown = 300;
        c.strategy.trial_until = 0;
        c
    }
    pub fn condition(&self) -> String {
        if self.guard() {
            format!(
                "失败 {} 轮 / 异常 {} 轮",
                self.monitor.failure_threshold, self.strategy.slow_rounds
            )
        } else if self.strategy.mode == Mode::Failover {
            format!("连续失败 {} 轮", self.monitor.failure_threshold)
        } else {
            format!("连续异常 {} 轮", self.monitor.failure_threshold)
        }
    }
}

pub fn defaults() -> Config {
    Config::parse(EXAMPLE).unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn safe_defaults() {
        let c = defaults();
        assert_eq!(c.names().count(), 4);
        assert!(c.needs_profile() && !c.monitor.enabled);
        let active = EXAMPLE.replace("enabled = false", "enabled = true");
        assert!(Config::parse(&active).is_err());
        assert!(Config::parse(&active.replace(PROFILE_PLACEHOLDER, "test_profile")).is_ok());
        assert_eq!(
            (
                c.monitor.interval,
                c.monitor.max_latency,
                c.monitor.failure_threshold
            ),
            (60, 500, 2)
        );
    }
    #[test]
    fn invalid_settings_pause_control() {
        let source = EXAMPLE;
        for (old, new) in [
            ("节点选择", "OpenAI"),
            ("美国 3", "美国 2"),
            ("timeout = 5000", "timeout = 0"),
            ("interval = 60", "interval = 1"),
            ("max_latency", "max_latncy"),
            ("https://", "http://"),
        ] {
            assert!(Config::parse(&source.replace(old, new)).is_err(), "{new}");
        }
    }
}
