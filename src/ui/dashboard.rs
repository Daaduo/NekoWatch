use super::*;
use data::rate;
use overview::latency;

pub fn spark(p: &Painter, area: Rect, rows: &[Record], n: &str, col: Color32) {
    let rows: Vec<_> = rows.iter().filter(|r| r.sample()).collect();
    let (Some(first), Some(last)) = (rows.first(), rows.last()) else {
        return;
    };
    let max = rows
        .iter()
        .filter_map(|r| r.values.get(n))
        .max()
        .copied()
        .unwrap_or_default()
        .max(500);
    let mut prev = None;
    let mut mesh = Mesh::default();
    let layer = p.add(Shape::Noop);
    for r in rows.iter() {
        let Some(v) = r.values.get(n).filter(|&&v| v > 0) else {
            prev = None;
            continue;
        };
        let x = area.left()
            + ((r.at - first.at) as f32 / (last.at - first.at).max(1) as f32) * area.width();
        let y = area.bottom() - area.height() * (*v as f32 / max as f32);
        let pt = pos2(x, y);
        if let Some((at, point)) = prev
            && r.at - at <= r.interval as i64 + 20
        {
            p.line_segment([point, pt], (1.6, col));
            let i = mesh.vertices.len() as u32;
            for pos in [point, pt] {
                mesh.colored_vertex(pos, col.gamma_multiply(0.22));
                mesh.colored_vertex(pos2(pos.x, area.bottom()), Color32::TRANSPARENT);
            }
            mesh.add_triangle(i, i + 1, i + 2);
            mesh.add_triangle(i + 1, i + 2, i + 3);
        } else {
            p.circle_filled(pt, 1.25, col);
        }
        prev = Some((r.at, pt));
    }
    if !mesh.vertices.is_empty() {
        p.set(layer, Shape::mesh(mesh));
    }
}
impl App {
    pub fn observed(&self) -> &str {
        self.focus.as_deref().unwrap_or_else(|| {
            if self.state.current.is_empty() {
                "等待节点"
            } else {
                &self.state.current
            }
        })
    }
    pub fn stale(&self) -> bool {
        (!self.connected && !self.preview)
            || self.state.paused
            || !self.cfg.monitor.enabled
            || self
                .state
                .last
                .as_ref()
                .is_none_or(|r| now() - r.at > self.cfg.monitor.interval as i64 * 2 + 10)
    }
    pub fn recent_samples(&self) -> &[Record] {
        let start = now() - 900;
        &self.history[self.history.partition_point(|r| r.at < start)..]
    }
    pub fn monitor_panel(&mut self, ctx: &Context) {
        let c = self.c;
        let narrow = ctx.screen_rect().width() < 1100.;
        let short = ctx.screen_rect().height() < 735. || self.dense;
        SidePanel::left("nodes")
            .resizable(false)
            .show_separator_line(false)
            .exact_width(if narrow { 227. } else { 294. })
            .frame(Frame::new().fill(c.rail).inner_margin(Margin::symmetric(
                if narrow { 12 } else { 18 },
                if short { 14 } else { 24 },
            )))
            .show(ctx, |ui| {
                let border = ui
                    .max_rect()
                    .expand2(vec2(if narrow { 12. } else { 18. }, 26.));
                ui.painter()
                    .vline(border.right() - 0.5, border.y_range(), (1., c.border));
                let stale = self.stale();
                let good = self
                    .cfg
                    .names()
                    .filter(|n| {
                        self.state
                            .last
                            .as_ref()
                            .and_then(|r| r.values.get(*n))
                            .is_some_and(|v| *v > 0 && *v <= self.cfg.monitor.max_latency)
                    })
                    .count();
                ui.horizontal(|ui| {
                    title(ui, "监测节点");
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        small(
                            ui,
                            c,
                            if stale {
                                "上次结果".into()
                            } else {
                                format!("{} / {} 达标", good, self.cfg.names().count())
                            },
                        );
                    });
                });
                let bottom = if short { 57. } else { 81. };
                let h = (ui.available_height() - bottom).max(150.);
                let mut focus = None;
                let mut toggle=None;
                ui.allocate_ui(vec2(ui.available_width(), h), |ui| {
                    ui.set_min_height(h);
                    ScrollArea::vertical()
                        .id_salt("watch-list")
                        .max_height(h)
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            ui.spacing_mut().item_spacing.y = if short { 7. } else { 11. };
                            let rows = self.recent_samples();
                            let card_h = if short {
                                ((h - 96.) / 4.).clamp(69., 83.)
                            } else {
                                ((h - 130.) / 4.).clamp(78., 105.)
                            };
                            for (k, tier) in [&self.cfg.nodes.primary, &self.cfg.nodes.backup]
                                .into_iter()
                                .enumerate()
                            {
                                if tier.is_empty() {
                                    continue;
                                }
                                if k == 1 && !short {
                                    ui.add_space(4.);
                                }
                                let collapsed=self.folded[k];
                                let (bar,resp)=ui.allocate_exact_size(vec2(ui.available_width(),19.),Sense::click());
                                let painter=ui.painter();
                                text(painter,bar.left()+1.,bar.center().y,Align2::LEFT_CENTER,format!("{}   {}",if k==0{"优先节点"}else{"备用节点"},tier.len()),12.5,c.muted);
                                let a=bar.right_center()-vec2(10.,0.);
                                let verts=if collapsed{[vec2(-2.,-4.),vec2(2.,0.),vec2(-2.,4.)]}else{[vec2(-4.,-2.),vec2(0.,2.),vec2(4.,-2.)]};
                                painter.add(Shape::line(verts.iter().map(|off|a+*off).collect(),(1.5,c.muted)));
                                if resp.on_hover_cursor(CursorIcon::PointingHand).clicked(){toggle=Some(k);}
                                if collapsed{continue;}
                                let t=now()-3600;
                                let hour=&self.history[self.history.partition_point(|r|r.at<t)..];
                                for n in tier.iter(){
                                    let summary=data::stats(hour,n);
                                    let active = n == &self.state.current;
                                    let selected = n == self.observed();
                                    let v = self
                                        .state
                                        .last
                                        .as_ref()
                                        .and_then(|r| r.values.get(n).copied());
                                    let (s, col) = match v {
                                        None => ("未采样", c.muted),
                                        _ if stale => ("历史", c.muted),
                                        Some(0) => ("失败", c.bad),
                                        Some(ms) if ms > self.cfg.monitor.max_latency => {
                                            ("高延迟", c.warn)
                                        }
                                        _ if active => ("使用中", c.ok),
                                        _ => ("正常", c.muted),
                                    };
                                    let (r, res) = ui.allocate_exact_size(
                                        vec2(ui.available_width(), card_h),
                                        Sense::click(),
                                    );
                                    let p = ui.painter();
                                    p.rect_filled(
                                        r,
                                        12,
                                        if selected {
                                            c.tint
                                        } else if res.hovered() {
                                            c.soft
                                        } else {
                                            c.surface
                                        },
                                    );
                                    p.rect_stroke(
                                        r,
                                        12,
                                        (
                                            if selected { 1.5 } else { 1. },
                                            if selected || res.has_focus() {
                                                c.blue
                                            } else {
                                                c.border
                                            },
                                        ),
                                        StrokeKind::Inside,
                                    );
                                    let x = r.left() + if narrow { 12. } else { 16. };
                                    let y = r.top() + r.height() * if short{0.25}else{0.21};
                                    let color=c.node(n);
                                    p.circle_filled(pos2(x + 4., y), 3.7, color);
                                    let name_rect = Rect::from_min_max(
                                        pos2(x + 15., y - 12.),
                                        pos2(r.right() - if active {100.}else{65.}, y + 12.),
                                    );
                                    clipped(
                                        p,
                                        name_rect,
                                        n,
                                        if selected { c.blue } else { c.text },
                                    );
                                    let state=if active&&s!="使用中"{format!("在用 · {s}")}else{s.into()};
                                    text(p,r.right()-13.,y,Align2::RIGHT_CENTER,state,12.,col);
                                    let extra=!short&&card_h>=88.;
                                    let mid = r.top() + r.height() * if extra{0.525}else{0.67};
                                    let pass=rate(summary.good,summary.count);
                                    let p95=if summary.ok==0{"—".into()}else{format!("{} ms",summary.p95)};
                                    if extra{
                                        text(p,x,r.bottom()-15.,Align2::LEFT_CENTER,format!("达标 {pass}"),11.8,c.muted);
                                        text(p,r.right()-15.,r.bottom()-15.,Align2::RIGHT_CENTER,format!("P95  {p95}"),11.8,c.muted);
                                    }
                                    let num = v.map_or("—".into(), |v| {
                                        if v == 0 {
                                            "失败".into()
                                        } else {
                                            v.to_string()
                                        }
                                    });
                                    let mr = p.text(
                                        pos2(x, mid),
                                        Align2::LEFT_CENTER,
                                        num,
                                        font(if narrow { 18. } else { 21. }),
                                        if col == c.warn || col == c.bad {
                                            col
                                        } else {
                                            c.text
                                        },
                                    );
                                    if v.is_some_and(|v| v > 0) {
                                        text(
                                            p,
                                            mr.right() + 4.,
                                            mid + 2.,
                                            Align2::LEFT_CENTER,
                                            "ms",
                                            12.,
                                            c.muted,
                                        );
                                    }
                                    spark(
                                        p,
                                        Rect::from_min_max(
                                            pos2(
                                                (x + 84.).max(r.center().x - 6.),
                                                mid - card_h * 0.13,
                                            ),
                                            pos2(r.right() - 14., mid + card_h * 0.13),
                                        ),
                                        rows,
                                        n,
                                        color,
                                    );
                                    if active && !selected {
                                        p.rect_filled(
                                            Rect::from_center_size(
                                                r.left_center() + vec2(1.7, 0.),
                                                vec2(3., card_h * 0.52),
                                            ),
                                            2,
                                            c.ok,
                                        );
                                    }
                                    if res
                                        .on_hover_cursor(CursorIcon::PointingHand)
                                        .on_hover_text(format!(
                                            "{n}  ·  近 15 分钟趋势\n近 1 小时达标 {pass}    P95  {p95}\n单击查看详情，不会切换线路"
                                        ))
                                        .clicked()
                                    {
                                        focus = Some(n.clone());
                                    }
                                }
                            }
                        });
                });
                if let Some(k)=toggle{self.folded[k] = !self.folded[k];}
                if let Some(n) = focus {
                    self.focus = if n == self.state.current {
                        None
                    } else {
                        Some(n)
                    };
                    self.reset_plot = true;
                }
                ui.spacing_mut().item_spacing.y = 5.;
                rule(ui, c);
                ui.horizontal(|ui| {
                    let (r, _) = ui.allocate_exact_size(vec2(18., 20.), Sense::hover());
                    icon(ui.painter(), r.center(), 4, c.blue);
                    ui.label(RichText::new(self.cfg.strategy.mode.title()).font(font(14.)));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if segment(ui, c, "配置 ›", false) {
                            self.screen(4);
                        }
                    });
                });
                let m = &self.cfg.monitor;
                if !short {
                    small(
                        ui,
                        c,
                        format!(
                            "每 {} 秒检测，连续 {} 轮异常切换",
                            m.interval, m.failure_threshold
                        ),
                    );
                }
            });
    }

    pub fn overview(&mut self, ui: &mut Ui) {
        let c = self.c;
        let n = self.observed().to_owned();
        let compact = ui.ctx().screen_rect().height() < 735. || self.dense;
        let narrow = ui.available_width() < 695.;
        let last = self.state.last.as_ref();
        let v = last.and_then(|r| r.values.get(&n).copied());
        let (r, _) = ui.allocate_exact_size(
            vec2(ui.available_width(), if compact { 63. } else { 88. }),
            Sense::hover(),
        );
        let p = ui.painter();
        let clr = match v {
            Some(0) => c.bad,
            Some(ms) if ms > self.cfg.monitor.max_latency => c.warn,
            _ if self.dark => c.text,
            _ => c.blue,
        };
        let m = if compact { 2. } else { 7. };
        text(
            p,
            r.left(),
            r.top() + m,
            Align2::LEFT_TOP,
            if self.stale() {
                "上次延迟"
            } else {
                "当前延迟"
            },
            13.,
            c.muted,
        );
        let num = v.map_or("—".into(), |x| {
            if x == 0 {
                "失败".into()
            } else {
                x.to_string()
            }
        });
        let sz = if compact || narrow { 35. } else { 48. };
        let digit = p.text(
            pos2(r.left(), r.bottom() + 1.),
            Align2::LEFT_BOTTOM,
            &num,
            font(if num.len() >= 5 { sz * 0.85 } else { sz }),
            clr,
        );
        if v.is_some_and(|x| x > 0) {
            text(
                p,
                digit.right() + 6.,
                digit.bottom() - 10.,
                Align2::LEFT_BOTTOM,
                "ms",
                17.,
                c.muted,
            );
        }
        let t = now() - 3600;
        let s = data::stats(
            &self.history[self.history.partition_point(|r| r.at < t)..],
            &n,
        );
        let last_count = if self.state.current == n {
            last.map_or("—".into(), |r| {
                format!("{} / {} 轮", r.bad, self.cfg.monitor.failure_threshold)
            })
        } else {
            format!("{} 次", s.count - s.ok)
        };
        for (i, (label, val)) in [
            ("1 小时达标率", rate(s.good, s.count)),
            (
                "1 小时 P95",
                if s.ok == 0 {
                    "—".into()
                } else {
                    format!("{} ms", s.p95)
                },
            ),
            (
                if self.state.current == n {
                    "连续异常"
                } else {
                    "1 小时失败"
                },
                last_count,
            ),
        ]
        .iter()
        .enumerate()
        {
            let x = r.left() + r.width() * [0.295, 0.55, 0.806][i];
            let pad = if narrow { 13. } else { 25. };
            p.vline(x, (r.top() + 12.)..=(r.bottom() - 9.), (1., c.border));
            text(
                p,
                x + pad,
                r.top() + m + 3.,
                Align2::LEFT_TOP,
                label,
                12.5,
                c.muted,
            );
            let (num, unit) = if let Some(v) = val.strip_suffix('%') {
                (v, "%")
            } else if let Some(v) = val.strip_suffix(" ms") {
                (v, "ms")
            } else if let Some(v) = val.strip_suffix(" 轮") {
                (v, "轮")
            } else {
                (val.as_str(), "")
            };
            let g = p.text(
                pos2(x + pad, r.bottom() - m - 4.),
                Align2::LEFT_BOTTOM,
                num,
                font(if narrow || compact { 18. } else { 24. }),
                c.text,
            );
            if !unit.is_empty() {
                text(
                    p,
                    g.right() + 4.,
                    g.bottom() - 3.,
                    Align2::LEFT_BOTTOM,
                    unit,
                    13.,
                    c.muted,
                );
            }
            if i == 2 && self.state.current == n && !self.stale() {
                let count = self.cfg.monitor.failure_threshold;
                let bad = last.map_or(0, |r| r.bad);
                let w = (r.right() - x - pad - 4.) / count as f32;
                for j in 0..count {
                    p.rect_filled(
                        Rect::from_min_size(
                            pos2(x + pad + w * j as f32, r.bottom() - 2.),
                            vec2((w - 2.).max(1.), 3.),
                        ),
                        1,
                        if j < bad { c.warn } else { c.border },
                    );
                }
            }
        }
        self.chart(ui, false);
        self.timeline(ui, true);
    }
    pub fn timeline(&mut self, ui: &mut Ui, brief: bool) {
        let c = self.c;
        let today = dt(now(), "%F");
        let total = self
            .events
            .iter()
            .take_while(|r| dt(r.at, "%F") == today)
            .filter(|r| r.switched())
            .count();
        ui.horizontal(|ui| {
            title(
                ui,
                if brief {
                    "最近切换"
                } else {
                    "事件时间线"
                },
            );
            small(ui, c, format!("今日 {} 次切换", total));
            if brief {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if segment(ui, c, "全部记录  ›", false) {
                        self.filter = 0;
                        self.screen(3);
                    }
                });
            }
        });
        if brief {
            let list: Vec<_> = self
                .events
                .iter()
                .filter(|r| r.switched())
                .take(3)
                .collect();
            if list.is_empty() {
                small(ui, c, "尚无已确认的切换");
            }
            if let Some(r) = event_list(ui, c, &list, true) {
                self.selected = Some(r);
                self.filter = 0;
                self.screen(3);
            }
        }
    }
}
pub fn delta(r: &Record) -> Option<i64> {
    if !r.switched() {
        return None;
    }
    let from = *r.values.get(&r.before)?;
    let to = *r.values.get(&r.current)?;
    (from > 0 && to > 0).then_some(i64::from(from) - i64::from(to))
}
pub fn event_list(ui: &mut Ui, c: Colors, rows: &[&Record], brief: bool) -> Option<Record> {
    let mut clicked = None;
    let tight = ui.ctx().screen_rect().height() < 735.;
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.y = 0.;
        let mut date = String::new();
        for (i, r) in rows.iter().enumerate() {
            let key = dt(r.at, "%Y-%m-%d");
            if !brief && date != key {
                date = key;
                let (day, _) =
                    ui.allocate_exact_size(vec2(ui.available_width(), 31.), Sense::hover());
                ui.painter().rect_filled(day, 7, c.soft);
                text(
                    ui.painter(),
                    day.left() + 12.,
                    day.center().y,
                    Align2::LEFT_CENTER,
                    &date,
                    13.,
                    c.muted,
                );
            }
            let (a, res) = ui.allocate_exact_size(
                vec2(
                    ui.available_width(),
                    if brief {
                        if tight { 46. } else { 57. }
                    } else {
                        67.
                    },
                ),
                Sense::click(),
            );
            if !ui.is_rect_visible(a) {
                continue;
            }
            let p = ui.painter();
            let mid = a.center().y;
            if res.hovered() || res.has_focus() {
                p.rect_filled(a, 8, c.soft);
            }
            let x = |ratio: f32| a.left() + a.width() * ratio;
            let cx = a.left() + 17.;
            let node = pos2(cx, mid);
            let color = if r.switched() {
                if i == 0 { c.blue } else { c.muted }
            } else if r.kind.contains("异常") || r.kind.contains("未确认") || r.kind == "无健康备选"
            {
                c.warn
            } else {
                c.muted
            };
            if i > 0 && (brief || dt(rows[i - 1].at, "%F") == date) {
                p.vline(cx, a.top()..=mid - 14., (1., c.border));
            }
            if i + 1 < rows.len() && (brief || dt(rows[i + 1].at, "%F") == date) {
                p.vline(cx, (mid + 14.)..=a.bottom(), (1., c.border));
            }
            p.circle_filled(node, 14., c.surface.lerp_to_gamma(color, 0.11));
            icon(p, node, if r.switched() { 3 } else { 7 }, color);
            let stamp = dt(
                r.at,
                if !brief || dt(r.at, "%F") == dt(now(), "%F") {
                    "%H:%M:%S"
                } else {
                    "%m-%d %H:%M:%S"
                },
            );
            text(
                p,
                a.left() + 40.,
                mid - if brief { 0. } else { 10. },
                Align2::LEFT_CENTER,
                &stamp,
                12.5,
                c.muted,
            );
            let route = if r.before.is_empty() {
                if r.current.is_empty() {
                    r.kind.clone()
                } else {
                    r.current.clone()
                }
            } else if r.current == r.before {
                r.current.clone()
            } else {
                format!("{}  →  {}", r.before, r.current)
            };
            let short = a.width() < 720.;
            if brief && !short {
                text(p, x(0.217), mid, Align2::LEFT_CENTER, &r.kind, 13., c.muted);
            }
            if !brief {
                text(
                    p,
                    a.left() + 40.,
                    mid + 11.,
                    Align2::LEFT_CENTER,
                    &r.kind,
                    12.,
                    color,
                );
            }
            let start = if !brief {
                x(0.213)
            } else if short {
                x(0.265)
            } else {
                x(0.355)
            };
            let width = if brief { 0.58 } else { 0.546 };
            let dy = if brief { 0. } else { 10. };
            clipped(
                p,
                Rect::from_min_max(pos2(start, mid - 12. - dy), pos2(x(width), mid + 12. - dy)),
                &route,
                c.text,
            );
            if !brief {
                clipped(
                    p,
                    Rect::from_min_max(pos2(start, mid + 2.), pos2(x(0.815), mid + 24.)),
                    &r.reason,
                    c.muted,
                );
            }
            let val = if r.values.is_empty() {
                "—".into()
            } else if r.before == r.current {
                latency(r, &r.before)
            } else {
                format!("{}  →  {}", latency(r, &r.before), latency(r, &r.current))
            };
            clipped(
                p,
                Rect::from_min_max(
                    pos2(x(width) + 5., mid - dy - 12.),
                    pos2(x(0.837), mid - dy + 12.),
                ),
                &val,
                c.text,
            );
            let gain = delta(r);
            if let Some(ms) = gain {
                let value = match ms.cmp(&0) {
                    std::cmp::Ordering::Greater => format!("↓ {ms} ms"),
                    std::cmp::Ordering::Less => format!("↑ {} ms", -ms),
                    std::cmp::Ordering::Equal => "延迟持平".into(),
                };
                text(
                    p,
                    a.right() - 27.,
                    mid + 10.,
                    Align2::RIGHT_CENTER,
                    value,
                    12.,
                    if ms > 0 {
                        c.ok
                    } else if ms < 0 {
                        c.warn
                    } else {
                        c.muted
                    },
                );
            }
            text(
                p,
                a.right() - 27.,
                if gain.is_some() { mid - 9. } else { mid },
                Align2::RIGHT_CENTER,
                if r.switched() {
                    "已确认"
                } else if r.kind == "切换未确认" {
                    "未确认"
                } else {
                    "详情"
                },
                13.,
                if r.switched() { c.ok } else { color },
            );
            text(
                p,
                a.right() - 8.,
                mid,
                Align2::RIGHT_CENTER,
                "›",
                18.,
                c.muted,
            );
            if res
                .on_hover_cursor(CursorIcon::PointingHand)
                .on_hover_text(format!("{stamp}  ·  {}\n{route}\n{}", r.kind, r.reason))
                .clicked()
            {
                clicked = Some((*r).clone());
            }
        }
    });
    clicked
}
