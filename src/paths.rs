//! Only the executable directory identifies the IPC peer. User files live outside app/.
use crate::{
    config::{Config, EXAMPLE},
    store::Db,
};
use anyhow::{Context, Result, ensure};
use std::{
    fs::{self, OpenOptions},
    io::{ErrorKind, Write},
    path::{Path, PathBuf},
};

#[derive(Clone, Debug)]
pub struct Paths {
    pub app: PathBuf,
    pub data: PathBuf,
    pub logs: PathBuf,
}

impl Paths {
    pub fn current() -> Result<Self> {
        let exe = std::env::current_exe()?;
        Ok(Self::for_app(exe.parent().context("无法定位程序目录")?))
    }

    // A packaged pair under <root>/app owns sibling data and logs. A raw
    // Cargo build stays self-contained under target/release or target/debug.
    pub fn for_app(app: &Path) -> Self {
        let root = if app
            .file_name()
            .is_some_and(|name| name.eq_ignore_ascii_case("app"))
        {
            app.parent().unwrap_or(app)
        } else {
            app
        };
        Self {
            app: app.to_owned(),
            data: root.join("data"),
            logs: root.join("logs"),
        }
    }

    fn staging(&self) -> PathBuf {
        self.data.with_file_name(".migrating")
    }

    pub fn prepare(&self) -> Result<()> {
        ensure!(!self.staging().try_exists()?, "旧数据正在迁移，请稍后再试");
        fs::create_dir_all(&self.logs).context("无法创建日志目录")?;
        fs::create_dir_all(&self.data).context("无法创建数据目录")?;
        // Never repair an existing file behind the user's back, even if invalid.
        let path = self.data.join("config.toml");
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(mut f) => {
                f.write_all(EXAMPLE.as_bytes())?;
                f.sync_all()?;
            }
            Err(e) if e.kind() == ErrorKind::AlreadyExists => {
                ensure!(path.is_file(), "配置路径不是文件")
            }
            Err(e) => return Err(e.into()),
        }
        Ok(())
    }

    /// Explicit one-time import. No implicit access to a different installation.
    pub fn migrate_from(&self, source: &Path) -> Result<()> {
        let cfg = Config::load(source).context("无法读取旧配置")?;
        ensure!(!cfg.needs_profile(), "迁移来源没有有效的订阅配置");
        ensure!(
            !self.data.try_exists()? && !self.logs.try_exists()?,
            "目标目录已存在，取消迁移以保留现有数据"
        );
        let staging = self.staging();
        fs::create_dir(&staging).context("已有迁移任务或残留暂存目录")?;
        let temp = Self::for_app(&staging);
        let result = (|| -> Result<()> {
            fs::create_dir(&temp.data)?;
            fs::create_dir(&temp.logs)?;
            for name in [
                "config.toml",
                "config.toml.bak",
                "tray.toml",
                "dark.theme",
                "system.theme",
                "compact.ui",
                "scale.ui",
            ] {
                copy_if_file(&source.join(name), &temp.data.join(name))?;
            }
            for name in [
                "monitor.log",
                "error.log",
                "ui-error.log",
                "import.log",
                "stats.txt",
                "shadow.log",
                "shadow-stats.txt",
            ] {
                for suffix in ["", ".1"] {
                    let file = format!("{name}{suffix}");
                    copy_if_file(&source.join(&file), &temp.logs.join(&file))?;
                }
            }
            let exports = source.join("exports");
            if exports.is_dir() {
                let out = temp.data.join("exports");
                fs::create_dir(&out)?;
                for entry in fs::read_dir(exports)? {
                    let e = entry?;
                    if e.file_type()?.is_file()
                        && e.path()
                            .extension()
                            .is_some_and(|ext| ext.eq_ignore_ascii_case("csv"))
                    {
                        fs::copy(e.path(), out.join(e.file_name()))?;
                    }
                }
            }
            if source.join("watch.db").try_exists()? {
                ensure!(
                    source.join("watch.db").symlink_metadata()?.is_file(),
                    "数据库必须是普通文件"
                );
                Db::open(source, false)?.snapshot_into(&temp.data)?;
            } else {
                Db::open(&temp.data, true)?.import(source, &cfg)?;
            }
            ensure!(
                Config::load(&temp.data)? == cfg && Config::load(source)? == cfg,
                "迁移期间配置发生变化"
            );
            // Both renames stay on the same drive. Only publish completed files.
            fs::rename(&temp.logs, &self.logs)?;
            if let Err(err) = fs::rename(&temp.data, &self.data) {
                fs::rename(&self.logs, &temp.logs).context("未能还原本次迁移的日志目录")?;
                return Err(err.into());
            }
            Ok(())
        })();
        // The staging directory was exclusively created by this invocation.
        fs::remove_dir_all(&staging).context("请检查迁移暂存目录")?;
        result
    }
}

fn copy_if_file(from: &Path, to: &Path) -> Result<()> {
    if from.try_exists()? {
        ensure!(from.symlink_metadata()?.is_file(), "迁移来源需要普通文件");
        fs::copy(from, to)?;
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::PROFILE_PLACEHOLDER;
    use crate::store::Record;
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct Sandbox(PathBuf);
    impl Sandbox {
        fn create() -> Self {
            static ID: AtomicUsize = AtomicUsize::new(0);
            let p = std::env::temp_dir().join(format!(
                "NodeWatch-目录测试-{}-{}-{}",
                std::process::id(),
                crate::store::now(),
                ID.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir(&p).unwrap();
            Self(p)
        }
        fn layout(&self) -> Paths {
            let app = self.0.join("app");
            fs::create_dir_all(&app).unwrap();
            Paths::for_app(&app)
        }
        fn legacy(&self) -> PathBuf {
            let source = self.0.join("old");
            fs::create_dir(&source).unwrap();
            fs::write(
                source.join("config.toml"),
                EXAMPLE
                    .replace(PROFILE_PLACEHOLDER, "test_profile")
                    .replace("interval = 60", "interval = 30"),
            )
            .unwrap();
            source
        }
    }
    impl Drop for Sandbox {
        fn drop(&mut self) {
            fs::remove_dir_all(&self.0).unwrap();
        }
    }
    #[test]
    fn fresh_layout_never_enables_monitoring_or_overwrites_user_config() {
        let test = Sandbox::create();
        let p = test.layout();
        assert_eq!(p.data, test.0.join("data"));
        assert_eq!(p.logs, test.0.join("logs"));
        p.prepare().unwrap();
        let c = Config::load(&p.data).unwrap();
        assert!(c.needs_profile() && !c.monitor.enabled);
        assert_eq!(fs::read_dir(&p.app).unwrap().count(), 0);
        let file = p.data.join("config.toml");
        fs::write(&file, "incomplete draft").unwrap();
        p.prepare().unwrap();
        assert_eq!(fs::read_to_string(&file).unwrap(), "incomplete draft");
        let dev = Paths::for_app(&test.0.join("release"));
        assert_eq!(dev.data, dev.app.join("data"));
        assert_eq!(dev.logs, dev.app.join("logs"));
    }
    #[test]
    fn migration_includes_uncheckpointed_history_and_retains_source() {
        let test = Sandbox::create();
        let p = test.layout();
        let old = test.legacy();
        let cfg = Config::load(&old).unwrap();
        let db = Db::open(&old, true).unwrap();
        let mut sample = Record::new(&cfg, "测速", "test");
        sample.values.insert("美国 1".into(), 234);
        db.add(&sample).unwrap();
        assert!(old.join("watch.db-wal").metadata().unwrap().len() > 0);
        fs::create_dir(old.join("exports")).unwrap();
        for file in [
            "monitor.log",
            "monitor.log.1",
            "stats.txt",
            "dark.theme",
            "scale.ui",
            "tray.toml",
            "exports/导出.csv",
            "exports/do-not-copy.exe",
        ] {
            fs::write(old.join(file), file).unwrap();
        }
        p.migrate_from(&old).unwrap();
        assert_eq!(Config::load(&p.data).unwrap(), cfg);
        assert_eq!(cfg.monitor.interval, 30);
        assert!(p.logs.join("monitor.log.1").is_file() && p.logs.join("stats.txt").is_file());
        assert!(
            p.data.join("exports/导出.csv").is_file()
                && !p.data.join("exports/do-not-copy.exe").exists()
        );
        assert!(!p.data.join("monitor.log").exists());
        for f in ["tray.toml", "dark.theme", "scale.ui"] {
            assert_eq!(
                fs::read(p.data.join(f)).unwrap(),
                fs::read(old.join(f)).unwrap()
            );
        }
        let copy = Db::open(&p.data, false).unwrap();
        for database in [&db, &copy] {
            let rows = database.rows("test_profile", 0, i64::MAX, false).unwrap();
            assert_eq!(rows.len(), 1);
            assert_eq!(rows[0].values, sample.values);
        }
        assert!(p.migrate_from(&old).is_err());
        assert_eq!(Config::load(&p.data).unwrap(), cfg);
    }

    #[test]
    fn migration_rejects_bad_database_and_existing_paths() {
        let test = Sandbox::create();
        let p = test.layout();
        let old = test.legacy();
        fs::write(old.join("watch.db"), b"bad database").unwrap();
        assert!(p.migrate_from(&old).is_err());
        assert!(!p.data.exists() && !p.logs.exists() && !p.staging().exists());
        assert_eq!(fs::read(old.join("watch.db")).unwrap(), b"bad database");
        fs::create_dir(p.staging()).unwrap();
        assert!(p.prepare().is_err() && p.migrate_from(&old).is_err());
        fs::remove_dir(p.staging()).unwrap();
        p.prepare().unwrap();
        assert!(p.migrate_from(&old).is_err());
        assert_eq!(
            fs::read_to_string(p.data.join("config.toml")).unwrap(),
            EXAMPLE
        );
    }
}
