use super::*;
use chrono::{Local, NaiveDate, TimeZone};
use data::{rate, stats};
use egui_plot::{HLine, Line, LineStyle, MarkerShape, Plot, Points, VLine};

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
    let previous = ui.spacing().item_spacing.x;
    ui.spacing_mut().item_spacing.x = 2.;
    for index in 0..RANGES.len() {
        let i = if ui.layout().main_dir == Direction::RightToLeft {
            RANGES.len() - index - 1
        } else {
            index
        };
        if segment(ui, c, RANGES[i].0, *period == i && !custom) {
            *period = i;
            changed = true;
        }
    }
    ui.spacing_mut().item_spacing.x = previous;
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
    pub fn chart(&mut self, ui: &mut Ui, detail: bool) {
        let c = self.c;
        let multi = detail || self.compare;
        let current = self.observed().to_owned();
        let tight = self.dense || ui.ctx().screen_rect().height() < 735.;
        let narrow = ui.available_width() < 786.;
        let active = self.state.current.clone();
        let line_color = |n: &str| {
            if !multi || n == active {
                c.blue
            } else {
                c.muted
            }
        };
        let names = if multi {
            self.cfg.names().cloned().collect::<Vec<_>>()
        } else {
            vec![current.clone()]
        };
        c.card().show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = if tight { 5. } else { 9. };
            ui.horizontal(|ui| {
                title(
                    ui,
                    if multi {
                        "节点对比"
                    } else {
                        "延迟趋势"
                    },
                );
                if !detail {
                    if segment(ui, c, if multi { "单线" } else { "对比" }, false) {
                        self.compare = !self.compare;
                        self.reset_plot = true;
                        self.hidden.clear();
                    }
                    if !narrow {
                        small(ui, c, format!("阈值 {} ms", self.cfg.monitor.max_latency));
                    }
                } else {
                    small(ui, c, "点击图例筛选节点");
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if detail {
                        if segment(ui, c, "重置视图", false) {
                            self.reset_plot = true;
                            self.hidden.clear();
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
                ui.horizontal_wrapped(|ui| {
                    for n in &names {
                        let on = !self.hidden.contains(n);
                        dot(ui, if on { line_color(n) } else { c.border });
                        let resp = ui.add(
                            Label::new(RichText::new(n).size(13.).color(if on {
                                c.text
                            } else {
                                c.muted
                            }))
                            .sense(Sense::click()),
                        );
                        if resp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                            if on {
                                self.hidden.insert(n.clone());
                            } else {
                                self.hidden.remove(n);
                            }
                        }
                    }
                });
            }
            let (a, b) = self.window();
            let x = |t: i64| (t - a) as f64;
            let height = if detail {
                225.
            } else {
                (ui.ctx().screen_rect().height() - 590.).clamp(155., 420.)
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
                .set_margin_fraction(vec2(0.014, 0.075))
                .show_background(false)
                .allow_scroll(false)
                .allow_zoom([true, false])
                .allow_drag([true, false])
                .show_grid([false, true])
                .show_x(false)
                .show_y(false)
                .include_y(0.)
                .include_y(threshold * 1.08)
                .include_x(0.)
                .include_x(x(b))
                .y_grid_spacer(move |grid| {
                    let (low, high) = grid.bounds;
                    let min = (high - low) / if height < 185. { 4. } else { 5. };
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
            ui.visuals_mut().widgets.noninteractive.fg_stroke.color = c.muted;
            ui.visuals_mut().widgets.noninteractive.bg_stroke.color = c.border;

            let result = plot.show(ui, |p| {
                p.hline(
                    HLine::new("阈值", threshold)
                        .style(LineStyle::dashed_dense())
                        .color(c.muted.gamma_multiply(0.72))
                        .allow_hover(false),
                );
                for r in rows
                    .iter()
                    .rev()
                    .filter(|r| {
                        r.switched() && (multi || r.before == current || r.current == current)
                    })
                    .take(300)
                {
                    p.vline(
                        VLine::new(format!("切换 {}", r.at), x(r.at))
                            .style(LineStyle::dotted_dense())
                            .color(c.muted.gamma_multiply(0.6))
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
                            p.line(
                                Line::new(name, pts)
                                    .style(if multi && n != &self.state.current {
                                        LineStyle::dashed_dense()
                                    } else {
                                        LineStyle::Solid
                                    })
                                    .color(col)
                                    .width(if !multi || n == &self.state.current {
                                        2.3
                                    } else {
                                        1.55_f32
                                    })
                                    .allow_hover(false),
                            );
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
                if self.capture {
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
                p.vline(
                    VLine::new("指针", x(snap.at))
                        .color(c.muted)
                        .allow_hover(false),
                );
                Some(snap)
            });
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
                    let color = c.blue;

                    p.circle_filled(pos, 3.7, color);
                    p.circle_stroke(pos, 3.7, (1.4, c.surface));
                    if mask.contains(pos)
                        && mask.width() > 125.
                        && mask.height() > 80.
                        && !result.response.hovered()
                    {
                        let galley = p.layout_no_wrap(
                            format!("{v} ms"),
                            font(12.),
                            if v > r.limit { c.warn } else { color },
                        );
                        let size = galley.size() + vec2(13., 6.);
                        let left = (pos.x - size.x + 7.)
                            .clamp(mask.left() + 1., mask.right() - size.x - 1.);
                        let top = if pos.y < mask.top() + size.y + 14. {
                            pos.y + 11.
                        } else {
                            pos.y - size.y - 11.
                        };
                        let badge = Rect::from_min_size(pos2(left, top), size);
                        p.rect_filled(badge, 5, c.bg);
                        p.rect_stroke(
                            badge,
                            5,
                            (1., color.gamma_multiply(0.7)),
                            StrokeKind::Inside,
                        );
                        p.galley(badge.min + vec2(6.5, 3.), galley, color);
                    }
                }
            }
            if multi {
                let tr = &result.transform;
                let mask = tr.frame().intersect(ui.clip_rect());
                let p = ui.painter().with_clip_rect(mask);
                let mut occupied = Vec::<Rect>::new();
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
                        let w = 108_f32.min(mask.width());
                        let mut rect = Rect::from_min_size(
                            pos2((pos.x - w - 6.).max(mask.left()), pos.y - 22.),
                            vec2(w, 20.),
                        );
                        for dy in [0., 24., -22., 46., -44., 68., -66., 90.] {
                            let test = rect.translate(vec2(0., dy));
                            if mask.contains_rect(test)
                                && !occupied.iter().any(|r| r.intersects(test))
                            {
                                rect = test;
                                p.rect_filled(rect, 3, c.bg);
                                clipped(&p, rect, &format!("{n}  {ms}"), col);
                                occupied.push(rect);
                                break;
                            }
                        }
                    }
                }
            }
            if let Some(r) = result.inner {
                result.response.on_hover_ui_at_pointer(|ui| {
                    ui.strong(dt(r.at, "%m-%d  %H:%M:%S"));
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
                    small(ui, c, format!("虚线 {} ms", self.cfg.monitor.max_latency));
                }
                if multi {
                    small(ui, c, "× 失败   竖线 切换");
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if !detail {
                        if segment(ui, c, "重置", false) {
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
    fn health(&mut self, ui: &mut Ui) {
        let c = self.c;
        let colors = [
            c.border,
            c.muted.gamma_multiply(0.58),
            c.warn,
            c.bad,
            c.soft,
        ];
        c.card().show(ui,|ui|{
            ui.set_width(ui.available_width());
            ui.horizontal_wrapped(|ui|{
                heading(ui,c,2,"节点健康度");
                for (i,s) in ["达标且 ≤250 ms","其他达标","超限","失败","缺测"].iter().enumerate(){
                    dot(ui,colors[i]);small(ui,c,*s);
                }
                ui.with_layout(Layout::right_to_left(Align::Center),|ui|{
                    if segment(ui,c,"全部对比",false){self.hidden.clear();self.reset_plot=true;}
                });
            });
            let rows=self.visible();
            let mut solo=None;
            let mut total=0;
            let mut first=None;let mut last=None;
            ui.spacing_mut().item_spacing.y=0.;
            let area=ui.available_width();
            let left=(area*0.24).max(186.);
            let right=area-270.;
            let (top,_)=ui.allocate_exact_size(vec2(area,34.),Sense::hover());
            let p=ui.painter();
            p.rect_filled(top,6,c.soft);
            for (x,label) in [(10.,"节点"),(left-18.,"最新 (ms)"),(left,"按采样顺序排列"),(area-192.,"P95 (ms)"),(area-116.,"失败"),(area-14.,"达标率")]{
                text(p,top.left()+x,top.center().y,if x==10.||x==left{Align2::LEFT_CENTER}else{Align2::RIGHT_CENTER},label,12.,c.muted);
            }
            for n in self.cfg.names(){
                let (r,res)=ui.allocate_exact_size(vec2(area,44.),Sense::click());
                let series=self.series.get(rows,n);
                let stat=&series.stats;
                let matrix=&series.blocks;
                let p=ui.painter();let y=r.center().y;
                if res.hovered()||res.has_focus()||n==&self.state.current{p.rect_filled(r,6,c.tint);}
                let l=r.left();
                p.circle_filled(pos2(l+12.,y),4.,if n==&self.state.current{c.blue}else{c.muted});
                clipped(p,Rect::from_min_max(pos2(l+25.,r.top()),pos2(l+left-89.,r.bottom())),n,if n==&self.state.current{c.blue}else{c.text});
                let ms=series.last;
                let val=match ms{None=>"—".into(),Some((0,_))=>"失败".into(),Some((v,_))=>v.to_string()};
                label_at(p,pos2(l+left-18.,y),Align2::RIGHT_CENTER,val,14.,match ms{Some((0,_))=>c.bad,Some((v,limit)) if v>limit=>c.warn,_=>c.text});
                for (x,v) in [(area-192.,readable(stat.p95)),(area-116.,(stat.count-stat.ok).to_string()),(area-14.,rate(stat.good,stat.count))]{text(p,l+x,y,Align2::RIGHT_CENTER,v,13.5,c.text);}
                let w=(right-left)/matrix.len().max(1) as f32;
                for (i,b) in matrix.iter().enumerate(){
                    let x=l+left+i as f32*w;
                    let rect=Rect::from_min_size(pos2(x,y-10.),vec2((w-1.).max(1.),20.));
                    p.rect_filled(rect,1,colors[b.class()]);
                    if b.class()==4 {p.line_segment([rect.left_bottom(),rect.right_top()],(1.,c.muted));}
                }
                if let (Some(f),Some(e))=(matrix.first(),matrix.last()){
                    first=Some(f.from);last=Some(e.to);
                }
                total=total.max(series.rounds);
                if let Some(pt)=res.hover_pos(){
                    let i=((pt.x-left-l)/w).floor();
                    if i>=0. && let Some(b)=matrix.get(i as usize){
                        p.rect_stroke(Rect::from_min_size(pos2(l+left+i*w,y-11.),vec2(w,22.)),1,(1.,c.text),StrokeKind::Outside);
                        res.clone().on_hover_text(format!("{}   {} – {}\n{} 次采样    超限 {} 次    失败 {} 次\n最高响应 {}    单击此行单独查看",n,dt(b.from,"%m-%d %H:%M:%S"),dt(b.to,"%m-%d %H:%M:%S"),b.count,b.over,b.failed,b.peak.map_or("—".into(),|v|format!("{v} ms"))));
                    }else{res.clone().on_hover_text(format!("{n}  ·  单击查看单条曲线"));}
                }
                if res.on_hover_cursor(CursorIcon::PointingHand).clicked(){solo=Some(n.clone());}
            }
            ui.add_space(6.);
            if let (Some(a),Some(b))=(first,last){
                small(ui,c,format!("{} 至 {}   ·   共 {total} 轮   ·   {}   ·   点击行聚焦节点",dt(a,"%m-%d %H:%M"),dt(b,"%m-%d %H:%M"),if total>120{"压缩为 120 格，按每格最差结果显示"}else{"每格一轮"}));
            }else{small(ui,c,"此时段没有测量记录");}
            if let Some(n)=solo{self.hidden=self.cfg.names().filter(|x|**x!=n).cloned().collect();self.reset_plot=true;}
        });
    }
    pub fn analytics(&mut self, ui: &mut Ui) {
        let c = self.c;
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 6.;
            if ranges(ui, c, &mut self.range, self.custom.is_some()) {
                self.custom = None;
                self.span();
            }
            ui.add_space(5.);
            small(ui, c, "日期");
            ui.add(TextEdit::singleline(&mut self.date1).desired_width(96.));
            ui.label("至");
            ui.add(TextEdit::singleline(&mut self.date2).desired_width(96.));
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
            if button(ui, c, "导出 CSV", false) {
                match data::export(&self.home.data, self.visible()) {
                    Ok(path) => launch(path.parent().unwrap()),
                    Err(e) => self.notify(e.to_string(), false),
                }
            }
        });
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
        ui.horizontal_wrapped(|ui| {
            small(ui, c, "所选时段");
            tag(ui, c, &format!("常规 {count} 次"), c.blue);
            tag(
                ui,
                c,
                &format!("达标 {}", rate(good, count)),
                if count > 0 { c.ok } else { c.muted },
            );
            tag(
                ui,
                c,
                &format!("失败 {failed} 次"),
                if failed > 0 { c.bad } else { c.muted },
            );
            if good > 0
                && let Some(first) = ranking.first()
            {
                small(ui, c, "达标率最高");

                ui.add(Label::new(first).truncate()).on_hover_text(first);
            }
        });
        ui.collapsing("采样覆盖与快速复核", |ui| {
            small(
                ui,
                c,
                "主图与达标率仅使用常规采样。使用时长按连续时间戳估算，断档及末轮不补时。",
            );
            for n in self.cfg.names() {
                let s = &self.series.get(rows, n).stats;
                small(
                    ui,
                    c,
                    format!(
                        "{n}    常规 {}    复核 {}    手动 {}    缺测 {}    断档 {}    使用 {} 秒",
                        s.count, s.rechecks, s.manual, s.missing, s.gaps, s.active
                    ),
                );
            }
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
        });
        self.period_quality(ui);
        self.health(ui);
        self.chart(ui, true);
        c.card().show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                heading(ui, c, 6, "稳定性排名");
                small(ui, c, "达标率优先，同率按 P95 从低到高排列  ·  延迟单位 ms");
            });
            let rows = self.visible();
            for (i, n) in std::iter::once(None)
                .chain(ranking.iter().map(Some))
                .enumerate()
            {
                let (rect, _) =
                    ui.allocate_exact_size(vec2(ui.available_width(), 27.), Sense::hover());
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
        c.card().show(ui,|ui|{
       ui.set_width(ui.available_width());heading(ui,c,7,"延迟分布与小时达标率");
       small(ui,c,"左侧分布  ·  ≤250 / ≤500 / ≤1000 / >1000 / 失败     右侧按本地小时聚合  ·  深色表示达标率高");
       let rows=self.visible();
       for n in self.cfg.names(){
          let s=&self.series.get(rows,n).stats;
          let hours=&s.hours;
          ui.horizontal(|ui|{
             ui.add_sized([92.,26.],Label::new(n).truncate());
             let (r,resp)=ui.allocate_exact_size(vec2(ui.available_width()*0.29,14.),Sense::hover());
             let mut left=r.left();
             for (i,v) in s.bins.iter().enumerate(){
                 let w=r.width()*(*v as f32/s.count.max(1) as f32);
                 if w>0.{ui.painter().rect_filled(Rect::from_min_size(pos2(left,r.top()),vec2(w,r.height())),1,[c.border,c.muted,c.text,c.warn,c.bad][i]);}
                 left+=w;
             }
             resp.on_hover_text(format!("≤250 ms   {}\n251–500   {}\n501–1000   {}\n>1000   {}\n失败   {}",s.bins[0],s.bins[1],s.bins[2],s.bins[3],s.bins[4]));
             ui.add_space(10.);
             ui.spacing_mut().item_spacing.x=2.;let w=ui.available_width()/24.-2.;
             for (h,(cnt,g)) in hours.iter().copied().enumerate(){
                let (r,resp)=ui.allocate_exact_size(vec2(w,22.),Sense::hover());
                let fill=if cnt==0{c.soft}else{c.muted.gamma_multiply(0.08+0.92*g as f32/cnt as f32)};
                ui.painter().rect_filled(r,3,fill);
                if h%3==0{text(ui.painter(),r.center().x,r.center().y,Align2::CENTER_CENTER,h,11.,if cnt>0&&g*10>=cnt*7&&!self.dark{Color32::WHITE}else{c.text});}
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
