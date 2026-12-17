use super::*;
use clash_node_watch::display::interval_fraction;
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
    let mut run = Vec::new();
    let paint = |run: &mut Vec<Pos2>| {
        if let Some(&end) = run.last() {
            let curve = overview::smooth_path(run);
            if curve.len() > 1 {
                p.add(overview::wash(
                    &curve,
                    area.bottom(),
                    area.height(),
                    col.gamma_multiply(0.20),
                ));
                p.add(Shape::line(curve, (1.55, col)));
            }
            p.circle_filled(end, 1.85, col);
            run.clear();
        }
    };
    let mut prev = None;
    for r in &rows {
        if prev.is_some_and(|at| r.elapsed_since(at).is_none()) {
            paint(&mut run);
        }
        prev = Some(r.at);
        let Some(v) = r.values.get(n).filter(|&&v| v > 0) else {
            paint(&mut run);
            continue;
        };
        let x = area.left()
            + ((r.at - first.at) as f32 / (last.at - first.at).max(1) as f32) * area.width();
        let y = area.bottom() - area.height() * (*v as f32 / max as f32);
        run.push(pos2(x, y));
    }
    paint(&mut run);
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
        let start = now() - 900;
        let recent = &self.history[self.history.partition_point(|r| r.at < start)..];
        let open = reveal(
            ui.ctx(),
            "node-list",
            (self.page, self.dark, &self.state.current),
            0.48,
        );
        let mut order = 0;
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
        let tall = self.tray_options.layout == 0;
        let compact = ui.available_height() < 250.;
        ui.spacing_mut().item_spacing.y = if compact { 1. } else { 2. };
        ui.spacing_mut().button_padding.y = 3.;
        ui.spacing_mut().interact_size.y = 26.;
        let row_height = ((ui.available_height() - if compact { 62. } else { 82. }) / 4.)
            .clamp(29., if tall { 94. } else { 46. });
        vertical_scroll()
            .id_salt("watch-list")
            .max_height(ui.available_height().max(175.))
            .show(ui, |ui| {
                for (k, tier) in [&self.cfg.nodes.primary, &self.cfg.nodes.backup]
                    .into_iter()
                    .enumerate()
                {
                    if tier.is_empty() {
                        continue;
                    }
                    if k == 1 && tall && ui.ctx().screen_rect().height() >= 660. {
                        ui.add_space(15.);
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
                        let (r, res) = ui.allocate_exact_size(
                            vec2(ui.available_width(), row_height),
                            Sense::click(),
                        );
                        let p = ui.painter();
                        let hover = hover_amount(ui, &res);
                        let selected = self.focus.as_ref() == Some(n);
                        let bg = if active {
                            c.tint
                        } else {
                            c.bg.lerp_to_gamma(c.soft, hover)
                        };
                        let row_t = if motion(ui.ctx()) == 2 {
                            (open * 1.5 - (order as f32) * 0.12).clamp(0., 1.)
                        } else {
                            1.
                        };
                        order = (order + 1).min(4);
                        p.rect_filled(r, 8, bg);
                        if selected || res.has_focus() {
                            p.rect_stroke(r, 8, (1., c.accent), StrokeKind::Inside);
                        }
                        let y = r.center().y;
                        if active && !tall {
                            p.rect_filled(
                                Rect::from_center_size(pos2(r.left() + 2., y), vec2(3., 19.)),
                                2,
                                c.accent,
                            );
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
                        if tall {
                            let name_box =
                                Rect::from_min_max(r.min + vec2(12., 2.), pos2(r.right() - 96., y));
                            let label = if active {
                                "在用"
                            } else if col == c.warn {
                                "偏慢"
                            } else {
                                ""
                            };
                            let space = if label.is_empty() { 0. } else { 37. };
                            let name_area = name_box.with_max_x(name_box.right() - space);
                            let galley = p.layout_no_wrap(n.to_owned(), font(16.), c.text);
                            let end = name_area.left() + galley.size().x.min(name_area.width());
                            p.with_clip_rect(name_area.intersect(p.clip_rect())).galley(
                                pos2(
                                    name_area.left(),
                                    name_area.center().y - galley.size().y * 0.5,
                                ),
                                galley,
                                c.text,
                            );
                            if !label.is_empty() {
                                text(
                                    p,
                                    end + 8.,
                                    name_box.center().y,
                                    Align2::LEFT_CENTER,
                                    label,
                                    12.,
                                    if active { c.accent } else { c.warn },
                                );
                            }
                            label_at(
                                p,
                                pos2(r.right() - 12., name_box.center().y),
                                Align2::RIGHT_CENTER,
                                val,
                                15.,
                                if active && col == c.text {
                                    c.accent
                                } else {
                                    col
                                },
                            );
                            let area = Rect::from_min_size(
                                pos2(r.left() + 13., y + 3.),
                                vec2((r.width() * 0.40).min(132.), (r.height() * 0.31).min(27.)),
                            );
                            let ink = if col != c.text {
                                col
                            } else if active {
                                c.accent
                            } else {
                                c.ok
                            };
                            if row_t > 0. {
                                spark(
                                    &p.with_clip_rect(
                                        area.expand(2.)
                                            .with_max_x(area.left() + area.width() * row_t)
                                            .intersect(p.clip_rect()),
                                    ),
                                    area,
                                    recent,
                                    n,
                                    ink,
                                );
                            }
                            let tag = if stale {
                                "上次"
                            } else if v == Some(0) {
                                "失败"
                            } else if col == c.warn {
                                "偏慢"
                            } else if n == &self.state.recommendation {
                                "优选"
                            } else {
                                "稳定"
                            };
                            let note = self
                                .state
                                .quality
                                .get(n)
                                .map_or_else(|| tag.to_owned(), |q| format!("{tag}   {q} 分"));
                            text(
                                p,
                                r.right() - 12.,
                                area.center().y,
                                Align2::RIGHT_CENTER,
                                note,
                                12.5,
                                if active { c.accent } else { c.muted },
                            );
                        } else {
                            let spark_w = if r.width() > 245. { 61. } else { 41. };
                            let ink = if active {
                                c.blue
                            } else if col != c.text {
                                col
                            } else if k == 0 {
                                c.ok
                            } else {
                                c.accent
                            };
                            let area = Rect::from_center_size(
                                pos2(r.right() - spark_w * 0.5 - 7., y),
                                vec2(spark_w - 4., r.height() * 0.58),
                            );
                            let clip = Rect::from_min_size(
                                area.min - vec2(2., 2.),
                                vec2((area.width() + 4.) * row_t, area.height() + 4.),
                            )
                            .intersect(p.clip_rect());
                            if clip.is_positive() {
                                spark(&p.with_clip_rect(clip), area, recent, n, ink);
                            }
                            label_at(
                                p,
                                pos2(r.right() - spark_w - 14., y),
                                Align2::RIGHT_CENTER,
                                val,
                                13.,
                                if active && col == c.text { c.blue } else { col },
                            );
                            let status = if active {
                                "在用"
                            } else if !stale && v.is_some_and(|x| x > self.cfg.monitor.max_latency)
                            {
                                "偏慢"
                            } else {
                                ""
                            };
                            text(
                                p,
                                r.right() - spark_w - 91.,
                                y,
                                Align2::RIGHT_CENTER,
                                status,
                                13.,
                                if active { c.blue } else { col },
                            );
                            clipped(
                                p,
                                Rect::from_min_max(
                                    r.min + vec2(10., 0.),
                                    r.max
                                        - vec2(
                                            spark_w + if status.is_empty() { 90. } else { 122. },
                                            0.,
                                        ),
                                ),
                                n,
                                c.text,
                            );
                        }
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
    fn hero(&mut self, ui: &mut Ui) {
        let c = self.c;
        let n = &self.state.current;
        let val = self
            .state
            .last
            .as_ref()
            .and_then(|r| r.values.get(n))
            .copied();
        let stale = self.stale();
        let ink = match val {
            _ if stale => c.muted,
            Some(0) => c.bad,
            Some(v) if v > self.cfg.monitor.max_latency => c.warn,
            _ => c.blue,
        };
        let t = now() - 3600;
        let stats = data::stats(
            &self.history[self.history.partition_point(|r| r.at < t)..],
            n,
        );
        let tight = ui.ctx().screen_rect().height() < 735. || self.dense;
        let h = if tight { 106. } else { 137. };
        let open = reveal(ui.ctx(), "instrument", (self.page, self.dark, n), 0.72);
        let change = reveal(
            ui.ctx(),
            "reading",
            (val, stale, self.state.locked, &self.state.next_check),
            0.33,
        );
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), h), Sense::hover());
        let p = ui.painter();
        let center = pos2(r.left() + h * 0.61, r.center().y);
        let radius = h * 0.47;
        let due = if self.capture && self.preview {
            self.state
                .last
                .as_ref()
                .map_or(0, |r| r.at.saturating_add(self.cfg.monitor.interval as i64))
        } else {
            self.state.due
        };
        let remaining = (due - now()).max(0);
        let timed = !stale && due > 0 && self.state.next_check.is_empty();
        let progress = if timed {
            interval_fraction(remaining, self.cfg.monitor.interval)
        } else {
            0.
        };
        let sweep = progress * open;
        let point = |v: f32, offset: f32| {
            center + Vec2::angled((130. + 280. * v).to_radians()) * (radius - offset)
        };
        p.circle_filled(center, radius - 1., c.surface.lerp_to_gamma(ink, 0.055));
        for i in 0..60 {
            let x = i as f32 / 60.;
            let col = if x < sweep {
                c.blue.lerp_to_gamma(c.accent, x)
            } else {
                c.border
            };
            p.line_segment([point(x, 0.), point(x + 1. / 60., 0.)], (4., col));
            if !tight && i % 3 == 0 {
                p.line_segment(
                    [point(x, 6.), point(x, if i % 15 == 0 { 11. } else { 9. })],
                    (1., col),
                );
            }
        }
        if timed {
            let tip = point(sweep, 0.);
            p.circle_filled(tip, 10., c.accent.gamma_multiply(0.1));
            p.circle_filled(tip, 7., c.accent.gamma_multiply(0.2));
            p.circle_filled(tip, 4., c.accent);
            p.circle_filled(tip, 2., c.surface);
        }
        let value = match val {
            None => "—".to_owned(),
            Some(0) => "失败".to_owned(),
            Some(v) => v.to_string(),
        };
        let sz = if value.chars().count() > 3 {
            h * 0.196
        } else {
            h * 0.282
        };
        label_at(
            p,
            center + vec2(0., -2. + (1. - change) * 5.),
            Align2::CENTER_CENTER,
            &value,
            sz,
            ink,
        );
        let caption = if self.state.paused {
            "已暂停".to_owned()
        } else if stale {
            "上次结果".into()
        } else if due <= 0 {
            "延迟".into()
        } else if remaining == 0 {
            "检测中".into()
        } else if !timed {
            "复核中".into()
        } else {
            format!("{remaining}s")
        };
        text(
            p,
            center.x,
            center.y + h * 0.38,
            Align2::CENTER_CENTER,
            caption,
            12.,
            c.muted,
        );
        let x0 = r.left() + h * 1.34;
        let w = (r.right() - x0) / 4.;
        let percent = rate(stats.good, stats.count);
        let failed = stats.count - stats.ok;
        let status = if self.state.paused {
            "已暂停"
        } else if !self.cfg.monitor.enabled {
            "已关闭"
        } else if stale || val.is_none() {
            "待更新"
        } else if !self.state.next_check.is_empty() {
            "复核中"
        } else if val == Some(0) {
            "失败"
        } else if ink == c.warn {
            "偏慢"
        } else if self.state.level > 0 {
            "需关注"
        } else {
            "正常"
        };
        let metrics = [
            (
                "线路状态",
                status.to_owned(),
                if self.state.level > 0 && ink == c.blue {
                    c.warn
                } else {
                    ink
                },
            ),
            (
                "近 1 小时达标",
                percent,
                if stats.count == 0 {
                    c.muted
                } else if stats.good < stats.count {
                    c.text
                } else {
                    c.ok
                },
            ),
            ("P95 延迟", overview::readable(stats.p95), c.text),
            (
                "失败次数",
                if stats.count == 0 {
                    "—".into()
                } else {
                    failed.to_string()
                },
                if failed > 0 { c.bad } else { c.text },
            ),
        ];
        for (i, (label, v, col)) in metrics.iter().enumerate() {
            let x = x0 + i as f32 * w;
            if i > 0 {
                p.vline(x - 16., r.top() + 6. ..=r.center().y + 6., (1., c.border));
            }
            text(
                p,
                x,
                r.top() + 12.,
                Align2::LEFT_CENTER,
                label,
                13.,
                c.muted,
            );
            let pos = pos2(x, r.top() + if tight { 42. } else { 48. });
            let (value, unit) = match i {
                2 => (v.as_str(), if stats.ok > 0 { "ms" } else { "" }),
                3 => (v.as_str(), if stats.count > 0 { "次" } else { "" }),
                _ => (v.as_str(), ""),
            };
            let bounds = p.text(
                pos,
                Align2::LEFT_CENTER,
                value,
                digits(self.tray_options.digits, if tight { 20. } else { 24. }),
                *col,
            );
            text(
                p,
                bounds.right() + 5.,
                bounds.bottom() - 9.,
                Align2::LEFT_CENTER,
                unit,
                13.,
                c.muted,
            );
        }
        if val.is_some_and(|v| v > 0) {
            text(
                p,
                center.x,
                center.y + h * 0.17,
                Align2::CENTER_CENTER,
                "ms",
                12.,
                c.muted,
            );
        }
        let bar = Rect::from_min_max(pos2(x0, r.bottom() - 36.), r.max);
        ui.scope_builder(
            UiBuilder::new()
                .max_rect(bar)
                .layout(Layout::left_to_right(Align::Center).with_main_wrap(true)),
            |ui| self.connection_bar(ui),
        );
    }

    fn reading(&mut self, ui: &mut Ui, compact: bool) {
        let c = self.c;
        let n = &self.state.current;
        let last = self
            .state
            .last
            .as_ref()
            .and_then(|r| r.values.get(n))
            .copied();
        let stale = self.stale();
        let ink = match last {
            _ if stale => c.muted,
            Some(0) => c.bad,
            Some(ms) if ms > self.cfg.monitor.max_latency => c.warn,
            _ => c.accent,
        };
        let val = last.map_or_else(|| "—".into(), overview::readable);
        let val = if last == Some(0) {
            "失败".to_owned()
        } else {
            val
        };
        let start = now() - 3600;
        let stats = data::stats(
            &self.history[self.history.partition_point(|r| r.at < start)..],
            n,
        );
        let change = reveal(
            ui.ctx(),
            "hero-reading",
            (last, stale, n, self.theme_id),
            0.3,
        );
        let compact_height = ui.ctx().screen_rect().height() < 660. || self.dense;
        let h = if compact {
            76.
        } else if compact_height {
            154.
        } else {
            200.
        };
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), h), Sense::hover());
        let p = ui.painter();
        let f = self.tray_options.digits;
        let size = if compact {
            35.
        } else if compact_height {
            68.
        } else {
            84.
        };
        let size = if val.chars().count() > 3 {
            size * 0.68
        } else {
            size
        };
        let mid = if compact {
            r.center().y + 6.
        } else {
            r.top() + h * 0.23
        };
        let b = p.text(
            pos2(r.left(), mid + (1. - change) * 5.),
            Align2::LEFT_CENTER,
            &val,
            digits(f, size),
            ink,
        );
        if last.is_some_and(|v| v > 0) {
            text(
                p,
                b.right() + 7.,
                mid + size * 0.18,
                Align2::LEFT_CENTER,
                "ms",
                if compact { 14. } else { 18. },
                c.muted,
            );
        }
        if !compact {
            let note = if stale {
                "上次采样，仅供参考"
            } else if self.state.locked {
                "已锁定，继续测速"
            } else if self.state.level > 0 || ink == c.warn || ink == c.bad {
                "线路需要关注"
            } else {
                "线路正常，保持当前节点"
            };
            label_at(
                p,
                pos2(r.right(), mid - 11.),
                Align2::RIGHT_CENTER,
                note,
                15.,
                c.text,
            );
            let due = if self.state.due > 0 && !stale {
                format!(
                    "{} 秒后{}",
                    (self.state.due - now()).max(0),
                    if self.state.next_check.is_empty() {
                        "检测"
                    } else {
                        "复核"
                    }
                )
            } else {
                format!("每 {} 秒检测", self.cfg.monitor.interval)
            };
            text(
                p,
                r.right(),
                mid + 16.,
                Align2::RIGHT_CENTER,
                due,
                13.,
                c.muted,
            );
        }
        let inset = 0.;
        if !compact {
            let boundary = c.border.gamma_multiply(0.65);
            p.hline(r.x_range(), r.center().y, (1., boundary));
            p.hline(r.x_range(), r.bottom(), (1., boundary));
        }
        let w = (r.width() - 2. * inset) / if compact { 4. } else { 3. };
        let y = r.bottom()
            - if compact {
                49.
            } else if compact_height {
                53.
            } else {
                63.
            };
        let p95 = if stats.ok == 0 {
            "—".to_owned()
        } else {
            format!("{} ms", stats.p95)
        };
        let failures = if stats.count == 0 {
            "—".to_owned()
        } else {
            (stats.count - stats.ok).to_string()
        };
        for (i, (name, value)) in [
            ("近 1 小时达标", rate(stats.good, stats.count)),
            ("延迟 P95", p95),
            ("失败次数", failures),
        ]
        .into_iter()
        .enumerate()
        {
            let x = r.left() + inset + w * (i + usize::from(compact)) as f32;
            text(p, x, y, Align2::LEFT_CENTER, name, 13., c.muted);
            p.text(
                pos2(x, y + 29.),
                Align2::LEFT_CENTER,
                value,
                digits(f, if compact_height { 21. } else { 24. }),
                if i == 2 && stats.count > stats.ok {
                    c.bad
                } else {
                    c.text
                },
            );
        }

        if compact
            || self.state.locked
            || !self.state.next_check.is_empty()
            || self.state.follows_group == Some(true)
            || self.cfg.strategy.trial_until > now()
        {
            self.connection_bar(ui);
        }
    }
    fn split_overview(&mut self, ui: &mut Ui) {
        let c = self.c;
        let width = ui.available_width();
        let left = (width * 0.314).clamp(236., 365.);
        let gap = if width < 900. { 30. } else { 50. };
        let right = width - left - gap;
        let h = ui.available_height();
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            ui.allocate_ui_with_layout(vec2(left, h), Layout::top_down(Align::Min), |ui| {
                ui.set_width(left);
                ui.spacing_mut().item_spacing.x = 9.;
                ui.allocate_ui_with_layout(
                    vec2(left, h - 51.),
                    Layout::top_down(Align::Min),
                    |ui| {
                        ui.set_height(h - 51.);
                        self.monitor_panel(ui);
                    },
                );
                let (rect, link) = ui.allocate_exact_size(vec2(left, 36.), Sense::click());
                let hover = hover_amount(ui, &link);
                let p = ui.painter();
                p.rect_filled(rect, 9, c.bg.lerp_to_gamma(c.tint, hover));
                text(
                    p,
                    rect.left() + 13.,
                    rect.center().y,
                    Align2::LEFT_CENTER,
                    "管理全部节点",
                    14.,
                    c.accent,
                );
                text(
                    p,
                    rect.right() - 14. + hover * 3.,
                    rect.center().y,
                    Align2::RIGHT_CENTER,
                    "›",
                    19.,
                    c.accent,
                );
                if link.has_focus() {
                    p.rect_stroke(rect, 9, (1., c.accent), StrokeKind::Inside);
                }
                if link.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                    self.screen(1);
                }
            });
            ui.allocate_ui_with_layout(vec2(right, h), Layout::top_down(Align::Min), |ui| {
                ui.set_width(right);
                ui.spacing_mut().item_spacing = vec2(8., if h < 620. { 6. } else { 10. });
                ui.add_space(6.);
                self.header(ui);
                self.reading(ui, false);
                ui.add_space(4.);
                // The plot fills the space left after the status, legend and last switch.
                let footer = recent_height(ui) + 6. + 2. * ui.spacing().item_spacing.y;
                self.chart(ui, false, footer);
                ui.add_space(5.);
                rule(ui, c);
                let list: Vec<_> = self
                    .events
                    .iter()
                    .filter(|r| r.switched())
                    .take(1)
                    .collect();
                if list.is_empty() {
                    ui.horizontal(|ui| {
                        small(ui, c, "暂无已确认的切换");
                        if ui.link("全部记录  ›").clicked() {
                            self.screen(3);
                        }
                    });
                } else if let Some(r) = event_list(ui, c, &list, true, &self.history) {
                    self.selected = Some(r);
                    self.filter = 0;
                    self.screen(3);
                }
            });
        });
    }
    pub fn overview(&mut self, ui: &mut Ui) {
        if self.tray_options.layout == 0 {
            self.split_overview(ui);
            return;
        }

        let c = self.c;
        c.card().show(ui, |ui| {
            if self.tray_options.layout == 1 {
                self.reading(ui, true)
            } else {
                self.hero(ui)
            }
        });
        let width = ui.available_width();
        let side = (width * 0.306).clamp(263., 335.);
        let gap = ui.spacing().item_spacing.x;
        let main = width - side - gap;
        ui.horizontal_top(|ui| {
            let chart =
                ui.allocate_ui_with_layout(vec2(main, 0.), Layout::top_down(Align::Min), |ui| {
                    ui.set_width(main);
                    self.chart(ui, false, 0.);
                });
            let h = chart.response.rect.height();
            ui.allocate_ui_with_layout(vec2(side, h), Layout::top_down(Align::Min), |ui| {
                ui.set_width(side);
                c.card().show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.set_height(h - 24.);
                    self.monitor_panel(ui)
                });
            });
        });
        c.card().show(ui, |ui| {
            ui.set_width(ui.available_width());
            self.timeline(ui, true)
        });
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
fn recent_height(ui: &Ui) -> f32 {
    if ui.ctx().screen_rect().height() < 735. {
        38.
    } else {
        43.
    }
}

pub fn event_list(
    ui: &mut Ui,
    c: Colors,
    rows: &[&Record],
    brief: bool,
    history: &[Record],
) -> Option<Record> {
    let mut clicked = None;
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.y = 0.;
        let mut date = String::new();
        let appear = reveal(
            ui.ctx(),
            if brief { "recents" } else { "events" },
            (rows.first().map(|r| r.at), rows.len()),
            0.4,
        );
        for (index, r) in rows.iter().enumerate() {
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
                for (x, s) in [
                    (0.14, "事件"),
                    (0.32, "线路"),
                    (0.53, "原因"),
                    (0.86, "切后表现"),
                ] {
                    text(
                        ui.painter(),
                        day.left() + day.width() * x,
                        day.center().y,
                        Align2::LEFT_CENTER,
                        s,
                        12.,
                        c.muted,
                    );
                }
            }
            let (a, res) = ui.allocate_exact_size(
                vec2(
                    ui.available_width(),
                    if brief { recent_height(ui) } else { 47. },
                ),
                Sense::click(),
            );
            if !ui.is_rect_visible(a) {
                continue;
            }
            let mut painter = ui.painter().clone();
            painter.multiply_opacity(stagger(ui, appear, index));
            let p = &painter;
            let mid = a.center().y;
            let hover = hover_amount(ui, &res);
            if hover > 0. {
                p.rect_filled(
                    a.shrink2(vec2(0., 1.)),
                    8,
                    c.surface.lerp_to_gamma(c.tint, hover * 0.75),
                );
            }
            let x = |ratio: f32| a.left() + a.width() * ratio;
            if !brief {
                p.hline(a.x_range(), a.top(), (1., c.border));
            }
            let stamp = dt(
                r.at,
                if !brief || dt(r.at, "%F") == dt(now(), "%F") {
                    "%H:%M:%S"
                } else {
                    "%m-%d %H:%M:%S"
                },
            );
            if brief {
                icon(p, pos2(a.left() + 10., mid), 3, c.accent);
            }
            text(
                p,
                a.left() + if brief { 27. } else { 9. },
                mid,
                Align2::LEFT_CENTER,
                &stamp,
                12.5,
                c.muted,
            );
            if !brief {
                clipped(
                    p,
                    a.with_min_x(x(0.14)).with_max_x(x(0.31)),
                    &r.kind,
                    if r.kind == "切换未确认" {
                        c.bad
                    } else {
                        c.text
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
            let start = x(if brief { 0.22 } else { 0.32 });
            clipped(
                p,
                Rect::from_min_max(
                    pos2(start, a.top()),
                    pos2(x(if brief { 0.51 } else { 0.52 }), a.bottom()),
                ),
                &route,
                c.text,
            );
            clipped(
                p,
                Rect::from_min_max(
                    pos2(x(if brief { 0.52 } else { 0.53 }), a.top()),
                    pos2(x(0.81), a.bottom()),
                ),
                r.reason.split("，回读确认").next().unwrap_or(&r.reason),
                c.muted,
            );
            let (label, ink) = protection::outcome_label(history, r, c);
            if !brief {
                text(
                    p,
                    a.right() - 8.,
                    mid,
                    Align2::RIGHT_CENTER,
                    "›",
                    16.,
                    c.accent,
                );
            }
            text(
                p,
                a.right() - if brief { 8. } else { 36. },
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
