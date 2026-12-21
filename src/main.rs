#![windows_subsystem = "windows"]
use clash_node_watch::clash;
use clash_node_watch::{config, paths::Paths, policy};
mod monitor;

mod service;
mod tray;

use anyhow::{Context, Result, bail, ensure};
use monitor::{Control, log};
use std::{path::Path, sync::Arc};
use windows_sys::Win32::{
    Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE},
    System::Threading::CreateMutexW,
    UI::WindowsAndMessaging::FindWindowW,
};

struct Instance(HANDLE);
impl Drop for Instance {
    fn drop(&mut self) {
        unsafe {
            CloseHandle(self.0);
        }
    }
}
impl Instance {
    fn take(key: &str) -> Result<Option<Self>> {
        let name = tray::wide(key);
        unsafe {
            let h = CreateMutexW(std::ptr::null(), 0, name.as_ptr());
            ensure!(!h.is_null(), "无法创建单实例锁");
            let exists = GetLastError() == ERROR_ALREADY_EXISTS;
            let token = Instance(h);
            Ok((!exists).then_some(token))
        }
    }
}

fn runtime(home: Paths, ctrl: Arc<Control>, shadow: Option<usize>) -> Result<()> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(monitor::run(home, ctrl, shadow))
}

fn start(home: &Paths) -> Result<()> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    if let [flag, source] = args.as_slice()
        && flag == "--migrate-from"
    {
        return home.migrate_from(Path::new(source));
    }
    if args.len() == 1 && args[0] == "--detect" {
        let d = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?
            .block_on(clash::discover())?;
        println!(
            "{} · Detected {} eligible nodes. Active is selectable: {}",
            d.controller,
            d.nodes.len(),
            d.nodes.contains(&d.current)
        );
        return Ok(());
    }
    let control = Arc::new(Control::default());
    if args.first().is_some_and(|s| s == "--shadow") {
        let count = args
            .get(1)
            .context("需要指定只读轮数")?
            .to_string_lossy()
            .parse::<usize>()?;
        ensure!((1..=120).contains(&count), "只读模式支持 1 至 120 轮");
        home.prepare()?;
        return runtime(home.to_owned(), control, Some(count));
    }
    if args.len() == 1 && args[0] == "--import-history" {
        home.prepare()?;
        let cfg = config::Config::load(&home.data)?;
        ensure!(!cfg.needs_profile(), "请先填写订阅 ID");
        let count = clash_node_watch::store::Db::open(&home.data, true)?.import(&home.app, &cfg)?;
        log(
            &home.logs.join("import.log"),
            2,
            &format!("历史导入 {count} 轮"),
        )?;
        return Ok(());
    }
    let boot = args.len() == 1 && args[0] == "--autostart";
    if !boot && !args.is_empty() {
        bail!("未知选项，未启动监测");
    }
    // Dispatch setup before taking the monitor mutex. No monitor runs until confirmation.
    home.prepare()?;
    if config::Config::load(&home.data).is_ok_and(|cfg| cfg.needs_profile()) {
        if !boot {
            std::process::Command::new(home.app.join("ClashNodeWatchUI.exe"))
                .current_dir(&home.app)
                .spawn()
                .context("无法打开初始配置")?;
        }
        return Ok(());
    }
    let Some(_token) = Instance::take(r"Local\ClashNodeWatch")? else {
        return Ok(());
    };
    // Older versions created a profile-specific mutex and the same tray window.
    let class = tray::wide("ClashNodeWatchRust");
    if !unsafe { FindWindowW(class.as_ptr(), class.as_ptr()) }.is_null() {
        return Ok(());
    }
    let _legacy = if let Ok(c) = config::Config::load(&home.data)
        && !c.needs_profile()
    {
        let Some(token) = Instance::take(&format!(r"Local\ClashNodeWatch-{}", c.clash.profile))?
        else {
            return Ok(());
        };
        Some(token)
    } else {
        None
    };
    let ui = tray::Tray::new()?;
    let state = control.clone();
    let dir = home.to_owned();
    let thread = std::thread::Builder::new()
        .name("monitor".into())
        .spawn(move || {
            let result = runtime(dir, state.clone(), None);
            state.stop();
            result
        })?;
    let result = ui.run(home, &control);
    control.stop();
    thread
        .join()
        .map_err(|_| anyhow::anyhow!("监测线程异常退出"))??;
    result
}

fn main() {
    if std::env::args_os()
        .nth(1)
        .is_some_and(|arg| arg == "--version")
    {
        println!("NekoWatch {}", clash_node_watch::VERSION);
        return;
    }
    let Ok(paths) = Paths::current() else {
        std::process::exit(1);
    };
    if let Err(e) = start(&paths) {
        eprintln!("{e:#}");
        if paths.logs.is_dir()
            && std::env::args_os()
                .nth(1)
                .is_none_or(|arg| arg != "--migrate-from")
        {
            let _ = log(&paths.logs.join("error.log"), 2, &format!("{e:#}"));
        }
        std::process::exit(1);
    }
}
