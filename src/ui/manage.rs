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
        let width = (ui.available_width() - 146.).clamp(94., 146.);
        let (rect, _) = ui.allocate_exact_size(vec2(width, 31.), Sense::hover());
        text(
            ui.painter(),
            rect.left(),
            rect.center().y,
            Align2::LEFT_CENTER,
            label,
            14.,
            c.text,
        );
        ui.add_sized(
            [(ui.available_width() - 52.).clamp(58., 120.), 31.],
            DragValue::new(v).range(range).speed(1.),
        );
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
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.label(value.into());
        });
    });
}
fn detail_title(ui: &mut Ui, c: Colors, title: &str) {
    let galley = ui.painter().layout_no_wrap(title.into(), font(23.), c.text);
    let w = (galley.size().x + 6.).min(ui.available_width() - 155.);
    let (r, res) = ui.allocate_exact_size(vec2(w, 34.), Sense::hover());
    let y = r.center().y - galley.size().y / 2.;
    ui.painter()
        .with_clip_rect(r.intersect(ui.clip_rect()))
        .galley(pos2(r.left(), y), galley, c.text);
    res.on_hover_text(title);
}
fn matches_query(r: &Record, q: &str) -> bool {
    q.is_empty()
        || format!(
            "{} {} {} {} {}",
            r.current,
            r.before,
            r.reason,
            r.kind,
            dt(r.at, "%F %T")
        )
        .to_lowercase()
        .contains(q)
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
    fn detail_columns(&mut self, ui: &mut Ui, node: bool, detail: impl FnOnce(&mut Self, &mut Ui)) {
        let c = self.c;
        let w = ui.available_width();
        let side = (w * 0.32).clamp(235., 356.);
        let gap = ui.spacing().item_spacing.x;
        let h = ui.available_height().max(400.);
        ui.horizontal_top(|ui| {
            ui.allocate_ui_with_layout(vec2(side, h), Layout::top_down(Align::Min), |ui| {
                ui.set_width(side);
                ui.label(RichText::new(if node { "监测名单" } else { "切换记录" }).font(font(22.)));
                if node {
                    ui.add_sized(
                        [side, 35.],
                        TextEdit::singleline(&mut self.detail_query)
                            .margin(Margin::symmetric(10, 9))
                            .hint_text("搜索节点名称"),
                    );
                }
                vertical_scroll()
                    .id_salt(("items", node))
                    .max_height(h - if node { 141. } else { 42. })
                    .show(ui, |ui| {
                        let mut item =
                            |title: &str, hint: &str, picked: bool, value: Option<&str>| {
                                let (r, res) = ui.allocate_exact_size(
                                    vec2(ui.available_width(), if node { 76. } else { 65. }),
                                    Sense::click(),
                                );
                                let progress = hover_amount(ui, &res);
                                let p = ui.painter();
                                p.rect_filled(
                                    r,
                                    10,
                                    if picked {
                                        c.tint
                                    } else {
                                        c.bg.lerp_to_gamma(c.soft, progress)
                                    },
                                );
                                let mut area = r.shrink2(vec2(13., 6.));
                                if let Some(v) = value {
                                    let col = match self
                                        .state
                                        .last
                                        .as_ref()
                                        .and_then(|r| r.values.get(title))
                                    {
                                        Some(&0) => c.bad,
                                        Some(&x) if x > self.cfg.monitor.max_latency => c.warn,
                                        _ => c.ok,
                                    };
                                    label_at(
                                        p,
                                        pos2(area.right(), area.center().y - 14.),
                                        Align2::RIGHT_CENTER,
                                        v,
                                        14.,
                                        if col == c.ok { c.text } else { col },
                                    );
                                    dashboard::spark(
                                        p,
                                        Rect::from_min_size(
                                            pos2(area.right() - 85., area.center().y + 2.),
                                            vec2(84., 24.),
                                        ),
                                        self.recent_samples(),
                                        title,
                                        col,
                                    );
                                    area.max.x -= 90.;
                                }
                                clipped(p, area.with_max_y(area.center().y), title, c.text);
                                clipped(
                                    p,
                                    area.with_min_y(area.center().y),
                                    hint,
                                    if picked { c.accent } else { c.muted },
                                );
                                res.on_hover_cursor(CursorIcon::PointingHand)
                                    .on_hover_text(format!("{title}   {hint}"))
                                    .clicked()
                            };
                        if node {
                            let search = self.detail_query.trim().to_lowercase();
                            let mut selected = None;
                            for n in self
                                .cfg
                                .names()
                                .filter(|n| n.to_lowercase().contains(&search))
                            {
                                let value = self.state.last.as_ref().map_or_else(
                                    || "—".into(),
                                    |r| {
                                        if r.values.get(n) == Some(&0) {
                                            "失败".into()
                                        } else {
                                            latency(r, n)
                                        }
                                    },
                                );
                                let status = if n == &self.state.current {
                                    "当前在用"
                                } else if self.cfg.nodes.primary.contains(n) {
                                    "优先节点"
                                } else {
                                    "备用节点"
                                };
                                if item(
                                    n,
                                    status,
                                    self.node_detail.as_ref() == Some(n),
                                    Some(&value),
                                ) {
                                    selected = Some(n.clone());
                                }
                            }
                            if let Some(n) = selected {
                                self.node_detail = Some(n);
                            }
                        } else {
                            let mut selected = None;
                            let query = self.find.trim().to_lowercase();
                            for r in self
                                .events
                                .iter()
                                .filter(|r| {
                                    matches_record(r, self.filter) && matches_query(r, &query)
                                })
                                .skip(self.period * 12)
                                .take(12)
                            {
                                let name = format!("{}   ·   {}", dt(r.at, "%H:%M:%S"), r.kind);
                                let hint = format!("{}   →   {}", r.before, r.current);
                                if item(
                                    &name,
                                    &hint,
                                    self.selected
                                        .as_ref()
                                        .is_some_and(|s| s.at == r.at && s.kind == r.kind),
                                    None,
                                ) {
                                    selected = Some(r.clone());
                                }
                            }
                            if let Some(r) = selected {
                                self.selected = Some(r);
                            }
                        }
                    });
                if node && ui.link("管理分组与顺序    ›").clicked() {
                    self.node_detail = None;
                }
            });
            let (r, _) = ui.allocate_exact_size(vec2(1., h), Sense::hover());
            ui.painter().rect_filled(r, 0, c.border);
            let right = w - side - 1. - 2. * gap;
            ui.allocate_ui_with_layout(vec2(right, 0.), Layout::top_down(Align::Min), |ui| {
                ui.set_width(right);
                ui.spacing_mut().item_spacing.y = 9.;
                Frame::new()
                    .inner_margin(Margin::symmetric(14, 6))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        let corner = ui.cursor().min;
                        let close = Rect::from_min_size(
                            pos2(ui.max_rect().right() - 34., corner.y),
                            vec2(34., 30.),
                        );
                        let exit = ui
                            .put(
                                close,
                                Button::new(RichText::new("×").color(c.muted).size(22.))
                                    .frame(false),
                            )
                            .on_hover_text("关闭")
                            .clicked();
                        ui.scope_builder(
                            UiBuilder::new()
                                .max_rect(Rect::from_min_max(corner, ui.max_rect().max)),
                            |ui| detail(self, ui),
                        );
                        if exit || ui.input(|i| i.key_pressed(Key::Escape)) {
                            self.node_detail = None;
                            self.selected = None;
                        }
                    });
            });
        });
    }
    pub fn nodes(&mut self, ui: &mut Ui) {
        if self.node_detail.is_some() {
            self.detail_columns(ui, true, Self::node_drawer);
            if self.node_detail.is_none() && self.custom.take().is_some() {
                self.span();
            }
            return;
        }

        let c = self.c;
        Frame::new().show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(RichText::new("节点管理").font(font(22.)));
                small(ui, c, format!("{} / 16", self.draft.names().count()));
                if ui
                    .add_enabled(
                        !self.preview && self.connected && self.cfg == self.draft && !self.busy,
                        Button::new("订阅设置").fill(c.soft).stroke(Stroke::NONE),
                    )
                    .on_hover_text("为当前订阅重新选择受控组和监测名单")
                    .clicked()
                {
                    let mut w = setup::Wizard::new(self.cfg.clone(), false, ui.ctx());
                    w.editing = true;
                    w.expected = self.cfg.clash.profile.clone();
                    self.wizard = Some(w);
                }
                ui.add_space((ui.available_width() - 355.).max(0.));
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
                ui.spacing_mut().interact_size.y = 36.;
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
                        Button::new(RichText::new("添加至备用").color(c.on_accent))
                            .fill(c.action())
                            .min_size(vec2(135., 36.)),
                    )
                    .clicked()
                {
                    self.draft.nodes.backup.push(std::mem::take(&mut self.pick));
                }
            });
            ui.horizontal(|ui| {
                ui.spacing_mut().interact_size.y = 35.;
                ui.add(
                    TextEdit::singleline(&mut self.node_query)
                        .margin(Margin::symmetric(10, 9))
                        .desired_width(ui.available_width() * 0.32)
                        .hint_text("搜索节点名称"),
                );
                segment_bar(ui, c, |ui| {
                    for (i, t) in ["全部节点", "异常", "使用中"].iter().enumerate() {
                        if segment(ui, c, t, self.node_filter == i) {
                            self.node_filter = i;
                        }
                    }
                });
                ui.add_space((ui.available_width() - 240.).max(0.));
                let orders = ["名单顺序", "延迟优先", "达标率优先", "稳定评分"];
                ComboBox::from_id_salt("node-order")
                    .width(145.)
                    .selected_text(orders[self.node_sort])
                    .show_ui(ui, |ui| {
                        for (i, t) in orders.iter().enumerate() {
                            ui.selectable_value(&mut self.node_sort, i, *t);
                        }
                    });
                if button(ui, c, "清除", false) {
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
            ui.add_space(10.);
            Frame::new().show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.add_space(2.);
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
                        3 => items.sort_by_key(|v|(std::cmp::Reverse(self.state.quality.get(v.1).copied()),v.2)),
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
                    let col_gap = ui.spacing().item_spacing.x;
                    let spark_w = 116.;
                    let ms_w = 99.;
                    let rate_w = 120.;
                    let score_w = 86.;
                    let nw = (ui.available_width() - 667.).clamp(125., 290.);
                    if !items.is_empty() {
                        let (r, _) =
                            ui.allocate_exact_size(vec2(ui.available_width(), 32.), Sense::hover());
                        let p = ui.painter();
                        p.rect_filled(r, 6, c.soft);
                        let x = r.left() + 12. + 22. + col_gap;
                        let y = r.center().y;
                        let c_spark = x + nw + col_gap;
                        let c_ms = c_spark + spark_w + col_gap;
                        let c_rate = c_ms + ms_w + col_gap;
                        let c_score = c_rate + rate_w + col_gap;
                        text(p, x, y, Align2::LEFT_CENTER, "节点名称", 12., c.muted);
                        text(
                            p,
                            c_spark + spark_w * 0.5,
                            y,
                            Align2::CENTER_CENTER,
                            "1 小时趋势",
                            12.,
                            c.muted,
                        );
                        text(
                            p,
                            c_ms + ms_w * 0.5,
                            y,
                            Align2::CENTER_CENTER,
                            "当前延迟",
                            12.,
                            c.muted,
                        );
                        text(
                            p,
                            c_rate + rate_w * 0.5,
                            y,
                            Align2::CENTER_CENTER,
                            "达标率 / P95",
                            12.,
                            c.muted,
                        );
                        text(
                            p,
                            c_score + score_w * 0.5,
                            y,
                            Align2::CENTER_CENTER,
                            "稳定评分",
                            12.,
                            c.muted,
                        );
                        text(p, r.right() - 62., y, Align2::CENTER_CENTER, "操作", 12., c.muted);
                    }
                    let progress=reveal(ui.ctx(),if idx==0{"primary-nodes"}else{"backup-nodes"},(self.node_filter,self.node_sort,&self.node_query,items.len()),0.44);
                    for (order,(i, n, _, stats)) in items.into_iter().enumerate() {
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
                            .fill(c.bg)
                            .corner_radius(8)
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.multiply_opacity(stagger(ui,progress,order));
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

                                    let (name_area, name) = ui.allocate_exact_size(
                                        vec2(
                                            nw,
                                            30.,
                                        ),
                                        Sense::click(),
                                    );
                                    clipped(
                                        ui.painter(),
                                        if active || !tracked {name_area.with_max_x(name_area.right()-60.)}else{name_area},
                                        n,
                                        if name.hovered() { c.blue } else { c.text },
                                    );
                                    name.context_menu(&mut menu);
                                    if name
                                        .on_hover_text(n)
                                        .on_hover_cursor(CursorIcon::PointingHand)
                                        .clicked()
                                    {
                                        self.detail_query.clear();
                                        self.node_detail = Some(n.clone());
                                    }
                                    if active || !tracked {
                                        let badge=Rect::from_center_size(pos2(name_area.right()-28.,name_area.center().y),vec2(52.,24.));
                                        ui.painter().rect_filled(badge,12,c.tint);
                                        let status=if tracked{"在用"}else if self.state.all.contains(n){"待保存"}else{"未发现"};
                                        text(ui.painter(),badge.center().x,badge.center().y,Align2::CENTER_CENTER,status,12.,c.accent);
                                    }
                                    let bad=stats.count-stats.good;
                                    let (spark_rect,spark_response)=ui.allocate_exact_size(vec2(116.,31.),Sense::hover());
                                    let recent=&self.history[self.history.partition_point(|v|v.at<now()-3600)..];
                                    dashboard::spark(ui.painter(),spark_rect.shrink2(vec2(6.,4.)),recent,n,if bad>0{c.warn}else if active{c.accent}else{c.ok});
                                    spark_response.on_hover_text(format!("近 1 小时共 {} 次，异常 {bad} 次",stats.count));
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
                                        Label::new(RichText::new(val.clone()).font(font(14.)).color(if col==c.text && active {c.blue}else{col}))
                                            .truncate(),
                                    )
                                    .on_hover_text(val);
                                    let best=self.state.recommendation==*n && !self.stale() && !self.state.paused;
                                    let label=self.state.quality.get(n).map_or("—".to_owned(),|score|if best {format!("优选 {score}")}else{format!("{score} 分")});
                                    ui.add_sized([120.,31.],Label::new(RichText::new(format!("{} / {}",rate(stats.good,stats.count),overview::readable(stats.p95))).size(13.).color(c.muted)));
                                    ui.add_sized([86.,31.],Label::new(RichText::new(label).color(if best {c.ok}else{c.muted}))).on_hover_text("本次测速与最近最多 9 轮自动采样的稳定评分。分数越高越稳定，优选仅供参考。");
                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        ui.menu_button("…", &mut menu).response.on_hover_text("更多");
                                        if !active
                                            && ui
                                                .add_enabled(
                                                    self.connected
                                                        && !self.busy
                                                        && tracked
                                                        && self
                                                            .state
                                                            .available
                                                            .contains(&self.state.current),
                                                    Button::new(RichText::new("切换").color(c.accent))
                                                        .frame(false),
                                                )
                                                .clicked()
                                        {
                                            self.confirm = Some(Request::Switch {
                                                from: self.state.current.clone(),
                                                to: n.clone(),
                                            });
                                        }
                                        if ui.add(Button::new(RichText::new("详情").color(c.accent)).frame(false)).clicked() {
                                            self.detail_query.clear();
                                            self.node_detail=Some(n.clone());
                                        }
                                    });
                                });
                            });
                        ui.painter().hline(board.response.rect.x_range(),board.response.rect.bottom()+2.,(1.,c.border.gamma_multiply(0.62)));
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
        ui.add_space(12.);
        ui.horizontal(|ui| {
            small(
                ui,
                c,
                "筛选和排序仅用于查看，清除后可拖动节点更改优先顺序。",
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if self.cfg.nodes != self.draft.nodes {
                    ui.colored_label(c.warn, "名单待保存");
                } else if self.connected
                    && !self.conflict
                    && self.cfg.names().all(|n| self.state.available.contains(n))
                {
                    ui.colored_label(c.ok, "名单与后台一致");
                }
            });
        });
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
    }
    fn node_drawer(&mut self, ui: &mut Ui) {
        let Some(n) = self.node_detail.clone() else {
            return;
        };
        let c = self.c;
        ui.horizontal(|ui| {
            detail_title(ui, c, &n);
            if self.state.current == n {
                tag(ui, c, "当前在用", c.ok);
            }
        });
        let (head, head_res) =
            ui.allocate_exact_size(vec2(ui.available_width(), 58.), Sense::hover());
        let p = ui.painter();
        if let Some(last) = &self.state.last {
            let v = last.values.get(&n).copied();
            let value = match v {
                Some(0) => "失败".into(),
                Some(x) => x.to_string(),
                None => "—".into(),
            };
            let col = if self.stale() {
                c.muted
            } else if v == Some(0) {
                c.bad
            } else if v.is_some_and(|x| x > self.cfg.monitor.max_latency) {
                c.warn
            } else {
                c.accent
            };
            let bounds = p.text(
                pos2(head.left(), head.center().y),
                Align2::LEFT_CENTER,
                &value,
                digits(
                    self.tray_options.digits,
                    if value.len() > 3 { 42. } else { 52. },
                ),
                col,
            );
            if v.is_some_and(|x| x > 0) {
                text(
                    p,
                    bounds.right() + 6.,
                    bounds.bottom() - 12.,
                    Align2::LEFT_CENTER,
                    "ms",
                    14.,
                    c.muted,
                );
            }
            head_res.on_hover_text(latency(last, &n));
        }
        text(
            p,
            head.right(),
            head.center().y,
            Align2::RIGHT_CENTER,
            "近 15 分钟趋势",
            12.5,
            c.muted,
        );
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 102.), Sense::hover());
        let graph = r.with_max_y(r.bottom() - 22.).shrink2(vec2(7., 3.));
        for t in [0., 0.5, 1.] {
            ui.painter().hline(
                graph.x_range(),
                graph.top() + t * graph.height(),
                (1., c.border.gamma_multiply(0.75)),
            );
        }
        let recent = self.recent_samples();
        dashboard::spark(ui.painter(), graph, recent, &n, c.blue);
        if let (Some(first), Some(last)) = (
            recent.iter().find(|r| r.regular()),
            recent.iter().rev().find(|r| r.regular()),
        ) {
            for i in 0..4 {
                let x = graph.left() + graph.width() * i as f32 / 3.;
                text(
                    ui.painter(),
                    x,
                    r.bottom() - 9.,
                    match i {
                        0 => Align2::LEFT_CENTER,
                        3 => Align2::RIGHT_CENTER,
                        _ => Align2::CENTER_CENTER,
                    },
                    dt(first.at + (last.at - first.at) * i / 3, "%H:%M"),
                    12.,
                    c.muted,
                );
            }
        }
        ui.horizontal(|ui| {
            segment_bar(ui, c, |ui| {
                for (index, (label, _)) in RANGES.iter().enumerate().take(4) {
                    if segment(ui, c, label, self.custom.is_none() && self.range == index) {
                        self.range = index;
                        self.custom = None;
                        self.span();
                    }
                }
            });
            ui.menu_button("自定义", |ui| {
                ui.horizontal(|ui| self.date_query(ui));
            });
        });
        ui.add_space(5.);
        let s = &self.series.get(self.visible(), &n).stats;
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
    }
    pub fn records(&mut self, ui: &mut Ui) {
        if self.selected.is_some() {
            self.detail_columns(ui, false, Self::event_drawer);
            return;
        }
        let c = self.c;
        let rows = self.events.clone();
        if self.report == Report::Outcomes {
            ui.horizontal(|ui| {
                ui.label(RichText::new("切后收益").font(font(22.)));
                small(ui, c, "最近 24 小时");
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if button(ui, c, "返回切换记录", false) {
                        self.report = Report::Main;
                    }
                });
            });
            self.switch_outcomes(ui);
            return;
        }
        Frame::new().show(ui, |ui| {
            ui.set_width(ui.available_width());
            let mut export = false;
            ui.horizontal(|ui| {
                ui.label(RichText::new("切换记录").font(font(22.)));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    export = button(ui, c, "导出筛选结果", true);
                    if button(ui, c, "切后收益", false) {
                        self.report = Report::Outcomes;
                    }
                });
            });
            ui.add_space(14.);
            ui.horizontal(|ui| {
                ui.spacing_mut().interact_size.y = 34.;
                segment_bar(ui, c, |ui| {
                    for (i, label) in ["全部切换", "自动", "手动", "异常", "所有事件"]
                        .iter()
                        .enumerate()
                    {
                        if segment(ui, c, label, self.filter == i) {
                            self.filter = i;
                            self.period = 0;
                        }
                    }
                });
                ui.add_space(
                    (ui.available_width() - if self.find.is_empty() { 302. } else { 358. }).max(0.),
                );
                if ui
                    .add(
                        TextEdit::singleline(&mut self.find)
                            .margin(Margin::symmetric(10, 9))
                            .desired_width(270.)
                            .hint_text("搜索节点 / 原因"),
                    )
                    .changed()
                {
                    self.period = 0;
                }
                if !self.find.is_empty() && chip(ui, c, "清除", false) {
                    self.find.clear();
                    self.period = 0;
                }
            });
            let filter = self.find.trim().to_lowercase();
            let filtered: Vec<_> = rows
                .iter()
                .filter(|r| matches_record(r, self.filter) && matches_query(r, &filter))
                .collect();
            let end = filtered.len().saturating_sub(1) / 12;
            self.period = self.period.min(end);
            if export {
                if filtered.is_empty() {
                    self.notify("没有匹配的记录可导出", false);
                } else {
                    let list = filtered.iter().map(|r| (**r).clone()).collect::<Vec<_>>();
                    match data::export(&self.home.data, &list) {
                        Ok(p) => launch(p.parent().unwrap()),
                        Err(e) => self.notify(e.to_string(), false),
                    }
                }
            }
            ui.add_space(10.);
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
                            "切换当轮平均{} {:.0} ms",
                            if mean >= 0. { "降低" } else { "升高" },
                            mean.abs()
                        ))
                        .color(if mean >= 0. { c.muted } else { c.warn }),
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
            if let Some(r) = dashboard::event_list(ui, c, &page, false, &self.history) {
                self.selected = Some(r);
            }
            if filtered.is_empty() {
                ui.add_space(12.);
                small(ui, c, "暂无匹配事件。可切换到「所有事件」或清除搜索。");
            }
            ui.add_space((ui.available_height() - 42.).max(8.));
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
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui
                        .add_enabled(self.period < end, Button::new("下一页"))
                        .clicked()
                    {
                        self.period += 1;
                    }
                    if ui
                        .add_enabled(self.period > 0, Button::new("上一页"))
                        .clicked()
                    {
                        self.period -= 1;
                    }
                });
            });
        });
    }
    fn event_drawer(&mut self, ui: &mut Ui) {
        let Some(r) = self.selected.clone() else {
            return;
        };
        let c = self.c;
        let route = if r.before.is_empty() || r.before == r.current {
            r.current.clone()
        } else {
            format!("{}   →   {}", r.before, r.current)
        };
        ui.horizontal(|ui| {
            detail_title(ui, c, if route.is_empty() { &r.kind } else { &route });
            if r.switched() {
                tag(ui, c, "回读已确认", c.ok);
            } else if r.kind == "切换未确认" {
                tag(ui, c, "未确认", c.bad);
            }
        });
        small(
            ui,
            c,
            format!(
                "{}  /  {}  /  {}  /  {}",
                dt(r.at, "%Y-%m-%d %T"),
                r.kind,
                r.policy,
                r.reason
            ),
        );
        if !r.source.is_empty() {
            small(ui, c, format!("来源   {}", r.source));
        }
        if r.switched() || r.kind == "切换未确认" {
            ui.add_space(12.);
            let gain = dashboard::delta(&r);
            ui.columns(3, |cols| {
                for (col, (key, value, ink)) in cols.iter_mut().zip([
                    ("原节点", latency(&r, &r.before), c.warn),
                    ("目标节点", latency(&r, &r.current), c.ok),
                    (
                        if gain.is_some_and(|x| x < 0) {
                            "当轮升高"
                        } else {
                            "当轮降低"
                        },
                        gain.map_or("—".into(), |v| format!("{} ms", v.abs())),
                        c.accent,
                    ),
                ]) {
                    small(col, c, key);
                    col.add(
                        Label::new(
                            RichText::new(&value)
                                .font(digits(
                                    self.tray_options.digits,
                                    if value.len() > 8 { 20. } else { 26. },
                                ))
                                .color(ink),
                        )
                        .truncate(),
                    )
                    .on_hover_text(&value);
                }
            });
        }
        if !r.check.is_empty() {
            small(ui, c, format!("本轮类型   {}", r.check));
        }
        if !r.trial_node.is_empty() {
            let action = if r.trial_to.is_empty() {
                "保持".into()
            } else {
                format!("建议切至 {}", r.trial_to)
            };
            small(
                ui,
                c,
                format!("连接保护模拟   {}  ·  {action}", r.trial_node),
            );
        }
        if r.switched() {
            self.followup_rows(ui, &r);
        }
        row_label(
            ui,
            c,
            "阈值 / 检测间隔",
            format!("{} ms / {} 秒", r.limit, r.interval),
        );
        if !r.values.is_empty() {
            ui.collapsing("查看当轮全部节点", |ui| {
                vertical_scroll()
                    .max_height((ui.ctx().screen_rect().height() - 460.).clamp(96., 254.))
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
            });
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if button(ui, c, "关闭", true) {
                self.selected = None;
            }
        });
    }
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
                .filter(|r| r.at >= start)
                .cloned()
                .map(|mut r| {
                    if !self
                        .cfg
                        .names()
                        .chain(self.draft.names())
                        .all(|n| r.values.contains_key(n))
                    {
                        r.values.clear();
                    }
                    r
                })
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
        match self.report {
            Report::Week => {
                ui.horizontal(|ui| {
                    page_title(ui, "七天对照");
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if button(ui, c, "返回策略", false) {
                            self.report = Report::Main;
                        }
                    });
                });
                self.guard_options(ui);
                return;
            }
            Report::Advanced => {
                self.advanced_policy(ui);
                return;
            }
            Report::Simulation if self.sim.is_some() => {
                self.simulation(ui);
                return;
            }
            _ => {}
        }
        let side = (ui.available_width() * 0.245).clamp(185., 255.);
        let gap = if ui.available_width() < 900. {
            16.
        } else {
            24.
        };
        ui.spacing_mut().item_spacing.x = gap;
        let w = ui.available_width() - side - ui.spacing().item_spacing.x * 2. - 1.;
        let viewport_h = ui.available_height();
        let top = ui.cursor().top();
        let mut sep_x = 0.;
        let row = ui.horizontal_top(|ui| {
            ui.allocate_ui_with_layout(vec2(side, 0.), Layout::top_down(Align::Min), |ui| {
                ui.set_width(side);
                ui.spacing_mut().item_spacing = vec2(
                    7.,
                    if ui.ctx().screen_rect().height() < 660. {
                        6.
                    } else {
                        11.
                    },
                );
                page_title(ui, "策略配置");
                ui.add_space(8.);
                let running = self.connected
                    && self.cfg.monitor.enabled
                    && !self.state.paused
                    && !self.state.locked;
                ui.horizontal(|ui| {
                    small(ui, c, "切换方式");
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        tag(
                            ui,
                            c,
                            &format!(
                                "{}{}",
                                self.cfg.strategy.mode.title(),
                                if running { "执行中" } else { "已保存" }
                            ),
                            if running { c.ok } else { c.muted },
                        );
                    });
                });
                for mode in [
                    Mode::Stable,
                    Mode::Guard,
                    Mode::Fastest,
                    Mode::Failover,
                    Mode::Primary,
                    Mode::Score,
                ] {
                    let active = mode == self.draft.strategy.mode;
                    let saved = mode == self.cfg.strategy.mode;
                    let (r, res) = ui.allocate_exact_size(vec2(side, 39.), Sense::click());
                    res.widget_info(|| {
                        WidgetInfo::selected(
                            WidgetType::Button,
                            ui.is_enabled(),
                            active,
                            mode.title(),
                        )
                    });
                    let amount = hover_amount(ui, &res);
                    let p = ui.painter();
                    p.rect_filled(
                        r,
                        9,
                        if active {
                            c.tint
                        } else {
                            c.bg.lerp_to_gamma(c.soft, amount)
                        },
                    );
                    label_at(
                        p,
                        r.left_center() + vec2(14., 0.),
                        Align2::LEFT_CENTER,
                        mode.title(),
                        15.,
                        if active { c.accent } else { c.text },
                    );
                    if saved {
                        p.circle_filled(
                            r.right_center() - vec2(if active { 34. } else { 18. }, 0.),
                            3.5,
                            if running { c.ok } else { c.muted },
                        );
                    }
                    if active {
                        label_at(
                            p,
                            r.right_center() - vec2(18., 0.),
                            Align2::RIGHT_CENTER,
                            "›",
                            18.,
                            c.accent,
                        );
                    }
                    if res
                        .on_hover_cursor(CursorIcon::PointingHand)
                        .on_hover_text(if saved {
                            if running {
                                "当前正在执行的策略"
                            } else {
                                "当前已保存的策略"
                            }
                        } else {
                            "点击切换为草稿并查看说明"
                        })
                        .clicked()
                        && !active
                    {
                        self.sim = None;
                        if mode == Mode::Guard {
                            self.draft = self.draft.protection();
                        } else {
                            self.draft.strategy.mode = mode;
                        }
                    }
                }
                rule(ui, c);
                if ui
                    .add_sized(
                        [side, 36.],
                        Button::new(RichText::new("七天对照").color(c.accent)).frame(false),
                    )
                    .clicked()
                {
                    self.report = Report::Week;
                }
            });
            let (r, _) = ui.allocate_exact_size(vec2(1., 1.), Sense::hover());
            sep_x = r.center().x;
            ui.allocate_ui_with_layout(vec2(w, 0.), Layout::top_down(Align::Min), |ui| {
                ui.set_width(w);
                ui.spacing_mut().item_spacing.x = 10.;
                self.policy_detail(ui);
            });
        });
        let bottom = row
            .response
            .rect
            .bottom()
            .max(top + (viewport_h - 4.).max(320.));
        ui.painter()
            .vline(sep_x, top..=bottom, (1_f32, c.border.gamma_multiply(0.75)));
    }
    fn reset_policy(&mut self) {
        let d = config::defaults();
        let retention = self.draft.strategy.retention;
        let enabled = self.draft.monitor.enabled;
        let trial = self.draft.strategy.trial_until;
        self.draft.strategy = d.strategy;
        self.draft.strategy.trial_until = trial;
        self.draft.strategy.retention = retention;
        self.draft.monitor = d.monitor;
        self.draft.monitor.enabled = enabled;
        self.sim = None;
    }
    fn policy_detail(&mut self, ui: &mut Ui) {
        let c = self.c;
        ui.horizontal(|ui| {
            page_title(ui, self.draft.strategy.mode.title());
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if button(ui, c, "运行对照", true) {
                    self.sim = None;
                    self.run_simulation();
                    if self.sim.is_some() {
                        self.report = Report::Simulation;
                    }
                }
                if button(ui, c, "高级参数", false) {
                    self.report = Report::Advanced;
                }
            });
        });
        ui.add_space(9.);
        let transition = style::reveal(ui.ctx(), "policy", self.draft.strategy.mode.title(), 0.27);
        ui.multiply_opacity(0.4 + 0.6 * transition);
        Frame::new().inner_margin(16).fill(c.soft).corner_radius(11).show(ui,|ui|{ui.set_width(ui.available_width());ui.label(match self.draft.strategy.mode {
                Mode::Guard=>"优先组内按稳定评分选达标节点，再看备用组。健康时保持；连续失败可跳过冷却。10 分钟内换回或已切两次时，多观察一轮异常。",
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
            });});

        ui.add_space(14.);
        title(ui, "探测与判定");
        let guard = self.draft.guard();
        ui.columns(2, |cols| {
            let m = &mut self.draft.monitor;
            let s = &mut self.draft.strategy;
            number(
                &mut cols[0],
                c,
                "检测间隔",
                &mut m.interval,
                10..=3600,
                "秒",
            );
            number(
                &mut cols[1],
                c,
                "延迟阈值",
                &mut m.max_latency,
                1..=30000,
                "ms",
            );
            if guard {
                number(
                    &mut cols[0],
                    c,
                    "连续失败",
                    &mut m.failure_threshold,
                    2..=20,
                    "轮",
                );
                s.slow_rounds = s.slow_rounds.max(m.failure_threshold);
                number(
                    &mut cols[1],
                    c,
                    "连续异常",
                    &mut s.slow_rounds,
                    m.failure_threshold..=20,
                    "轮",
                );
                number(
                    &mut cols[0],
                    c,
                    "失败后复核",
                    &mut s.recheck_secs,
                    5..=10,
                    "秒",
                );
                number(
                    &mut cols[1],
                    c,
                    "切换冷却",
                    &mut s.cooldown,
                    0..=86400,
                    "秒",
                );
            } else {
                number(
                    &mut cols[0],
                    c,
                    "连续异常",
                    &mut m.failure_threshold,
                    1..=20,
                    "轮",
                );
                number(
                    &mut cols[1],
                    c,
                    "测速超时",
                    &mut m.timeout,
                    500..=30000,
                    "ms",
                );
                number(
                    &mut cols[0],
                    c,
                    "切换冷却",
                    &mut s.cooldown,
                    0..=86400,
                    "秒",
                );
                switch_row(&mut cols[1], c, "自动监测", "", &mut m.enabled);
            }
        });
        ui.add_space(10.);
        rule(ui, c);
        let m = &self.draft.monitor;
        let rule_text = if !m.enabled {
            "保存后将停用自动监测".to_string()
        } else if self.draft.guard() {
            format!(
                "每 {} 秒巡检，{}。超 {} ms 或失败算异常。",
                m.interval,
                self.draft.condition(),
                m.max_latency
            )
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

        title(
            ui,
            if self.cfg == self.draft {
                "当前策略"
            } else {
                "草稿预览"
            },
        );
        ui.label(rule_text);
        small(
            ui,
            c,
            format!(
                "优先  {}    备用  {}",
                self.draft.nodes.primary.join("、"),
                self.draft.nodes.backup.join("、")
            ),
        );
        if self.cfg.strategy.trial_until > now() && guard {
            ui.colored_label(c.warn, "应用后将结束对照，由连接保护接管切换。");
        }
        ui.add_space(12.);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if button(ui, c, "恢复默认策略", false) {
                self.reset_policy();
            }
        });
    }
    fn advanced_policy(&mut self, ui: &mut Ui) {
        let c = self.c;
        ui.horizontal(|ui| {
            page_title(ui, "探测与判定");
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if button(ui, c, "返回策略", false) {
                    self.report = Report::Main;
                }
                if button(ui, c, "恢复默认策略", false) {
                    self.reset_policy();
                }
            });
        });
        ui.add_space(20.);
        ui.columns(2, |col| {
            Frame::new().show(&mut col[0], |ui| {
                ui.set_width(ui.available_width());
                title(ui, "检测规则");
                let m = &mut self.draft.monitor;
                number(ui, c, "检测间隔", &mut m.interval, 10..=3600, "秒");
                number(ui, c, "延迟阈值", &mut m.max_latency, 1..=30000, "ms");
                number(ui, c, "测速超时", &mut m.timeout, 500..=30000, "ms");
                if self.draft.strategy.mode == Mode::Guard {
                    number(ui, c, "连续失败", &mut m.failure_threshold, 2..=20, "轮");
                    let slow = &mut self.draft.strategy.slow_rounds;
                    *slow = (*slow).max(m.failure_threshold);
                    number(ui, c, "连续异常", slow, m.failure_threshold..=20, "轮");
                } else {
                    number(ui, c, "连续异常", &mut m.failure_threshold, 1..=20, "轮");
                }
                small(ui, c, "超时低于检测间隔，延迟阈值不超过超时。");
            });
            Frame::new().show(&mut col[1], |ui| {
                ui.set_width(ui.available_width());
                title(ui, "防止频繁切换");
                let s = &mut self.draft.strategy;
                number(ui, c, "切换冷却", &mut s.cooldown, 0..=86400, "秒");
                if s.mode == Mode::Guard {
                    number(ui, c, "失败后复核", &mut s.recheck_secs, 5..=10, "秒");
                    small(ui, c, "切换后 5 秒复核。短时复核不重复累计同一段高延迟。");
                } else {
                    ui.add_enabled_ui(matches!(s.mode, Mode::Fastest | Mode::Score), |ui| {
                        number(ui, c, "最小改善", &mut s.margin, 0..=30000, "ms");
                    });
                    ui.add_enabled_ui(
                        matches!(s.mode, Mode::Fastest | Mode::Score | Mode::Primary),
                        |ui| {
                            number(ui, c, "连续改善 / 恢复", &mut s.recovery, 1..=100, "轮");
                        },
                    );
                }
                switch_row(ui, c, "启用自动监测", "", &mut self.draft.monitor.enabled);
                small(ui, c, "冷却仅限制高延迟或主动优化，故障时仍可切换。");
            });
        });

        ui.add_space(14.);
        rule(ui, c);
        ui.columns(2, |cols| {
            for (col, (label, url, note)) in cols.iter_mut().zip([
                (
                    "主测速地址",
                    &mut self.draft.probe.url,
                    "使用返回 HTTP 204 的 HTTPS 地址。",
                ),
                (
                    "备用复核地址",
                    &mut self.draft.probe.fallback_url,
                    "所有节点失败时才使用，仅用于诊断。",
                ),
            ]) {
                title(col, label);
                col.add(
                    TextEdit::singleline(url)
                        .desired_width(col.available_width() - 18.)
                        .margin(Margin::same(9)),
                );
                small(col, c, note);
            }
        });
    }
    fn simulation(&mut self, ui: &mut Ui) {
        let c = self.c;
        ui.horizontal(|ui| {
            page_title(ui, "策略模拟");
            tag(ui, c, "离线回放", c.accent);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if button(ui, c, "重新模拟", true) {
                    self.run_simulation();
                }
                if button(ui, c, "返回编辑", false) {
                    self.report = Report::Main;
                }
            });
        });
        small(
            ui,
            c,
            "最近 24 小时，仅回放两份名单都有数据的常规采样。模拟结果不会改变实际选路。",
        );
        ui.add_space(16.);
        let Some((a, b, d)) = &self.sim else {
            return;
        };
        if *d != self.draft {
            ui.colored_label(c.warn, "参数已变化，请重新模拟");
        }
        if a.n == 0 || b.n == 0 {
            ui.label("没有可以同时匹配两份名单的样本。");
            return;
        }
        let avg = |s: &data::ResultSet| s.good_ms.checked_div((s.n - s.failures) as u64);
        let latency = |s: &data::ResultSet| avg(s).map_or("—".to_string(), |v| format!("{v} ms"));
        let gain = avg(a)
            .zip(avg(b))
            .map_or("—".into(), |(x, y)| format!("{} ms", x as i64 - y as i64));
        let difference = 100. * (a.bad as f64 / a.n as f64 - b.bad as f64 / b.n as f64);
        Frame::new()
            .fill(c.soft)
            .inner_margin(18)
            .corner_radius(12)
            .show(ui, |ui| {
                ui.columns(4, |cols| {
                    for (col, (name, val, ink)) in cols.iter_mut().zip([
                        ("共同采样轮次", a.n.min(b.n).to_string(), c.text),
                        ("预计切换", b.changes.to_string(), c.accent),
                        (
                            "达标率提升（百分点）",
                            format!("{difference:+.1}"),
                            if difference >= 0. { c.ok } else { c.warn },
                        ),
                        ("平均响应降低", gain, c.text),
                    ]) {
                        small(col, c, name);
                        col.label(
                            RichText::new(val)
                                .font(digits(self.tray_options.digits, 29.))
                                .color(ink),
                        );
                    }
                });
            });
        ui.add_space(15.);
        report_row(
            ui,
            c,
            &[
                "指标",
                &format!("当前生效 / {}", self.cfg.strategy.mode.title()),
                &format!("编辑方案 / {}", d.strategy.mode.title()),
            ],
            true,
        );
        for (label, real, draft) in [
            (
                "预计切换",
                format!("{} 次", a.changes),
                format!("{} 次", b.changes),
            ),
            (
                "超时或失败",
                format!("{} 轮", a.failures),
                format!("{} 轮", b.failures),
            ),
            (
                "达标率",
                format!(
                    "{}  /  {} ms",
                    rate(a.n - a.bad, a.n),
                    self.cfg.monitor.max_latency
                ),
                format!(
                    "{}  /  {} ms",
                    rate(b.n - b.bad, b.n),
                    d.monitor.max_latency
                ),
            ),
            (
                "最长异常估算",
                format!("{} 秒", a.slowest),
                format!("{} 秒", b.slowest),
            ),
            ("平均响应", latency(a), latency(b)),
        ] {
            report_row(ui, c, &[label, &real, &draft], false);
        }
        small(
            ui,
            c,
            "按切换前节点统计。只使用已有采样，不补造复核或改写原检测间隔。",
        );
    }
    fn appearance(&mut self, ui: &mut Ui) {
        let c = self.c;
        let choice = if self.follow_system { 4 } else { self.theme_id };
        let mut system = self.follow_system;
        if switch_row(ui, c, "跟随系统", "", &mut system) {
            self.tray_options.desktop = if system { 4 } else { self.theme_id };
        }
        let preview_t = reveal(
            ui.ctx(),
            "appearance-cards",
            (
                self.tray_options.layout,
                self.tray_options.digits,
                self.tray_options.motion,
            ),
            0.26,
        );
        let slide_time = match self.tray_options.motion {
            0 => 0.0_f32,
            1 => 0.16_f32,
            _ => 0.28_f32,
        };
        let w = (ui.available_width() - ui.spacing().item_spacing.x * 2.) / 3.;
        ui.horizontal(|ui| {
            for (id, label) in [(1, "雾蓝"), (2, "暗夜"), (3, "暖白")] {
                let tone = Colors::get(id);
                let (r, res) = ui.allocate_exact_size(vec2(w, 142.), Sense::click());
                let over = hover_amount(ui, &res);
                let p = ui.painter();
                let on = choice == id;
                p.rect_filled(
                    r,
                    12,
                    c.surface
                        .lerp_to_gamma(c.tint, if on { 0.32 } else { 0.14 * over }),
                );
                p.rect_stroke(
                    r,
                    12,
                    (
                        if on { 2_f32 } else { 1_f32 },
                        if on || res.has_focus() {
                            c.accent
                        } else {
                            c.border
                        },
                    ),
                    StrokeKind::Inside,
                );
                let r2 = Rect::from_center_size(
                    r.center() - vec2(0., 15. + over * 2.),
                    vec2((w - 28.).min(192.), 92.),
                );
                p.rect_filled(r2, 7, tone.bg);
                p.rect_stroke(r2, 7, (1_f32, tone.border), StrokeKind::Inside);
                let x = r2.left();
                let y = r2.top();
                let k = r2.width() / 180.;
                let at = |a: f32, b: f32| pos2(x + a * k, y + b);
                // Sidebar rail shared by all layouts.
                p.rect_filled(Rect::from_min_max(at(1., 1.), at(16., 91.)), 6, tone.nav);
                for row in 0..4 {
                    let v = row as f32 * 18. + 17.;
                    p.circle_filled(
                        at(8.5, v),
                        2.3,
                        if row == 0 { tone.accent } else { tone.muted },
                    );
                }
                let mut mp = p.clone();
                mp.multiply_opacity(0.65 + 0.35 * preview_t);
                let lift = (1. - preview_t) * 2.5;
                match self.tray_options.layout {
                    0 => {
                        // Split overview: left node list + right hero & trend.
                        for row in 0..4 {
                            let v = row as f32 * 18. + 17.;
                            if row == 1 {
                                mp.rect_filled(
                                    Rect::from_min_max(at(21., v - 7.), at(74., v + 8.)),
                                    3,
                                    tone.tint,
                                );
                            }
                            mp.line_segment([at(26., v), at(57., v)], (2_f32, tone.muted));
                            mp.circle_filled(at(66., v), 2., tone.ok);
                        }
                        mp.vline(at(78., 0.).x, y + 6.0..=y + 86., (1_f32, tone.border));
                        mp.text(
                            at(87., 25. + lift),
                            Align2::LEFT_CENTER,
                            "186",
                            digits(self.tray_options.digits, 22.),
                            tone.accent,
                        );
                        mp.rect_filled(
                            Rect::from_min_max(at(143., 17.), at(172., 28.)),
                            4,
                            tone.accent,
                        );
                        let pts = [0., 6., 3., 11., 4., 8., 1., 23., 3., 7., 4., 13., 6., 9.]
                            .iter()
                            .enumerate()
                            .map(|(i, v)| at(87. + i as f32 * 6.3, 76. - v))
                            .collect();
                        mp.add(Shape::line(pts, Stroke::new(1.5_f32, tone.accent)));
                    }
                    1 => {
                        // Classic card: top metric strip + bottom chart & node cards.
                        let top_card = Rect::from_min_max(at(22., 8.), at(173., 37.));
                        mp.rect_filled(top_card, 4, tone.surface);
                        mp.rect_stroke(top_card, 4, (0.8_f32, tone.border), StrokeKind::Inside);
                        mp.text(
                            at(29., 22. + lift),
                            Align2::LEFT_CENTER,
                            "186",
                            digits(self.tray_options.digits, 15.),
                            tone.accent,
                        );
                        for col in 0..3 {
                            let cx = 74. + col as f32 * 33.;
                            mp.vline(
                                at(cx - 5., 0.).x,
                                y + 13.0..=y + 31.,
                                (0.8_f32, tone.border),
                            );
                            mp.line_segment(
                                [at(cx, 17.), at(cx + 18., 17.)],
                                (1.5_f32, tone.muted),
                            );
                            mp.line_segment([at(cx, 26.), at(cx + 22., 26.)], (2.5_f32, tone.text));
                        }
                        let chart_card = Rect::from_min_max(at(22., 42.), at(118., 85.));
                        mp.rect_filled(chart_card, 4, tone.surface);
                        mp.rect_stroke(chart_card, 4, (0.8_f32, tone.border), StrokeKind::Inside);
                        let pts = [2., 7., 5., 12., 8., 15., 6., 18., 10., 13.]
                            .iter()
                            .enumerate()
                            .map(|(i, v)| at(28. + i as f32 * 9.2, 76. - v))
                            .collect();
                        mp.add(Shape::line(pts, Stroke::new(1.4_f32, tone.accent)));
                        let list_card = Rect::from_min_max(at(123., 42.), at(173., 85.));
                        mp.rect_filled(list_card, 4, tone.surface);
                        mp.rect_stroke(list_card, 4, (0.8_f32, tone.border), StrokeKind::Inside);
                        for row in 0..3 {
                            let ry = 51. + row as f32 * 12.;
                            if row == 0 {
                                mp.rect_filled(
                                    Rect::from_min_max(at(126., ry - 4.5), at(170., ry + 4.5)),
                                    2,
                                    tone.tint,
                                );
                            }
                            mp.line_segment([at(130., ry), at(154., ry)], (1.8_f32, tone.muted));
                            mp.circle_filled(at(164., ry), 1.8, tone.ok);
                        }
                    }
                    _ => {
                        // Dashboard instrument: circular gauge + metric strip + bottom split cards.
                        let top_card = Rect::from_min_max(at(22., 7.), at(173., 44.));
                        mp.rect_filled(top_card, 4, tone.surface);
                        mp.rect_stroke(top_card, 4, (0.8_f32, tone.border), StrokeKind::Inside);
                        let gc = at(42., 25.5);
                        let gr = 13.5 * k.min(1.0);
                        mp.circle_stroke(gc, gr, Stroke::new(2.2_f32, tone.border));
                        let arc: Vec<Pos2> = (0..=18)
                            .map(|i| {
                                let a = (135. + 210. * (i as f32 / 18.)).to_radians();
                                gc + Vec2::angled(a) * gr
                            })
                            .collect();
                        mp.add(Shape::line(arc, Stroke::new(2.2_f32, tone.accent)));
                        mp.text(
                            gc + vec2(0., lift * 0.5),
                            Align2::CENTER_CENTER,
                            "186",
                            digits(self.tray_options.digits, 9.5),
                            tone.accent,
                        );
                        for col in 0..3 {
                            let cx = 70. + col as f32 * 34.;
                            mp.line_segment(
                                [at(cx, 18.), at(cx + 18., 18.)],
                                (1.5_f32, tone.muted),
                            );
                            mp.line_segment(
                                [at(cx, 28.), at(cx + 22., 28.)],
                                (2.5_f32, if col == 0 { tone.ok } else { tone.text }),
                            );
                        }
                        let chart_card = Rect::from_min_max(at(22., 49.), at(118., 86.));
                        mp.rect_filled(chart_card, 4, tone.surface);
                        mp.rect_stroke(chart_card, 4, (0.8_f32, tone.border), StrokeKind::Inside);
                        let pts = [3., 8., 6., 14., 9., 11., 16., 10., 13., 9.]
                            .iter()
                            .enumerate()
                            .map(|(i, v)| at(28. + i as f32 * 9.2, 79. - v))
                            .collect();
                        mp.add(Shape::line(pts, Stroke::new(1.4_f32, tone.accent)));
                        let list_card = Rect::from_min_max(at(123., 49.), at(173., 86.));
                        mp.rect_filled(list_card, 4, tone.surface);
                        mp.rect_stroke(list_card, 4, (0.8_f32, tone.border), StrokeKind::Inside);
                        for row in 0..3 {
                            let ry = 57. + row as f32 * 10.5;
                            mp.line_segment([at(129., ry), at(154., ry)], (1.8_f32, tone.muted));
                            mp.circle_filled(at(164., ry), 1.8, tone.ok);
                        }
                    }
                }
                let y = r.bottom() - 17.;
                p.circle_filled(pos2(r.left() + 18., y), 5., tone.accent);
                label_at(
                    p,
                    pos2(r.left() + 32., y),
                    Align2::LEFT_CENTER,
                    label,
                    14.,
                    c.text,
                );
                if on {
                    p.circle_filled(pos2(r.right() - 21., y), 8., c.accent);
                    p.circle_filled(pos2(r.right() - 21., y), 3., c.on_accent);
                }
                if res.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                    self.tray_options.desktop = id;
                }
            }
        });
        let p = &mut self.tray_options;

        // Helper for animated sliding-thumb segmented tracks.
        let layout_note = match p.layout {
            1 => "顶部读数，卡片分栏",
            2 => "顶部表盘，多维状态",
            _ => "左侧节点，右侧趋势",
        };
        let digits_note = match p.digits {
            1 => "现代无衬线 · 干练清晰",
            2 => "等宽数字 · 严格对齐",
            _ => "经典衬线 · 杂志读数",
        };
        let motion_note = match p.motion {
            0 => "立即切换，无过渡动画",
            2 => "弹性入场与层次过渡",
            _ => "柔和淡入与平滑切换",
        };

        // 1. Overview layout selector with visual wireframes.
        rule(ui, c);
        ui.horizontal_wrapped(|ui| {
            ui.vertical(|ui| {
                ui.set_width(163.);
                ui.spacing_mut().item_spacing.y = 3.;
                title(ui, "总览布局");
                small(ui, c, layout_note);
            });
            Frame::new()
                .fill(c.soft)
                .corner_radius(9)
                .inner_margin(4)
                .show(ui, |ui| {
                    let count = 3usize;
                    let gap = 3.;
                    let cell_w = (ui.available_width() - gap * (count - 1) as f32) / count as f32;
                    let cell_h = 54.;
                    let (track_rect, _) =
                        ui.allocate_exact_size(vec2(ui.available_width(), cell_h), Sense::hover());
                    let slide = ui.ctx().animate_value_with_time(
                        ui.id().with("layout-slide"),
                        p.layout.min(2) as f32,
                        slide_time,
                    );
                    let thumb = Rect::from_min_size(
                        pos2(track_rect.left() + slide * (cell_w + gap), track_rect.top()),
                        vec2(cell_w, cell_h),
                    );
                    ui.painter().rect_filled(thumb, 7, c.surface);
                    ui.painter().rect_stroke(
                        thumb,
                        7,
                        (1_f32, c.accent.gamma_multiply(0.38)),
                        StrokeKind::Inside,
                    );
                    for (i, name) in ["双栏", "经典卡片", "仪表盘"].iter().enumerate() {
                        let cell = Rect::from_min_size(
                            pos2(
                                track_rect.left() + i as f32 * (cell_w + gap),
                                track_rect.top(),
                            ),
                            vec2(cell_w, cell_h),
                        );
                        let res =
                            ui.interact(cell, ui.id().with(("layout-opt", i)), Sense::click());
                        let selected = p.layout == i as u8;
                        let hover = hover_amount(ui, &res);
                        let painter = ui.painter();
                        if !selected && hover > 0. {
                            painter.rect_filled(cell, 7, c.surface.gamma_multiply(0.45 * hover));
                        }
                        let icon_col = if selected {
                            c.accent
                        } else {
                            c.muted.lerp_to_gamma(c.text, hover * 0.5)
                        };
                        let box_r = Rect::from_center_size(
                            pos2(cell.center().x, cell.top() + 18.),
                            vec2(38., 22.),
                        );
                        painter.rect_stroke(
                            box_r,
                            3,
                            (1_f32, icon_col.gamma_multiply(0.55)),
                            StrokeKind::Inside,
                        );
                        let bx = box_r.left();
                        let by = box_r.top();
                        match i {
                            0 => {
                                painter.rect_filled(
                                    Rect::from_min_max(
                                        pos2(bx + 2.5, by + 2.5),
                                        pos2(bx + 13., by + 19.5),
                                    ),
                                    2,
                                    icon_col.gamma_multiply(0.26),
                                );
                                painter.line_segment(
                                    [pos2(bx + 17., by + 7.), pos2(bx + 29., by + 7.)],
                                    (2_f32, icon_col),
                                );
                                painter.line_segment(
                                    [pos2(bx + 17., by + 15.), pos2(bx + 34., by + 12.)],
                                    (1.5_f32, icon_col.gamma_multiply(0.75)),
                                );
                            }
                            1 => {
                                painter.rect_filled(
                                    Rect::from_min_max(
                                        pos2(bx + 2.5, by + 2.5),
                                        pos2(bx + 35.5, by + 9.),
                                    ),
                                    2,
                                    icon_col.gamma_multiply(0.32),
                                );
                                painter.rect_filled(
                                    Rect::from_min_max(
                                        pos2(bx + 2.5, by + 11.5),
                                        pos2(bx + 23.5, by + 19.5),
                                    ),
                                    2,
                                    icon_col.gamma_multiply(0.20),
                                );
                                painter.rect_filled(
                                    Rect::from_min_max(
                                        pos2(bx + 26., by + 11.5),
                                        pos2(bx + 35.5, by + 19.5),
                                    ),
                                    2,
                                    icon_col.gamma_multiply(0.20),
                                );
                            }
                            _ => {
                                painter.circle_stroke(
                                    pos2(bx + 9.5, by + 7.5),
                                    4.2,
                                    Stroke::new(1.6_f32, icon_col),
                                );
                                painter.line_segment(
                                    [pos2(bx + 17., by + 6.), pos2(bx + 34., by + 6.)],
                                    (1.8_f32, icon_col.gamma_multiply(0.7)),
                                );
                                painter.line_segment(
                                    [pos2(bx + 17., by + 10.), pos2(bx + 29., by + 10.)],
                                    (1.4_f32, icon_col.gamma_multiply(0.45)),
                                );
                                painter.rect_filled(
                                    Rect::from_min_max(
                                        pos2(bx + 2.5, by + 13.5),
                                        pos2(bx + 24., by + 19.5),
                                    ),
                                    2,
                                    icon_col.gamma_multiply(0.22),
                                );
                                painter.rect_filled(
                                    Rect::from_min_max(
                                        pos2(bx + 26., by + 13.5),
                                        pos2(bx + 35.5, by + 19.5),
                                    ),
                                    2,
                                    icon_col.gamma_multiply(0.22),
                                );
                            }
                        }
                        text(
                            painter,
                            cell.center().x,
                            cell.bottom() - 11.,
                            Align2::CENTER_CENTER,
                            *name,
                            12.5,
                            if selected { c.accent } else { c.muted },
                        );
                        if res.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                            p.layout = i as u8;
                        }
                    }
                });
        });

        // 2. Digit font selector with live specimen glyphs.
        rule(ui, c);
        ui.horizontal_wrapped(|ui| {
            ui.vertical(|ui| {
                ui.set_width(163.);
                ui.spacing_mut().item_spacing.y = 3.;
                title(ui, "数字字体");
                small(ui, c, digits_note);
            });
            Frame::new()
                .fill(c.soft)
                .corner_radius(9)
                .inner_margin(4)
                .show(ui, |ui| {
                    let count = 3usize;
                    let gap = 3.;
                    let cell_w = (ui.available_width() - gap * (count - 1) as f32) / count as f32;
                    let cell_h = 52.;
                    let (track_rect, _) =
                        ui.allocate_exact_size(vec2(ui.available_width(), cell_h), Sense::hover());
                    let slide = ui.ctx().animate_value_with_time(
                        ui.id().with("digits-slide"),
                        p.digits.min(2) as f32,
                        slide_time,
                    );
                    let thumb = Rect::from_min_size(
                        pos2(track_rect.left() + slide * (cell_w + gap), track_rect.top()),
                        vec2(cell_w, cell_h),
                    );
                    ui.painter().rect_filled(thumb, 7, c.surface);
                    ui.painter().rect_stroke(
                        thumb,
                        7,
                        (1_f32, c.accent.gamma_multiply(0.38)),
                        StrokeKind::Inside,
                    );
                    for (i, name) in ["经典衬线", "现代无衬线", "等宽数字"].iter().enumerate()
                    {
                        let cell = Rect::from_min_size(
                            pos2(
                                track_rect.left() + i as f32 * (cell_w + gap),
                                track_rect.top(),
                            ),
                            vec2(cell_w, cell_h),
                        );
                        let res =
                            ui.interact(cell, ui.id().with(("digits-opt", i)), Sense::click());
                        let selected = p.digits == i as u8;
                        let hover = hover_amount(ui, &res);
                        let painter = ui.painter();
                        if !selected && hover > 0. {
                            painter.rect_filled(cell, 7, c.surface.gamma_multiply(0.45 * hover));
                        }
                        painter.text(
                            pos2(cell.center().x, cell.top() + 17.),
                            Align2::CENTER_CENTER,
                            "186",
                            digits(i as u8, 17.),
                            if selected { c.accent } else { c.text },
                        );
                        text(
                            painter,
                            cell.center().x,
                            cell.bottom() - 11.,
                            Align2::CENTER_CENTER,
                            *name,
                            12.,
                            if selected { c.accent } else { c.muted },
                        );
                        if res.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                            p.digits = i as u8;
                        }
                    }
                });
        });

        // 3. Mini theme selector with palette swatches.
        rule(ui, c);
        ui.horizontal_wrapped(|ui| {
            ui.vertical(|ui| {
                ui.set_width(163.);
                ui.spacing_mut().item_spacing.y = 3.;
                title(ui, "Mini 主题");
                small(ui, c, "可单独为小窗配色");
            });
            Frame::new()
                .fill(c.soft)
                .corner_radius(9)
                .inner_margin(4)
                .show(ui, |ui| {
                    let items = ["跟随主窗口", "雾蓝", "暗夜", "暖白"];
                    let gap = 3.;
                    let cell_w = (ui.available_width() - gap * (items.len() - 1) as f32)
                        / items.len() as f32;
                    let cell_h = 34.;
                    let (track_rect, _) =
                        ui.allocate_exact_size(vec2(ui.available_width(), cell_h), Sense::hover());
                    let slide = ui.ctx().animate_value_with_time(
                        ui.id().with("mini-theme-slide"),
                        p.theme.min(3) as f32,
                        slide_time,
                    );
                    let thumb = Rect::from_min_size(
                        pos2(track_rect.left() + slide * (cell_w + gap), track_rect.top()),
                        vec2(cell_w, cell_h),
                    );
                    ui.painter().rect_filled(thumb, 7, c.surface);
                    ui.painter().rect_stroke(
                        thumb,
                        7,
                        (1_f32, c.accent.gamma_multiply(0.38)),
                        StrokeKind::Inside,
                    );
                    for (i, name) in items.iter().enumerate() {
                        let cell = Rect::from_min_size(
                            pos2(
                                track_rect.left() + i as f32 * (cell_w + gap),
                                track_rect.top(),
                            ),
                            vec2(cell_w, cell_h),
                        );
                        let res =
                            ui.interact(cell, ui.id().with(("mini-theme-opt", i)), Sense::click());
                        let selected = p.theme == i as u8;
                        let hover = hover_amount(ui, &res);
                        let painter = ui.painter();
                        if !selected && hover > 0. {
                            painter.rect_filled(cell, 7, c.surface.gamma_multiply(0.45 * hover));
                        }
                        let tone = if i == 0 { c } else { Colors::get(i as u8) };
                        let text_col = if selected { c.accent } else { c.muted };
                        let galley = painter.layout_no_wrap(
                            (*name).to_owned(),
                            FontId::proportional(13.),
                            text_col,
                        );
                        let total_w = 14. + 6. + galley.size().x;
                        let start_x = cell.center().x - total_w * 0.5;
                        let dot_c = pos2(start_x + 6., cell.center().y);
                        painter.circle_filled(dot_c, 5.5, tone.bg);
                        painter.circle_stroke(dot_c, 5.5, Stroke::new(1_f32, tone.border));
                        painter.circle_filled(dot_c, 2.8, tone.accent);
                        text(
                            painter,
                            start_x + 17.,
                            cell.center().y,
                            Align2::LEFT_CENTER,
                            *name,
                            13.,
                            text_col,
                        );
                        if res.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                            p.theme = i as u8;
                        }
                    }
                });
        });

        // 4. Motion intensity selector with animated sliding thumb.
        rule(ui, c);
        ui.horizontal_wrapped(|ui| {
            ui.vertical(|ui| {
                ui.set_width(163.);
                ui.spacing_mut().item_spacing.y = 3.;
                title(ui, "动效强度");
                small(ui, c, motion_note);
            });
            Frame::new()
                .fill(c.soft)
                .corner_radius(9)
                .inner_margin(4)
                .show(ui, |ui| {
                    let items = ["关闭", "轻柔", "丰富"];
                    let gap = 3.;
                    let cell_w = (ui.available_width() - gap * (items.len() - 1) as f32)
                        / items.len() as f32;
                    let cell_h = 34.;
                    let (track_rect, _) =
                        ui.allocate_exact_size(vec2(ui.available_width(), cell_h), Sense::hover());
                    let slide = ui.ctx().animate_value_with_time(
                        ui.id().with("motion-slide"),
                        p.motion.min(2) as f32,
                        slide_time,
                    );
                    let thumb = Rect::from_min_size(
                        pos2(track_rect.left() + slide * (cell_w + gap), track_rect.top()),
                        vec2(cell_w, cell_h),
                    );
                    ui.painter().rect_filled(thumb, 7, c.surface);
                    ui.painter().rect_stroke(
                        thumb,
                        7,
                        (1_f32, c.accent.gamma_multiply(0.38)),
                        StrokeKind::Inside,
                    );
                    for (i, name) in items.iter().enumerate() {
                        let cell = Rect::from_min_size(
                            pos2(
                                track_rect.left() + i as f32 * (cell_w + gap),
                                track_rect.top(),
                            ),
                            vec2(cell_w, cell_h),
                        );
                        let res =
                            ui.interact(cell, ui.id().with(("motion-opt", i)), Sense::click());
                        let selected = p.motion == i as u8;
                        let hover = hover_amount(ui, &res);
                        let painter = ui.painter();
                        if !selected && hover > 0. {
                            painter.rect_filled(cell, 7, c.surface.gamma_multiply(0.45 * hover));
                        }
                        text(
                            painter,
                            cell.center().x,
                            cell.center().y,
                            Align2::CENTER_CENTER,
                            *name,
                            13.,
                            if selected { c.accent } else { c.muted },
                        );
                        if res.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                            p.motion = i as u8;
                        }
                    }
                });
        });
    }
    fn general_settings(&mut self, ui: &mut Ui) {
        let c = self.c;
        ui.scope(|ui| {
            ui.set_width(ui.available_width());
            let status = if self.preview {
                "离线预览"
            } else if !self.connected {
                "未连接"
            } else if self.state.paused {
                "已暂停"
            } else if !self.cfg.monitor.enabled {
                "已停用"
            } else {
                "已连接"
            };
            let col = if self.preview || !self.connected {
                c.muted
            } else if self.state.paused || !self.cfg.monitor.enabled {
                c.warn
            } else {
                c.ok
            };
            Frame::new()
                .fill(col.gamma_multiply(0.1))
                .corner_radius(10)
                .inner_margin(18)
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal_wrapped(|ui| {
                        dot(ui, col);
                        ui.colored_label(col, format!("后台{status}"));
                        if self.connected || self.preview {
                            small(
                                ui,
                                c,
                                format!(
                                    "{}   /   每 {} 秒检测",
                                    self.state.current, self.cfg.monitor.interval
                                ),
                            );
                        }
                    });
                });
            ui.add_space(10.);
            if self.state.follows_group == Some(true) {
                small(ui, c, "OpenAI 当前跟随受控组，切换会影响新连接。");
            }
            use clash_node_watch::startup::{self, State as Boot};
            let startup_state = if self.capture && self.preview {
                Ok(Boot::On)
            } else {
                startup::state(&self.home)
            };
            ui.scope(|ui| match startup_state {
                Ok(state @ (Boot::On | Boot::Off)) => {
                    let mut on = state == Boot::On;
                    if ui
                        .add_enabled_ui(!self.preview && !self.capture, |ui| {
                            switch_row(
                                ui,
                                c,
                                "登录 Windows 时启动后台",
                                "仅启动托盘，不打开管理窗口。",
                                &mut on,
                            )
                        })
                        .inner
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
        });
        rule(ui, c);
        if switch_row(
            ui,
            c,
            "紧凑布局",
            "减小内容间距，在同一窗口显示更多信息。",
            &mut self.dense,
        ) {
            self.set_option("compact.ui", self.dense.then_some("compact"));
        }
        rule(ui, c);
        ui.horizontal_wrapped(|ui| {
            title(ui, "界面缩放");
            segment_bar(ui, c, |ui| {
                for pct in [90, 100, 110] {
                    if segment(ui, c, &format!("{pct}%"), self.scale_percent == pct) {
                        self.scale_percent = pct;
                        self.set_option("scale.ui", Some(&pct.to_string()));
                    }
                }
            });
            if (ui.ctx().zoom_factor() * 100. - self.scale_percent as f32).abs() > 1. {
                small(ui, c, "已按窗口大小适配");
            }
        });
        ui.add_space(20.);
        small(
            ui,
            c,
            "关闭管理窗口后，后台仍继续工作。可从托盘 Mini 重新打开。",
        );
    }
    fn mini_settings(&mut self, ui: &mut Ui) {
        let c = self.c;
        ui.scope(|ui| {
            ui.set_width(ui.available_width());
            let p = &mut self.tray_options;
            for (name, note, flag) in [
                (
                    "图标跟随状态",
                    "猫脸随监测状态和任务栏深浅变化，关闭后固定为紫色。",
                    &mut p.dynamic,
                ),
                (
                    "节点趋势图",
                    "在每个节点旁显示最近的延迟变化。",
                    &mut p.trends,
                ),
                (
                    "检测倒计时",
                    "显示距离下一次检测的剩余时间。",
                    &mut p.countdown,
                ),
                (
                    "中键立即测速",
                    "在托盘图标上单击中键，额外测速一次。",
                    &mut p.middle,
                ),
            ] {
                switch_row(ui, c, name, note, flag);
                rule(ui, c);
            }
            let theme_names = ["跟随主窗口", "雾蓝", "暗夜", "暖白"];
            let current_theme = theme_names[usize::from(p.theme.min(3))];
            ui.horizontal(|ui| {
                small(ui, c, format!("Mini 主题  ·  {current_theme}"));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if chip(ui, c, "前往外观修改  ›", false) {
                        self.settings_page = 1;
                    }
                });
            });
            ui.horizontal_wrapped(|ui| {
                small(ui, c, "左键开关 Mini，右键打开菜单。拖动顶栏可移动窗口。");
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let theme = Colors::get(p.mini_choice(self.theme_id));
                    let (r, _) = ui.allocate_exact_size(vec2(148., 34.), Sense::hover());
                    let painter = ui.painter();
                    let show = reveal(
                        ui.ctx(),
                        "mini-preview",
                        (p.mini_choice(self.theme_id), p.trends, p.countdown),
                        0.28,
                    );
                    painter.rect_filled(r, 8, theme.surface);
                    painter.rect_stroke(r, 8, (1., theme.border), StrokeKind::Inside);
                    label_at(
                        painter,
                        r.left_center() + vec2(10., 0.),
                        Align2::LEFT_CENTER,
                        "Mini",
                        13.,
                        theme.text,
                    );
                    if p.trends {
                        let area =
                            Rect::from_center_size(r.center() + vec2(19., 0.), vec2(76., 19.));
                        let rows =
                            &self.history[self.history.partition_point(|r| r.at < now() - 900)..];
                        dashboard::spark(painter, area, rows, &self.state.current, theme.blue);
                    }
                    if p.countdown {
                        painter.rect_filled(
                            Rect::from_min_size(
                                r.left_bottom() + vec2(9., -4.),
                                vec2(100. * show, 2.),
                            ),
                            1,
                            theme.accent,
                        );
                    }
                });
            });
        });
    }
    fn notification_settings(&mut self, ui: &mut Ui) {
        let c = self.c;

        let p = &mut self.tray_options;
        for (flag, name, note) in [
            (
                &mut p.switches,
                "自动切换",
                "回读确认后显示原节点与新节点。",
            ),
            (&mut p.errors, "故障异常", "同一持续故障只提醒一次。"),
            (&mut p.recovered, "恢复正常", "当前线路恢复后发送通知。"),
            (&mut p.sound, "提示声音", "同时遵循 Windows 的勿扰设置。"),
        ] {
            switch_row(ui, c, name, note, flag);
            rule(ui, c);
        }
        ui.add_space(14.);
        Frame::new()
            .fill(c.soft)
            .corner_radius(10)
            .inner_margin(16)
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.image((self.logo.id(), Vec2::splat(40.)));
                    ui.vertical(|ui| {
                        title(ui, "NekoWatch");
                        ui.label(format!(
                            "已切换至 {}",
                            if self.state.current.is_empty() {
                                "目标节点"
                            } else {
                                &self.state.current
                            }
                        ));
                        small(ui, c, "通知预览   ·   自动切换确认后显示");
                    });
                });
            });
    }
    fn storage_settings(&mut self, ui: &mut Ui) {
        let c = self.c;

        ui.set_width(ui.available_width());
        title(ui, "本机存储");
        number(
            ui,
            c,
            "原始采样保留",
            &mut self.draft.strategy.retention,
            1..=365,
            "天",
        );
        number(
            ui,
            c,
            "日志单文件上限",
            &mut self.draft.log.max_size_mb,
            1..=50,
            "MiB",
        );
        if self.draft.strategy.retention < self.cfg.strategy.retention {
            ui.colored_label(c.warn, "保存后，超过新保留期的原始数据会在下次清理时删除。");
        }
        let bytes = ["watch.db", "watch.db-wal", "watch.db-shm"]
            .iter()
            .filter_map(|f| fs::metadata(self.home.data.join(f)).ok())
            .map(|m| m.len())
            .sum::<u64>();
        let size = match bytes {
            0 => "未连接".to_owned(),
            1..1048576 => format!("{:.1} KiB", bytes as f64 / 1024.),
            _ => format!("{:.2} MiB", bytes as f64 / 1048576.),
        };
        row_label(
            ui,
            c,
            "数据库占用",
            format!("{size}   ·   watch.db 及临时文件"),
        );
        small(
            ui,
            c,
            "小时统计保留 365 天。已确认的切换记录长期保留，CSV 导出在数据目录的 exports 文件夹。",
        );
        rule(ui, c);
        ui.set_width(ui.available_width());
        title(ui, "本地文件");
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
            if button(ui, c, "打开配置文件", false)
                && let Ok(file) = Config::file_for(&self.home.data, &self.cfg.clash.profile)
            {
                launch(&file);
            }
            if button(ui, c, "打开启动文件夹", false)
                && let Some(a) = std::env::var_os("APPDATA")
            {
                launch(&PathBuf::from(a).join(r"Microsoft\Windows\Start Menu\Programs\Startup"));
            }
        });
        ui.horizontal_wrapped(|ui| {
            if button(ui, c, "导出最近 24 小时", true) {
                let start = now() - 86400;
                let rows = &self.history[self.history.partition_point(|r| r.at < start)..];
                match data::export(&self.home.data, rows) {
                    Ok(path) => launch(path.parent().unwrap()),
                    Err(e) => self.notify(e.to_string(), false),
                }
            }
            if button(ui, c, "刷新数据", false) {
                let _ = self.tx.send(Cmd::Refresh);
            }
        });
    }
    pub fn settings(&mut self, ui: &mut Ui) {
        let c = self.c;
        let previous = self.tray_options.clone();
        let cats = [
            "常规",
            "外观",
            "托盘与 Mini",
            "通知",
            "文件与存储",
            "使用帮助",
            "关于与更新",
        ];
        let side = if ui.available_width() < 910. {
            142.
        } else {
            179.
        };
        let gap = if ui.available_width() < 900. {
            16.
        } else {
            28.
        };
        ui.spacing_mut().item_spacing.x = gap;
        let content = ui.available_width() - side - 2. * gap - 1.;
        let viewport_h = ui.available_height();
        let top = ui.cursor().top();
        let mut sep_x = 0.;
        let row = ui.horizontal_top(|ui| {
            ui.allocate_ui_with_layout(vec2(side, 0.), Layout::top_down(Align::Min), |ui| {
                ui.set_width(side);
                page_title(ui, "设置");
                ui.add_space(10.);
                for (i, n) in cats.iter().enumerate() {
                    let active = self.settings_page == i;
                    let (r, res) = ui.allocate_exact_size(vec2(side, 42.), Sense::click());
                    let hover = hover_amount(ui, &res);
                    let p = ui.painter();
                    p.rect_filled(
                        r,
                        10,
                        if active {
                            c.tint
                        } else {
                            c.bg.lerp_to_gamma(c.soft, hover)
                        },
                    );
                    label_at(
                        p,
                        r.left_center() + vec2(14., 0.),
                        Align2::LEFT_CENTER,
                        n,
                        14.,
                        if active { c.accent } else { c.text },
                    );
                    if active {
                        label_at(
                            p,
                            r.right_center() - vec2(13., 0.),
                            Align2::RIGHT_CENTER,
                            "›",
                            19.,
                            c.accent,
                        );
                    }
                    if res.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                        self.settings_page = i;
                    }
                }
            });
            let (sep, _) = ui.allocate_exact_size(vec2(1., 1.), Sense::hover());
            sep_x = sep.center().x;
            ui.allocate_ui_with_layout(vec2(content, 0.), Layout::top_down(Align::Min), |ui| {
                ui.set_width(content);
                ui.spacing_mut().item_spacing.x = 8.;
                ui.horizontal(|ui| {
                    page_title(ui, cats[self.settings_page]);
                    if self.settings_page == 1 {
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            small(ui, c, "更改自动保存");
                        });
                    }
                });
                ui.add_space(10.);
                ui.push_id(self.settings_page, |ui| match self.settings_page {
                    0 => self.general_settings(ui),
                    1 => self.appearance(ui),
                    2 => self.mini_settings(ui),
                    3 => self.notification_settings(ui),
                    4 => self.storage_settings(ui),
                    5 => self.native_help(ui),
                    _ => {
                        self.updater.show(
                            ui,
                            c,
                            &self.home,
                            !self.busy && self.cfg == self.draft,
                            self.logo.id(),
                        );
                    }
                });
            });
        });
        let bottom = row
            .response
            .rect
            .bottom()
            .max(top + (viewport_h - 4.).max(320.));
        ui.painter()
            .vline(sep_x, top..=bottom, (1_f32, c.border.gamma_multiply(0.75)));
        if self.tray_options != previous {
            if !self.preview && !self.capture && self.tray_options.theme == previous.theme {
                self.tray_options.theme =
                    clash_node_watch::display::Preferences::load(&self.home.data).theme;
            }
            if !self.capture
                && !self.preview
                && let Err(e) = self.tray_options.save(&self.home.data)
            {
                self.tray_options = previous;
                self.notify(format!("无法保存外观设置 · {e}"), false);
            } else if self.tray_options.desktop != previous.desktop {
                let id = self.tray_options.desktop;
                self.follow_system = id == 4;
                let resolved = if id == 4 {
                    if ui.ctx().system_theme() == Some(Theme::Dark) {
                        2
                    } else {
                        3
                    }
                } else {
                    id
                };
                self.apply_theme(ui.ctx(), resolved);
            }
        }
    }
}
