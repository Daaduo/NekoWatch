use super::*;
use data::{rate, simulate};
use overview::latency;

fn number<T: egui::emath::Numeric>(
    ui: &mut Ui,
    c: Colors,
    label: &str,
    v: &mut T,
    range: std::ops::RangeInclusive<T>,
    unit: &str,
) {
    ui.horizontal(|ui| {
        let (rect, _) = ui.allocate_exact_size(vec2(105., 31.), Sense::hover());
        text(
            ui.painter(),
            rect.left(),
            rect.center().y,
            Align2::LEFT_CENTER,
            label,
            14.,
            c.text,
        );
        ui.spacing_mut().slider_width = (ui.available_width() - 170.).clamp(65., 218.);
        let log = range.end().to_f64() > 500.;
        ui.scope(|ui| {
            ui.spacing_mut().interact_size.y = 19.;
            ui.spacing_mut().slider_rail_height = 5.;
            let w = &mut ui.visuals_mut().widgets;
            for e in [&mut w.inactive, &mut w.hovered, &mut w.active] {
                e.bg_fill = c.border;
                e.fg_stroke = Stroke::new(2_f32, c.blue);
            }
            ui.add(
                Slider::new(v, range.clone())
                    .logarithmic(log)
                    .trailing_fill(true)
                    .show_value(false),
            );
        });
        ui.add_sized([100., 31.], DragValue::new(v).range(range).speed(1.));
        small(ui, c, unit);
    });
}
fn row_label(ui: &mut Ui, c: Colors, name: &str, value: impl Into<String>) {
    ui.horizontal(|ui| {
        let (rect, _) = ui.allocate_exact_size(vec2(112., 25.), Sense::hover());
        text(
            ui.painter(),
            rect.left(),
            rect.center().y,
            Align2::LEFT_CENTER,
            name,
            13.,
            c.muted,
        );
        ui.label(value.into());
    });
}
fn matches_record(r: &Record, filter: usize) -> bool {
    match filter {
        0 => r.switched() || r.kind == "切换未确认" || r.kind == "外部变更",
        1 => r.kind == "自动切换",
        2 => r.kind == "手动切换",
        3 => matches!(
            r.kind.as_str(),
            "无健康备选" | "全组异常" | "检测异常" | "切换未确认"
        ),
        _ => true,
    }
}

impl App {
    pub fn nodes(&mut self, ui: &mut Ui) {
        let c = self.c;
        c.card().show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                heading(ui, c, 1, "监测名单");
                small(ui, c, format!("{} / 16", self.draft.names().count()));
                let mut names: Vec<_> = self
                    .state
                    .all
                    .iter()
                    .filter(|n| !self.draft.names().any(|x| x == *n))
                    .cloned()
                    .collect();
                names.sort();
                if !names.contains(&self.pick) {
                    self.pick.clear();
                }
                ComboBox::from_id_salt("nodepick")
                    .width(193.)
                    .selected_text(if self.pick.is_empty() {
                        "选择 Clash 节点"
                    } else {
                        &self.pick
                    })
                    .show_ui(ui, |ui| {
                        if names.is_empty() {
                            small(ui, c, "暂无其他可选节点");
                        }
                        for n in names {
                            ui.selectable_value(&mut self.pick, n.clone(), n);
                        }
                    });
                if ui
                    .add_enabled(
                        !self.pick.is_empty() && self.draft.names().count() < 16,
                        Button::new("添加至备用"),
                    )
                    .clicked()
                {
                    self.draft.nodes.backup.push(std::mem::take(&mut self.pick));
                }
            });
            ui.horizontal_wrapped(|ui| {
                ui.add(
                    TextEdit::singleline(&mut self.node_query)
                        .desired_width(150.)
                        .hint_text("搜索节点名称"),
                );
                for (i, t) in ["全部节点", "异常", "使用中"].iter().enumerate() {
                    if segment(ui, c, t, self.node_filter == i) {
                        self.node_filter = i;
                    }
                }
                ui.separator();
                for (i, t) in ["名单顺序", "延迟优先", "达标率优先"].iter().enumerate()
                {
                    if segment(ui, c, t, self.node_sort == i) {
                        self.node_sort = i;
                    }
                }
                if (!self.node_query.is_empty() || self.node_sort != 0 || self.node_filter != 0)
                    && segment(ui, c, "清除", false)
                {
                    self.node_query.clear();
                    self.node_sort = 0;
                    self.node_filter = 0;
                }
            });
        });
        let query = self.node_query.trim().to_lowercase();
        let manual_order = self.node_sort == 0 && self.node_filter == 0 && query.is_empty();
        let mut move_to = None;
        let mut remove = None;
        for (idx, list) in [
            self.draft.nodes.primary.clone(),
            self.draft.nodes.backup.clone(),
        ]
        .iter()
        .enumerate()
        {
            c.card().show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    dot(ui, if idx == 0 { c.blue } else { c.ok });
                    title(
                        ui,
                        if idx == 0 {
                            "优先节点"
                        } else {
                            "备用节点"
                        },
                    );
                    small(ui, c, format!("{} 个", list.len()));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        small(
                            ui,
                            c,
                            if manual_order {
                                "拖动调整顺序  ·  右键节点名查看更多操作"
                            } else {
                                "筛选和排序仅用于查看  ·  清除后可拖动"
                            },
                        );
                    });
                });
                let zone = ui.scope(|ui| {
                    if list.is_empty() {
                        ui.label("拖入节点或从另一组移入");
                    }
                    let cutoff = now() - 3600;
                    let history = &self.history[self.history.partition_point(|r| r.at < cutoff)..];
                    let last = self.state.last.as_ref();
                    let mut items: Vec<_> = list
                        .iter()
                        .enumerate()
                        .filter_map(|(i, n)| {
                            let ms = last.and_then(|r| r.values.get(n)).copied();
                            let abnormal = ms
                                .is_some_and(|v| v == 0 || v > self.cfg.monitor.max_latency)
                                || !self.state.available.contains(n);
                            if (!query.is_empty() && !n.to_lowercase().contains(&query))
                                || (self.node_filter == 1 && !abnormal)
                                || (self.node_filter == 2 && n != &self.state.current)
                            {
                                return None;
                            }
                            let s = data::stats(history, n);
                            Some((i, n, ms.filter(|v| *v > 0).unwrap_or(u32::MAX), s))
                        })
                        .collect();
                    match self.node_sort {
                        1 => items.sort_by_key(|v| v.2),
                        2 => items.sort_by(|a, b| {
                            let sa = &a.3;
                            let sb = &b.3;
                            (sa.count == 0)
                                .cmp(&(sb.count == 0))
                                .then_with(|| (sb.good * sa.count).cmp(&(sa.good * sb.count)))
                                .then_with(|| a.2.cmp(&b.2))
                        }),
                        _ => {}
                    }
                    if !list.is_empty() && items.is_empty() {
                        small(ui, c, "该组没有匹配的节点");
                    }
                    for (i, n, _, stats) in items {
                        let mut menu = |ui: &mut Ui| {
                            ui.set_min_width(110.);
                            for (enabled, label, to) in [
                                (manual_order && i > 0, "上移", i.saturating_sub(1)),
                                (manual_order && i + 1 < list.len(), "下移", i + 1),
                            ] {
                                if ui.add_enabled(enabled, Button::new(label)).clicked() {
                                    move_to = Some((n.clone(), idx, to));
                                    ui.close();
                                }
                            }
                            if ui
                                .button(if idx == 0 {
                                    "移至备用"
                                } else {
                                    "移至优先"
                                })
                                .clicked()
                            {
                                move_to = Some((n.clone(), 1 - idx, usize::MAX));
                                ui.close();
                            }
                            ui.separator();
                            if ui.button(RichText::new("移出名单").color(c.bad)).clicked() {
                                remove = Some(n.clone());
                                ui.close();
                            }
                        };
                        let active = n == &self.state.current;
                        let tracked = self.state.available.contains(n);
                        let board = Frame::new()
                            .inner_margin(Margin::symmetric(12, 9))
                            .fill(if active { c.tint } else { c.soft })
                            .corner_radius(7)
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.horizontal(|ui| {
                                    let (r, res) =
                                        ui.allocate_exact_size(vec2(22., 29.), Sense::drag());
                                    for x in [-2.5, 2.5] {
                                        for y in [-5., 0., 5.] {
                                            ui.painter().circle_filled(
                                                r.center() + vec2(x, y),
                                                1.35,
                                                c.muted,
                                            );
                                        }
                                    }
                                    if manual_order && res.drag_started() {
                                        self.drag = Some(n.clone());
                                    }
                                    if manual_order {
                                        res.on_hover_cursor(CursorIcon::Grab);
                                    }
                                    let color = c.node(n);
                                    dot(ui, color);
                                    let (name_area, name) = ui.allocate_exact_size(
                                        vec2(
                                            if ui.available_width() > 800. {
                                                150.
                                            } else {
                                                102.
                                            },
                                            30.,
                                        ),
                                        Sense::click(),
                                    );
                                    clipped(
                                        ui.painter(),
                                        name_area,
                                        n,
                                        if name.hovered() { c.blue } else { c.text },
                                    );
                                    name.context_menu(&mut menu);
                                    if name
                                        .on_hover_text(n)
                                        .on_hover_cursor(CursorIcon::PointingHand)
                                        .clicked()
                                    {
                                        self.node_detail = Some(n.clone());
                                    }
                                    let rows = self.recent_samples();
                                    let (rr, _) = ui.allocate_exact_size(
                                        vec2(
                                            if ui.available_width() > 720. {
                                                142.
                                            } else {
                                                85.
                                            },
                                            32.,
                                        ),
                                        Sense::hover(),
                                    );
                                    dashboard::spark(ui.painter(), rr, rows, n, color);
                                    let measured = self.state.last.as_ref();
                                    let ms = measured.and_then(|r| r.values.get(n).copied());
                                    let val = measured.map_or("—".to_owned(), |r| latency(r, n));
                                    let col = match ms {
                                        Some(0) => c.bad,
                                        Some(x) if x > self.cfg.monitor.max_latency => c.warn,
                                        _ => c.text,
                                    };
                                    ui.add_sized(
                                        [99., 31.],
                                        Label::new(RichText::new(val.clone()).color(col))
                                            .truncate(),
                                    )
                                    .on_hover_text(val);
                                    if ui.available_width() > 545. {
                                        small(
                                            ui,
                                            c,
                                            format!(
                                                "1 小时达标 {}   ·   P95  {} ms",
                                                rate(stats.good, stats.count),
                                                overview::readable(stats.p95)
                                            ),
                                        );
                                    }
                                    if active {
                                        tag(ui, c, "使用中", c.ok);
                                    }
                                    if !tracked {
                                        small(
                                            ui,
                                            c,
                                            if self.state.all.contains(n) {
                                                "待保存"
                                            } else {
                                                "未发现"
                                            },
                                        );
                                    }
                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        ui.menu_button("更多", &mut menu);
                                        if button(ui, c, "详情", false) {
                                            self.node_detail = Some(n.clone());
                                        }
                                        if ui
                                            .add_enabled(
                                                self.connected
                                                    && !self.busy
                                                    && tracked
                                                    && !active
                                                    && self
                                                        .state
                                                        .available
                                                        .contains(&self.state.current),
                                                Button::new("切换"),
                                            )
                                            .clicked()
                                        {
                                            self.confirm = Some(Request::Switch {
                                                from: self.state.current.clone(),
                                                to: n.clone(),
                                            });
                                        }
                                    });
                                });
                            });
                        if let Some(moving) = self.drag.clone()
                            && board
                                .response
                                .rect
                                .contains(ui.input(|q| q.pointer.hover_pos().unwrap_or_default()))
                        {
                            ui.painter().rect_stroke(
                                board.response.rect,
                                6,
                                (1.5, c.blue),
                                StrokeKind::Inside,
                            );
                            if ui.input(|q| q.pointer.any_released()) {
                                move_to = Some((moving, idx, i));
                            }
                        }
                    }
                });
                if list.is_empty()
                    && let Some(moving) = self.drag.clone()
                    && zone.response.contains_pointer()
                    && ui.input(|q| q.pointer.any_released())
                {
                    move_to = Some((moving, idx, 0));
                }
            });
        }
        if ui.input(|q| q.pointer.any_released()) {
            self.drag = None;
        }
        if let Some(n) = remove.as_ref().or_else(|| move_to.as_ref().map(|x| &x.0)) {
            let nodes = &mut self.draft.nodes;
            nodes.primary.retain(|x| x != n);
            nodes.backup.retain(|x| x != n);
            if let Some((v, t, i)) = move_to {
                let group = if t == 0 {
                    &mut nodes.primary
                } else {
                    &mut nodes.backup
                };
                group.insert(i.min(group.len()), v);
            }
        }
        if let Some(n) = self.node_detail.clone() {
            let s = &self.series.get(self.visible(), &n).stats;
            let modal = Modal::new(Id::new("detail"))
                .area(
                    Modal::default_area(Id::new("detail"))
                        .anchor(Align2::RIGHT_CENTER, vec2(-14., 10.)),
                )
                .frame(c.card().inner_margin(20))
                .show(ui.ctx(), |ui| {
                    ui.set_width(426.);
                    ui.spacing_mut().item_spacing.y = 8.;
                    heading(ui, c, 1, &format!("{n}  ·  节点详情"));
                    let (r, _) =
                        ui.allocate_exact_size(vec2(ui.available_width(), 78.), Sense::hover());
                    ui.painter().rect_filled(r, 10, c.soft);
                    dashboard::spark(
                        ui.painter(),
                        r.shrink(10.),
                        self.recent_samples(),
                        &n,
                        c.node(&n),
                    );
                    small(ui, c, "近 15 分钟趋势");
                    rule(ui, c);
                    row_label(
                        ui,
                        c,
                        "样本",
                        format!(
                            "{} 次  ·  {}",
                            s.count,
                            if self.custom.is_some() {
                                "自定义"
                            } else {
                                RANGES[self.range].0
                            }
                        ),
                    );
                    row_label(
                        ui,
                        c,
                        "响应率 / 达标率",
                        format!("{} / {}", rate(s.ok, s.count), rate(s.good, s.count)),
                    );
                    if s.ok > 0 {
                        row_label(
                            ui,
                            c,
                            "最低 / 均值 / 最高",
                            format!("{} / {:.0} / {} ms", s.min, s.mean, s.max),
                        );
                        row_label(
                            ui,
                            c,
                            "P95 / 抖动",
                            format!(
                                "{} / {} ms",
                                s.p95,
                                s.jitter.map_or("—".into(), |v| format!("{v:.0}"))
                            ),
                        );
                    }
                    let events = self.visible().iter().filter(|r| r.switched());
                    row_label(
                        ui,
                        c,
                        "切入 / 切出",
                        format!(
                            "{} / {} 次",
                            events.clone().filter(|r| r.current == n).count(),
                            events.filter(|r| r.before == n).count()
                        ),
                    );
                    row_label(ui, c, "使用时长估算", format!("{} 分钟", s.active / 60));
                    let last = self
                        .visible()
                        .iter()
                        .rev()
                        .find(|r| r.values.get(&n).is_some_and(|v| *v == 0 || *v > r.limit));
                    row_label(
                        ui,
                        c,
                        "上次异常",
                        last.map_or("—".into(), |r| {
                            format!("{}  ·  {}", dt(r.at, "%m-%d %H:%M:%S"), latency(r, &n))
                        }),
                    );
                    if button(ui, c, "关闭", true) {
                        self.node_detail = None;
                    }
                });
            if modal.should_close() {
                self.node_detail = None;
            }
        }
    }
    pub fn records(&mut self, ui: &mut Ui) {
        let c = self.c;
        let rows = self.events.clone();

        c.card().show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                for (i, label) in ["全部切换", "自动", "手动", "异常", "所有事件"]
                    .iter()
                    .enumerate()
                {
                    if segment(ui, c, label, self.filter == i) {
                        self.filter = i;
                        self.period = 0;
                    }
                }
                if ui
                    .add(
                        TextEdit::singleline(&mut self.find)
                            .desired_width(125.)
                            .hint_text("搜索节点 / 原因"),
                    )
                    .changed()
                {
                    self.period = 0;
                }
                if !self.find.is_empty() && segment(ui, c, "清除", false) {
                    self.find.clear();
                    self.period = 0;
                }
            });
            let filter = self.find.trim().to_lowercase();
            let filtered: Vec<_> = rows
                .iter()
                .filter(|r| {
                    matches_record(r, self.filter)
                        && (filter.is_empty()
                            || format!(
                                "{} {} {} {} {}",
                                r.current,
                                r.before,
                                r.reason,
                                r.kind,
                                dt(r.at, "%F %T")
                            )
                            .to_lowercase()
                            .contains(&filter))
                })
                .collect();
            let end = filtered.len().saturating_sub(1) / 12;
            self.period = self.period.min(end);
            rule(ui, c);
            self.timeline(ui, false);
            let auto = filtered.iter().filter(|r| r.kind == "自动切换").count();
            let hand = filtered.iter().filter(|r| r.kind == "手动切换").count();
            let pending = filtered.iter().filter(|r| r.kind == "切换未确认").count();
            let gains: Vec<_> = filtered
                .iter()
                .filter_map(|r| dashboard::delta(r))
                .collect();
            ui.horizontal_wrapped(|ui| {
                small(ui, c, "筛选结果");
                tag(ui, c, &format!("自动 {auto}"), c.blue);
                tag(ui, c, &format!("手动 {hand}"), c.muted);
                tag(
                    ui,
                    c,
                    &format!("未确认 {pending}"),
                    if pending > 0 { c.warn } else { c.muted },
                );
                if !gains.is_empty() {
                    let mean = gains.iter().sum::<i64>() as f64 / gains.len() as f64;
                    ui.label(
                        RichText::new(format!(
                            "平均{} {:.0} ms",
                            if mean >= 0. { "降低" } else { "升高" },
                            mean.abs()
                        ))
                        .color(if mean >= 0. { c.ok } else { c.warn }),
                    )
                    .on_hover_text(format!(
                        "仅统计切换前后都有有效延迟的 {} 条记录",
                        gains.len()
                    ));
                }
            });
            let page: Vec<_> = filtered
                .iter()
                .skip(self.period * 12)
                .take(12)
                .copied()
                .collect();
            if let Some(r) = dashboard::event_list(ui, c, &page, false) {
                self.selected = Some(r);
            }
            rule(ui, c);
            if filtered.is_empty() {
                ui.add_space(12.);
                small(ui, c, "暂无匹配事件。可切换到「所有事件」或清除搜索。");
            }
            ui.horizontal(|ui| {
                small(
                    ui,
                    c,
                    format!(
                        "共 {} 条    第 {} / {} 页",
                        filtered.len(),
                        self.period + 1,
                        end + 1
                    ),
                );
                if ui
                    .add_enabled(self.period > 0, Button::new("上一页"))
                    .clicked()
                {
                    self.period -= 1;
                }
                if ui
                    .add_enabled(self.period < end, Button::new("下一页"))
                    .clicked()
                {
                    self.period += 1;
                }
                if ui
                    .add_enabled(!filtered.is_empty(), Button::new("导出筛选结果"))
                    .clicked()
                {
                    let list = filtered.iter().map(|r| (**r).clone()).collect::<Vec<_>>();
                    match data::export(&self.home.data, &list) {
                        Ok(p) => launch(p.parent().unwrap()),
                        Err(e) => self.notify(e.to_string(), false),
                    }
                }
            });
        });

        if let Some(r) = self.selected.clone() {
            let modal = Modal::new(Id::new("event"))
                .frame(c.card().inner_margin(20))
                .show(ui.ctx(), |ui| {
                    ui.set_width(490.);
                    ui.spacing_mut().item_spacing.y = 8.;
                    heading(
                        ui,
                        c,
                        3,
                        &format!("{}   ·   {}", r.kind, dt(r.at, "%Y-%m-%d %H:%M:%S")),
                    );
                    row_label(ui, c, "来源", format!("{}  ·  {}", r.source, r.policy));
                    if !r.before.is_empty() {
                        row_label(ui, c, "选路", format!("{}   →   {}", r.before, r.current));
                    }
                    if let Some(g) = dashboard::delta(&r) {
                        row_label(
                            ui,
                            c,
                            "延迟变化",
                            format!(
                                "{}  →  {}    ·    {} {} ms",
                                latency(&r, &r.before),
                                latency(&r, &r.current),
                                if g >= 0 { "降低" } else { "升高" },
                                g.abs()
                            ),
                        );
                    }
                    guide(ui, c, &r.reason);
                    if !r.values.is_empty() {
                        ui.separator();
                        ScrollArea::vertical()
                            .max_height(254.)
                            .id_salt("event_samples")
                            .show(ui, |ui| {
                                for (n, v) in &r.values {
                                    let ok = *v > 0 && *v <= r.limit;
                                    ui.horizontal(|ui| {
                                        dot(
                                            ui,
                                            if ok {
                                                c.ok
                                            } else if *v == 0 {
                                                c.bad
                                            } else {
                                                c.warn
                                            },
                                        );
                                        row_label(ui, c, n, latency(&r, n));
                                        if n == &r.current && r.switched() {
                                            ui.colored_label(c.blue, "已选中");
                                        } else if *v > r.limit {
                                            ui.colored_label(c.warn, "超出阈值");
                                        }
                                    });
                                }
                            });
                        small(
                            ui,
                            c,
                            format!("当时阈值 {} ms  ·  采样间隔 {} s", r.limit, r.interval),
                        );
                    }
                    if button(ui, c, "关闭", true) {
                        self.selected = None;
                    }
                });
            if modal.should_close() {
                self.selected = None;
            }
        }
    }
}

impl App {
    pub fn run_simulation(&mut self) {
        let valid = toml::to_string(&self.draft)
            .map_err(anyhow::Error::from)
            .and_then(|x| Config::parse(&x));
        if let Err(e) = valid {
            self.notify(e.to_string(), false);
        } else {
            let start = now() - 86400;
            let list: Vec<_> = self
                .history
                .iter()
                .filter(|r| {
                    r.at >= start
                        && self
                            .cfg
                            .names()
                            .chain(self.draft.names())
                            .all(|n| r.values.contains_key(n))
                })
                .cloned()
                .collect();
            self.sim = Some((
                simulate(&list, &self.cfg),
                simulate(&list, &self.draft),
                self.draft.clone(),
            ));
        }
    }
    pub fn policy(&mut self, ui: &mut Ui) {
        let c = self.c;
        let mut reveal = false;
        c.card().show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui|{
                heading(ui,c,4,"切换方式");
                ui.with_layout(Layout::right_to_left(Align::Center),|ui|{
                    if button(ui,c,"运行对照",true){self.run_simulation();reveal=self.sim.as_ref().is_some_and(|(_,_,d)|*d==self.draft);}
                    small(ui,c,"使用近 24 小时采样模拟");
                });
            });
            ui.columns(5,|cols|{
                for (ui,(mode,id,desc)) in cols.iter_mut().zip([
                    (Mode::Stable,6,"优先保持连接"),
                    (Mode::Fastest,2,"比较实时延迟"),
                    (Mode::Failover,7,"仅在失败时切换"),
                    (Mode::Primary,3,"恢复后回到优先组"),
                    (Mode::Score,4,"兼顾延迟与抖动")
                ]){
                    let selected=self.draft.strategy.mode==mode;
                    let (r,res)=ui.allocate_exact_size(vec2(ui.available_width(),if self.dense{55.}else{64.}),Sense::click());
                    let p=ui.painter();
                    p.rect_filled(r,9,if selected||res.hovered(){c.tint}else{c.soft});
                    p.rect_stroke(r,9,(if selected{1.5}else{1.},if selected||res.has_focus(){c.blue}else{c.border}),StrokeKind::Inside);
                    let color=if selected{c.blue}else{c.text};
                    let y=r.center().y;
                    icon(p,pos2(r.left()+23.,y-10.),id,color);
                    label_at(p,pos2(r.left()+43.,y-10.),Align2::LEFT_CENTER,mode.title(),14.,color);
                    text(p,r.left()+13.,y+13.,Align2::LEFT_CENTER,desc,12.,c.muted);
                    if selected{p.circle_filled(pos2(r.right()-13.,y-10.),3.5,c.blue);}
                    if res.on_hover_cursor(CursorIcon::PointingHand).clicked(){self.draft.strategy.mode=mode;}
                }
            });
            guide(ui,c,match self.draft.strategy.mode {
                Mode::Stable => {
                    "当前节点健康时保持。连续异常后，先选优先组内延迟最低的健康节点，再看备用组。"
                }
                Mode::Fastest => {
                    "跨组比较延迟。候选节点持续达到改善幅度后切换，故障时选最快的健康节点。"
                }
                Mode::Failover => "仅在连续测速失败时换线。高延迟仍可保留，候选节点必须在阈值内。",
                Mode::Primary => "备用节点在用时，如果同一优先节点连续达标，自动切回优先组。",
                Mode::Score => {
                    "跨组比较近 10 轮均值加抖动的一半，失败按超时值计。持续达到改善幅度后切换。"
                }
            });
        });
        ui.columns(2, |col| {
            c.card().show(&mut col[0], |ui| {
                ui.set_width(ui.available_width());
                heading(ui, c, 6, "探测与判定");
                let m = &mut self.draft.monitor;
                number(ui, c, "检测间隔", &mut m.interval, 10..=3600, "秒");
                number(ui, c, "延迟阈值", &mut m.max_latency, 1..=30000, "ms");
                number(ui, c, "测速超时", &mut m.timeout, 500..=30000, "ms");
                number(ui, c, "连续异常", &mut m.failure_threshold, 1..=20, "轮");
                small(ui, c, "超时低于检测间隔，延迟阈值不超过超时。");
            });
            c.card().show(&mut col[1], |ui| {
                ui.set_width(ui.available_width());
                heading(ui, c, 7, "防止频繁切换");
                let s = &mut self.draft.strategy;
                number(ui, c, "切换冷却", &mut s.cooldown, 0..=86400, "秒");
                ui.add_enabled_ui(matches!(s.mode, Mode::Fastest | Mode::Score), |ui| {
                    number(ui, c, "最小改善", &mut s.margin, 0..=30000, "ms");
                });
                ui.add_enabled_ui(
                    matches!(s.mode, Mode::Fastest | Mode::Score | Mode::Primary),
                    |ui| {
                        number(ui, c, "连续改善 / 恢复", &mut s.recovery, 1..=100, "轮");
                    },
                );
                ui.checkbox(&mut self.draft.monitor.enabled, "启用自动监测");
                small(ui, c, "冷却仅限制高延迟或主动优化，故障时仍可切换。");
            });
        });
        let m = &self.draft.monitor;
        let rule_text = if !m.enabled {
            "保存后将停用自动监测".to_string()
        } else {
            let cond = if self.draft.strategy.mode == Mode::Failover {
                "测速失败".to_string()
            } else {
                format!("测速失败或超过 {} ms", m.max_latency)
            };
            format!(
                "每 {} 秒检测一次。当前节点连续 {} 轮{}，有达标候选时按「{}」处理。",
                m.interval,
                m.failure_threshold,
                cond,
                self.draft.strategy.mode.title()
            )
        };
        ui.horizontal_wrapped(|ui| {
            tag(
                ui,
                c,
                if self.cfg == self.draft {
                    "当前策略"
                } else {
                    "草稿预览"
                },
                if self.cfg == self.draft { c.ok } else { c.blue },
            );
            ui.label(rule_text);
        });
        let simulation=c.card().show(ui,|ui|{
       ui.set_width(ui.available_width());
       ui.horizontal_wrapped(|ui|{
           heading(ui,c,2,"策略模拟");small(ui,c,"最近 24 小时  ·  仅使用名单齐全的自动采样");
           if button(ui,c,"恢复默认策略",false){let d=config::defaults();let retention=self.draft.strategy.retention;let enabled=self.draft.monitor.enabled;self.draft.strategy=d.strategy;self.draft.strategy.retention=retention;self.draft.monitor=d.monitor;self.draft.monitor.enabled=enabled;}
       });
       if let Some((a,b,d))=&self.sim{
          if *d!=self.draft{ui.colored_label(c.warn,"参数已变化，请重新模拟");}
          if a.n==0||b.n==0{small(ui,c,"没有可以同时匹配两份名单的样本。");}
          else{
             ui.separator();
             ui.columns(2,|cols|{
                 for (i,(label,r)) in [("当前生效",a),("编辑方案",b)].into_iter().enumerate(){
                   let ui=&mut cols[i];
                   tag(ui,c,label,if i==0{c.ok}else{c.blue});
                   row_label(ui,c,"模拟样本",format!("{} 轮",r.n));
                   row_label(ui,c,"预计切换",format!("{} 次",r.changes));
                   row_label(ui,c,"500 ms 达标率",rate(r.n-r.bad,r.n));
                   row_label(ui,c,"最长异常估算",format!("{} 秒",r.slowest));
                   row_label(ui,c,"平均响应",if r.n==r.failures{"—".into()}else{format!("{} ms",r.good_ms/(r.n-r.failures) as u64)});
                 }
             });
          }
       }
       small(ui,c,"模拟按原时间戳和已测延迟回放。修改间隔、超时或网址不会重建历史请求。结果不影响当前选路。");
    });
        if reveal {
            simulation.response.scroll_to_me(Some(Align::Center));
        }
        c.card().show(ui, |ui| {
            ui.set_width(ui.available_width());
            heading(ui, c, 1, "探测地址");
            for (label, url) in [
                ("主测速地址", &mut self.draft.probe.url),
                ("备用复核地址", &mut self.draft.probe.fallback_url),
            ] {
                ui.horizontal(|ui| {
                    ui.add_sized([118., 30.], Label::new(label).halign(Align::Min));
                    ui.add(TextEdit::singleline(url).desired_width(ui.available_width() - 8.));
                });
            }
            small(
                ui,
                c,
                "使用返回 HTTP 204 的 HTTPS 地址。全部失败时才用备用地址复核。",
            );
        });
    }
    pub fn settings(&mut self, ui: &mut Ui) {
        let c = self.c;
        ui.columns(2, |cols| {
            for (i, dark) in [false, true].into_iter().enumerate() {
                let ui = &mut cols[i];
                let selected = !self.follow_system && self.dark == dark;
                let (r, res) =
                    ui.allocate_exact_size(vec2(ui.available_width(), 131.), Sense::click());
                let p = ui.painter();
                let palette = Colors::get(dark);
                p.rect_filled(r, 12, if selected { c.tint } else { c.surface });
                p.rect_stroke(
                    r,
                    12,
                    (
                        if selected { 1.5 } else { 1. },
                        if selected || res.hovered() || res.has_focus() {
                            c.blue
                        } else {
                            c.border
                        },
                    ),
                    StrokeKind::Inside,
                );
                let a = Rect::from_min_size(r.min + vec2(14., 12.), vec2(152., 107.));
                p.rect_filled(a, 8, palette.bg);
                p.rect_filled(a.with_max_x(a.left() + 42.), 6, palette.nav);
                for j in 0..3 {
                    p.rect_filled(
                        Rect::from_min_size(a.min + vec2(7., 12. + 30. * j as f32), vec2(28., 22.)),
                        4,
                        if j == 1 {
                            palette.accent
                        } else {
                            palette.surface
                        },
                    );
                }
                p.rect_filled(
                    Rect::from_min_size(a.min + vec2(51., 12.), vec2(39., 9.)),
                    3,
                    palette.text,
                );
                p.rect_filled(
                    Rect::from_min_size(a.min + vec2(51., 29.), vec2(88., 53.)),
                    4,
                    palette.soft,
                );
                let mut last = None;
                for (idx, t) in [0., 5., 3., 20., 8., 12., 27., 10., 14., 9., 21.]
                    .iter()
                    .enumerate()
                {
                    let pos = a.min + vec2(55. + idx as f32 * 8., 70. - t);
                    if let Some(v) = last {
                        p.line_segment([v, pos], (1.6, palette.blue));
                    }
                    last = Some(pos);
                }
                p.rect_filled(
                    Rect::from_min_size(a.min + vec2(51., 89.), vec2(86., 5.)),
                    3,
                    palette.border,
                );
                label_at(
                    p,
                    pos2(a.right() + 20., r.center().y - 13.),
                    Align2::LEFT_CENTER,
                    if dark { "深色主题" } else { "浅色主题" },
                    17.,
                    c.text,
                );
                text(
                    p,
                    a.right() + 20.,
                    r.center().y + 16.,
                    Align2::LEFT_CENTER,
                    if dark {
                        "深蓝灰与淡紫色"
                    } else {
                        "雾蓝与白色"
                    },
                    13.,
                    c.muted,
                );
                let pos = r.right_center() - vec2(25., 0.);
                p.circle_stroke(pos, 9., (1.5, if selected { c.blue } else { c.muted }));
                if selected {
                    p.circle_filled(pos, 5., c.blue);
                }
                if res.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                    self.follow_system = false;
                    self.set_option("system.theme", None);
                    self.change_theme(ui.ctx(), dark);
                }
            }
        });
        c.card().show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                heading(ui, c, 5, "外观");
                if ui
                    .checkbox(&mut self.follow_system, "跟随系统主题")
                    .changed()
                {
                    self.set_option("system.theme", self.follow_system.then_some("system"));
                    if !self.follow_system {
                        self.change_theme(ui.ctx(), self.dark);
                    }
                }
                if ui.checkbox(&mut self.dense, "紧凑布局").changed() {
                    self.set_option("compact.ui", self.dense.then_some("compact"));
                }
                ui.separator();
                small(ui, c, "界面缩放");
                for pct in [90, 100, 110] {
                    if segment(ui, c, &format!("{pct}%"), self.scale_percent == pct) {
                        self.scale_percent = pct;
                        self.set_option("scale.ui", Some(&pct.to_string()));
                    }
                }
                if (ui.ctx().zoom_factor() * 100. - self.scale_percent as f32).abs() > 1. {
                    small(ui, c, "已按窗口大小适配");
                }
            });
        });
        let previous = self.tray_options.clone();
        c.card().show(ui, |ui| {
            ui.set_width(ui.available_width());
            let p = &mut self.tray_options;
            ui.horizontal_wrapped(|ui| {
                let (mark, _) = ui.allocate_exact_size(Vec2::splat(22.), Sense::hover());
                ui.painter().image(
                    self.logo.id(),
                    mark,
                    Rect::from_min_max(Pos2::ZERO, pos2(1., 1.)),
                    Color32::WHITE,
                );
                title(ui, "托盘与 Mini 窗口");
                small(ui, c, "左键开关 Mini，右键打开菜单。可拖动顶栏或固定窗口。");
            });
            ui.horizontal_wrapped(|ui| {
                small(ui, c, "Mini 主题");
                for (i, name) in ["跟随管理端", "浅色", "深色"].into_iter().enumerate() {
                    if segment(ui, c, name, p.theme == i as u8) {
                        p.theme = i as u8;
                    }
                }
                ui.separator();
                ui.checkbox(&mut p.dynamic, "图标跟随状态").on_hover_text(
                    "开启时，猫脸随监测状态和任务栏深浅变化。关闭后固定显示紫色侧耳猫。",
                );
            });
            ui.horizontal_wrapped(|ui| {
                ui.checkbox(&mut p.trends, "节点趋势图");
                ui.checkbox(&mut p.countdown, "检测倒计时");
                ui.checkbox(&mut p.middle, "中键立即测速");
            });
            rule(ui, c);
            ui.horizontal_wrapped(|ui| {
                small(ui, c, "Windows 通知");
                ui.checkbox(&mut p.switches, "自动切换");
                ui.checkbox(&mut p.errors, "故障异常");
                ui.checkbox(&mut p.recovered, "恢复正常");
                ui.checkbox(&mut p.sound, "提示声音");
            });
        });
        if self.tray_options != previous
            && !self.capture
            && !self.preview
            && let Err(e) = self.tray_options.save(&self.home.data)
        {
            self.tray_options = previous;
            self.notify(format!("无法保存托盘设置 · {e}"), false);
        }
        c.card().show(ui, |ui| {
            ui.set_width(ui.available_width());
            heading(ui, c, 1, "后台与文件");
            row_label(
                ui,
                c,
                "版本",
                format!(
                    "NekoWatch {}    ·    Rust / egui    ·    Windows x64",
                    clash_node_watch::VERSION
                ),
            );
            row_label(ui, c, "控制范围", "节点选择  ·  OpenAI 保持原有设置");
            use clash_node_watch::startup::{self, State as Boot};
            if self.capture && self.shot == 16 {
                ui.scroll_to_cursor(Some(Align::Center));
            }
            let startup_state = if self.capture && self.preview {
                Ok(Boot::On)
            } else {
                startup::state(&self.home)
            };
            ui.horizontal_wrapped(|ui| match startup_state {
                Ok(state @ (Boot::On | Boot::Off)) => {
                    let mut on = state == Boot::On;
                    if ui
                        .add_enabled(
                            !self.preview && !self.capture,
                            egui::Checkbox::new(&mut on, "登录 Windows 时启动后台"),
                        )
                        .changed()
                    {
                        match startup::change(&self.home, on) {
                            Ok(()) => self.notify(
                                if on {
                                    "已启用登录启动"
                                } else {
                                    "已关闭登录启动"
                                },
                                true,
                            ),
                            Err(e) => self.notify(e.to_string(), false),
                        }
                    }
                    small(ui, c, "仅启动托盘，不打开管理窗口。");
                }
                Ok(Boot::Legacy) => small(
                    ui,
                    c,
                    "已检测到旧版登录快捷方式。请先在启动文件夹中移出旧快捷方式。",
                ),
                Ok(Boot::Other) => small(
                    ui,
                    c,
                    "另一份 NekoWatch 已设置登录启动，当前副本不会覆盖它。",
                ),
                Err(e) => small(ui, c, e.to_string()),
            });
            row_label(
                ui,
                c,
                "数据目录",
                if self.capture {
                    r"%LOCALAPPDATA%\NekoWatch\data".to_owned()
                } else {
                    self.home.data.display().to_string()
                },
            );
            ui.horizontal_wrapped(|ui| {
                if button(ui, c, "打开数据目录", false) {
                    launch(&self.home.data);
                }
                if button(ui, c, "查看运行日志", false) {
                    launch(&self.home.logs.join("monitor.log"));
                }
                if button(ui, c, "打开配置文件", false) {
                    launch(&self.home.data.join("config.toml"));
                }
                if button(ui, c, "打开启动文件夹", false)
                    && let Some(a) = std::env::var_os("APPDATA")
                {
                    launch(
                        &PathBuf::from(a).join(r"Microsoft\Windows\Start Menu\Programs\Startup"),
                    );
                }
            });
            small(
                ui,
                c,
                "关闭本窗口后后台仍继续工作。在托盘 Mini 窗口点击「打开管理界面」即可返回。",
            );
        });
        c.card().show(ui,|ui|{
        ui.set_width(ui.available_width());heading(ui,c,5,"本机存储");
        number(ui,c,"原始采样保留",&mut self.draft.strategy.retention,1..=365,"天");
        number(ui,c,"日志单文件上限",&mut self.draft.log.max_size_mb,1..=50,"MiB");
        if self.draft.strategy.retention<self.cfg.strategy.retention{ui.colored_label(c.warn,"保存后，超过新保留期的原始数据会在下次清理时删除。");}
        let bytes=["watch.db","watch.db-wal","watch.db-shm"].iter().filter_map(|f|fs::metadata(self.home.data.join(f)).ok()).map(|m|m.len()).sum::<u64>();
        let size=match bytes{
            0=>"未连接".to_owned(),
            1..1048576=>format!("{:.1} KiB",bytes as f64/1024.),
            _=>format!("{:.2} MiB",bytes as f64/1048576.)
        };
        row_label(ui,c,"数据库占用",format!("{size}   ·   watch.db 及临时文件"));
        small(ui,c,"小时统计保留 365 天。已确认的切换记录长期保留，CSV 导出在数据目录的 exports 文件夹。");
        ui.horizontal_wrapped(|ui|{
            if button(ui,c,"导出最近 24 小时",false){
               let start=now()-86400;
               let rows=&self.history[self.history.partition_point(|r|r.at<start)..];
               match data::export(&self.home.data,rows){Ok(path)=>launch(path.parent().unwrap()),Err(e)=>self.notify(e.to_string(),false)}
            }
            if button(ui,c,"刷新数据",false){let _=self.tx.send(Cmd::Refresh);}
        });
    });
    }
}
