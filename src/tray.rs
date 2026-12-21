mod draw;
mod icons;
mod panel;
mod status;
use crate::monitor::{Control, DisplayState};
use anyhow::{Result, ensure};
use clash_node_watch::{display::Preferences, paths::Paths, protocol::Request};
use icons::Icons;
use panel::{Action, Panel, Tool};
use status::{Alerts, Health, Notice, copy_utf16};
use std::{
    path::{Path, PathBuf},
    process::Command,
    ptr::{null, null_mut},
    sync::atomic::Ordering::SeqCst,
};
use windows_sys::Win32::{
    Foundation::*,
    System::{
        LibraryLoader::GetModuleHandleW,
        Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW},
    },
    UI::{HiDpi::*, Shell::*, WindowsAndMessaging::*},
};

const TRAY: u32 = WM_APP + 41;
const MENU: u32 = WM_APP + 42;
const RESTORE: u32 = WM_APP + 43;
const MINI: u32 = WM_APP + 44;
const TEST: u32 = WM_APP + 45;
const CLOSE_UI: u32 = WM_APP + 130;
static CREATED: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}
unsafe extern "system" fn procedure(hwnd: HWND, msg: u32, _w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        let code = match msg {
            m if m != 0 && m == CREATED.load(SeqCst) => RESTORE,
            TRAY => match l as u32 {
                WM_LBUTTONUP | NIN_BALLOONUSERCLICK | NIN_SELECT => MINI,
                WM_RBUTTONUP | WM_CONTEXTMENU => MENU,
                WM_MBUTTONUP => TEST,
                _ => return 0,
            },
            WM_CLOSE | WM_DESTROY => {
                PostQuitMessage(0);
                return 0;
            }
            WM_ENDSESSION if _w != 0 => {
                PostQuitMessage(0);
                return 0;
            }
            WM_DPICHANGED | WM_DISPLAYCHANGE | WM_THEMECHANGED | WM_SETTINGCHANGE => RESTORE,
            _ => return DefWindowProcW(hwnd, msg, _w, l),
        };
        PostMessageW(hwnd, code, usize::from(msg != CREATED.load(SeqCst)), 0);
        0
    }
}
fn item(menu: HMENU, id: usize, label: &str) {
    let flag = if label.is_empty() {
        MF_SEPARATOR
    } else if id == 0 {
        MF_DISABLED | MF_GRAYED
    } else {
        MF_STRING
    };
    unsafe {
        AppendMenuW(menu, flag, id, wide(&label.replace('&', "&&")).as_ptr());
    }
}
fn open(name: &str, path: &Path) {
    if let Some(win) = std::env::var_os("SystemRoot") {
        let _ = Command::new(Path::new(&win).join(name)).arg(path).spawn();
    }
}
fn launch(home: &Paths, page: Option<usize>) {
    let mut cmd = Command::new(home.app.join("ClashNodeWatchUI.exe"));
    if let Some(n) = page {
        cmd.arg("--page").arg(n.to_string());
    }
    if let Err(e) = cmd.current_dir(&home.app).spawn() {
        let _ = crate::monitor::log(
            &home.logs.join("error.log"),
            2,
            &format!("无法启动管理端 {e}"),
        );
    }
}
fn close_ui(home: &Paths) {
    let Ok(expected) = home.app.join("ClashNodeWatchUI.exe").canonicalize() else {
        return;
    };
    unsafe extern "system" fn notify(hwnd: HWND, data: LPARAM) -> i32 {
        let expected = unsafe { &*(data as *const PathBuf) };
        let mut title = [0u16; 128];
        let n = unsafe { GetWindowTextW(hwnd, title.as_mut_ptr(), title.len() as i32) };
        if n <= 0 {
            return 1;
        }
        let text = String::from_utf16_lossy(&title[..n as usize]);
        if text != "NekoWatch · 节点管理" && text != "ClashNodeWatch · 节点管理" {
            return 1;
        }
        let mut pid = 0u32;
        unsafe {
            GetWindowThreadProcessId(hwnd, &mut pid);
        }
        if pid == 0 {
            return 1;
        }
        let proc = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
        if proc.is_null() {
            return 1;
        }
        let mut buf = [0u16; 32768];
        let mut len = buf.len() as u32;
        let queried = unsafe { QueryFullProcessImageNameW(proc, 0, buf.as_mut_ptr(), &mut len) };
        unsafe {
            CloseHandle(proc);
        }
        if queried != 0
            && PathBuf::from(String::from_utf16_lossy(&buf[..len as usize]))
                .canonicalize()
                .ok()
                .as_ref()
                == Some(expected)
        {
            unsafe {
                PostMessageW(hwnd, CLOSE_UI, 0, 0);
                PostMessageW(hwnd, WM_CLOSE, 0, 0);
            }
        }
        1
    }
    unsafe {
        EnumWindows(Some(notify), (&expected as *const PathBuf) as LPARAM);
    }
}
pub struct Tray {
    hwnd: HWND,
    icons: Icons,
    data: NOTIFYICONDATAW,
    last: String,
    registered: bool,
    panel: Option<Panel>,
    opts: Preferences,
    opts_modified: Option<std::time::SystemTime>,
    alerts: Alerts,
}
impl Tray {
    pub fn new() -> Result<Self> {
        unsafe {
            SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            let name = wide(if cfg!(test) {
                "NodeWatchMiniTest"
            } else {
                "ClashNodeWatchRust"
            });
            let instance = GetModuleHandleW(null());
            let class = WNDCLASSW {
                lpfnWndProc: Some(procedure),
                hInstance: instance,
                lpszClassName: name.as_ptr(),
                ..Default::default()
            };
            ensure!(RegisterClassW(&class) != 0, "无法注册托盘窗口");
            let hwnd = CreateWindowExW(
                WS_EX_TOOLWINDOW,
                name.as_ptr(),
                name.as_ptr(),
                WS_POPUP,
                0,
                0,
                0,
                0,
                null_mut(),
                null_mut(),
                instance,
                null(),
            );
            ensure!(!hwnd.is_null(), "创建托盘失败");
            let icons = Icons::new(panel::icon_scale(hwnd), icons::taskbar_dark())?;
            let data = NOTIFYICONDATAW {
                cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
                hWnd: hwnd,
                uID: 1,
                uFlags: NIF_ICON | NIF_TIP | NIF_MESSAGE,
                uCallbackMessage: TRAY,
                ..Default::default()
            };
            ensure!(SetTimer(hwnd, 1, 1000, None) != 0, "无法创建托盘定时器");
            Ok(Self {
                hwnd,
                icons,
                data,
                last: String::new(),
                registered: false,
                panel: Panel::new(hwnd).ok(),
                opts: Preferences::default(),
                opts_modified: None,
                alerts: Alerts::default(),
            })
        }
    }
    fn update(&mut self, s: &DisplayState) {
        let title = status::tip(s);
        let icon = self.icons.tray(status::health(s), self.opts.dynamic);
        if self.registered && title == self.last && icon == self.data.hIcon {
            return;
        }
        self.data.hIcon = icon;
        copy_utf16(&mut self.data.szTip, &title);
        self.registered = unsafe {
            Shell_NotifyIconW(
                if self.registered { NIM_MODIFY } else { NIM_ADD },
                &self.data,
            ) != 0
        };
        self.last = title;
    }
    fn notify(&self, n: Notice) {
        let mut info = NOTIFYICONDATAW {
            cbSize: self.data.cbSize,
            hWnd: self.hwnd,
            uID: 1,
            uFlags: NIF_INFO,
            hBalloonIcon: self.icons.balloon(n.2),
            dwInfoFlags: NIIF_RESPECT_QUIET_TIME
                | NIIF_USER
                | NIIF_LARGE_ICON
                | if self.opts.sound { 0 } else { NIIF_NOSOUND },
            ..Default::default()
        };
        copy_utf16(&mut info.szInfoTitle, n.0);
        copy_utf16(&mut info.szInfo, &n.1);
        unsafe {
            Shell_NotifyIconW(NIM_MODIFY, &info);
        }
    }
    fn tool(home: &Paths, tool: Tool) {
        match tool {
            Tool::Stats => open("System32\\notepad.exe", &home.logs.join("stats.txt")),
            Tool::Log => open("System32\\notepad.exe", &home.logs.join("monitor.log")),
            Tool::Config => {
                if let Ok(file) = crate::clash::current_profile()
                    .and_then(|id| crate::config::Config::file_for(&home.data, &id))
                    && file.is_file()
                {
                    open("System32\\notepad.exe", &file);
                }
            }
            Tool::Directory => open("explorer.exe", &home.data),
            Tool::Startup => {
                if let Some(dir) = std::env::var_os("APPDATA") {
                    open(
                        "explorer.exe",
                        &Path::new(&dir).join(r"Microsoft\Windows\Start Menu\Programs\Startup"),
                    );
                }
            }
        }
    }
    fn popup(&self, s: &DisplayState, busy: bool) -> Option<Action> {
        let v = &s.snapshot;
        let cmd = unsafe {
            let menu = CreatePopupMenu();
            if menu.is_null() {
                return None;
            }
            item(menu, 14, "显示 Mini 窗口");
            item(menu, 7, "打开管理界面");
            item(menu, 8, "切换记录");
            item(menu, 9, "策略配置");
            item(menu, 10, "系统设置");
            item(menu, 0, "");
            item(menu, if busy { 0 } else { 11 }, "立即测速");
            if !v.locked && !busy {
                item(menu, 15, "锁定 15 分钟");
                item(menu, 16, "锁定 30 分钟");
                item(menu, 17, "锁定 60 分钟");
            }
            item(
                menu,
                if busy { 0 } else { 12 },
                if v.locked {
                    "解除锁定"
                } else {
                    "锁定至后台退出"
                },
            );
            item(
                menu,
                if busy || s.config.as_ref().is_none_or(|c| !c.monitor.enabled) {
                    0
                } else {
                    1
                },
                if v.paused {
                    "继续监测"
                } else {
                    "暂停监测"
                },
            );
            item(menu, 0, "");
            let submenu = CreatePopupMenu();
            let nested = !submenu.is_null()
                && AppendMenuW(
                    menu,
                    MF_POPUP,
                    submenu as usize,
                    wide("文件与工具").as_ptr(),
                ) != 0;
            if !nested && !submenu.is_null() {
                DestroyMenu(submenu);
            }
            let files = if nested { submenu } else { menu };
            for (id, name) in [
                (2, "查看测速统计"),
                (3, "查看监测日志"),
                (13, "打开数据目录"),
                (4, "编辑配置（保存后生效）"),
                (5, "打开 Windows 启动文件夹"),
            ] {
                item(files, id, name);
            }
            item(menu, 0, "");
            item(menu, 6, "退出本次监测");
            let mut pt = POINT::default();
            GetCursorPos(&mut pt);
            SetForegroundWindow(self.hwnd);
            let cmd = TrackPopupMenu(
                menu,
                TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON,
                pt.x,
                pt.y,
                0,
                self.hwnd,
                null(),
            );
            PostMessageW(self.hwnd, WM_NULL, 0, 0);
            DestroyMenu(menu);
            cmd
        };
        match cmd {
            7 => return Some(Action::Main(None)),
            8..=10 => return Some(Action::Main(Some((cmd - 5) as usize))),
            11 => return Some(Action::Measure),
            12 => return Some(Action::Lock(!v.locked)),
            15 => return Some(Action::LockFor(15)),
            16 => return Some(Action::LockFor(30)),
            17 => return Some(Action::LockFor(60)),
            1 => return Some(Action::Pause(!v.paused)),
            2 => return Some(Action::Tools(Tool::Stats)),
            3 => return Some(Action::Tools(Tool::Log)),
            4 => return Some(Action::Tools(Tool::Config)),
            5 => return Some(Action::Tools(Tool::Startup)),
            13 => return Some(Action::Tools(Tool::Directory)),
            14 => unsafe {
                PostMessageW(self.hwnd, MINI, 1, 0);
            },
            6 if unsafe {
                MessageBoxW(
                    self.hwnd,
                    wide("退出后将停止本次监测和自动切换。登录启动选项保持不变。").as_ptr(),
                    wide("退出 NekoWatch？").as_ptr(),
                    MB_YESNO | MB_ICONQUESTION | MB_DEFBUTTON2,
                )
            } == IDYES =>
            {
                return Some(Action::Exit);
            }
            _ => {}
        }
        None
    }

    fn act(&mut self, home: &Paths, ctrl: &Control, s: &DisplayState, action: Action) {
        match action {
            Action::Main(page) => {
                if let Some(p) = &mut self.panel {
                    p.hide(false);
                }
                launch(home, page);
            }
            Action::Close => {
                if let Some(p) = &mut self.panel {
                    p.hide(false);
                }
            }
            Action::Theme(id) => {
                let mut opts = Preferences::load(&home.data);
                opts.theme = id;
                match opts.save(&home.data) {
                    Ok(()) => {
                        self.opts = opts;
                        if let Some(panel) = &mut self.panel {
                            panel.refresh_palette(&home.data, &self.opts);
                        }
                    }
                    Err(e) => {
                        if let Some(panel) = &mut self.panel {
                            panel.process(Action::Cancel, s, ctrl);
                            panel.message(format!("保存主题失败 · {e}"), false);
                        }
                    }
                }
            }
            Action::Exit => {
                if let Some(p) = &mut self.panel {
                    p.hide(false);
                }
                close_ui(home);
                ctrl.stop();
            }
            Action::Tools(t) => {
                if let Some(p) = &mut self.panel {
                    p.hide(false);
                }
                Self::tool(home, t);
            }
            Action::Menu => {
                if let Some(p) = &mut self.panel {
                    p.hide(false);
                }
                let busy = ctrl.local.lock().unwrap().busy;
                if let Some(a) = self.popup(s, busy) {
                    self.act(home, ctrl, s, a);
                }
            }
            action => {
                if let Some(p) = &mut self.panel {
                    p.process(action, s, ctrl);
                } else {
                    let Some(cfg) = &s.config else { return };
                    let req = match action {
                        Action::Pause(v) => Request::Pause(v),
                        Action::Lock(v) => Request::Lock(v),
                        Action::LockFor(m) => Request::LockFor(m),
                        Action::Measure => Request::Measure,
                        _ => return,
                    };
                    ctrl.submit(Request::Scoped {
                        target: cfg.clash.clone(),
                        action: Box::new(req),
                    });
                }
            }
        }
    }
    fn tick(&mut self, ctrl: &Control, s: &DisplayState, home: &Paths) {
        let modified = std::fs::metadata(home.data.join("tray.toml"))
            .and_then(|file| file.modified())
            .ok();
        if modified != self.opts_modified {
            self.opts = Preferences::load(&home.data);
            self.opts_modified = modified;
        }
        if !cfg!(test) {
            self.update(s);
        }
        let (alerts, answer) = {
            let mut queue = ctrl.local.lock().unwrap();
            (std::mem::take(&mut queue.alerts), queue.result.take())
        };
        for event in alerts {
            if let Some(n) = self.alerts.event(&event, &self.opts) {
                self.notify(n);
            }
        }
        if let Some(n) = self.alerts.recover(s, &self.opts) {
            self.notify(n);
        }
        if let Some((ok, msg)) = answer {
            if let Some(panel) = &mut self.panel
                && panel.shown()
            {
                panel.message(msg, ok);
            } else if !ok && self.opts.errors {
                self.notify(Notice("NekoWatch · 操作未完成", msg, true));
            }
        }
    }
    pub fn run(mut self, home: &Paths, ctrl: &Control) -> Result<()> {
        CREATED.store(
            unsafe { RegisterWindowMessageW(wide("TaskbarCreated").as_ptr()) },
            SeqCst,
        );
        self.tick(ctrl, &DisplayState::default(), home);
        let mut msg = MSG::default();
        while !ctrl.quit.load(SeqCst) {
            let result = unsafe { GetMessageW(&mut msg, null_mut(), 0, 0) };
            ensure!(result >= 0, "无法读取窗口消息");
            if result == 0 {
                break;
            }
            let m = msg.message;
            if msg.hwnd != self.hwnd
                || !matches!(
                    m,
                    MINI | MENU
                        | RESTORE
                        | WM_TIMER
                        | TEST
                        | panel::REDRAW
                        | panel::HIDE
                        | panel::MOVE
                        | panel::KEY
                        | panel::PRESS
                        | panel::REPOSITION
                        | panel::DISMISS
                        | panel::LEAVE
                        | panel::ACT
                        | panel::SCROLL
                )
            {
                unsafe {
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
                continue;
            }
            let s = ctrl.display.lock().unwrap().clone();
            match m {
                // Animation frames only repaint the Mini. They never poll, measure or notify.
                WM_TIMER if msg.wParam == panel::MOTION_TIMER => {}
                WM_TIMER | RESTORE => {
                    if m == RESTORE {
                        let size = panel::icon_scale(self.hwnd);
                        let dark = icons::taskbar_dark();
                        if (size, dark) != (self.icons.size, self.icons.dark)
                            && let Ok(icons) = Icons::new(size, dark)
                        {
                            self.icons = icons;
                            self.data.hIcon = null_mut();
                        }
                        self.last.clear();
                        if msg.wParam == 0 {
                            self.registered = false;
                        }
                    }
                    self.tick(ctrl, &s, home);
                    if !self
                        .panel
                        .as_mut()
                        .is_some_and(|p| p.tick(&home.data, &self.opts))
                    {
                        continue;
                    }
                }
                MINI => {
                    let ok = if let Some(p) = &mut self.panel {
                        p.toggle(&home.data, &self.opts, &s, msg.wParam == 1)
                    } else {
                        Err(anyhow::anyhow!("Mini 窗口初始化失败"))
                    };
                    if let Err(e) = ok {
                        let _ =
                            crate::monitor::log(&home.logs.join("error.log"), 2, &e.to_string());
                        self.act(home, ctrl, &s, Action::Menu);
                    }
                }
                MENU => self.act(home, ctrl, &s, Action::Menu),
                TEST if self.opts.middle => self.act(home, ctrl, &s, Action::Measure),
                panel::HIDE | panel::DISMISS => {
                    if let Some(p) = &mut self.panel {
                        p.hide(m == panel::HIDE);
                    }
                }
                panel::REPOSITION => {
                    if let Some(p) = &mut self.panel
                        && p.shown()
                        && p.fit(&s, true).is_err()
                    {
                        p.hide(false);
                    }
                }
                _ => {
                    if let Some(p) = &mut self.panel
                        && p.shown()
                    {
                        let before = p.hovered();
                        let action = p.input(m, msg.wParam, msg.lParam);
                        if m == panel::MOVE && p.hovered() == before {
                            continue;
                        }
                        if let Some(a) = action {
                            self.act(home, ctrl, &s, a);
                        }
                    }
                }
            }
            if let Some(p) = &mut self.panel
                && p.shown()
            {
                let busy = ctrl.local.lock().unwrap().busy;
                p.draw(&self.opts, &s, busy);
            }
        }
        Ok(())
    }
}
impl Drop for Tray {
    fn drop(&mut self) {
        self.panel = None;
        unsafe {
            KillTimer(self.hwnd, 1);
            if self.registered {
                Shell_NotifyIconW(NIM_DELETE, &self.data);
            }
            DestroyWindow(self.hwnd);
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::config;
    use clash_node_watch::store::{Db, Record, now};
    pub(super) fn state() -> DisplayState {
        let mut c = config::defaults();
        c.monitor.enabled = true;
        c.clash.profile = "test_profile".into();
        let mut s = DisplayState::default();
        s.snapshot.current = "美国 2".into();
        let mut r = Record::new(&c, "测速", "");
        for n in c.names() {
            r.values
                .insert(n.clone(), if n == "美国 4" { 0 } else { 220 });
        }
        s.snapshot.last = Some(r);
        s.snapshot.status = "正常".into();
        s.snapshot.available = c.names().cloned().collect();
        s.config = Some(c);
        s
    }
    #[test]
    fn tray_follows_active_node_and_handles_long_names() {
        let mut s = state();
        assert_eq!(status::health(&s), Health::Good);
        let summary = status::tip(&s);
        assert!(summary.starts_with("NekoWatch · 监测中"));
        assert!(summary.contains("220 ms") && summary.contains("3/4"));
        s.snapshot
            .last
            .as_mut()
            .unwrap()
            .values
            .insert("美国 2".into(), 501);
        s.bad = 1;
        assert_eq!(status::health(&s), Health::Attention);
        assert!(status::tip(&s).contains("1/2"));
        s.snapshot.locked = true;
        assert_eq!(status::health(&s), Health::Locked);
        s.snapshot.paused = true;
        assert_eq!(status::health(&s), Health::Paused);
        s.snapshot.paused = false;
        s.snapshot.level = 2;
        assert_eq!(status::health(&s), Health::Fault);
        let mut buf = [0; 4];
        copy_utf16(&mut buf, "测试🟢长字符串");
        assert_eq!(buf[2], 0);
        assert!(String::from_utf16(&buf).is_ok());
    }
    #[test]
    fn sole_node_warning_uses_fresh_data_and_real_error_kind() {
        let mut s = state();
        let r = s.snapshot.last.as_mut().unwrap();
        r.values.insert("美国 1".into(), 501);
        r.values.insert("美国 3".into(), 0);
        r.errors.insert("美国 3".into(), "超时".into());
        assert_eq!(status::measured(&s, "美国 3"), "超时");
        assert_ne!(status::measured(&s, "美国 4"), "超时");
        assert!(status::sole_healthy(&s));
        s.snapshot.paused = true;
        assert!(!status::sole_healthy(&s));
        s.snapshot.paused = false;
        s.snapshot.last.as_mut().unwrap().at -= 3600;
        assert!(!status::sole_healthy(&s));
    }
    #[test]
    fn fault_deduplication_and_recovery() {
        let p = Preferences::default();
        let mut notices = Alerts::default();
        let mut fault = Record::new(&config::defaults(), "全组异常", "超时");
        let warning = notices.event(&fault, &p).unwrap();
        assert_eq!(warning.0, "NekoWatch · 检测异常");
        assert!(warning.2);
        fault.at += 360;
        assert!(notices.event(&fault, &p).is_none());
        assert_eq!(
            notices.recover(&state(), &p).unwrap().0,
            "NekoWatch · 监测恢复"
        );
        assert!(notices.recover(&state(), &p).is_none());
        fault.kind = "自动切换".into();
        assert_eq!(
            notices.event(&fault, &p).unwrap().0,
            "NekoWatch · 已自动切换"
        );
        assert!(
            notices
                .event(
                    &fault,
                    &Preferences {
                        switches: false,
                        ..p
                    }
                )
                .is_none()
        );
    }
    #[test]
    fn queue_does_not_repeat_actions_or_interrupt_a_probe() {
        let ctrl = Control::default();
        assert!(ctrl.submit(Request::Measure));
        assert!(!ctrl.submit(Request::Pause(true)));
        assert_eq!(ctrl.generation.load(SeqCst), 0);
        assert!(matches!(
            ctrl.local.lock().unwrap().pending,
            Some(Request::Measure)
        ));
    }
    #[test]
    fn native_panel_fixture() {
        // Explicitly opt into a desktop render test. No monitor, no tray registration or pipe.
        let Some(home) = std::env::var_os("NODEWATCH_TEST_PANEL") else {
            return;
        };
        let home = std::path::PathBuf::from(home);
        let c = config::Config::load(&home).unwrap();
        let rows = Db::open(&home, false)
            .unwrap()
            .rows(&c.clash.profile, now() - 3600, now() + 1, false)
            .unwrap();
        let mut s = state();
        let r = rows.iter().rev().find(|r| r.sample()).unwrap().clone();
        s.snapshot.current = r.current.clone();
        let ratings = clash_node_watch::protection::live_ratings(
            &c,
            &rows[..rows.len().saturating_sub(1)],
            &r.values,
        );
        s.snapshot.recommendation =
            clash_node_watch::protection::suggest(&c, &r.current, &r.values, &ratings)
                .unwrap_or_default();
        s.snapshot.quality = ratings;
        s.last_switch = rows.iter().rev().find(|x| x.switched()).cloned();
        s.snapshot.last = Some(r);
        s.snapshot.due = now() + c.monitor.interval.min(24) as i64;
        s.history = std::sync::Arc::new(rows.into_iter().filter(Record::sample).collect());
        s.config = Some(c);
        let ctrl = Control::default();
        *ctrl.display.lock().unwrap() = s;
        let shell = Tray::new().unwrap();
        unsafe {
            PostMessageW(shell.hwnd, TRAY, 1, WM_LBUTTONUP as isize);
        }
        let hwnd = shell.hwnd as usize;
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_secs(25));
            unsafe {
                PostMessageW(hwnd as HWND, WM_CLOSE, 0, 0);
            }
        });
        shell
            .run(
                &Paths {
                    app: home.clone(),
                    logs: home.clone(),
                    data: home,
                },
                &ctrl,
            )
            .unwrap();
    }
}
