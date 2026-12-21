//! All COM objects are owned by the tray thread and released with the popup.
use super::wide;
use anyhow::{Result, ensure};
use std::{
    collections::HashMap,
    ops::Deref,
    ptr::{null, null_mut},
};
use winapi::{
    Interface,
    shared::dxgiformat::DXGI_FORMAT_B8G8R8A8_UNORM,
    um::{
        d2d1::*,
        dcommon::{D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_PIXEL_FORMAT},
        dwrite::*,
        unknwnbase::IUnknown,
    },
};
use windows_sys::Win32::Foundation::HWND;
struct Object<T>(*mut T);
impl<T> Object<T> {
    fn make(f: impl FnOnce(*mut *mut T) -> i32) -> Result<Self> {
        let mut raw = null_mut();
        let hr = f(&mut raw);
        ensure!(hr >= 0 && !raw.is_null(), "绘图资源不可用 {hr:#x}");
        Ok(Self(raw))
    }
}
impl<T> Deref for Object<T> {
    type Target = T;
    fn deref(&self) -> &T {
        unsafe { &*self.0 }
    }
}
impl<T> Drop for Object<T> {
    fn drop(&mut self) {
        unsafe {
            (*self.0.cast::<IUnknown>()).Release();
        }
    }
}
pub type BoxF = [f32; 4];
pub fn inside(r: BoxF, x: f32, y: f32) -> bool {
    x >= r[0] && x < r[0] + r[2] && y >= r[1] && y < r[1] + r[3]
}
fn rect([x, y, w, h]: BoxF) -> D2D1_RECT_F {
    D2D1_RECT_F {
        left: x,
        top: y,
        right: x + w,
        bottom: y + h,
    }
}
fn point(x: f32, y: f32) -> D2D1_POINT_2F {
    D2D1_POINT_2F { x, y }
}
fn ink(c: u32) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: ((c >> 16) & 255) as f32 / 255.,
        g: ((c >> 8) & 255) as f32 / 255.,
        b: (c & 255) as f32 / 255.,
        a: 1.,
    }
}
pub const LEFT: u32 = DWRITE_TEXT_ALIGNMENT_LEADING;
pub const RIGHT: u32 = DWRITE_TEXT_ALIGNMENT_TRAILING;
pub const CENTER: u32 = DWRITE_TEXT_ALIGNMENT_CENTER;
pub struct Canvas {
    factory: Object<ID2D1Factory>,
    marks: Vec<Object<ID2D1Bitmap>>,
    brush: Object<ID2D1SolidColorBrush>,
    target: Object<ID2D1HwndRenderTarget>,
    pub digits: u8,
    fonts: HashMap<(u32, bool, u32, u8), Object<IDWriteTextFormat>>,
    writer: Object<IDWriteFactory>,
}
impl Canvas {
    pub fn new(hwnd: HWND, w: u32, h: u32, scale: f32) -> Result<Self> {
        unsafe {
            let factory = Object::<ID2D1Factory>::make(|ptr| {
                D2D1CreateFactory(
                    D2D1_FACTORY_TYPE_SINGLE_THREADED,
                    &ID2D1Factory::uuidof(),
                    null(),
                    ptr.cast(),
                )
            })?;
            let writer = Object::<IDWriteFactory>::make(|ptr| {
                DWriteCreateFactory(
                    DWRITE_FACTORY_TYPE_SHARED,
                    &IDWriteFactory::uuidof(),
                    ptr.cast(),
                )
            })?;
            let props = D2D1_RENDER_TARGET_PROPERTIES {
                dpiX: 96. * scale,
                dpiY: 96. * scale,
                ..std::mem::zeroed()
            };
            let win = D2D1_HWND_RENDER_TARGET_PROPERTIES {
                hwnd: hwnd.cast(),
                pixelSize: D2D1_SIZE_U {
                    width: w,
                    height: h,
                },
                presentOptions: D2D1_PRESENT_OPTIONS_NONE,
            };
            let target = Object::<ID2D1HwndRenderTarget>::make(|ptr| {
                factory.CreateHwndRenderTarget(&props, &win, ptr)
            })?;
            let brush = Object::<ID2D1SolidColorBrush>::make(|ptr| {
                target.CreateSolidColorBrush(&ink(0), null(), ptr)
            })?;
            // A Direct2D bitmap belongs to its render target. Upload only on creation.
            use clash_node_watch::icon::{SIDE, panel_mark};
            let mut marks = Vec::with_capacity(3);
            for theme in 1..=3 {
                let mut bgra = panel_mark(theme);
                for pixel in bgra.as_chunks_mut::<4>().0 {
                    pixel.swap(0, 2);
                    let alpha = u16::from(pixel[3]);
                    for channel in &mut pixel[..3] {
                        *channel = ((u16::from(*channel) * alpha + 127) / 255) as u8;
                    }
                }
                let bitmap = D2D1_BITMAP_PROPERTIES {
                    pixelFormat: D2D1_PIXEL_FORMAT {
                        format: DXGI_FORMAT_B8G8R8A8_UNORM,
                        alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                    },
                    dpiX: 96.,
                    dpiY: 96.,
                };
                let mark = Object::make(|ptr| {
                    target.CreateBitmap(
                        D2D1_SIZE_U {
                            width: SIDE,
                            height: SIDE,
                        },
                        bgra.as_ptr().cast(),
                        SIDE * 4,
                        &bitmap,
                        ptr,
                    )
                })?;
                marks.push(mark);
            }
            Ok(Self {
                factory,
                marks,
                brush,
                target,
                digits: 0,
                fonts: HashMap::new(),
                writer,
            })
        }
    }
    pub fn begin(&self, c: u32) {
        unsafe {
            self.target.BeginDraw();
            self.target.Clear(&ink(c));
        }
    }
    // Each continuous run closes on the baseline. Missing and failed
    // samples must leave holes in both the trace and its translucent fill.
    pub fn shade_trace(
        &self,
        runs: &[Vec<(f32, f32)>],
        top: f32,
        bottom: f32,
        color: u32,
    ) -> Result<()> {
        unsafe {
            let path =
                Object::<ID2D1PathGeometry>::make(|ptr| self.factory.CreatePathGeometry(ptr))?;
            let sink = Object::<ID2D1GeometrySink>::make(|ptr| path.Open(ptr))?;
            for line in runs.iter().filter(|line| line.len() >= 2) {
                sink.BeginFigure(point(line[0].0, line[0].1), D2D1_FIGURE_BEGIN_FILLED);
                for &p in &line[1..] {
                    sink.AddLine(point(p.0, p.1));
                }
                sink.AddLine(point(line[line.len() - 1].0, bottom));
                sink.AddLine(point(line[0].0, bottom));
                sink.EndFigure(D2D1_FIGURE_END_CLOSED);
            }
            ensure!(sink.Close() >= 0, "绘制趋势区域失败");
            let stops = [(0., 0.22), (1., 0.)].map(|(position, a)| D2D1_GRADIENT_STOP {
                position,
                color: D2D1_COLOR_F { a, ..ink(color) },
            });
            let stop_list = Object::<ID2D1GradientStopCollection>::make(|p| {
                self.target.CreateGradientStopCollection(
                    stops.as_ptr(),
                    2,
                    D2D1_GAMMA_2_2,
                    D2D1_EXTEND_MODE_CLAMP,
                    p,
                )
            })?;
            let props = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                startPoint: point(0., top),
                endPoint: point(0., bottom),
            };
            let brush = Object::<ID2D1LinearGradientBrush>::make(|p| {
                self.target
                    .CreateLinearGradientBrush(&props, null(), stop_list.0, p)
            })?;
            self.target
                .FillGeometry(path.0.cast(), brush.0.cast(), null_mut());
        }
        Ok(())
    }
    pub fn wash(&self, r: BoxF, color: u32, opacity: f32) {
        // Restore the shared brush before drawing the next element.
        unsafe {
            self.brush.SetOpacity(opacity.clamp(0., 1.));
        }
        self.fill(r, 9., color);
        unsafe {
            self.brush.SetOpacity(1.);
        }
    }
    pub fn finish(&self) -> bool {
        unsafe { self.target.EndDraw(null_mut(), null_mut()) >= 0 }
    }
    pub fn logo(&self, r: BoxF, theme: u8) {
        unsafe {
            self.target.DrawBitmap(
                self.marks[usize::from(theme.clamp(1, 3)) - 1].0,
                &rect(r),
                1.,
                D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                null(),
            );
        }
    }
    fn brush(&self, c: u32) -> *mut ID2D1Brush {
        unsafe {
            self.brush.SetColor(&ink(c));
        }
        self.brush.0.cast()
    }
    pub fn line(&self, a: (f32, f32), b: (f32, f32), w: f32, c: u32) {
        unsafe {
            self.target.DrawLine(
                point(a.0, a.1),
                point(b.0, b.1),
                self.brush(c),
                w,
                null_mut(),
            )
        }
    }
    pub fn circle(&self, x: f32, y: f32, r: f32, c: u32) {
        unsafe {
            self.target.FillEllipse(
                &D2D1_ELLIPSE {
                    point: point(x, y),
                    radiusX: r,
                    radiusY: r,
                },
                self.brush(c),
            )
        }
    }
    pub fn fill(&self, r: BoxF, radius: f32, c: u32) {
        unsafe {
            self.target.FillRoundedRectangle(
                &D2D1_ROUNDED_RECT {
                    rect: rect(r),
                    radiusX: radius,
                    radiusY: radius,
                },
                self.brush(c),
            )
        }
    }
    pub fn outline(&self, r: BoxF, radius: f32, width: f32, color: u32) {
        unsafe {
            self.target.DrawRoundedRectangle(
                &D2D1_ROUNDED_RECT {
                    rect: rect(r),
                    radiusX: radius,
                    radiusY: radius,
                },
                self.brush(color),
                width,
                null_mut(),
            );
        }
    }
    fn text_format(
        &mut self,
        s: &str,
        size: u32,
        bold: bool,
        align: u32,
    ) -> Option<*mut IDWriteTextFormat> {
        let face = if bold && size >= 20 && s.starts_with(|c: char| c.is_ascii_digit()) {
            self.digits.min(2) + 1
        } else {
            0
        };
        let key = (size, bold, align, face);
        if let std::collections::hash_map::Entry::Vacant(e) = self.fonts.entry(key) {
            unsafe {
                let Ok(format) = Object::<IDWriteTextFormat>::make(|ptr| {
                    self.writer.CreateTextFormat(
                        wide(match face {
                            1 => "Georgia",
                            2 => "Segoe UI",
                            3 => "Consolas",
                            _ => "Microsoft YaHei UI",
                        })
                        .as_ptr(),
                        null_mut(),
                        if bold {
                            DWRITE_FONT_WEIGHT_BOLD
                        } else {
                            DWRITE_FONT_WEIGHT_NORMAL
                        },
                        DWRITE_FONT_STYLE_NORMAL,
                        DWRITE_FONT_STRETCH_NORMAL,
                        size as f32,
                        wide("zh-cn").as_ptr(),
                        ptr,
                    )
                }) else {
                    return None;
                };
                format.SetTextAlignment(align);
                format.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
                format.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
                e.insert(format);
            }
        }
        Some(self.fonts[&key].0)
    }
    pub fn measure_width(&mut self, s: &str, size: u32, bold: bool) -> f32 {
        if s.is_empty() {
            return 0.;
        }
        let Some(fmt) = self.text_format(s, size, bold, LEFT) else {
            return s.len() as f32 * size as f32 * 0.58;
        };
        let text = wide(s);
        unsafe {
            let Ok(layout) = Object::<IDWriteTextLayout>::make(|ptr| {
                self.writer.CreateTextLayout(
                    text.as_ptr(),
                    (text.len() - 1) as u32,
                    fmt,
                    400.,
                    200.,
                    ptr,
                )
            }) else {
                return s.len() as f32 * size as f32 * 0.58;
            };
            let mut metrics: DWRITE_TEXT_METRICS = std::mem::zeroed();
            if layout.GetMetrics(&mut metrics) >= 0 {
                metrics.widthIncludingTrailingWhitespace
            } else {
                s.len() as f32 * size as f32 * 0.58
            }
        }
    }
    pub fn text(&mut self, r: BoxF, s: &str, size: u32, bold: bool, align: u32, c: u32) {
        if s.is_empty() {
            return;
        }
        let Some(fmt) = self.text_format(s, size, bold, align) else {
            return;
        };
        let text = wide(s);
        unsafe {
            self.target.DrawText(
                text.as_ptr(),
                (text.len() - 1) as u32,
                fmt,
                &rect(r),
                self.brush(c),
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
                0,
            );
        }
    }
}
