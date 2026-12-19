use crate::{config::Config, policy::Samples};
use anyhow::{Context, Result, bail, ensure};
use chrono::{Local, NaiveDateTime, TimeZone};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    ffi::{CStr, CString, c_char, c_void},
    fs,
    path::Path,
    ptr::{null, null_mut},
};

#[derive(Default, Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Record {
    pub at: i64,
    pub before: String,
    pub current: String,
    pub kind: String,
    pub reason: String,
    pub values: Samples,
    pub errors: BTreeMap<String, String>,
    pub limit: u32,
    pub source: String,
    pub interval: u64,
    pub bad: u32,
    pub policy: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub trial_node: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub trial_to: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub check: String,
    pub profile: String,
}
impl Record {
    pub fn switched(&self) -> bool {
        matches!(self.kind.as_str(), "自动切换" | "手动切换")
    }
    pub fn sample(&self) -> bool {
        !self.values.is_empty() && self.kind != "手动切换"
    }
    pub fn regular(&self) -> bool {
        self.sample() && self.kind != "手动测速" && self.check.is_empty()
    }
    // Only credit time bounded by two observations. A missed cycle, clock
    // regression or sleep breaks the segment instead of filling it in.
    pub fn elapsed_since(&self, previous: i64) -> Option<i64> {
        let dt = self.at.checked_sub(previous)?;
        let slack = (self.interval * 65 / 100).min(20);
        (dt > 0 && dt as u64 <= self.interval + slack).then_some(dt)
    }
    pub fn shared_bad(&self) -> usize {
        let bad = |x: &u32| *x == 0 || *x > self.limit;
        if self.values.get(&self.before).is_some_and(bad) {
            self.values.values().filter(|v| bad(v)).count()
        } else {
            0
        }
    }
    pub fn new(cfg: &Config, kind: &str, why: &str) -> Self {
        Self {
            at: now(),
            kind: kind.into(),
            reason: why.into(),
            limit: cfg.monitor.max_latency,
            source: "Rust 2".into(),
            interval: cfg.monitor.interval,
            policy: cfg.strategy.mode.title().into(),
            profile: cfg.clash.profile.clone(),
            ..Default::default()
        }
    }
}
pub fn now() -> i64 {
    Local::now().timestamp()
}
pub fn dt(t: i64, fmt: &str) -> String {
    Local
        .timestamp_opt(t, 0)
        .single()
        .map_or_else(|| "—".into(), |d| d.format(fmt).to_string())
}

// Windows ships SQLite. The connection stays on its owner thread. Only prepared
// statements bind data (including imported log lines), never interpolate user text.
type Handle = *mut c_void;
#[link(name = "winsqlite3", kind = "raw-dylib")]
unsafe extern "C" {
    fn sqlite3_open_v2(
        file: *const c_char,
        out: *mut Handle,
        flags: i32,
        vfs: *const c_char,
    ) -> i32;
    fn sqlite3_close_v2(db: Handle) -> i32;
    fn sqlite3_errmsg(db: Handle) -> *const c_char;
    fn sqlite3_prepare_v2(
        db: Handle,
        sql: *const c_char,
        n: i32,
        out: *mut Handle,
        tail: *mut *const c_char,
    ) -> i32;
    fn sqlite3_finalize(stmt: Handle) -> i32;
    fn sqlite3_step(stmt: Handle) -> i32;
    fn sqlite3_bind_text(
        stmt: Handle,
        n: i32,
        s: *const c_char,
        len: i32,
        destructor: usize,
    ) -> i32;
    fn sqlite3_column_text(stmt: Handle, n: i32) -> *const c_char;
    fn sqlite3_busy_timeout(db: Handle, n: i32) -> i32;
}
pub struct Db(Handle);
struct Stmt(Handle);
impl Drop for Db {
    fn drop(&mut self) {
        unsafe {
            sqlite3_close_v2(self.0);
        }
    }
}
impl Drop for Stmt {
    fn drop(&mut self) {
        unsafe {
            sqlite3_finalize(self.0);
        }
    }
}

impl Db {
    pub fn open(home: &Path, write: bool) -> Result<Self> {
        let mut p = null_mut();
        let path = CString::new(home.join("watch.db").to_string_lossy().as_bytes())?;
        let code =
            unsafe { sqlite3_open_v2(path.as_ptr(), &mut p, if write { 6 } else { 1 }, null()) };
        ensure!(!p.is_null(), "无法打开历史数据库");
        let db = Db(p);
        db.check(code)?;
        unsafe {
            sqlite3_busy_timeout(p, 350);
        }
        if write {
            for s in [
                "PRAGMA journal_mode=WAL",
                "PRAGMA synchronous=NORMAL",
                "CREATE TABLE IF NOT EXISTS history(id INTEGER PRIMARY KEY,at INTEGER NOT NULL,profile TEXT NOT NULL, category INTEGER NOT NULL, data TEXT NOT NULL,origin TEXT UNIQUE)",
                "CREATE INDEX IF NOT EXISTS by_time ON history(profile,at)",
                "CREATE INDEX IF NOT EXISTS by_kind ON history(profile,category,at)",
                "CREATE TABLE IF NOT EXISTS settings(key TEXT PRIMARY KEY,val TEXT NOT NULL)",
                "CREATE TABLE IF NOT EXISTS hourly(profile TEXT, hour INTEGER, node TEXT, probes INTEGER, good INTEGER, valid INTEGER, total INTEGER, PRIMARY KEY(profile,hour,node))",
            ] {
                db.exec(s, &[])?;
            }
        }
        Ok(db)
    }
    /// SQLite reads the committed WAL as part of a consistent snapshot.
    /// Never copy a running database and its sidecars as independent files.
    pub(crate) fn snapshot_into(&self, data: &Path) -> Result<()> {
        let path = data.join("watch.db");
        ensure!(!path.try_exists()?, "目标数据库已存在");
        self.exec(
            "VACUUM INTO ?",
            &[path.to_str().context("无效的数据库路径")?],
        )?;
        let db = Self::open(data, false)?;
        let mut ok = false;
        db.query("PRAGMA quick_check", &[], |result| {
            ensure!(result == "ok", "数据库完整性检查失败");
            ok = true;
            Ok(())
        })?;
        ensure!(ok, "无法验证数据库");
        db.exec("SELECT id,profile,data FROM history LIMIT 0", &[])?;
        Ok(())
    }
    fn check(&self, c: i32) -> Result<()> {
        if c != 0 {
            let msg = unsafe { CStr::from_ptr(sqlite3_errmsg(self.0)) };
            bail!("SQLite {c} · {}", msg.to_string_lossy());
        }
        Ok(())
    }
    fn query(
        &self,
        q: &str,
        params: &[&str],
        mut visit: impl FnMut(&str) -> Result<()>,
    ) -> Result<()> {
        let sql = CString::new(q)?;
        let mut p = null_mut();
        unsafe {
            self.check(sqlite3_prepare_v2(
                self.0,
                sql.as_ptr(),
                -1,
                &mut p,
                null_mut(),
            ))?;
            let stmt = Stmt(p);
            for (i, v) in params.iter().enumerate() {
                self.check(sqlite3_bind_text(
                    stmt.0,
                    i as i32 + 1,
                    v.as_ptr().cast(),
                    v.len() as i32,
                    usize::MAX,
                ))?;
            }
            loop {
                match sqlite3_step(stmt.0) {
                    100 => {
                        let col = sqlite3_column_text(stmt.0, 0);
                        if !col.is_null() {
                            visit(CStr::from_ptr(col).to_str()?)?;
                        }
                    }
                    101 => break,
                    code => self.check(code)?,
                }
            }
        }
        Ok(())
    }
    fn exec(&self, q: &str, p: &[&str]) -> Result<()> {
        self.query(q, p, |_| Ok(()))
    }
    fn tx(&self, work: impl FnOnce() -> Result<()>) -> Result<()> {
        self.exec("BEGIN IMMEDIATE", &[])?;
        let r = work().and_then(|_| self.exec("COMMIT", &[]));
        if r.is_err() {
            let _ = self.exec("ROLLBACK", &[]);
        }
        r
    }
    fn insert(&self, r: &Record, key: &str) -> Result<()> {
        let k = if r.switched() {
            "2"
        } else if r.kind == "测速" {
            "0"
        } else {
            "1"
        };
        self.exec("INSERT OR IGNORE INTO history(at,profile,category,data,origin) VALUES(?,?,?,?,nullif(?,''))",
       &[&r.at.to_string(),&r.profile,k,&serde_json::to_string(r)?,key])?;
        if r.regular() {
            for (n, v) in &r.values {
                self.exec("INSERT INTO hourly VALUES(?,?,?,1,?,?,?) ON CONFLICT(profile,hour,node) DO UPDATE SET probes=probes+1,good=good+excluded.good,valid=valid+excluded.valid,total=total+excluded.total",
                &[&r.profile,&(r.at/3600*3600).to_string(),n,if *v>0 && *v<=r.limit {"1"}else{"0"},if *v>0{"1"}else{"0"},&v.to_string()])?;
            }
        }
        Ok(())
    }
    pub fn add(&self, r: &Record) -> Result<()> {
        self.tx(|| self.insert(r, ""))
    }
    pub fn config_changed(&self, c: &Config) -> Result<()> {
        let mut clean = c.clone();
        for raw in [&mut clean.probe.url, &mut clean.probe.fallback_url] {
            if let Some((base, _)) = raw.split_once('?') {
                *raw = base.to_owned();
            }
        }
        let mut record = Record::new(
            c,
            "策略生效",
            &format!(
                "{} · {} 秒 · {} ms · {}",
                c.strategy.mode.title(),
                c.monitor.interval,
                c.monitor.max_latency,
                c.condition()
            ),
        );
        record.reason += &format!(
            " · 主力 {} · 备用 {}",
            clean.nodes.primary.join(" / "),
            clean.nodes.backup.join(" / ")
        );
        self.add(&record)
    }
    pub fn cleanup(&self, profile: &str, days: u32) -> Result<()> {
        self.exec(
            "DELETE FROM history WHERE profile=? AND category<>2 AND at<?",
            &[profile, &(now() - days as i64 * 86400).to_string()],
        )?;
        self.exec(
            "DELETE FROM hourly WHERE hour<?",
            &[&(now() - 365 * 86400).to_string()],
        )
    }
    pub fn rows(&self, profile: &str, start: i64, end: i64, events: bool) -> Result<Vec<Record>> {
        let mut out = vec![];
        self.query(if events{"SELECT data FROM history WHERE profile=? AND at BETWEEN ? AND ? AND category>0 ORDER BY at DESC,id DESC"}else{"SELECT data FROM history WHERE profile=? AND at BETWEEN ? AND ? ORDER BY at,id"},
      &[profile,&start.to_string(),&end.to_string()],|s|{out.push(serde_json::from_str(s)?);Ok(())})?;
        Ok(out)
    }
    pub fn import(&self, home: &Path, c: &Config) -> Result<usize> {
        let mut imported = false;
        self.query(
            "SELECT val FROM settings WHERE key='legacy-v1'",
            &[],
            |_| {
                imported = true;
                Ok(())
            },
        )?;
        if imported {
            return Ok(0);
        }
        let mut records = BTreeMap::new();
        for (dir, source) in [(home.parent().unwrap_or(home), "C#"), (home, "Rust 1")] {
            for name in ["monitor.log.1", "monitor.log"] {
                let path = dir.join(name);
                if !path.is_file() {
                    continue;
                }
                let raw = fs::read_to_string(&path).context("历史日志读取失败")?;
                for line in raw.lines() {
                    if let Some(r) = parse_old(line.trim_start_matches('\u{feff}'), c, source) {
                        records.insert(format!("{}-{}", source, r.at), r);
                    }
                }
            }
        }
        self.tx(|| {
            for (k, r) in &records {
                self.insert(r, k)?;
            }
            self.exec(
                "INSERT INTO settings VALUES('legacy-v1',?)",
                &[&records.len().to_string()],
            )
        })?;
        Ok(records.len())
    }
}
fn parse_old(line: &str, c: &Config, src: &str) -> Option<Record> {
    let date = NaiveDateTime::parse_from_str(line.get(..19)?, "%Y-%m-%d %H:%M:%S").ok()?;
    let mut parts = line.get(19..)?.trim().split("  |  ");
    let title = parts.next()?;
    let now = title
        .strip_prefix("节点选择 = ")
        .or_else(|| title.strip_prefix("节点选择 · "))?
        .split("  ·")
        .next()?
        .trim();
    let reason = parts.next()?.trim();
    let data = parts.next()?;
    if now.is_empty() || data.trim().is_empty() {
        return None;
    }
    let mut r = Record::new(c, "测速", reason);
    r.source = src.into();
    r.at = Local.from_local_datetime(&date).earliest()?.timestamp();
    r.limit = 500;
    r.interval = 30;
    r.policy = "稳定优先".into();
    r.current = now.into();
    r.before = now.into();
    if let Some((_, pair)) = reason.split_once("回读确认 ") {
        let (a, b) = pair.split_once(" → ")?;
        r.before = a.into();
        r.current = b.into();
        r.kind = "自动切换".into();
    } else if reason.contains("健康备选") {
        r.kind = "无健康备选".into();
    } else if reason.contains("异常 1/") {
        r.bad = 1;
    }
    let parts: Vec<_> = data.split_whitespace().collect();
    for w in parts.windows(3) {
        if w[0] != "美国" || !matches!(w[1], "1" | "2" | "3" | "4") {
            continue;
        }
        let node = format!("美国 {}", w[1]);
        if let Ok(ms) = w[2].parse::<u32>() {
            r.values.insert(node, ms);
        } else if w[2] == "错误或超时" {
            r.values.insert(node.clone(), 0);
            r.errors.insert(node, "错误或超时".into());
        }
    }
    (!r.values.is_empty()).then_some(r)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn roundtrip_and_idempotent_import() {
        let home = std::env::temp_dir()
            .join(format!("cnw-sql-{}-{}", std::process::id(), now()))
            .join("Rust");
        fs::create_dir_all(&home).unwrap();
        let c = crate::config::defaults();
        let db = Db::open(&home, true).unwrap();
        fs::write(home.join("monitor.log"),"2026-12-15 11:23:09  节点选择 · 美国 3  ·  11:23:09  |  正常  |  优先 美国 1 错误或超时   ●  备用    美国 3      234 ms").unwrap();
        assert_eq!(db.import(&home, &c).unwrap(), 1);
        assert_eq!(db.import(&home, &c).unwrap(), 0);
        let mut r = Record::new(&c, "自动切换", "确认 ' ✓");
        r.values.insert("美国 1".into(), 324);
        db.add(&r).unwrap();
        let reader = Db::open(&home, false).unwrap();
        let list = reader.rows(&c.clash.profile, 0, i64::MAX, false).unwrap();
        assert_eq!(list.len(), 2);
        assert!(list.iter().any(|r| r.values.get("美国 1") == Some(&0)));
        assert_eq!(
            reader.rows(&c.clash.profile, 0, i64::MAX, true).unwrap()[0].reason,
            r.reason
        );
        drop(reader);
        drop(db);
        for name in ["watch.db", "watch.db-shm", "watch.db-wal", "monitor.log"] {
            let _ = fs::remove_file(home.join(name));
        }
        let _ = fs::remove_dir(&home);
        let _ = fs::remove_dir(home.parent().unwrap());
    }

    #[test]
    fn retention_is_per_subscription() {
        let dir = std::env::temp_dir().join(format!("watch-retention-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let db = Db::open(&dir, true).unwrap();
        let mut r = Record::new(&crate::config::defaults(), "测速", "测试");
        r.at = now() - 5 * 86400;
        for id in ["A", "B"] {
            r.profile = id.into();
            db.add(&r).unwrap();
        }
        db.cleanup("A", 1).unwrap();
        assert!(db.rows("A", 0, now(), false).unwrap().is_empty());
        assert_eq!(db.rows("B", 0, now(), false).unwrap().len(), 1);
        drop(db);
        fs::remove_dir_all(dir).unwrap();
    }
}
