use super::*;
use data::rate;
use overview::latency;

pub fn spark(p: &Painter, area: Rect, rows: &[Record], n: &str, col: Color32) {
    let rows: Vec<_> = rows.iter().filter(|r| r.regular()).collect();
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
            && r.elapsed_since(at).is_some()
        {
            p.line_segment([point, pt], (1.6, col));
        } else {
            p.circle_filled(pt, 1.25, col);
        }
        prev = Some((r.at, pt));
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
    fn monitor_panel(&mut self, ui: &mut Ui) {
        let c = self.c;
        let stale = self.stale();
        let last = self.state.last.as_ref();
        let good = self
            .cfg
            .names()
            .filter(|n| {
                last.and_then(|r| r.values.get(*n))
                    .is_some_and(|v| *v > 0 && *v <= self.cfg.monitor.max_latency)
            })
            .count();
        let r = ui.max_rect();
        ui.painter()
            .vline(r.left() - 12., r.y_range(), (1., c.border));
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
                )
            });
        });
        ui.spacing_mut().item_spacing.y = 2.;
        ScrollArea::vertical()
            .id_salt("watch-list")
            .max_height((ui.available_height() - 8.).max(180.))
            .show(ui, |ui| {
                for (k, tier) in [&self.cfg.nodes.primary, &self.cfg.nodes.backup]
                    .into_iter()
                    .enumerate()
                {
                    if tier.is_empty() {
                        continue;
                    }
                    let label = format!(
                        "{}   {}",
                        if k == 0 {
                            "优先节点"
                        } else {
                            "备用节点"
                        },
                        tier.len()
                    );
                    if segment(ui, c, &label, false) {
                        self.folded[k] = !self.folded[k];
                    }
                    if self.folded[k] {
                        continue;
                    }
                    for n in tier {
                        let active = n == &self.state.current;
                        let (r, res) =
                            ui.allocate_exact_size(vec2(ui.available_width(), 40.), Sense::click());
                        let p = ui.painter();
                        if res.hovered() || res.has_focus() || self.focus.as_ref() == Some(n) {
                            p.rect_filled(r, 4, c.soft);
                        }
                        let y = r.center().y;
                        if active {
                            p.vline(r.left() + 2., y - 8. ..=y + 8., (3., c.blue));
                        }
                        let v = last.and_then(|x| x.values.get(n)).copied();
                        let col = if stale {
                            c.muted
                        } else {
                            match v {
                                Some(0) => c.bad,
                                Some(x) if x > self.cfg.monitor.max_latency => c.warn,
                                _ => c.text,
                            }
                        };
                        let val = last.map_or_else(|| "—".into(), |x| latency(x, n));
                        text(p, r.right() - 6., y, Align2::RIGHT_CENTER, val, 14., col);
                        let status = if active {
                            "在用"
                        } else if !stale && v.is_some_and(|x| x > self.cfg.monitor.max_latency) {
                            "偏慢"
                        } else {
                            ""
                        };
                        text(
                            p,
                            r.right() - 87.,
                            y,
                            Align2::RIGHT_CENTER,
                            status,
                            13.,
                            if active { c.blue } else { col },
                        );
                        clipped(
                            p,
                            Rect::from_min_max(r.min + vec2(10., 0.), r.max - vec2(121., 0.)),
                            n,
                            c.text,
                        );
                        if res
                            .clone()
                            .on_hover_text(format!("{n} · 点击查看趋势，双击查看详情"))
                            .on_hover_cursor(CursorIcon::PointingHand)
                            .double_clicked()
                        {
                            self.node_detail = Some(n.clone());
                            self.page = 1;
                        } else if res.clicked() {
                            self.focus = (!active).then(|| n.clone());
                            self.reset_plot = true;
                        }
                    }
                }
            });
    }
    pub fn overview(&mut self, ui: &mut Ui) {
        let c = self.c;
        let n = self.observed().to_owned();
        let h = (ui.ctx().screen_rect().height() - 394.).clamp(324., 620.)
            + if self.compare { 44. } else { 0. };
        let width = ui.available_width();
        let side = (width * 0.30).clamp(235., 320.);
        ui.horizontal_top(|ui| {
            ui.allocate_ui_with_layout(
                vec2(width - side - 28., h),
                Layout::top_down(Align::Min),
                |ui| {
                    ui.set_width(width - side - 28.);
                    let last = self.state.last.as_ref();
                    let val = last.and_then(|r| r.values.get(&n)).copied();
                    let stale = self.stale();
                    let col = if stale {
                        c.muted
                    } else {
                        match val {
                            Some(0) => c.bad,
                            Some(x) if x > self.cfg.monitor.max_latency => c.warn,
                            _ => c.text,
                        }
                    };
                    let t = now() - 3600;
                    let stats = data::stats(
                        &self.history[self.history.partition_point(|r| r.at < t)..],
                        &n,
                    );
                    ui.horizontal(|ui| {
                        let value = val.map_or("—".into(), |v| {
                            if v == 0 {
                                "失败".into()
                            } else {
                                v.to_string()
                            }
                        });
                        ui.label(RichText::new(value).size(40.).color(col));
                        if val.is_some_and(|x| x > 0) {
                            small(ui, c, "ms");
                        }
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            small(
                                ui,
                                c,
                                format!(
                                    "近 1 小时达标 {}    ·    P95  {} ms",
                                    rate(stats.good, stats.count),
                                    overview::readable(stats.p95)
                                ),
                            );
                        });
                    });
                    self.connection_bar(ui);
                    self.chart(ui, false);
                },
            );
            ui.add_space(18.);
            ui.allocate_ui_with_layout(vec2(side, h), Layout::top_down(Align::Min), |ui| {
                self.monitor_panel(ui)
            });
        });
        self.timeline(ui, true);
        rule(ui, c);
        ui.horizontal_wrapped(|ui| {
            if segment(ui, c, self.cfg.strategy.mode.title(), false) {
                self.screen(4);
            }
            small(
                ui,
                c,
                format!(
                    "每 {} 秒检测   ·   {}",
                    self.cfg.monitor.interval,
                    self.cfg.condition()
                ),
            );
        });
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
            if let Some(r) = event_list(ui, c, &list, true, &self.history) {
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
pub fn event_list(
    ui: &mut Ui,
    c: Colors,
    rows: &[&Record],
    brief: bool,
    history: &[Record],
) -> Option<Record> {
    let mut clicked = None;
    let tight = ui.ctx().screen_rect().height() < 735.;
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.y = 0.;
        let mut date = String::new();
        for r in rows {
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
                        if tight { 38. } else { 43. }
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
            p.hline(a.x_range(), a.top(), (1., c.border));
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
                a.left() + 9.,
                mid - if brief { 0. } else { 10. },
                Align2::LEFT_CENTER,
                &stamp,
                12.5,
                c.muted,
            );
            if !brief {
                text(
                    p,
                    a.left() + 9.,
                    mid + 11.,
                    Align2::LEFT_CENTER,
                    &r.kind,
                    12.,
                    if r.kind == "切换未确认" {
                        c.bad
                    } else {
                        c.muted
                    },
                );
            }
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
            let start = x(0.18);
            clipped(
                p,
                Rect::from_min_max(pos2(start, a.top()), pos2(x(0.45), a.bottom())),
                &route,
                c.text,
            );
            clipped(
                p,
                Rect::from_min_max(pos2(x(0.46), a.top()), pos2(x(0.81), a.bottom())),
                r.reason.split("，回读确认").next().unwrap_or(&r.reason),
                c.muted,
            );
            let (label, ink) = protection::outcome_label(history, r, c);
            text(
                p,
                a.right() - 12.,
                mid,
                Align2::RIGHT_CENTER,
                label,
                13.,
                ink,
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
