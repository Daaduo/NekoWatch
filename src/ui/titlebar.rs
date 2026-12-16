use super::*;
use std::cell::Cell;
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
    Graphics::Gdi::ScreenToClient,
    System::Threading::GetCurrentThreadId,
    UI::{
        Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
        WindowsAndMessaging::*,
    },
};

const OPEN_PAGE: u32 = WM_APP + 129;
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
const HEIGHT: f32 = 44.;
const KEY: f32 = 46.;
thread_local! {
    static PAGE:Cell<Option<usize>>=const{Cell::new(None)};
    static DPI:Cell<f32>=const{Cell::new(1.)};
    static HOOK:Cell<bool>=const{Cell::new(false)};
    static MAX_HOVER:Cell<bool>=const{Cell::new(false)};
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
    let pos = rect.center();
    let over = res.hovered() || res.has_focus() || (i == 1 && MAX_HOVER.with(Cell::get));
    if over {
        p.rect_filled(
            rect,
            0,
            if i == 2 {
                rgb(0xcf3448)
            } else {
                c.nav.lerp_to_gamma(c.text, 0.11)
            },
        );
    }
    let col = if over && i == 2 {
        Color32::WHITE
    } else {
        c.text
    };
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
            .frame(Frame::new().fill(c.bg))
            .show(ctx, |ui| {
                let (r, _) = ui.allocate_exact_size(ui.available_size(), Sense::hover());
                let mid = r.center().y;
                let edge = r.right() - 3. * KEY;
                let p = ui.painter();
                let logo = pos2(32., mid);
                p.image(
                    self.logo.id(),
                    Rect::from_center_size(logo, Vec2::splat(32.)),
                    Rect::from_min_max(Pos2::ZERO, pos2(1., 1.)),
                    Color32::WHITE,
                );
                label_at(
                    p,
                    pos2(55., mid),
                    Align2::LEFT_CENTER,
                    "NekoWatch",
                    16.5,
                    c.text,
                );
                p.vline(171., (mid - 8.)..=(mid + 8.), (1., c.border));
                if self.wizard.is_some() {
                    text(p, 190., mid, Align2::LEFT_CENTER, "初始配置", 13.5, c.text);
                } else {
                    text(p, 190., mid, Align2::LEFT_CENTER, "节点选择", 13.5, c.text);
                    if (self.connected || self.preview) && !self.state.current.is_empty() {
                        p.circle_filled(pos2(264., mid), 3.6, c.blue);
                        clipped(
                            p,
                            Rect::from_min_size(pos2(275., mid - 11.), vec2(145., 22.)),
                            &self.state.current,
                            c.text,
                        );
                    }
                    if self.cfg != self.draft && !matches!(self.page, 1 | 4 | 5) {
                        p.circle_filled(pos2(432., mid), 3.4, c.warn);
                        text(p, 442., mid, Align2::LEFT_CENTER, "未保存", 12., c.warn);
                    }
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

                    let (conn, tc) = if self.preview {
                        ("历史预览", c.muted)
                    } else if self.connected {
                        ("后台已连接", c.ok)
                    } else {
                        ("后台未连接", c.bad)
                    };
                    let status = if self.connected && !paused && self.state.due > 0 {
                        let t = self.state.due - now();
                        if t <= 0 {
                            format!("{state}    检测中…")
                        } else {
                            format!(
                                "{state}    {t} 秒后{}",
                                if self.state.next_check.is_empty() {
                                    "检测"
                                } else {
                                    "复核"
                                }
                            )
                        }
                    } else if self.preview || !self.connected {
                        String::new()
                    } else {
                        state.to_owned()
                    };
                    text(
                        p,
                        edge - 129.,
                        mid,
                        Align2::RIGHT_CENTER,
                        status,
                        13.,
                        if col == c.ok { c.muted } else { col },
                    );
                    p.circle_filled(pos2(edge - 103., mid), 3.4, tc);
                    text(p, edge - 22., mid, Align2::RIGHT_CENTER, conn, 13., tc);
                }
                p.vline(edge, (mid - 8.)..=(mid + 8.), (1., c.border));
                p.hline(r.x_range(), r.bottom() - 0.5, (1., c.border));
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
