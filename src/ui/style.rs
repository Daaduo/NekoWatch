use eframe::egui::*;
use std::{path::PathBuf, sync::Arc};
#[derive(Clone, Copy)]
pub struct Colors {
    pub nav: Color32,
    pub on_accent: Color32,
    pub bg: Color32,
    pub surface: Color32,
    pub soft: Color32,
    pub text: Color32,
    pub muted: Color32,
    pub border: Color32,
    pub blue: Color32,
    pub accent: Color32,
    pub tint: Color32,
    pub ok: Color32,
    pub warn: Color32,
    pub bad: Color32,
}
// Show translucent floating scrollbars only when lists overflow so long rosters remain discoverable.
pub fn vertical_scroll() -> ScrollArea {
    ScrollArea::vertical()
        .scroll_bar_visibility(scroll_area::ScrollBarVisibility::VisibleWhenNeeded)
}
pub fn rgb(x: u32) -> Color32 {
    Color32::from_rgb((x >> 16) as u8, (x >> 8) as u8, x as u8)
}
impl Colors {
    pub fn get(theme: u8) -> Self {
        let p = clash_node_watch::display::Palette::theme(theme);
        Self {
            nav: rgb(p.nav),
            on_accent: rgb(p.on),
            bg: rgb(p.bg),
            surface: rgb(p.card),
            soft: rgb(p.soft),
            text: rgb(p.fg),
            muted: rgb(p.muted),
            border: rgb(p.edge),
            blue: rgb(p.accent),
            accent: rgb(p.accent),
            tint: rgb(p.tint),
            ok: rgb(p.good),
            warn: rgb(p.warn),
            bad: rgb(p.bad),
        }
    }
    pub fn action(self) -> Color32 {
        self.accent
    }
    pub fn card(self) -> Frame {
        Frame::new()
            .inner_margin(Margin::symmetric(13, 11))
            .corner_radius(10)
            .stroke((1., self.border))
            .fill(self.surface)
    }
    pub fn apply(self, ctx: &Context, dark: bool) {
        ctx.set_theme(if dark { Theme::Dark } else { Theme::Light });
        let mut style = (*ctx.style()).clone();
        let mut v = if dark {
            Visuals::dark()
        } else {
            Visuals::light()
        };
        v.override_text_color = Some(self.text);
        v.hyperlink_color = self.accent;
        v.panel_fill = self.bg;
        v.window_fill = self.surface;
        v.window_corner_radius = CornerRadius::same(12);
        style.spacing.window_margin = Margin::same(20);
        v.extreme_bg_color = self.soft;
        v.faint_bg_color = self.soft;
        v.code_bg_color = self.soft;
        v.selection.bg_fill = self.accent;
        v.selection.stroke = Stroke::new(1_f32, self.on_accent);
        v.window_stroke = Stroke::new(1_f32, self.border);
        v.widgets.inactive.weak_bg_fill = self.soft;
        v.widgets.inactive.bg_fill = self.soft;
        v.widgets.inactive.bg_stroke = Stroke::new(1_f32, self.border);
        v.widgets.noninteractive.bg_stroke = Stroke::new(1_f32, self.border);
        v.widgets.noninteractive.fg_stroke = Stroke::new(1_f32, self.muted);
        v.widgets.hovered.weak_bg_fill = self.tint;
        v.widgets.hovered.bg_stroke = Stroke::new(1_f32, self.blue);
        v.widgets.active.weak_bg_fill = self.tint;
        for w in [
            &mut v.widgets.inactive,
            &mut v.widgets.hovered,
            &mut v.widgets.active,
        ] {
            w.corner_radius = CornerRadius::same(6);
            w.expansion = 0.;
        }
        v.widgets.inactive.fg_stroke.color = self.muted;
        v.widgets.hovered.fg_stroke.color = self.accent;
        v.widgets.active.fg_stroke.color = self.accent;
        style.spacing.scroll.floating = true;
        style.spacing.scroll.bar_width = 7.;
        style.spacing.scroll.floating_width = 3.5;
        style.spacing.scroll.floating_allocated_width = 0.;
        style.spacing.scroll.bar_inner_margin = 4.;
        style.spacing.scroll.bar_outer_margin = 4.;
        style.spacing.scroll.handle_min_length = 32.;
        style.spacing.scroll.foreground_color = true;
        style.spacing.scroll.dormant_background_opacity = 0.;
        style.spacing.scroll.active_background_opacity = 0.;
        style.spacing.scroll.interact_background_opacity = 0.;
        style.spacing.scroll.dormant_handle_opacity = 0.22;
        style.spacing.scroll.active_handle_opacity = 0.44;
        style.spacing.scroll.interact_handle_opacity = 0.78;
        style.visuals = v;
        style.animation_time = 0.16;
        style.spacing.item_spacing = vec2(10., 11.);
        style.spacing.button_padding = vec2(10., 6.);
        style.spacing.interact_size = vec2(38., 30.);
        style.spacing.combo_width = 130.;
        style
            .text_styles
            .insert(TextStyle::Body, FontId::proportional(14.));
        style
            .text_styles
            .insert(TextStyle::Button, FontId::proportional(14.));
        style
            .text_styles
            .insert(TextStyle::Heading, FontId::proportional(19.));
        style
            .text_styles
            .insert(TextStyle::Small, FontId::proportional(12.));
        ctx.set_style(style);
    }
}
pub fn fonts(ctx: &Context) {
    let dir = PathBuf::from(std::env::var_os("WINDIR").unwrap_or_else(|| "C:\\Windows".into()))
        .join("Fonts");
    let mut defs = FontDefinitions::default();
    for (id, names) in [
        ("cn", ["msyh.ttc", "simhei.ttf", "simsun.ttc"]),
        ("emoji", ["seguiemj.ttf", "seguisym.ttf", "symbol.ttf"]),
        ("bold", ["msyhbd.ttc", "msyh.ttc", "simhei.ttf"]),
    ] {
        if let Some(data) = names
            .iter()
            .find_map(|name| std::fs::read(dir.join(name)).ok())
        {
            defs.font_data
                .insert(id.into(), Arc::new(FontData::from_owned(data)));
            if id != "bold" {
                for family in [FontFamily::Proportional, FontFamily::Monospace] {
                    defs.families.get_mut(&family).unwrap().push(id.to_owned());
                }
            } else {
                let mut list = defs.families[&FontFamily::Proportional].clone();
                list.insert(0, id.to_owned());
                defs.families.insert(FontFamily::Name("title".into()), list);
            }
        }
    }
    defs.families
        .entry(FontFamily::Name("title".into()))
        .or_insert_with(|| vec!["Ubuntu-Light".into()]);
    for (family, file) in [
        ("serif", "georgiab.ttf"),
        ("sans", "segoeuib.ttf"),
        ("mono", "consolab.ttf"),
    ] {
        let mut fallback = defs.families[&FontFamily::Name("title".into())].clone();
        if let Ok(data) = std::fs::read(dir.join(file)) {
            defs.font_data
                .insert(family.into(), Arc::new(FontData::from_owned(data)));
            fallback.insert(0, family.into());
        }
        defs.families
            .insert(FontFamily::Name(family.into()), fallback);
    }
    ctx.set_fonts(defs);
}
pub fn digits(mode: u8, sz: f32) -> FontId {
    FontId::new(
        sz,
        FontFamily::Name(
            match mode {
                1 => "sans",
                2 => "mono",
                _ => "serif",
            }
            .into(),
        ),
    )
}
pub fn font(sz: f32) -> FontId {
    FontId::new(sz, FontFamily::Name("title".into()))
}
pub fn page_title(ui: &mut Ui, label: &str) {
    ui.label(RichText::new(label).font(font(22.)));
}

pub fn switch_row(ui: &mut Ui, c: Colors, name: &str, hint: &str, on: &mut bool) -> bool {
    let height = if hint.is_empty() { 36. } else { 54. };
    let (r, mut response) =
        ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::click());
    if response.clicked() {
        *on = !*on;
        response.mark_changed();
    }
    response.widget_info(|| WidgetInfo::selected(WidgetType::Checkbox, ui.is_enabled(), *on, name));
    let amount = if motion(ui.ctx()) == 0 {
        f32::from(*on)
    } else {
        ui.ctx()
            .animate_bool_with_time(response.id.with(name), *on, 0.16)
    };
    let p = ui.painter();
    let track = Rect::from_center_size(r.right_center() - vec2(24., 0.), vec2(42., 23.));
    p.rect_filled(
        track,
        12,
        c.muted.gamma_multiply(0.42).lerp_to_gamma(c.accent, amount),
    );
    p.circle_filled(
        track.left_center() + vec2(11.5 + 19. * amount, 0.),
        8.5,
        Color32::WHITE,
    );
    if response.has_focus() {
        p.rect_stroke(track.expand(3.), 14, (1., c.accent), StrokeKind::Outside);
    }
    let left = p.with_clip_rect(p.clip_rect().intersect(r.with_max_x(track.left() - 8.)));
    label_at(
        &left,
        r.left_center() - vec2(0., if hint.is_empty() { 0. } else { 11. }),
        Align2::LEFT_CENTER,
        name,
        14.,
        c.text,
    );
    if !hint.is_empty() {
        label_at(
            &left,
            r.left_center() + vec2(0., 11.),
            Align2::LEFT_CENTER,
            hint,
            12.5,
            c.muted,
        );
    }
    response.on_hover_cursor(CursorIcon::PointingHand).changed()
}

pub fn title(ui: &mut Ui, label: &str) {
    ui.label(RichText::new(label).font(font(16.)));
}
pub fn small(ui: &mut Ui, c: Colors, label: impl Into<String>) {
    ui.label(RichText::new(label).color(c.muted).size(12.5));
}
pub const TIMER_WIDTH: f32 = 60.;
#[derive(Clone, Copy, PartialEq)]
pub enum ActionIcon {
    Measure,
    Pause,
    Play,
    Lock,
    Unlock,
    Timer,
}

// The lock and duration actions share one surface, but remain independent
// keyboard targets. Keep the labels intact for assistive technology.
pub fn action_button(
    ui: &mut Ui,
    c: Colors,
    label: &str,
    kind: ActionIcon,
    width: f32,
    primary: bool,
) -> Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(width, 38.), Sense::click());
    resp.widget_info(|| WidgetInfo::labeled(WidgetType::Button, ui.is_enabled(), label));
    let p = ui.painter();
    let pressed = resp.is_pointer_button_down_on();
    let active = kind == ActionIcon::Timer && Popup::menu(&resp).is_open();
    let hover = if active || pressed {
        1.
    } else {
        hover_amount(ui, &resp)
    };
    let ink = if primary {
        c.on_accent
    } else if kind == ActionIcon::Unlock {
        c.accent
    } else {
        c.text.lerp_to_gamma(c.accent, hover)
    };
    let base = if primary {
        c.action()
    } else if kind == ActionIcon::Unlock {
        c.tint
    } else {
        c.soft
    };
    let over = if primary {
        base.lerp_to_gamma(c.bg, 0.14)
    } else {
        c.tint
    };
    let mut corners = CornerRadius::same(9);
    if kind == ActionIcon::Lock {
        corners.ne = 0;
        corners.se = 0;
    }
    if kind == ActionIcon::Timer {
        corners.nw = 0;
        corners.sw = 0;
    }
    let fill = base.lerp_to_gamma(over, hover);
    p.rect_filled(
        rect,
        corners,
        if pressed {
            fill.lerp_to_gamma(c.text, 0.08)
        } else {
            fill
        },
    );
    if kind == ActionIcon::Timer {
        p.vline(
            rect.left() + 0.5,
            rect.shrink(10.).y_range(),
            (1., c.muted.gamma_multiply(0.32)),
        );
    }
    if resp.has_focus() {
        p.rect_stroke(rect, corners, (1., c.accent), StrokeKind::Inside);
    }
    let mut job = eframe::egui::text::LayoutJob::simple_singleline(
        label.into(),
        FontId::proportional(14.),
        ink,
    );
    let timer = kind == ActionIcon::Timer;
    let icon_w = if timer { 16. } else { 22. };
    job.wrap = eframe::egui::text::TextWrapping::truncate_at_width(width - icon_w - 12.);
    let galley = p.layout_job(job);
    let galley = if kind == ActionIcon::Lock && galley.elided {
        p.layout_no_wrap("锁定节点".into(), FontId::proportional(14.), ink)
    } else {
        galley
    };
    let start = rect.center()
        - vec2(
            (galley.size().x + icon_w) * 0.5,
            if pressed { -1. } else { 0. },
        );
    let pos = start + vec2(if timer { galley.size().x + 11. } else { 7. }, 0.);
    p.galley(
        start + vec2(if timer { 0. } else { icon_w }, -galley.size().y / 2.),
        galley,
        ink,
    );
    let path = |points: &[(f32, f32)]| {
        p.add(Shape::line(
            points.iter().map(|(x, y)| pos + vec2(*x, *y)).collect(),
            Stroke::new(1.6_f32, ink),
        ));
    };
    match kind {
        ActionIcon::Measure => path(&[
            (1., -7.),
            (-5., 1.),
            (-1., 1.),
            (-1., 7.),
            (6., -1.),
            (1., -1.),
            (1., -7.),
        ]),
        ActionIcon::Pause => {
            path(&[(-3., -5.), (-3., 5.)]);
            path(&[(3., -5.), (3., 5.)]);
        }
        ActionIcon::Lock | ActionIcon::Unlock => {
            p.rect_stroke(
                Rect::from_center_size(pos + vec2(0., 2.), vec2(11., 8.)),
                2,
                (1.4, ink),
                StrokeKind::Middle,
            );
            path(&[
                (-3., -2.),
                (-3., -5.),
                (-1., -7.),
                (1., -7.),
                (3., -5.),
                (3., if kind == ActionIcon::Lock { -2. } else { -4. }),
            ]);
        }
        ActionIcon::Timer => path(&[(-3., -1.5), (0., 1.5), (3., -1.5)]),
        ActionIcon::Play => path(&[(-4., -6.), (5., 0.), (-4., 6.), (-4., -6.)]),
    }
    resp.on_hover_cursor(CursorIcon::PointingHand)
}
pub fn button(ui: &mut Ui, c: Colors, label: &str, primary: bool) -> bool {
    if label == "运行对照" {
        return action_button(ui, c, label, ActionIcon::Play, 106., primary).clicked();
    }
    let text = RichText::new(label).color(if primary { c.on_accent } else { c.text });
    ui.add(
        Button::new(text)
            .min_size(vec2(if primary { 106. } else { 68. }, 36.))
            .corner_radius(8)
            .fill(if primary { c.action() } else { c.soft })
            .stroke(Stroke::NONE),
    )
    .on_hover_cursor(CursorIcon::PointingHand)
    .clicked()
}
pub fn segment_bar(ui: &mut Ui, c: Colors, add_contents: impl FnOnce(&mut Ui)) {
    Frame::new()
        .fill(c.soft)
        .corner_radius(8)
        .inner_margin(Margin::same(3))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 2.;
                add_contents(ui);
            });
        });
}
pub fn segment(ui: &mut Ui, c: Colors, label: &str, selected: bool) -> bool {
    let strength = if motion(ui.ctx()) == 0 {
        if selected { 1. } else { 0. }
    } else {
        ui.ctx()
            .animate_bool_with_time(ui.next_auto_id().with(("segment", label)), selected, 0.16)
    };
    let fill = if strength > 0.01 {
        c.soft.lerp_to_gamma(c.surface, strength)
    } else {
        Color32::TRANSPARENT
    };
    let stroke = if selected {
        Stroke::new(1_f32, c.border.gamma_multiply(0.65))
    } else {
        Stroke::NONE
    };
    ui.add(
        Button::new(RichText::new(label).size(13.).color(if selected {
            c.accent
        } else {
            c.muted
        }))
        .min_size(vec2(34., 26.))
        .corner_radius(6)
        .fill(fill)
        .stroke(stroke),
    )
    .on_hover_cursor(CursorIcon::PointingHand)
    .clicked()
}
pub fn chip(ui: &mut Ui, c: Colors, label: &str, active: bool) -> bool {
    ui.add(
        Button::new(
            RichText::new(label)
                .size(12.5)
                .color(if active { c.accent } else { c.text }),
        )
        .min_size(vec2(36., 26.))
        .corner_radius(7)
        .fill(if active { c.tint } else { c.soft })
        .stroke(Stroke::new(
            1_f32,
            if active {
                c.accent.gamma_multiply(0.45)
            } else {
                c.border.gamma_multiply(0.75)
            },
        )),
    )
    .on_hover_cursor(CursorIcon::PointingHand)
    .clicked()
}
pub fn fold_header(ui: &mut Ui, c: Colors, label: &str, folded: bool) -> bool {
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_owned(), FontId::proportional(13.), c.muted);
    let size = vec2(galley.size().x + 26., 26.);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    resp.widget_info(|| WidgetInfo::selected(WidgetType::Button, ui.is_enabled(), !folded, label));
    let hover = hover_amount(ui, &resp);
    let p = ui.painter();
    if hover > 0. {
        p.rect_filled(rect, 6, c.bg.lerp_to_gamma(c.soft, hover));
    }
    if resp.has_focus() {
        p.rect_stroke(rect, 6, (1., c.accent), StrokeKind::Inside);
    }
    let ink = c.muted.lerp_to_gamma(c.text, hover);
    let at = pos2(rect.left() + 9., rect.center().y);
    let pts = if folded {
        vec![
            at + vec2(-2., -3.5),
            at + vec2(2.5, 0.),
            at + vec2(-2., 3.5),
        ]
    } else {
        vec![
            at + vec2(-3.5, -2.),
            at + vec2(0., 2.5),
            at + vec2(3.5, -2.),
        ]
    };
    p.add(Shape::line(pts, Stroke::new(1.4_f32, ink)));
    p.galley(
        pos2(rect.left() + 18., rect.center().y - galley.size().y * 0.5),
        galley,
        ink,
    );
    resp.on_hover_cursor(CursorIcon::PointingHand).clicked()
}
pub fn dot(ui: &mut Ui, col: Color32) {
    let (r, _) = ui.allocate_exact_size(vec2(9., 16.), Sense::hover());
    ui.painter().circle_filled(r.center(), 4., col);
}
pub fn text(
    p: &Painter,
    x: f32,
    y: f32,
    align: Align2,
    msg: impl ToString,
    size: f32,
    col: Color32,
) {
    p.text(
        pos2(x, y),
        align,
        msg.to_string(),
        FontId::proportional(size),
        col,
    );
}
pub fn clipped(p: &Painter, rect: Rect, s: &str, col: Color32) {
    let mut job =
        eframe::egui::text::LayoutJob::simple_singleline(s.into(), FontId::proportional(14.), col);
    job.wrap.max_rows = 1;
    job.wrap.max_width = rect.width().max(1.);
    job.wrap.break_anywhere = true;
    let g = p.layout_job(job);
    p.galley(pos2(rect.left(), rect.center().y - g.size().y / 2.), g, col);
}
pub fn icon(p: &Painter, at: Pos2, i: usize, color: Color32) {
    let pt = |x: f32, y: f32| at + vec2(x - 10., y - 10.);
    let line = |x: f32, y: f32, u: f32, v: f32| {
        p.line_segment([pt(x, y), pt(u, v)], Stroke::new(1.65_f32, color));
    };
    let rect = |x, y, w, h| {
        p.rect_stroke(
            Rect::from_min_size(pt(x, y), vec2(w, h)),
            2,
            Stroke::new(1.5_f32, color),
            StrokeKind::Inside,
        );
    };
    match i {
        0 => {
            for x in [2., 11.] {
                for y in [2., 11.] {
                    rect(x, y, 7., 7.)
                }
            }
        }
        1 => {
            for y in [2., 11.] {
                rect(1., y, 18., 7.);
                p.circle_filled(pt(5., y + 3.5), 1.1, color);
            }
        }
        2 => {
            line(2., 2., 2., 17.);
            line(2., 17., 19., 17.);
            line(5., 12., 9., 7.);
            line(9., 7., 13., 10.);
            line(13., 10., 18., 4.);
        }
        3 => {
            line(2., 6., 17., 6.);
            line(13., 2., 17., 6.);
            line(17., 14., 2., 14.);
            line(2., 14., 6., 18.);
        }
        4 => {
            for (x, y) in [(7., 4.), (14., 10.), (5., 16.)] {
                line(2., y, x - 2., y);
                line(x + 2., y, 18., y);
                p.circle_stroke(pt(x, y), 2.2, Stroke::new(1.5_f32, color));
            }
        }
        5 => {
            p.circle_stroke(at, 6.6, Stroke::new(1.6_f32, color));
            p.circle_stroke(at, 2.4, Stroke::new(1.6_f32, color));
            for a in 0..8 {
                let v = Vec2::angled(a as f32 * std::f32::consts::FRAC_PI_4);
                p.line_segment([at + v * 6.6, at + v * 9.], Stroke::new(2.5_f32, color));
            }
        }
        6 => {
            line(1., 11., 5., 11.);
            line(5., 11., 8., 3.);
            line(8., 3., 12., 17.);
            line(12., 17., 15., 8.);
            line(15., 8., 20., 8.);
        }
        _ => {
            p.circle_stroke(at, 7.6, Stroke::new(1.6_f32, color));
            line(10., 5., 10., 10.);
            line(10., 10., 14., 12.);
        }
    }
}
pub fn label_at(p: &Painter, pos: Pos2, anchor: Align2, s: impl ToString, sz: f32, col: Color32) {
    p.text(pos, anchor, s.to_string(), font(sz), col);
}
pub fn tag(ui: &mut Ui, c: Colors, s: &str, col: Color32) -> Response {
    ui.add(
        Button::new(RichText::new(s).size(12.).color(col))
            .fill(c.surface.lerp_to_gamma(col, 0.08))
            .stroke(Stroke::new(1_f32, c.surface.lerp_to_gamma(col, 0.22)))
            .sense(Sense::hover())
            .corner_radius(6)
            .min_size(vec2(0., 22.)),
    )
}
pub fn dialog_title(ui: &mut Ui, c: Colors, name: &str) -> bool {
    let close = ui
        .horizontal(|ui| {
            ui.label(RichText::new(name).font(font(18.)));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add_sized(
                    [28., 28.],
                    Button::new(RichText::new("×").size(20.).color(c.muted)).frame(false),
                )
                .on_hover_text("关闭")
                .on_hover_cursor(CursorIcon::PointingHand)
                .clicked()
            })
            .inner
        })
        .inner;
    ui.add_space(6.);
    close
}
pub fn guide(ui: &mut Ui, c: Colors, value: impl Into<String>) {
    Frame::new()
        .fill(c.soft)
        .corner_radius(4)
        .inner_margin(Margin::symmetric(12, 9))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(value).size(13.).color(c.text));
            });
        });
}
pub fn rule(ui: &mut Ui, c: Colors) {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.), Sense::hover());
    ui.painter().hline(r.x_range(), r.top(), (1., c.border));
}

pub fn motion(ctx: &Context) -> u8 {
    ctx.data(|d| d.get_temp::<u8>(Id::new("motion-level")))
        .unwrap_or(0)
}
pub fn hover_amount(ui: &Ui, r: &Response) -> f32 {
    let on = r.hovered() || r.has_focus();
    if motion(ui.ctx()) == 0 {
        return if on { 1. } else { 0. };
    }
    ui.ctx()
        .animate_bool_with_time(r.id.with("hover"), on, 0.125)
}
/// A fixed slot tracks the newest event. A new key interrupts the previous transition.
pub fn reveal(ctx: &Context, slot: &str, event: impl std::hash::Hash, seconds: f32) -> f32 {
    let mode = motion(ctx);
    if mode == 0 {
        return 1.;
    }
    let key = Id::new(event);
    let at = ctx.input(|i| i.time);
    let frame = ctx.cumulative_frame_nr();
    let start = ctx.data_mut(|d| {
        let v = d.get_temp_mut_or_insert_with(Id::new(("reveal", slot)), || (key, at, frame));
        if v.0 != key || frame.saturating_sub(v.2) > 1 {
            *v = (key, at, frame);
        }
        v.2 = frame;
        v.1
    });
    let duration = if mode == 1 {
        seconds.min(0.16)
    } else {
        seconds
    };
    let t = ((at - start) as f32 / duration).clamp(0., 1.);
    if t < 1. {
        ctx.request_repaint();
    }
    1. - (1. - t).powi(3)
}

pub fn stagger(ui: &Ui, progress: f32, index: usize) -> f32 {
    if motion(ui.ctx()) != 2 {
        return 1.;
    }
    0.22 + 0.78 * (progress * 1.5 - index.min(4) as f32 * 0.125).clamp(0., 1.)
}
pub fn pending(ui: &mut Ui, c: Colors) {
    if motion(ui.ctx()) == 0 {
        dot(ui, c.accent);
    } else {
        ui.add(Spinner::new().size(16.).color(c.accent));
    }
}

pub fn report_row(ui: &mut Ui, c: Colors, values: &[&str], head: bool) {
    let (r, response) = ui.allocate_exact_size(
        vec2(ui.available_width(), if head { 32. } else { 38. }),
        Sense::hover(),
    );
    let p = ui.painter();
    if head {
        p.rect_filled(r, 6, c.soft);
    } else {
        p.hline(r.x_range(), r.bottom(), (1., c.border.gamma_multiply(0.65)));
    }
    let mut x = r.left() + 10.;
    for (i, value) in values.iter().enumerate() {
        let w = if i == 0 {
            r.width() * 0.23
        } else {
            r.width() * 0.77 / (values.len() - 1) as f32
        };
        clipped(
            p,
            Rect::from_min_size(pos2(x, r.top()), vec2(w - 14., r.height())),
            value,
            if head { c.muted } else { c.text },
        );
        x += w;
    }
    if !head {
        response.on_hover_text(values.join("   ·   "));
    }
}
