use super::*;
use std::cell::Cell;
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
    Graphics::{Dwm::DwmSetWindowAttribute, Gdi::ScreenToClient},
    System::Threading::GetCurrentThreadId,
    UI::{
        Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
        WindowsAndMessaging::*,
    },
};

const OPEN_PAGE: u32 = WM_APP + 129;
const CLOSE_APP: u32 = WM_APP + 130;
pub fn route(hwnd: HWND, page: usize) {
    if page < PAGES.len() {
        unsafe {
            PostMessageW(hwnd, OPEN_PAGE, page, 0);
        }
    }
}
pub fn take_page() -> Option<usize> {
    PAGE.with(Cell::take)
}
pub fn exiting() -> bool {
    EXIT.with(Cell::get)
}
#[cfg(test)]
pub fn set_exiting(value: bool) {
    EXIT.with(|e| e.set(value));
}
const HEIGHT: f32 = 62.;
const KEY: f32 = 46.;
thread_local! {
    static PAGE:Cell<Option<usize>>=const{Cell::new(None)};
    static DPI:Cell<f32>=const{Cell::new(1.)};
    static HOOK:Cell<bool>=const{Cell::new(false)};
    static MAX_HOVER:Cell<bool>=const{Cell::new(false)};
    static WINDOW:Cell<HWND>=const{Cell::new(std::ptr::null_mut())};
    static ROUNDED:Cell<bool>=const{Cell::new(false)};
    static EXIT:Cell<bool>=const{Cell::new(false)};
}
pub fn rounded() -> bool {
    ROUNDED.with(Cell::get)
}
pub fn set_border(col: Color32) {
    let hwnd = WINDOW.with(Cell::get);
    if hwnd.is_null() {
        return;
    }
    let colorref = u32::from(col.r()) | (u32::from(col.g()) << 8) | (u32::from(col.b()) << 16);
    unsafe {
        DwmSetWindowAttribute(hwnd, 34, (&colorref as *const u32).cast(), 4);
    }
}

// Convert physical screen coordinates to the same point geometry the bar uses.
fn hit(pt: Pos2, size: Vec2, zoomed: bool) -> u32 {
    let right = size.x - pt.x;
    if !zoomed {
        let top = pt.y < 5.;
        let bottom = size.y - pt.y < 6.;
        let left = pt.x < 6.;
        let end = right < 6.;
        if top && left {
            return HTTOPLEFT;
        }
        if top && end {
            return HTTOPRIGHT;
        }
        if bottom && left {
            return HTBOTTOMLEFT;
        }
        if bottom && end {
            return HTBOTTOMRIGHT;
        }
        if top {
            return HTTOP;
        }
        if bottom {
            return HTBOTTOM;
        }
        if left {
            return HTLEFT;
        }
        if end {
            return HTRIGHT;
        }
    }
    if pt.y < HEIGHT {
        if right > KEY * 3. {
            return HTCAPTION;
        }
        if right > KEY && right <= KEY * 2. {
            return HTMAXBUTTON;
        }
    }
    HTCLIENT
}
unsafe extern "system" fn chrome(
    hwnd: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
    id: usize,
    _data: usize,
) -> LRESULT {
    unsafe {
        match msg {
            OPEN_PAGE if w < PAGES.len() => {
                PAGE.with(|p| p.set(Some(w)));
                windows_sys::Win32::Graphics::Gdi::InvalidateRect(hwnd, std::ptr::null(), 0);
                return 0;
            }
            CLOSE_APP => {
                EXIT.with(|e| e.set(true));
                windows_sys::Win32::Graphics::Gdi::InvalidateRect(hwnd, std::ptr::null(), 0);
                return 0;
            }
            WM_NCHITTEST => {
                let mut rect = RECT::default();
                let mut cursor = POINT {
                    x: l as i16 as i32,
                    y: (l >> 16) as i16 as i32,
                };
                if GetClientRect(hwnd, &mut rect) != 0 && ScreenToClient(hwnd, &mut cursor) != 0 {
                    let dpi = DPI.with(Cell::get).max(0.25);
                    let part = hit(
                        pos2(cursor.x as f32 / dpi, cursor.y as f32 / dpi),
                        vec2(rect.right as f32 / dpi, rect.bottom as f32 / dpi),
                        IsZoomed(hwnd) != 0,
                    );
                    if MAX_HOVER.with(|h| h.replace(part == HTMAXBUTTON)) != (part == HTMAXBUTTON) {
                        windows_sys::Win32::Graphics::Gdi::InvalidateRect(
                            hwnd,
                            std::ptr::null(),
                            0,
                        );
                    }
                    return part as isize;
                }
            }
            WM_NCLBUTTONDOWN | WM_NCLBUTTONDBLCLK
                if w as u32 == HTMAXBUTTON
                    || (msg == WM_NCLBUTTONDBLCLK && w as u32 == HTCAPTION) =>
            {
                let op = if IsZoomed(hwnd) != 0 {
                    SC_RESTORE
                } else {
                    SC_MAXIMIZE
                };
                PostMessageW(hwnd, WM_SYSCOMMAND, op as usize, 0);
                return 0;
            }
            WM_NCDESTROY => {
                RemoveWindowSubclass(hwnd, Some(chrome), id);
                HOOK.with(|h| h.set(false));
                WINDOW.with(|w| w.set(std::ptr::null_mut()));
                ROUNDED.with(|r| r.set(false));
                EXIT.with(|e| e.set(false));
            }
            _ => {}
        }
        DefSubclassProc(hwnd, msg, w, l)
    }
}
// Thread enumeration targets our own eframe window even while a preview is open.
unsafe extern "system" fn install_on_window(hwnd: HWND, _: LPARAM) -> i32 {
    let mut title = [0u16; 128];
    let n = unsafe { GetWindowTextW(hwnd, title.as_mut_ptr(), title.len() as i32) };
    if n > 0
        && title[..n as usize].iter().copied().eq(TITLE.encode_utf16())
        && unsafe { SetWindowSubclass(hwnd, Some(chrome), 0x4E57, 0) } != 0
    {
        HOOK.with(|h| h.set(true));
        WINDOW.with(|w| w.set(hwnd));
        let pref = 2i32;
        let ok = unsafe { DwmSetWindowAttribute(hwnd, 33, (&pref as *const i32).cast(), 4) } == 0;
        ROUNDED.with(|r| r.set(ok));
        return 0;
    }
    1
}
pub fn install() {
    unsafe {
        EnumThreadWindows(GetCurrentThreadId(), Some(install_on_window), 0);
    }
}
fn native_key(ui: &mut Ui, c: Colors, rect: Rect, i: usize, zoom: bool) {
    let name = match i {
        0 => "最小化",
        1 if zoom => "还原窗口",
        1 => "最大化",
        _ => "关闭管理窗口，后台继续运行",
    };
    let res = ui.interact(rect, Id::new(("window-controls", i)), Sense::click());
    let p = ui.painter();
    // Keep the native resize / Snap Layout zones. Limit the painted state
    // to an inset tile rather than filling the entire drag bar.
    let pressed = res.is_pointer_button_down_on();
    let over = res.hovered() || (i == 1 && MAX_HOVER.with(Cell::get));
    let t = if motion(ui.ctx()) == 0 {
        if over { 1. } else { 0. }
    } else {
        ui.ctx()
            .animate_bool_with_time(res.id.with("tile"), over, 0.12)
    };
    let pos = rect.center() + vec2(0., if pressed { 1. } else { 0. });
    let tile =
        Rect::from_center_size(rect.center(), vec2(38., 34.)).shrink(if pressed { 1. } else { 0. });
    let accent = if i == 2 { c.bad } else { c.text };
    let tint = if i == 2 { 0.17 } else { 0.095 };
    p.rect_filled(
        tile,
        9,
        c.bg.lerp_to_gamma(accent, if pressed { tint + 0.10 } else { tint * t }),
    );
    if res.has_focus() {
        p.rect_stroke(
            tile,
            9,
            (1., if i == 2 { c.bad } else { c.accent }),
            StrokeKind::Inside,
        );
    }
    let col = c.muted.lerp_to_gamma(c.text, 0.60).lerp_to_gamma(accent, t);
    let line = |x, y, u, v| {
        p.line_segment([pos + vec2(x, y), pos + vec2(u, v)], (1.2, col));
    };
    match i {
        0 => line(-5.5, 0., 5.5, 0.),
        1 if zoom => {
            p.rect_stroke(
                Rect::from_center_size(pos + vec2(-1., 1.), vec2(9., 9.)),
                1,
                (1.15, col),
                StrokeKind::Inside,
            );
            line(-2., -4., -2., -5.);
            line(-2., -5., 5., -5.);
            line(5., -5., 5., 2.);
            line(5., 2., 4., 2.);
        }
        1 => {
            p.rect_stroke(
                Rect::from_center_size(pos, vec2(11., 11.)),
                1,
                (1.2, col),
                StrokeKind::Inside,
            );
        }
        _ => {
            line(-5., -5., 5., 5.);
            line(-5., 5., 5., -5.);
        }
    }
    if res.on_hover_text(name).clicked() {
        ui.ctx().send_viewport_cmd(match i {
            0 => ViewportCommand::Minimized(true),
            1 => ViewportCommand::Maximized(!zoom),
            _ => ViewportCommand::Close,
        });
    }
}
impl App {
    pub fn titlebar(&self, ctx: &Context) {
        DPI.with(|v| v.set(ctx.pixels_per_point()));
        let c = self.c;
        let zoom = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
        TopBottomPanel::top("shell")
            .exact_height(HEIGHT)
            .show_separator_line(false)
            .frame(Frame::new().fill(c.bg))
            .show(ctx, |ui| {
                let (r, _) = ui.allocate_exact_size(ui.available_size(), Sense::hover());
                let mid = r.center().y;
                let edge = r.right() - 3. * KEY;
                let p = ui.painter();
                let x = if self.wizard.is_some() {
                    p.rect_filled(r.with_max_x(setup::rail_width(ctx)), 0, c.nav);
                    p.image(
                        self.logo.id(),
                        Rect::from_center_size(pos2(34., mid), Vec2::splat(36.)),
                        Rect::from_min_max(Pos2::ZERO, pos2(1., 1.)),
                        Color32::WHITE,
                    );
                    60.
                } else {
                    r.left() + 26.
                };
                let brand = p.layout_no_wrap("NekoWatch".into(), font(20.), c.text);
                let brand_w = brand.size().x;
                p.galley(pos2(x, mid - brand.size().y * 0.5), brand, c.text);
                if self.wizard.is_none() {
                    let paused = self.state.paused || !self.cfg.monitor.enabled;
                    let (state, col) = if self.preview {
                        ("历史预览", c.muted)
                    } else if !self.connected {
                        ("未连接", c.bad)
                    } else if paused {
                        ("已暂停", c.warn)
                    } else if self.state.level == 2 {
                        ("检测异常", c.bad)
                    } else if self.state.locked {
                        ("已锁定", c.warn)
                    } else if self.state.level == 1 {
                        ("关注", c.warn)
                    } else {
                        ("监测中", c.ok)
                    };

                    let mut cursor = x + brand_w + 26.;
                    p.circle_filled(pos2(cursor, mid), 3.8, col);
                    cursor += 11.;
                    let state_g = p.layout_no_wrap(state.into(), font(14.), col);
                    let state_w = state_g.size().x;
                    p.galley(pos2(cursor, mid - state_g.size().y * 0.5), state_g, col);
                    cursor += state_w + 22.;

                    let interval = format!("每 {} 秒检测", self.cfg.monitor.interval);
                    let interval_g =
                        p.layout_no_wrap(interval, FontId::proportional(13.5), c.muted);
                    let interval_w = interval_g.size().x;
                    p.galley(
                        pos2(cursor, mid - interval_g.size().y * 0.5),
                        interval_g,
                        c.muted,
                    );
                    cursor += interval_w + 20.;

                    if !self.state.profile_name.is_empty() {
                        let width = edge - cursor - if self.cfg != self.draft { 90. } else { 22. };
                        if width > 90. {
                            let label =
                                format!("{}  ·  {}", self.state.profile_name, self.cfg.clash.group);
                            let mut job = eframe::egui::text::LayoutJob::simple_singleline(
                                label,
                                FontId::proportional(13.),
                                c.muted,
                            );
                            job.wrap = eframe::egui::text::TextWrapping::truncate_at_width(width);
                            let g = p.layout_job(job);
                            p.galley(pos2(cursor, mid - g.size().y / 2.), g, c.muted);
                        }
                    }
                    if self.cfg != self.draft {
                        text(
                            p,
                            edge - 18.,
                            mid,
                            Align2::RIGHT_CENTER,
                            "未保存",
                            13.,
                            c.warn,
                        );
                    }
                }
                if !HOOK.with(Cell::get) {
                    let drag = ui.interact(
                        r.with_max_x(edge),
                        Id::new("fallback-title"),
                        Sense::click_and_drag(),
                    );
                    if drag.double_clicked() {
                        ctx.send_viewport_cmd(ViewportCommand::Maximized(!zoom));
                    } else if drag.drag_started() {
                        ctx.send_viewport_cmd(ViewportCommand::StartDrag);
                    }
                }
                for k in 0..3 {
                    native_key(
                        ui,
                        c,
                        Rect::from_min_size(
                            pos2(edge + KEY * k as f32, r.top()),
                            vec2(KEY, HEIGHT),
                        ),
                        k,
                        zoom,
                    );
                }
            });
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn native_zones() {
        for sz in [vec2(930., 630.), vec2(1250., 830.)] {
            let w = sz.x;
            let h = sz.y;
            for (x, y, z) in [
                (1., 1., HTTOPLEFT),
                (w - 2., 2., HTTOPRIGHT),
                (1., h - 2., HTBOTTOMLEFT),
                (w - 2., h - 2., HTBOTTOMRIGHT),
                (w - 10., 22., HTCLIENT),
                (w - 70., 22., HTMAXBUTTON),
                (w - 110., 22., HTCLIENT),
                (217., 22., HTCAPTION),
                (7., 65., HTCLIENT),
                (202., h - 1., HTBOTTOM),
                (w - 1., 65., HTRIGHT),
                (1., 75., HTLEFT),
                (202., 1., HTTOP),
            ] {
                assert_eq!(hit(pos2(x, y), sz, false), z);
            }
            assert_eq!(hit(pos2(w - 1., 0.), sz, true), HTCLIENT);
        }
    }
}
