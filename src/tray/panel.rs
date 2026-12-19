use super::{draw::*, status::*, *};
use clash_node_watch::display::{rate, stats};
use clash_node_watch::store::{dt, now};
use std::time::Instant;
use windows_sys::Win32::{
    Graphics::{Dwm::DwmSetWindowAttribute, Gdi::*},
    UI::HiDpi::*,
};
mod chart;
mod glyph;
mod model;
mod paint;

const WM_MOUSELEAVE: u32 = 0x02a3;
pub const REDRAW: u32 = WM_APP + 52;
pub const HIDE: u32 = WM_APP + 53;
pub const ACT: u32 = WM_APP + 54;
pub const MOVE: u32 = WM_APP + 55;
pub const KEY: u32 = WM_APP + 56;
pub const SCROLL: u32 = WM_APP + 57;
pub const PRESS: u32 = WM_APP + 58;
pub const REPOSITION: u32 = WM_APP + 59;
pub const DISMISS: u32 = WM_APP + 60;
pub const LEAVE: u32 = WM_APP + 61;
pub(super) const MOTION_TIMER: usize = 2;
#[derive(PartialEq, Eq)]
struct Scene {
    mode: Mode,
    page: usize,
    theme_id: u8,
}
const WIDTH: f32 = 392.;
const HEADER: f32 = 208.;
const ROW: f32 = 56.;
const FOOT: f32 = 144.;
const GROUP: f32 = 27.;
#[derive(Clone, Debug, Default, PartialEq, Eq)]
enum Mode {
    #[default]
    List,
    Tools,
    Locks,
    Appearance,
    Quit,
    Detail {
        from: String,
        to: String,
    },
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tool {
    Stats,
    Log,
    Directory,
    Config,
    Startup,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    Main(Option<usize>),
    More,
    Menu,
    Pin,
    Tools(Tool),
    AskExit,
    Detail,
    Close,
    Measure,
    Lock(bool),
    LockMenu,
    Appearance,
    Theme(u8),
    LockFor(u32),
    Pause(bool),
    Node(String),
    Confirm,
    Cancel,
    Page(i32),
    Exit,
}
unsafe extern "system" fn popup_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        let owner = GetWindow(hwnd, GW_OWNER);
        let code = match msg {
            WM_ACTIVATE if w as u16 == WA_INACTIVE as u16 => HIDE,
            WM_CLOSE | WM_DISPLAYCHANGE => DISMISS,
            WM_NCHITTEST => {
                let mut pt = POINT {
                    x: l as i16 as i32,
                    y: (l >> 16) as i16 as i32,
                };
                let mut rect = RECT::default();
                if ScreenToClient(hwnd, &mut pt) != 0
                    && GetClientRect(hwnd, &mut rect) != 0
                    && rect.right > 0
                {
                    let scale = rect.right as f32 / WIDTH;
                    if (51.0..302.).contains(&(pt.x as f32 / scale))
                        && (0.0..46.).contains(&(pt.y as f32 / scale))
                    {
                        return HTCAPTION as isize;
                    }
                }
                return HTCLIENT as isize;
            }
            WM_EXITSIZEMOVE => REPOSITION,
            WM_NCLBUTTONDBLCLK if w as u32 == HTCAPTION => return 0,
            WM_LBUTTONDOWN => PRESS,
            WM_PAINT => {
                ValidateRect(hwnd, null());
                REDRAW
            }
            WM_ERASEBKGND => return 1,
            WM_MOUSEMOVE => {
                use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
                    TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent,
                };
                let mut event = TRACKMOUSEEVENT {
                    cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                };
                TrackMouseEvent(&mut event);
                MOVE
            }
            WM_MOUSELEAVE => LEAVE,
            WM_LBUTTONUP => ACT,
            WM_KEYDOWN => KEY,
            WM_MOUSEWHEEL => SCROLL,

            _ => return DefWindowProcW(hwnd, msg, w, l),
        };
        if !owner.is_null() {
            PostMessageW(owner, code, w, l);
        }
        0
    }
}
fn theme(home: &Path, p: &Preferences) -> u8 {
    match p.mini_choice(p.desktop_choice(home)) {
        4 if icons::dark_theme("AppsUseLightTheme").unwrap_or(false) => 2,
        4 => 3,
        id => id,
    }
}
fn icon_rect(owner: HWND) -> Option<RECT> {
    let ident = NOTIFYICONIDENTIFIER {
        cbSize: std::mem::size_of::<NOTIFYICONIDENTIFIER>() as u32,
        hWnd: owner,
        uID: 1,
        ..Default::default()
    };
    let mut r = RECT::default();
    (unsafe { Shell_NotifyIconGetRect(&ident, &mut r) } == 0 && r.right > r.left).then_some(r)
}
pub fn icon_scale(owner: HWND) -> usize {
    // The shell's hit rectangle includes padding. Use it to locate the
    // monitor, then ask Windows for the actual small-icon size at that DPI.
    let mut dpi = unsafe { GetDpiForSystem() };
    if let Some(r) = icon_rect(owner) {
        let mut dx = 0;
        let mut dy = 0;
        unsafe {
            let monitor = MonitorFromRect(&r, MONITOR_DEFAULTTONEAREST);
            if GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dx, &mut dy) == 0 {
                dpi = dx;
            }
        }
    }
    let want = unsafe { GetSystemMetricsForDpi(SM_CXSMICON, dpi) } as u32;
    icons::SIZES
        .into_iter()
        .min_by_key(|v| want.abs_diff(*v))
        .unwrap_or(24) as usize
}
fn placement(area: RECT, at: POINT, scale: f32, n: usize) -> (i32, i32, u32, u32, f32, usize) {
    let (aw, ah) = (
        (area.right - area.left).max(1),
        (area.bottom - area.top).max(1),
    );
    let scale = scale
        .min((aw - 18) as f32 / WIDTH)
        .min((ah - 18) as f32 / (HEADER + FOOT + 2. * GROUP + 3. * ROW))
        .max(0.5);
    let space = ((ah - 18) as f32 / scale - HEADER - FOOT - 2. * GROUP) / ROW;
    let cap = n.clamp(3, (space.floor() as usize).clamp(3, 6));
    let w = (WIDTH * scale).round() as i32;
    let h = ((HEADER + FOOT + 2. * GROUP + cap as f32 * ROW) * scale).round() as i32;
    let minx = area.left + 8;
    let miny = area.top + 8;
    let x = (at.x - w / 2).clamp(minx, (area.right - w - 8).max(minx));
    let y = if at.y - area.top < ah / 2 {
        at.y + 18
    } else {
        at.y - h - 16
    }
    .clamp(miny, (area.bottom - h - 8).max(miny));
    (x, y, w as u32, h as u32, scale, cap)
}
pub struct Panel {
    hwnd: HWND,
    owner: HWND,
    canvas: Option<Canvas>,
    scale: f32,
    cap: usize,
    page: usize,
    theme_id: u8,
    areas: Vec<(BoxF, Action)>,
    hover: Option<Action>,
    cursor: Option<i32>,
    mode: Mode,
    scope: Option<clash_node_watch::config::Clash>,
    pressed: Option<Action>,
    pinned: bool,
    keyboard: bool,
    message: Option<(String, bool, i64)>,
    dismissed: Option<Instant>,
    last_tick: i64,
    scene: Option<Scene>,
    animation: Option<Instant>,
    motion: u8,
}
impl Panel {
    pub fn new(owner: HWND) -> Result<Self> {
        let hwnd = unsafe {
            let name = wide(if cfg!(test) {
                "NodeWatchPanelTest"
            } else {
                "NodeWatchMini"
            });
            let instance = GetModuleHandleW(null());
            let class = WNDCLASSW {
                lpfnWndProc: Some(popup_proc),
                hInstance: instance,
                hIcon: LoadIconW(instance, std::ptr::without_provenance(1)),
                hCursor: LoadCursorW(null_mut(), IDC_ARROW),
                lpszClassName: name.as_ptr(),
                style: CS_DROPSHADOW,
                ..Default::default()
            };
            ensure!(RegisterClassW(&class) != 0, "无法注册 Mini 窗口");
            let hwnd = CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
                name.as_ptr(),
                wide("NekoWatch Mini").as_ptr(),
                WS_POPUP,
                0,
                0,
                0,
                0,
                owner,
                null_mut(),
                instance,
                null(),
            );
            ensure!(!hwnd.is_null(), "无法创建 Mini 窗口");
            let pref = 2i32;
            DwmSetWindowAttribute(hwnd, 33, (&pref as *const i32).cast(), 4);
            hwnd
        };
        Ok(Self {
            hwnd,
            owner,
            canvas: None,
            scale: 1.,
            cap: 4,
            page: 0,
            theme_id: 3,
            areas: Vec::new(),
            hover: None,
            cursor: None,
            mode: Mode::default(),
            scope: None,
            pressed: None,
            pinned: false,
            keyboard: false,
            message: None,
            dismissed: None,
            last_tick: 0,
            scene: None,
            animation: None,
            motion: 0,
        })
    }
    fn stop_motion(&mut self) {
        if self.animation.take().is_some() {
            unsafe {
                KillTimer(self.owner, MOTION_TIMER);
            }
        }
    }
    fn transition(&mut self) -> f32 {
        let scene = Scene {
            mode: self.mode.clone(),
            page: self.page,
            theme_id: self.theme_id,
        };
        if self.scene.as_ref() != Some(&scene) {
            self.scene = Some(scene);
            if self.motion > 0 && unsafe { SetTimer(self.owner, MOTION_TIMER, 16, None) } != 0 {
                self.animation = Some(Instant::now());
            }
        }
        if let Some(start) = self.animation {
            let duration = if self.motion == 2 { 0.3 } else { 0.145 };
            let t = start.elapsed().as_secs_f32() / duration;
            if t < 1. && self.motion > 0 {
                return 1. - (1. - t).powi(3);
            }
            self.stop_motion();
        }
        1.
    }
    pub fn shown(&self) -> bool {
        self.canvas.is_some()
    }
    pub fn hide(&mut self, blur: bool) {
        if !self.shown() {
            return;
        }
        self.pressed = None;
        self.cursor = None;
        if blur && self.pinned {
            self.hover = None;
            self.keyboard = false;
            if matches!(self.mode, Mode::Detail { .. } | Mode::Quit | Mode::Locks) {
                self.mode = Mode::List;
            }
            return;
        }
        if blur {
            let mut pt = POINT::default();
            unsafe {
                GetCursorPos(&mut pt);
            }
            if icon_rect(self.owner).is_some_and(|r| {
                pt.x >= r.left && pt.x < r.right && pt.y >= r.top && pt.y < r.bottom
            }) {
                self.dismissed = Some(Instant::now());
            }
        }
        self.stop_motion();
        self.scene = None;
        self.canvas = None;
        self.mode = Mode::List;
        self.message = None;
        self.pinned = false;
        self.keyboard = false;
        self.hover = None;
        self.areas.clear();
        unsafe {
            ShowWindow(self.hwnd, SW_HIDE);
        }
    }
    pub fn toggle(
        &mut self,
        home: &Path,
        p: &Preferences,
        s: &DisplayState,
        explicit: bool,
    ) -> Result<()> {
        if self.shown() {
            self.hide(false);
            return Ok(());
        }
        if !explicit
            && self
                .dismissed
                .take()
                .is_some_and(|t| t.elapsed().as_millis() < 300)
        {
            return Ok(());
        }
        self.theme_id = theme(home, p);
        self.motion = p.motion_level();
        self.page = 0;
        self.fit(s, false)
    }
    pub fn fit(&mut self, s: &DisplayState, relocate: bool) -> Result<()> {
        let mut pt = POINT::default();
        let mut previous = RECT::default();
        unsafe {
            GetCursorPos(&mut pt);
            if relocate {
                ensure!(
                    GetWindowRect(self.hwnd, &mut previous) != 0,
                    "无法读取 Mini 坐标"
                );
                pt.x = previous.left + (previous.right - previous.left) / 2;
                pt.y = previous.top + (previous.bottom - previous.top) / 2;
            } else if let Some(r) = icon_rect(self.owner) {
                pt.x = (r.left + r.right) / 2;
                pt.y = (r.top + r.bottom) / 2;
            }
            let mon = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
            let mut mi = MONITORINFO {
                cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            ensure!(GetMonitorInfoW(mon, &mut mi) != 0, "无法读取可用屏幕区域");
            let (mut dx, mut dy) = (96, 96);
            GetDpiForMonitor(mon, MDT_EFFECTIVE_DPI, &mut dx, &mut dy);
            let n = s.config.as_ref().map_or(4, |c| c.names().count());
            let (mut x, mut y, w, h, scale, cap) = placement(mi.rcWork, pt, dx as f32 / 96., n);
            if relocate {
                x = previous.left.clamp(
                    mi.rcWork.left,
                    (mi.rcWork.right - w as i32).max(mi.rcWork.left),
                );
                y = previous.top.clamp(
                    mi.rcWork.top,
                    (mi.rcWork.bottom - h as i32).max(mi.rcWork.top),
                );
            }
            self.stop_motion();
            self.scene = None;
            self.canvas = None;
            self.pressed = None;
            self.hover = None;
            self.cursor = None;
            self.areas.clear();
            self.scale = scale;
            self.cap = cap;
            for _ in 0..2 {
                SetWindowPos(
                    self.hwnd,
                    HWND_TOPMOST,
                    x,
                    y,
                    w as i32,
                    h as i32,
                    SWP_NOACTIVATE,
                );
            }
            let d = (scale * 26.) as i32;
            let region = CreateRoundRectRgn(0, 0, w as i32 + 1, h as i32 + 1, d, d);
            if !region.is_null() && SetWindowRgn(self.hwnd, region, 0) == 0 {
                DeleteObject(region);
            }
            self.canvas = Some(Canvas::new(self.hwnd, w, h, scale)?);
            if relocate {
                return Ok(());
            }
            ShowWindow(self.hwnd, SW_SHOW);
            SetForegroundWindow(self.hwnd);
            windows_sys::Win32::UI::Input::KeyboardAndMouse::SetFocus(self.hwnd);
        }
        Ok(())
    }
    pub fn tick(&mut self, home: &Path, p: &Preferences) -> bool {
        if !self.shown() || self.last_tick == now() {
            return false;
        }
        self.last_tick = now();
        self.theme_id = theme(home, p);
        self.motion = p.motion_level();
        if self.keyboard {
            return true;
        }
        let mut cur = POINT::default();
        unsafe {
            GetCursorPos(&mut cur);
            ScreenToClient(self.hwnd, &mut cur);
        }
        if cur.x < 0
            || cur.y < 0
            || cur.x as f32 >= WIDTH * self.scale
            || cur.y as f32 >= self.height() * self.scale
        {
            self.hover = None;
            self.cursor = None;
        }
        true
    }
    fn height(&self) -> f32 {
        HEADER + FOOT + GROUP * 2. + self.cap as f32 * ROW
    }
    pub fn refresh_palette(&mut self, home: &Path, options: &Preferences) {
        self.theme_id = theme(home, options);
        self.hover = None;
        self.pressed = None;
    }
    pub fn message(&mut self, msg: String, ok: bool) {
        self.message = Some((msg, ok, now() + 5));
    }
    pub fn hovered(&self) -> (Option<Action>, Option<i32>) {
        (self.hover.clone(), self.cursor)
    }
    pub fn input(&mut self, msg: u32, w: usize, l: isize) -> Option<Action> {
        if msg == REDRAW {
            return None;
        }
        self.cursor = None;
        match msg {
            LEAVE => {
                if !self.keyboard {
                    self.hover = None;
                }
                self.pressed = None;
            }
            MOVE | PRESS | ACT => {
                self.keyboard = false;
                let x = l as i16 as f32 / self.scale;
                let y = (l >> 16) as i16 as f32 / self.scale;
                if matches!(self.mode, Mode::Detail { .. })
                    && inside(paint::plot_bounds(self.height()), x, y)
                {
                    self.cursor = Some(x.round() as i32);
                }
                let a = self
                    .areas
                    .iter()
                    .rev()
                    .find(|(r, _)| inside(*r, x, y))
                    .map(|(_, a)| a.clone());
                self.hover = a.clone();
                unsafe {
                    SetCursor(LoadCursorW(
                        null_mut(),
                        if a.is_some() { IDC_HAND } else { IDC_ARROW },
                    ));
                }
                if msg == PRESS {
                    self.pressed = a;
                } else if msg == ACT {
                    let down = self.pressed.take();
                    if a == down {
                        return a;
                    }
                }
            }
            KEY if w == 27 => {
                return Some(if !matches!(self.mode, Mode::List) {
                    Action::Cancel
                } else {
                    Action::Close
                });
            }
            KEY if w == 9 || w == 38 || w == 40 => {
                self.keyboard = true;
                let n = self.areas.len();
                if n > 0 {
                    let i = self
                        .areas
                        .iter()
                        .position(|(_, a)| Some(a) == self.hover.as_ref())
                        .map_or(0, |i| {
                            if w == 38 {
                                (i + n - 1) % n
                            } else {
                                (i + 1) % n
                            }
                        });
                    self.hover = Some(self.areas[i].1.clone());
                }
            }
            KEY if (w == 13 || w == 32) && l & (1 << 30) == 0 && self.keyboard => {
                return self
                    .hover
                    .clone()
                    .filter(|focus| self.areas.iter().any(|(_, a)| a == focus));
            }
            KEY if (w == 37 || w == 39) && self.mode == Mode::List => {
                return Some(Action::Page(if w == 37 { -1 } else { 1 }));
            }
            SCROLL if self.mode == Mode::List => {
                return Some(Action::Page(if (w >> 16) as i16 > 0 { -1 } else { 1 }));
            }
            _ => {}
        }
        None
    }
    pub fn process(&mut self, a: Action, s: &DisplayState, ctrl: &Control) {
        if self.scope.as_ref() != s.config.as_ref().map(|c| &c.clash) {
            return;
        }
        self.cursor = None;
        let v = &s.snapshot;
        let cmd = match a {
            Action::Cancel
            | Action::More
            | Action::AskExit
            | Action::LockMenu
            | Action::Appearance => {
                self.mode = match a {
                    Action::LockMenu => Mode::Locks,
                    Action::Appearance => Mode::Appearance,
                    Action::More => Mode::Tools,
                    Action::AskExit => Mode::Quit,
                    _ if self.mode == Mode::Quit => Mode::Tools,
                    _ => Mode::List,
                };
                self.hover = None;
                self.pressed = None;
                return;
            }
            Action::Pin => {
                self.pinned = !self.pinned;
                self.message(
                    if self.pinned {
                        "已固定，拖动顶栏可移动窗口"
                    } else {
                        "已取消固定，点击窗口外部收起"
                    }
                    .to_owned(),
                    true,
                );
                return;
            }
            Action::Detail => {
                if !v.current.is_empty() {
                    self.mode = Mode::Detail {
                        from: v.current.clone(),
                        to: v.current.clone(),
                    };
                    self.hover = None;
                }
                return;
            }
            Action::Page(delta) => {
                let count = s.config.as_ref().map_or(0, |c| c.names().count());
                self.page = (self.page as i32 + delta)
                    .clamp(0, count.saturating_sub(1) as i32 / self.cap as i32)
                    as usize;
                self.hover = None;
                return;
            }
            Action::Node(to) => {
                self.mode = Mode::Detail {
                    from: v.current.clone(),
                    to,
                };
                self.hover = None;
                return;
            }
            Action::Confirm => {
                let Mode::Detail { from, to } = std::mem::take(&mut self.mode) else {
                    return;
                };
                self.hover = None;
                if !model::can_switch(s, &from, &to) {
                    self.message("节点状态已变化，请重新选择".into(), false);
                    return;
                }
                Request::Switch { from, to }
            }
            Action::Pause(p) => Request::Pause(p),
            Action::Lock(l) => Request::Lock(l),
            Action::LockFor(m) => Request::LockFor(m),
            Action::Measure => Request::Measure,
            _ => return,
        };
        if self.mode == Mode::Locks {
            self.mode = Mode::List;
            self.hover = None;
        }
        let locking = cmd.locks();
        let Some(c) = &s.config else {
            self.message("请先打开管理窗口配置订阅".into(), false);
            return;
        };
        if !ctrl.submit(Request::Scoped {
            target: c.clash.clone(),
            action: Box::new(cmd),
        }) {
            self.message("正在处理上一项操作".into(), false);
        } else if locking {
            self.message(format!("正在锁定 {}，等待后台确认", v.current), true);
        }
    }
}
impl Drop for Panel {
    fn drop(&mut self) {
        self.stop_motion();
        self.scene = None;
        self.canvas = None;
        unsafe {
            DestroyWindow(self.hwnd);
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn hidden_mini_renders_themes_and_states() {
        let mut state = super::super::tests::state();
        let mut panel = Panel::new(null_mut()).unwrap();
        for cap in [3, 4, 6] {
            panel.cap = cap;
            for theme in 1..=3 {
                panel.theme_id = theme;
                let opts = Preferences {
                    theme,
                    digits: theme - 1,
                    ..Default::default()
                };
                panel.canvas =
                    Some(Canvas::new(panel.hwnd, WIDTH as u32, panel.height() as u32, 1.).unwrap());
                for mode in [
                    Mode::List,
                    Mode::Appearance,
                    Mode::Tools,
                    Mode::Detail {
                        from: "美国 2".into(),
                        to: "美国 1".into(),
                    },
                    Mode::Locks,
                    Mode::Quit,
                ] {
                    panel.mode = mode;
                    panel.draw(&opts, &state, false);
                    assert_eq!(unsafe { IsWindowVisible(panel.hwnd) }, 0);
                    assert!(panel.canvas.is_some());
                    assert!(panel.areas.iter().any(|(_, a)| *a == Action::Close));
                    for ([x, y, w, h], action) in &panel.areas {
                        assert!(
                            *x >= 0.
                                && *y >= 0.
                                && *w > 0.
                                && *h > 0.
                                && x + w <= WIDTH
                                && y + h <= panel.height(),
                            "out of bounds: {action:?} in {:?}",
                            panel.mode
                        );
                    }
                    if panel.mode == Mode::List {
                        assert!(panel.areas.iter().any(|(_, a)| *a == Action::Appearance));
                        state.snapshot.paused = true;
                        panel.draw(&opts, &state, false);
                        assert!(panel.areas.iter().any(|(_, a)| *a == Action::Pause(false)));
                        assert!(!panel.areas.iter().any(|(_, a)| *a == Action::LockMenu));
                        state.snapshot.paused = false;
                    }
                    if panel.mode == Mode::Appearance {
                        panel.hover = None;
                        let target = Action::Theme(theme);
                        for _ in 0..panel.areas.len() {
                            panel.input(KEY, 9, 0);
                            if panel.hover.as_ref() == Some(&target) {
                                break;
                            }
                        }
                        assert_eq!(panel.input(KEY, 13, 0), Some(target));
                        assert_eq!(panel.input(KEY, 27, 0), Some(Action::Cancel));
                        panel.hover = None;
                        assert_eq!(
                            panel
                                .areas
                                .iter()
                                .filter(|(_, a)| matches!(a, Action::Theme(_)))
                                .count(),
                            4
                        );
                    }
                }
            }
        }
    }
    #[test]
    fn stays_in_work_area_on_either_monitor() {
        for (left, top, w, h, scale) in [
            (-1920, 0, 1920, 1040, 1.),
            (0, -1600, 2560, 1528, 1.5),
            (0, 0, 1366, 728, 2.),
        ] {
            for (x, y) in [(left, top), (left + w, top + h), (left + w / 2, top)] {
                let (px, py, pw, ph, _, count) = placement(
                    RECT {
                        left,
                        top,
                        right: left + w,
                        bottom: top + h,
                    },
                    POINT { x, y },
                    scale,
                    16,
                );
                assert!(
                    px >= left
                        && py >= top
                        && px + pw as i32 <= left + w
                        && py + ph as i32 <= top + h
                );
                assert!((3..=6).contains(&count));
            }
        }
    }
}
