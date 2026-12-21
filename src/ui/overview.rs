use super::*;
use chrono::{Local, NaiveDate, TimeZone};
use data::{rate, stats};
use egui_plot::{
    HLine, Line, LineStyle, MarkerShape, Plot, PlotBounds, PlotGeometry, PlotItem, PlotItemBase,
    PlotTransform, Points,
};

// Monotone cubic interpolation in screen space. Keep each measurement and flatten
// tangents at extrema so an interpolated segment can never invent a threshold crossing.
pub(super) fn smooth_path(points: &[Pos2]) -> Vec<Pos2> {
    let mut path = Vec::with_capacity(points.len());
    let slope = |a: Pos2, b: Pos2| {
        if b.x > a.x {
            (b.y - a.y) / (b.x - a.x)
        } else {
            0.
        }
    };
    let tangent = |i: usize| {
        if i == 0 {
            return slope(points[0], points[1]);
        }
        if i + 1 == points.len() {
            return slope(points[i - 1], points[i]);
        }
        let l = slope(points[i - 1], points[i]);
        let r = slope(points[i], points[i + 1]);
        if l * r <= 0. {
            0.
        } else {
            2. * l * r / (l + r)
        }
    };
    for (i, pair) in points.windows(2).enumerate() {
        let (a, b) = (pair[0], pair[1]);
        path.push(a);
        let dx = b.x - a.x;
        if dx < 3. {
            continue;
        }
        let steps = (dx.ceil() as usize).min(24);
        let (m0, m1) = (dx * tangent(i), dx * tangent(i + 1));
        for j in 1..steps {
            let t = j as f32 / steps as f32;
            let y =
                a.y + (b.y - a.y) * t * t * (3. - 2. * t) + t * (1. - t) * ((1. - t) * m0 - t * m1);
            path.push(pos2(a.x + dx * t, y.clamp(a.y.min(b.y), a.y.max(b.y))));
        }
    }
    path.extend(points.last().copied());
    path
}

pub(super) fn wash(curve: &[Pos2], baseline: f32, height: f32, color: Color32) -> Shape {
    let mut mesh = Mesh::default();
    for &point in curve {
        let i = mesh.vertices.len() as u32;
        mesh.colored_vertex(
            point,
            color.gamma_multiply(((baseline - point.y) / height.max(1.)).clamp(0., 1.)),
        );
        mesh.colored_vertex(pos2(point.x, baseline), Color32::TRANSPARENT);
        if i > 0 {
            mesh.add_triangle(i - 2, i - 1, i);
            mesh.add_triangle(i, i - 1, i + 1);
        }
    }
    Shape::mesh(mesh)
}

// Let egui_plot manage bounds, zoom and panning from the original series.
struct Trend {
    line: Line<'static>,
    stroke: Stroke,
    shaded: bool,
}
impl PlotItem for Trend {
    fn shapes(&self, _: &Ui, tr: &PlotTransform, shapes: &mut Vec<Shape>) {
        let PlotGeometry::Points(points) = self.geometry() else {
            return;
        };
        let range = tr.bounds().range_x();
        let lo = points
            .partition_point(|p| p.x < *range.start())
            .saturating_sub(2);
        let hi = (points.partition_point(|p| p.x <= *range.end()) + 2).min(points.len());
        let visible: Vec<_> = points[lo..hi]
            .iter()
            .map(|p| tr.position_from_point(p))
            .collect();
        let path = smooth_path(&visible);
        if path.len() < 2 {
            return;
        }
        if self.shaded {
            shapes.push(wash(
                &path,
                tr.position_from_point_y(0.),
                tr.frame().height(),
                self.stroke.color.gamma_multiply(0.32),
            ));
        }
        shapes.push(Shape::line(path, self.stroke));
    }
    fn initialize(&mut self, range: std::ops::RangeInclusive<f64>) {
        self.line.initialize(range);
    }
    fn color(&self) -> Color32 {
        self.stroke.color
    }
    fn geometry(&self) -> PlotGeometry<'_> {
        self.line.geometry()
    }
    fn bounds(&self) -> PlotBounds {
        self.line.bounds()
    }
    fn base(&self) -> &PlotItemBase {
        self.line.base()
    }
    fn base_mut(&mut self) -> &mut PlotItemBase {
        self.line.base_mut()
    }
}

pub fn latency(r: &Record, n: &str) -> String {
    match r.values.get(n) {
        None => "—".into(),
        Some(0) => r.errors.get(n).cloned().unwrap_or_else(|| "异常".into()),
        Some(x) => format!("{x} ms"),
    }
}
pub fn readable(x: u32) -> String {
    if x == 0 {
        "—".to_string()
    } else {
        x.to_string()
    }
}
fn ms_format(x: f64) -> String {
    format!("{x:.0}")
}
fn compact_plot(lines: &[[f64; 2]], size: usize) -> Vec<[f64; 2]> {
    if lines.len() <= size {
        return lines.to_owned();
    }
    let mut result = vec![];
    for group in lines.chunks(lines.len().div_ceil(size / 2)) {
        let min = group.iter().min_by(|a, b| a[1].total_cmp(&b[1])).unwrap();
        let max = group.iter().max_by(|a, b| a[1].total_cmp(&b[1])).unwrap();
        if min[0] <= max[0] {
            result.push(*min);
            result.push(*max);
        } else {
            result.push(*max);
            result.push(*min);
        }
    }
    result
}
// A sliding time range changes the x origin every frame. Reuse the points
// and summaries until its samples change. New query results reset this cache.
#[derive(Default)]
pub(super) struct SeriesCache(std::cell::RefCell<std::collections::HashMap<String, Arc<Series>>>);
#[derive(Default)]
struct Block {
    from: i64,
    to: i64,
    peak: Option<u32>,
    count: usize,
    failed: usize,
    over: usize,
}
impl Block {
    fn class(&self) -> usize {
        if self.failed > 0 {
            3
        } else if self.over > 0 {
            2
        } else if self.peak.is_some_and(|v| v <= 250) {
            0
        } else if self.peak.is_some() {
            1
        } else {
            4
        }
    }
}
fn blocks(rows: &[Record], node: &str) -> Vec<Block> {
    let count = rows.iter().filter(|r| r.regular()).count();
    if count == 0 {
        return vec![];
    }
    let n = count.min(120);
    let mut blocks = Vec::with_capacity(n);
    for (i, r) in rows.iter().filter(|r| r.regular()).enumerate() {
        if i * n / count == blocks.len() {
            blocks.push(Block {
                from: r.at,
                ..Default::default()
            });
        }
        let block = blocks.last_mut().unwrap();
        block.to = r.at;
        if let Some(&ms) = r.values.get(node) {
            block.count += 1;
            if ms == 0 {
                block.failed += 1;
            } else {
                block.over += usize::from(ms > r.limit);
                block.peak = Some(ms.max(block.peak.unwrap_or_default()));
            }
        }
    }
    blocks
}
pub(super) struct Series {
    blocks: Vec<Block>,
    last: Option<(u32, u32)>,
    rounds: usize,
    key: (usize, i64, i64),
    pub stats: data::Stats,
    parts: Vec<Vec<[f64; 2]>>,
    failures: Vec<i64>,
}
impl SeriesCache {
    pub fn get(&self, rows: &[Record], node: &str) -> Arc<Series> {
        let key = (
            rows.len(),
            rows.first().map_or(0, |r| r.at),
            rows.last().map_or(0, |r| r.at),
        );
        if let Some(v) = self.0.borrow().get(node)
            && v.key == key
        {
            return v.clone();
        }
        let mut parts = Vec::new();
        let mut failures = Vec::new();
        let mut part = Vec::new();
        let mut prev = 0;
        let mut flush = |part: &mut Vec<[f64; 2]>| {
            if !part.is_empty() {
                parts.push(compact_plot(part, 1800));
                part.clear();
            }
        };
        for r in rows.iter().filter(|r| r.regular()) {
            let v = r.values.get(node).copied();
            if r.elapsed_since(prev).is_none() || v.unwrap_or(0) == 0 {
                flush(&mut part);
            }
            match v {
                Some(0) => failures.push(r.at),
                Some(y) => part.push([r.at as f64, y as f64]),
                None => {}
            }
            prev = r.at;
        }
        flush(&mut part);
        let v = Arc::new(Series {
            key,
            stats: stats(rows, node),
            blocks: blocks(rows, node),
            last: rows
                .iter()
                .rev()
                .find(|r| r.regular())
                .and_then(|r| r.values.get(node).map(|&v| (v, r.limit))),
            rounds: rows.iter().filter(|r| r.regular()).count(),
            parts,
            failures,
        });
        self.0.borrow_mut().insert(node.to_owned(), v.clone());
        v
    }
}
fn ranges(ui: &mut Ui, c: Colors, period: &mut usize, custom: bool) -> bool {
    let mut changed = false;
    segment_bar(ui, c, |ui| {
        for (i, (label, _)) in RANGES.iter().enumerate() {
            if segment(ui, c, label, *period == i && !custom) {
                *period = i;
                changed = true;
            }
        }
    });
    changed
}
impl App {
    pub fn visible(&self) -> &[Record] {
        let (a, b) = self.window();
        let rows = &self.history;
        let l = rows.partition_point(|r| r.at < a);
        let h = rows.partition_point(|r| r.at <= b);
        &rows[l.min(h)..h]
    }
    pub fn chart(&mut self, ui: &mut Ui, detail: bool, footer: f32) {
        let c = self.c;
        let multi = detail || self.compare;
        let current = self.observed().to_owned();
        let tight = self.dense || ui.ctx().screen_rect().height() < 735.;
        let narrow = ui.available_width() < 786. || self.focus.is_some();
        let active = self.state.current.clone();
        let palette: Vec<_> = self.cfg.names().cloned().collect();
        let dark = self.dark;
        let line_color = |n: &str| {
            if !multi || n == active {
                c.blue
            } else {
                let idx = palette
                    .iter()
                    .filter(|v| **v != active)
                    .position(|v| v == n)
                    .unwrap_or(0);
                [
                    c.ok,
                    if dark { rgb(0x91b8ff) } else { rgb(0x46658a) },
                    c.warn,
                    c.muted,
                ][idx % 4]
            }
        };
        let names = if multi {
            self.cfg.names().cloned().collect::<Vec<_>>()
        } else {
            vec![current.clone()]
        };
        (if detail || self.tray_options.layout == 0 {
            Frame::new()
        } else {
            c.card()
        })
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = if tight { 5. } else { 9. };
            ui.horizontal(|ui| {
                title(
                    ui,
                    if multi {
                        "延迟对比"
                    } else {
                        "延迟趋势"
                    },
                );
                if !detail {
                    if chip(ui, c, if multi { "单线" } else { "对比" }, multi) {
                        self.compare = !self.compare;
                        self.reset_plot = true;
                        self.hidden.clear();
                    }
                    if self.focus.is_some() {
                        let w = (ui.available_width() - 215.).clamp(48., 190.);
                        ui.add_sized(
                            [w, 26.],
                            Label::new(RichText::new(format!("查看 · {current}")).color(c.accent))
                                .truncate(),
                        )
                        .on_hover_text(&current);
                        if chip(ui, c, "跟随当前", false) {
                            self.focus = None;
                            self.reset_plot = true;
                        }
                    } else if !narrow {
                        small(ui, c, format!("阈值 {} ms", self.cfg.monitor.max_latency));
                    }
                } else {
                    small(ui, c, "点击图例筛选节点");
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if detail {
                        if chip(ui, c, "全部对比", false) {
                            self.hidden.clear();
                            self.reset_plot = true;
                        }
                        if chip(ui, c, "重置视图", false) {
                            self.reset_plot = true;
                            self.hidden.clear();
                        }
                    } else if self.focus.is_none() && self.tray_options.layout == 0 {
                        let old = self.range;
                        ui.menu_button(
                            if self.range > 2 {
                                RANGES[self.range].0
                            } else {
                                "…"
                            },
                            |ui| {
                                for (i, (label, _)) in RANGES.iter().enumerate().skip(3) {
                                    if ui.selectable_value(&mut self.range, i, *label).clicked() {
                                        ui.close();
                                    }
                                }
                                if ui.button("重置视图").clicked() {
                                    self.reset_plot = true;
                                    self.hidden.clear();
                                    ui.close();
                                }
                                if ui.button(self.cfg.strategy.mode.title()).clicked() {
                                    self.screen(4);
                                    ui.close();
                                }
                            },
                        );
                        for (i, (label, _)) in RANGES[..3].iter().enumerate().rev() {
                            let active = self.range == i;
                            let tab = ui.add(
                                Button::new(RichText::new(*label).size(13.).color(if active {
                                    c.accent
                                } else {
                                    c.muted
                                }))
                                .frame(false)
                                .min_size(vec2(59., 30.)),
                            );
                            if active {
                                ui.painter().hline(
                                    tab.rect.shrink(8.).x_range(),
                                    tab.rect.bottom(),
                                    (1.5, c.accent),
                                );
                            }
                            if tab.clicked() {
                                self.range = i;
                            }
                        }
                        if old != self.range {
                            self.custom = None;
                            self.span();
                        }
                    } else if narrow {
                        let old = self.range;
                        ComboBox::from_id_salt("period")
                            .width(84.)
                            .selected_text(RANGES[old].0)
                            .show_ui(ui, |ui| {
                                for (idx, (label, _)) in RANGES.iter().enumerate() {
                                    ui.selectable_value(&mut self.range, idx, *label);
                                }
                            });
                        if old != self.range {
                            self.custom = None;
                            self.span();
                        }
                    } else if ranges(ui, c, &mut self.range, false) {
                        self.custom = None;
                        self.span();
                    }
                });
            });
            if multi {
                let mut toggle = None;
                let last = self
                    .visible()
                    .iter()
                    .rev()
                    .find(|r| r.regular())
                    .map(|r| &r.values);
                ui.horizontal_wrapped(|ui| {
                    for n in &names {
                        let on = !self.hidden.contains(n);
                        let resp = ui
                            .horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 5.;
                                dot(ui, if on { line_color(n) } else { c.border });
                                ui.add(
                                    Label::new(RichText::new(n).size(13.).color(if on {
                                        c.text
                                    } else {
                                        c.muted
                                    }))
                                    .sense(Sense::hover()),
                                );
                                if on && let Some(&value) = last.and_then(|values| values.get(n)) {
                                    let label = if value == 0 {
                                        "失败".to_owned()
                                    } else {
                                        format!("{value} ms")
                                    };
                                    ui.label(RichText::new(label).size(12.).color(if value == 0 {
                                        c.bad
                                    } else {
                                        line_color(n)
                                    }));
                                }
                            })
                            .response;
                        let resp = ui.interact(
                            resp.rect,
                            ui.make_persistent_id(("legend", n)),
                            Sense::click(),
                        );
                        if resp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                            toggle = Some(n);
                        }
                    }
                });
                if let Some(n) = toggle
                    && !self.hidden.remove(n)
                {
                    self.hidden.insert(n.clone());
                }
            }
            let (a, b) = self.window();
            let x = |t: i64| (t - a) as f64;
            let height = if detail {
                (ui.ctx().screen_rect().height() * 0.205).clamp(125., 212.)
            } else if self.tray_options.layout == 0 {
                let summary = if multi {
                    ui.spacing().interact_size.y + ui.spacing().item_spacing.y
                } else {
                    0.
                };
                (ui.available_height() - footer - summary - 2.).max(96.)
            } else {
                (ui.ctx().screen_rect().height() - 545.).clamp(178., 380.)
            };
            let reset = std::mem::take(&mut self.reset_plot);
            let rows = self.visible();
            if rows.iter().all(|r| !r.regular())
                || multi
                    && self.hidden.len() >= names.len()
                    && names.iter().all(|n| self.hidden.contains(n))
            {
                ui.allocate_ui_with_layout(
                    vec2(ui.available_width(), height),
                    Layout::centered_and_justified(Direction::LeftToRight),
                    |ui| {
                        small(
                            ui,
                            c,
                            if rows.iter().all(|r| !r.regular()) {
                                "这段时间没有测速记录，试试其他时间范围"
                            } else {
                                "点击图例重新显示节点"
                            },
                        );
                    },
                );
                return;
            }
            let threshold = f64::from(self.cfg.monitor.max_latency);
            let mut plot = Plot::new(("delay", detail, multi, self.range, self.custom, &current))
                .height(height)
                .set_margin_fraction(vec2(0.02, 0.065))
                .show_background(false)
                .allow_scroll(false)
                .allow_zoom([true, false])
                .allow_drag([true, false])
                .show_grid([false, true])
                .grid_spacing(8.0..=3600.0)
                .show_x(false)
                .show_y(false)
                .include_y(0.)
                .include_y(threshold * 1.08)
                .include_x(0.)
                .include_x(x(b))
                .y_grid_spacer(move |grid| {
                    let (low, high) = grid.bounds;
                    let min = (high - low)
                        / if !multi {
                            3.
                        } else if height < 185. {
                            4.
                        } else {
                            5.
                        };
                    let step = [
                        5., 10., 20., 25., 50., 75., 100., 150., 200., 250., 300., 400., 500.,
                        750., 1000., 1500., 2000., 3000., 4000., 5000., 7500., 10000.,
                    ]
                    .into_iter()
                    .find(|v| *v >= min)
                    .unwrap_or(min.max(1.));
                    let start = (low / step).ceil() * step;
                    (0..8)
                        .map(|k| start + step * k as f64)
                        .filter(|&v| v >= 0. && v <= high)
                        .map(|value| egui_plot::GridMark {
                            value,
                            step_size: step,
                        })
                        .collect()
                })
                .x_grid_spacer(move |grid| {
                    let (lo, hi) = grid.bounds;
                    let step = [
                        1., 2., 5., 10., 15., 30., 60., 120., 180., 300., 600., 900., 1800., 3600.,
                        7200., 10800., 21600., 43200., 86400., 172800., 432000., 604800.,
                    ]
                    .into_iter()
                    .find(|&s| s >= (hi - lo) / 8.)
                    .unwrap_or(((hi - lo) / 6.).max(1.));
                    let offset = Local::now().offset().local_minus_utc() as f64 + a as f64;
                    let start = ((lo + offset) / step).ceil() * step - offset;
                    (0..12)
                        .map(|i| start + i as f64 * step)
                        .filter(|&v| v <= hi && v >= 0. && v <= (b - a) as f64)
                        .map(|value| egui_plot::GridMark {
                            value,
                            step_size: step,
                        })
                        .collect()
                })
                .x_axis_formatter(move |mark, range| {
                    dt(
                        a + mark.value.round() as i64,
                        if range.end() - range.start() < 240. {
                            "%H:%M:%S"
                        } else if b - a > 172800 {
                            "%m/%d"
                        } else if b - a > 86400 {
                            "%m/%d %H:%M"
                        } else {
                            "%H:%M"
                        },
                    )
                })
                .y_axis_formatter(|mark, _| ms_format(mark.value))
                .label_formatter(|_, _| String::new());
            if reset {
                plot = plot.reset();
            }
            let previous_text = ui.visuals().override_text_color;
            let previous_font = TextStyle::Body.resolve(ui.style());
            ui.visuals_mut().override_text_color = Some(c.muted);
            ui.style_mut()
                .text_styles
                .insert(TextStyle::Body, FontId::proportional(12.));

            let full = motion(ui.ctx()) == 2;
            let transition = reveal(
                ui.ctx(),
                "plot",
                (&current, detail, multi, self.range, self.custom, self.dark),
                0.65,
            );
            let pulse = reveal(ui.ctx(), "plot-end", rows.last().map(|r| r.at), 0.58);
            let result = plot.show(ui, |p| {
                p.hline(
                    HLine::new("阈值", threshold)
                        .style(LineStyle::Dashed { length: 4. })
                        .color(c.warn.gamma_multiply(0.46))
                        .allow_hover(false),
                );
                if detail
                    && let Some(ts) = self.matrix_hover_at
                    && ts >= a
                    && ts <= b
                {
                    p.vline(
                        egui_plot::VLine::new("时间游标", x(ts))
                            .style(LineStyle::Dashed { length: 3. })
                            .color(c.accent.gamma_multiply(0.6))
                            .allow_hover(false),
                    );
                }
                for n in &names {
                    if multi && self.hidden.contains(n) {
                        continue;
                    }
                    let col = line_color(n);
                    let series = self.series.get(rows, n);
                    for (idx, part) in series.parts.iter().enumerate() {
                        let name = format!("{n}-{idx}");
                        let pts = part
                            .iter()
                            .map(|&[t, v]| [t - a as f64, v])
                            .collect::<Vec<_>>();
                        if part.len() == 1 {
                            p.points(
                                Points::new(name, pts)
                                    .color(col)
                                    .radius(2.5_f32)
                                    .allow_hover(false),
                            );
                        } else {
                            let primary = !multi || n == &self.state.current;
                            let stroke = Stroke::new(
                                if primary { 2.25 } else { 1.5_f32 },
                                c.surface.lerp_to_gamma(
                                    col,
                                    (0.35 + transition * 0.65) * if primary { 1. } else { 0.80 },
                                ),
                            );
                            p.add(Trend {
                                line: Line::new(name, pts).allow_hover(false),
                                stroke,
                                shaded: !multi,
                            });
                        }
                    }
                    if !series.failures.is_empty() {
                        let failures = series
                            .failures
                            .iter()
                            .map(|&t| [x(t), 0.0])
                            .collect::<Vec<_>>();
                        p.points(
                            Points::new(format!("{n} 异常"), failures)
                                .shape(MarkerShape::Cross)
                                .radius(4.5_f32)
                                .color(c.bad)
                                .allow_hover(false),
                        );
                    }
                }
                if self.capture || !p.response().hovered() {
                    return None;
                }
                let pt = p.pointer_coordinate()?;
                let time = a.saturating_add(pt.x.round() as i64);
                let i = rows.partition_point(|r| r.at < time);
                let snap = rows[i.saturating_sub(4)..(i + 4).min(rows.len())]
                    .iter()
                    .filter(|r| r.regular())
                    .min_by_key(|r| r.at.abs_diff(time))?;
                if time.abs_diff(snap.at) > snap.interval / 2 + 5 {
                    return None;
                }
                Some(snap)
            });
            ui.visuals_mut().override_text_color = previous_text;
            ui.style_mut()
                .text_styles
                .insert(TextStyle::Body, previous_font);
            if full && transition < 1. && !result.response.hovered() {
                let frame = *result.transform.frame();
                let mut curtain = frame;
                curtain.min.x += transition * frame.width();
                ui.painter().rect_filled(
                    curtain,
                    0,
                    c.surface.gamma_multiply(0.88 * (1. - transition)),
                );
            }
            let thresh_tr = &result.transform;
            let thresh_mask = thresh_tr.frame().intersect(ui.clip_rect());
            let thresh_y = thresh_tr.position_from_point_y(threshold);
            if thresh_y >= thresh_mask.top() + 14. && thresh_y <= thresh_mask.bottom() - 8. {
                let tp = ui.painter().with_clip_rect(thresh_mask);
                let label = format!("阈值 {} ms", self.cfg.monitor.max_latency);
                let galley = tp.layout_no_wrap(
                    label,
                    FontId::proportional(11.5),
                    c.warn.gamma_multiply(0.92),
                );
                let sz = galley.size();
                let pos = pos2(thresh_mask.right() - 8. - sz.x, thresh_y - 9. - sz.y * 0.5);
                let pad = Rect::from_min_size(pos, sz).expand2(vec2(5., 2.));
                tp.rect_filled(pad, 4, c.bg.gamma_multiply(0.9));
                tp.galley(pos, galley, c.warn.gamma_multiply(0.92));
            }
            if !multi {
                let tr = &result.transform;
                let mask = tr.frame().intersect(ui.clip_rect());
                if let Some(r) = rows.iter().rev().find(|r| r.regular())
                    && let Some(&v) = r.values.get(&current)
                    && v > 0
                {
                    let pos = pos2(
                        tr.position_from_point_x(x(r.at)),
                        tr.position_from_point_y(v.into()),
                    );
                    let p = ui.painter().with_clip_rect(mask);
                    let color = if v > r.limit { c.warn } else { c.accent };

                    if full && pulse < 1. {
                        p.circle_filled(
                            pos,
                            6. + pulse * 12.,
                            color.gamma_multiply(0.4 * (1. - pulse)),
                        );
                    }
                    p.circle_filled(pos, 8., color.gamma_multiply(0.14));
                    p.circle_filled(pos, 5., c.bg);
                    p.circle_filled(pos, 3.5, color);
                }
            }
            if multi {
                let tr = &result.transform;
                let mask = tr.frame().intersect(ui.clip_rect());
                let p = ui.painter().with_clip_rect(mask);
                for n in names.iter().filter(|n| !self.hidden.contains(*n)) {
                    if let Some(row) = rows.iter().rev().find(|r| r.regular())
                        && let Some(&ms) = row.values.get(n)
                        && ms > 0
                    {
                        let pos = pos2(
                            tr.position_from_point_x(x(row.at)),
                            tr.position_from_point_y(ms as f64),
                        );
                        if !mask.contains(pos) {
                            continue;
                        }
                        let col = line_color(n);
                        p.circle_filled(pos, 3., col);
                        p.circle_stroke(pos, 3.4, (1., c.surface));
                    }
                }
            }
            let chart_hover = result.inner.map(|r| r.at);
            if let Some(r) = result.inner {
                let tr = &result.transform;
                let p = ui
                    .painter()
                    .with_clip_rect(tr.frame().intersect(ui.clip_rect()));
                for n in names.iter().filter(|n| !multi || !self.hidden.contains(*n)) {
                    if let Some(&v) = r.values.get(n)
                        && v > 0
                    {
                        let pos = pos2(
                            tr.position_from_point_x(x(r.at)),
                            tr.position_from_point_y(v.into()),
                        );
                        let ink = line_color(n);
                        p.circle_filled(pos, 8., ink.gamma_multiply(0.16));
                        p.circle_filled(pos, 5., c.bg);
                        p.circle_filled(pos, 3.5, ink);
                    }
                }
                result.response.clone().on_hover_ui_at_pointer(|ui| {
                    ui.strong(dt(r.at, "%m-%d  %H:%M:%S"));
                    if !multi {
                        small(ui, c, format!("阈值 {} ms", r.limit));
                    }
                    for n in names.iter().filter(|n| !multi || !self.hidden.contains(*n)) {
                        ui.horizontal(|ui| {
                            dot(ui, line_color(n));
                            ui.label(format!("{n}    {}", latency(r, n)));
                        });
                    }
                    if !multi
                        && r.values
                            .get(&current)
                            .is_some_and(|&v| v > r.limit || v == 0)
                    {
                        ui.colored_label(c.warn, format!("异常采样  ·  当时阈值 {} ms", r.limit));
                        if !r.reason.is_empty() {
                            ui.label(&r.reason);
                        }
                    }
                    if r.switched() {
                        ui.label(format!("{} → {}", r.before, r.current));
                        if multi && !r.reason.is_empty() {
                            ui.label(&r.reason);
                        }
                    }
                });
            }
            if detail {
                self.chart_hover_at = chart_hover;
                return;
            }
            if self.tray_options.layout == 0 && !multi {
                let s = &self.series.get(rows, &current).stats;
                if result.inner.is_none() {
                    result.response.on_hover_text_at_pointer(format!(
                        "{} 次采样   失败 {} 次   阈值 {} ms",
                        s.count,
                        s.count - s.ok,
                        self.cfg.monitor.max_latency
                    ));
                }
                return;
            }
            let summary = (!multi).then(|| self.series.get(rows, &current));
            ui.horizontal(|ui| {
                if let Some(series) = summary {
                    let s = &series.stats;
                    small(ui, c, format!("{} 次采样", s.count));
                    ui.label(
                        RichText::new(format!("×  失败 {} 次", s.count - s.ok))
                            .size(12.5)
                            .color(if s.count > s.ok { c.bad } else { c.muted }),
                    );
                }
                if multi || narrow {
                    small(ui, c, format!("阈值 {} ms", self.cfg.monitor.max_latency));
                }
                if multi {
                    small(ui, c, "× 失败");
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if !detail {
                        if chip(ui, c, "重置", false) {
                            self.reset_plot = true;
                            self.hidden.clear();
                        }
                        if let Some(r) = &self.state.last {
                            small(ui, c, format!("{} 更新", dt(r.at, "%H:%M:%S")));
                        }
                    }
                });
            });
        });
    }
    fn health(&mut self, ui: &mut Ui, ranking: &[String]) {
        let c = self.c;
        let colors = [
            c.ok,
            c.ok.lerp_to_gamma(c.surface, 0.52),
            c.warn,
            c.bad,
            c.soft,
        ];
        Frame::new().show(ui,|ui|{
            ui.set_width(ui.available_width());
            ui.horizontal_wrapped(|ui|{
                if ui.add(Button::new(RichText::new("稳定性排名").font(font(17.))).frame(false)).on_hover_cursor(CursorIcon::PointingHand).on_hover_text("打开排名与延迟分布").clicked() { self.report=Report::Ranking; }
                small(ui,c,"›");
                for (i,s) in ["达标且 ≤250 ms","其他达标","超限","失败","缺测"].iter().enumerate(){
                    dot(ui,colors[i]);small(ui,c,*s);
                }
                ui.with_layout(Layout::right_to_left(Align::Center),|ui|{
                    if ui.add(Button::new(RichText::new("采样覆盖与快速复核  ›").color(c.accent)).frame(false)).clicked(){self.report=Report::Samples;}
                });
            });
            let rows=self.visible();
            let mut solo=None;
            let mut next_matrix_hover=None;
            let mut total=0;
            let mut first=None;let mut last=None;
            ui.spacing_mut().item_spacing.y=0.;
            let area=ui.available_width();
            let left=(area*0.305).max(255.);
            let right=area-8.;
            for n in ranking{
                let (r,res)=ui.allocate_exact_size(vec2(area,39.),Sense::click());
                let series=self.series.get(rows,n);
                let stat=&series.stats;
                let matrix=&series.blocks;
                let p=ui.painter();let y=r.center().y;
                if res.hovered()||res.has_focus(){p.rect_filled(r,6,c.soft);}
                let l=r.left();
                clipped(p,r.with_min_x(l+5.).with_max_x(l+left-154.),n,c.text);
                label_at(p,pos2(l+left-94.,y),Align2::RIGHT_CENTER,rate(stat.good,stat.count),14.,c.text);
                let p95=if stat.ok>0 {format!("{} ms",stat.p95)}else{"—".into()};
                text(p,l+left-14.,y,Align2::RIGHT_CENTER,p95,13.,c.muted);
                let w=(right-left)/matrix.len().max(1) as f32;
                for (i,b) in matrix.iter().enumerate(){
                    let x=l+left+i as f32*w;
                    let rect=Rect::from_min_size(pos2(x,y-10.),vec2((w-1.).max(1.),20.));
                    p.rect_filled(rect,1,colors[b.class()]);
                    if b.class()==4 {p.line_segment([rect.left_bottom(),rect.right_top()],(1.,c.muted));}
                    if self.chart_hover_at.is_some_and(|t| t >= b.from && t <= b.to) {
                        p.rect_stroke(
                            Rect::from_min_size(pos2(x, y - 11.), vec2(w, 22.)),
                            1,
                            (1.5_f32, c.accent),
                            StrokeKind::Outside,
                        );
                    }
                }
                if let (Some(f),Some(e))=(matrix.first(),matrix.last()){
                    first=Some(f.from);last=Some(e.to);
                }
                total=total.max(series.rounds);
                if let Some(pt)=res.hover_pos(){
                    let i=((pt.x-left-l)/w).floor();
                    if i>=0. && let Some(b)=matrix.get(i as usize){
                        next_matrix_hover = Some((b.from + b.to) / 2);
                        p.rect_stroke(Rect::from_min_size(pos2(l+left+i*w,y-11.),vec2(w,22.)),1,(1.,c.text),StrokeKind::Outside);
                        res.clone().on_hover_text(format!("{}   {} – {}\n{} 次采样    超限 {} 次    失败 {} 次\n最高响应 {}    单击此行单独查看",n,dt(b.from,"%m-%d %H:%M:%S"),dt(b.to,"%m-%d %H:%M:%S"),b.count,b.over,b.failed,b.peak.map_or("—".into(),|v|format!("{v} ms"))));
                    }else{
                        let value=series.last.map_or("—".into(),|(v,_)| if v==0{"失败".into()}else{format!("{v} ms")});
                        res.clone().on_hover_text(format!("{n}   最新 {value}    失败 {} 次   ·   单击查看单条曲线",stat.count-stat.ok));}
                }
                if res.on_hover_cursor(CursorIcon::PointingHand).clicked(){solo=Some(n.clone());}
            }
            ui.add_space(6.);
            if let (Some(a),Some(b))=(first,last){
                small(ui,c,format!("{} 至 {}   ·   共 {total} 轮   ·   {}   ·   点击行聚焦节点",dt(a,"%m-%d %H:%M"),dt(b,"%m-%d %H:%M"),if total>120{"压缩为 120 格，按每格最差结果显示"}else{"每格一轮"}));
            }else{small(ui,c,"此时段没有测量记录");}
            self.matrix_hover_at = next_matrix_hover;
            if let Some(n)=solo{self.hidden=self.cfg.names().filter(|x|**x!=n).cloned().collect();self.reset_plot=true;}
        });
    }
    pub(super) fn date_query(&mut self, ui: &mut Ui) {
        let c = self.c;
        ui.spacing_mut().interact_size.y = 34.;
        ui.add(
            TextEdit::singleline(&mut self.date1)
                .margin(Margin::symmetric(9, 8))
                .desired_width(96.),
        );
        ui.label("至");
        ui.add(
            TextEdit::singleline(&mut self.date2)
                .margin(Margin::symmetric(9, 8))
                .desired_width(96.),
        );
        if button(ui, c, "查询", false) {
            let stamp = |x: &str| {
                NaiveDate::parse_from_str(x, "%Y-%m-%d")
                    .ok()?
                    .and_hms_opt(0, 0, 0)
                    .and_then(|v| Local.from_local_datetime(&v).earliest())
                    .map(|d| d.timestamp())
            };
            match (stamp(&self.date1), stamp(&self.date2)) {
                (Some(a), Some(b)) if b >= a && b - a < 31 * 86400 => {
                    self.custom = Some((a, b + 86399));
                    self.span();
                }
                _ => self.notify("请输入 YYYY-MM-DD 格式，范围 1 至 31 天", false),
            }
        }
    }
    fn export_button(&mut self, ui: &mut Ui) {
        if button(ui, self.c, "导出 CSV", true) {
            match data::export(&self.home.data, self.visible()) {
                Ok(path) => launch(path.parent().unwrap()),
                Err(e) => self.notify(e.to_string(), false),
            }
        }
    }
    pub fn analytics(&mut self, ui: &mut Ui) {
        let c = self.c;
        if self.report != Report::Main {
            let report = self.report;
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(if report == Report::Ranking {
                        "稳定性排名"
                    } else {
                        "采样与复核"
                    })
                    .font(font(22.)),
                );
                let (a, b) = self.window();
                small(
                    ui,
                    c,
                    format!("{} – {}", dt(a, "%m/%d %H:%M"), dt(b, "%m/%d %H:%M")),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    self.export_button(ui);
                    if button(ui, c, "返回分析", false) {
                        self.report = Report::Main;
                    }
                });
            });
            ui.add_space(12.);
            if report == Report::Samples {
                self.samples(ui);
                return;
            }
        } else {
            ui.horizontal(|ui| {
                ui.label(RichText::new("历史分析").font(font(22.)));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    self.export_button(ui);
                    let custom_label = if let Some((a, b)) = self.custom {
                        format!("{} – {}", dt(a, "%m/%d"), dt(b, "%m/%d"))
                    } else {
                        "自定义日期".to_owned()
                    };
                    let custom_text = RichText::new(custom_label).color(if self.custom.is_some() {
                        c.accent
                    } else {
                        c.text
                    });
                    ui.menu_button(custom_text, |ui| {
                        ui.set_min_width(305.);
                        ui.spacing_mut().item_spacing = vec2(6., 8.);
                        small(ui, c, "快捷选择或输入日期范围（最多 31 天）");
                        ui.horizontal(|ui| {
                            let today = Local::now().date_naive();
                            for (label, days_back, span_days) in
                                [("今天", 0, 0), ("昨天", 1, 0), ("近 7 天", 6, 6)]
                            {
                                if chip(ui, c, label, false) {
                                    let d1 = today - chrono::Duration::days(days_back);
                                    let d2 = d1 + chrono::Duration::days(span_days);
                                    self.date1 = d1.format("%Y-%m-%d").to_string();
                                    self.date2 = d2.format("%Y-%m-%d").to_string();
                                    if let (Some(a), Some(b)) = (
                                        d1.and_hms_opt(0, 0, 0)
                                            .and_then(|v| Local.from_local_datetime(&v).earliest())
                                            .map(|d| d.timestamp()),
                                        d2.and_hms_opt(0, 0, 0)
                                            .and_then(|v| Local.from_local_datetime(&v).earliest())
                                            .map(|d| d.timestamp() + 86399),
                                    ) {
                                        self.custom = Some((a, b));
                                        self.span();
                                        ui.close();
                                    }
                                }
                            }
                        });
                        ui.horizontal(|ui| self.date_query(ui));
                    });
                });
            });
            ui.horizontal_wrapped(|ui| {
                if ranges(ui, c, &mut self.range, self.custom.is_some()) {
                    self.custom = None;
                    self.span();
                }
            });
        }
        let mut ranking: Vec<_> = self.cfg.names().cloned().collect();
        let rows = self.visible();
        let mut count = 0;
        let mut good = 0;
        let mut failed = 0;
        for n in &ranking {
            let s = &self.series.get(rows, n).stats;
            count += s.count;
            good += s.good;
            failed += s.count - s.ok;
        }
        ranking.sort_by(|a, b| {
            let a = &self.series.get(rows, a).stats;
            let b = &self.series.get(rows, b).stats;
            (a.count == 0)
                .cmp(&(b.count == 0))
                .then_with(|| (b.good * a.count).cmp(&(a.good * b.count)))
                .then_with(|| (a.ok == 0).cmp(&(b.ok == 0)))
                .then_with(|| a.p95.cmp(&b.p95))
        });
        if self.report == Report::Ranking {
            self.ranking(ui, &ranking);
            return;
        }
        let width = (ui.available_width() - ui.spacing().item_spacing.x * 3.) / 4.;
        ui.horizontal_top(|ui| {
            for (label, value, color) in [
                ("常规采样", count.to_string(), c.text),
                (
                    "时段达标率",
                    rate(good, count),
                    if count > 0 { c.ok } else { c.muted },
                ),
                (
                    "失败次数",
                    failed.to_string(),
                    if failed > 0 { c.bad } else { c.text },
                ),
                ("监测节点", ranking.len().to_string(), c.text),
            ] {
                ui.allocate_ui_with_layout(vec2(width, 53.), Layout::top_down(Align::Min), |ui| {
                    ui.set_width(width);
                    ui.spacing_mut().item_spacing.y = 1.;
                    small(ui, c, label);
                    ui.label(
                        RichText::new(value)
                            .font(digits(self.tray_options.digits, 26.))
                            .color(color),
                    );
                });
            }
        });
        self.chart(ui, true, 0.);
        self.health(ui, &ranking);
    }
    fn samples(&self, ui: &mut Ui) {
        let c = self.c;
        let rows = self.visible();
        title(ui, "采样明细");
        report_row(
            ui,
            c,
            &[
                "节点",
                "常规采样",
                "快速复核",
                "手动测速",
                "缺测",
                "断档",
                "使用估算",
            ],
            true,
        );
        for n in self.cfg.names() {
            let s = &self.series.get(rows, n).stats;
            report_row(
                ui,
                c,
                &[
                    n,
                    &s.count.to_string(),
                    &s.rechecks.to_string(),
                    &s.manual.to_string(),
                    &s.missing.to_string(),
                    &s.gaps.to_string(),
                    &format!("{} 分钟", s.active / 60),
                ],
                false,
            );
        }
        small(ui, c, "使用时长按连续时间戳估算，断档及末轮不补时。");
        ui.add_space(20.);
        self.period_quality(ui);
        if rows.iter().any(|r| !r.check.is_empty()) {
            title(ui, "最近复核");
            for r in rows.iter().rev().filter(|r| !r.check.is_empty()).take(6) {
                small(
                    ui,
                    c,
                    format!(
                        "{}   {}   {}   {}",
                        dt(r.at, "%m-%d %T"),
                        r.check,
                        r.before,
                        latency(r, &r.before)
                    ),
                );
            }
        }
    }
    fn ranking(&self, ui: &mut Ui, ranking: &[String]) {
        let c = self.c;
        Frame::new().show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 2.;
            let rows = self.visible();
            for (i, n) in std::iter::once(None)
                .chain(ranking.iter().map(Some))
                .enumerate()
            {
                let (rect, _) =
                    ui.allocate_exact_size(vec2(ui.available_width(), 42.), Sense::hover());
                if i == 0 {
                    ui.painter().rect_filled(rect, 4, c.soft);
                }
                let vals = if let Some(n) = n {
                    let s = &self.series.get(rows, n).stats;
                    vec![
                        n.clone(),
                        s.count.to_string(),
                        rate(s.ok, s.count),
                        rate(s.good, s.count),
                        readable(s.min),
                        if s.ok == 0 {
                            "—".into()
                        } else {
                            format!("{:.0}", s.mean)
                        },
                        readable(s.p95),
                        readable(s.max),
                        s.jitter.map_or("—".into(), |x| format!("{x:.0}")),
                        format!("{} 分", s.active / 60),
                    ]
                } else {
                    [
                        "节点",
                        "样本",
                        "响应率",
                        "达标率",
                        "最低",
                        "均值",
                        "P95",
                        "最高",
                        "抖动",
                        "使用估算",
                    ]
                    .map(String::from)
                    .to_vec()
                };
                for (k, t) in vals.iter().enumerate() {
                    if k == 0 {
                        clipped(
                            ui.painter(),
                            rect.shrink2(vec2(7., 0.))
                                .with_max_x(rect.left() + rect.width() * 0.15),
                            t,
                            c.text,
                        );
                    } else {
                        text(
                            ui.painter(),
                            rect.left() + rect.width() * (0.087 + 0.1 * k as f32),
                            rect.center().y,
                            Align2::RIGHT_CENTER,
                            t,
                            13.,
                            if i == 0 { c.muted } else { c.text },
                        );
                    }
                }
            }
        });
        ui.add_space(22.);
        Frame::new().show(ui,|ui|{
       ui.set_width(ui.available_width());
       ui.horizontal(|ui|{title(ui,"延迟分布");ui.add_space(ui.available_width()*0.355);title(ui,"小时达标率");});
       small(ui,c,"左侧分布  ·  ≤250 / ≤500 / ≤1000 / >1000 / 失败     右侧按本地小时聚合  ·  深色表示达标率高");
       let rows=self.visible();
       for n in ranking{
          let s=&self.series.get(rows,n).stats;
          let hours=&s.hours;
          ui.horizontal(|ui|{
             ui.add_sized([92.,26.],Label::new(n).truncate());
             let (r,resp)=ui.allocate_exact_size(vec2(ui.available_width()*0.29,14.),Sense::hover());
             let mut left=r.left();
             for (i,v) in s.bins.iter().enumerate(){
                 let w=r.width()*(*v as f32/s.count.max(1) as f32);
                 if w>0.{ui.painter().rect_filled(Rect::from_min_size(pos2(left,r.top()),vec2(w,r.height())),1,[c.ok,c.ok.lerp_to_gamma(c.surface,0.52),c.warn.gamma_multiply(0.66),c.warn,c.bad][i]);}
                 left+=w;
             }
             resp.on_hover_text(format!("≤250 ms   {}\n251–500   {}\n501–1000   {}\n>1000   {}\n失败   {}",s.bins[0],s.bins[1],s.bins[2],s.bins[3],s.bins[4]));
             ui.add_space(10.);
             ui.spacing_mut().item_spacing.x=2.;let w=ui.available_width()/24.-2.;
             for (h,(cnt,g)) in hours.iter().copied().enumerate(){
                let (r,resp)=ui.allocate_exact_size(vec2(w,22.),Sense::hover());
                let fill=if cnt==0{c.soft}else{c.ok.gamma_multiply(0.08+0.92*g as f32/cnt as f32)};
                ui.painter().rect_filled(r,3,fill);
                if h%3==0{text(ui.painter(),r.center().x,r.center().y,Align2::CENTER_CENTER,h,11.,if cnt>0&&g*10>=cnt*7{if self.dark{c.bg}else{Color32::WHITE}}else{c.text});}
                resp.on_hover_text(format!("{h:02} 时  ·  {} 次  ·  达标 {}",cnt,rate(g,cnt)));
             }
          });
       }
    });
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rounded_curves_pass_through_measurements_without_overshoot() {
        let points = [
            pos2(0., 4.),
            pos2(9., 22.),
            pos2(26., 5.),
            pos2(47., 5.),
            pos2(49., 3.),
            pos2(52., 8.),
            pos2(80., 21.),
        ];
        let curve = smooth_path(&points);
        assert!(curve.len() > points.len());
        assert!(points.iter().all(|p| curve.contains(p)));
        for pair in points.windows(2) {
            let bounds = Rect::from_two_pos(pair[0], pair[1]);
            assert!(
                curve
                    .iter()
                    .filter(|p| bounds.x_range().contains(p.x))
                    .all(|&p| bounds.contains(p))
            );
        }
        assert_eq!(smooth_path(&points[..1]), points[..1]);
        assert!(smooth_path(&[]).is_empty());
    }
    #[test]
    fn series_preserves_failed_slow_missing() {
        let c = config::defaults();
        let mut rows = vec![];
        for i in 0..361 {
            let mut r = Record::new(&c, "测速", "");
            r.values.insert(
                "A".into(),
                match i {
                    0 => 0,
                    360 => 601,
                    _ => 220,
                },
            );
            rows.push(r);
        }
        let b = blocks(&rows, "A");
        assert_eq!(b.len(), 120);
        assert_eq!((b[0].class(), b[1].class(), b[119].class()), (3, 0, 2));
        assert_eq!(b.iter().map(|x| x.count).sum::<usize>(), 361);
        assert_eq!(blocks(&rows[..120], "X")[0].class(), 4);
        rows[1].limit = 200;
        assert_eq!(blocks(&rows[..5], "A")[1].class(), 2);
        assert!(blocks(&[], "A").is_empty());
    }
    #[test]
    fn cache_keeps_gaps_and_slides() {
        let c = config::defaults();
        let node = &c.nodes.primary[0];
        let mut rows = vec![];
        for (i, v) in [180, 210, 0, 620, 220].into_iter().enumerate() {
            let mut r = Record::new(&c, "测速", "");
            r.at = 1800000000 + (i as i64) * 30;
            r.values.insert(node.clone(), v);
            rows.push(r);
        }
        let cache = SeriesCache::default();
        let first = cache.get(&rows[..4], node);
        assert_eq!(
            (first.parts.len(), first.failures.len(), first.stats.good),
            (2, 1, 2)
        );
        assert!(Arc::ptr_eq(&first, &cache.get(&rows[..4], node)));
        let next = cache.get(&rows[1..], node);
        assert!(!Arc::ptr_eq(&first, &next));
        assert_eq!(next.parts[1].len(), 2);
        assert_eq!(next.parts[0][0][1], 210.0);
    }
}
