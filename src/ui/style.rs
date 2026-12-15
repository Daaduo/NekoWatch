use eframe::egui::*;
use std::{path::PathBuf, sync::Arc};
#[derive(Clone, Copy)]
pub struct Colors {
    pub nav: Color32,
    pub rail: Color32,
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
    pub lines: [Color32; 6],
}
pub fn rgb(x: u32) -> Color32 {
    Color32::from_rgb((x >> 16) as u8, (x >> 8) as u8, x as u8)
}
impl Colors {
    pub fn get(dark: bool) -> Self {
        let p = |l, d| rgb(if dark { d } else { l });
        Self {
            nav: p(0xe7f0ff, 0x141824),
            rail: p(0xf1f6ff, 0x131824),
            on_accent: p(0xffffff, 0x1a1433),
            bg: p(0xf8faff, 0x0f121c),
            surface: p(0xffffff, 0x191e2d),
            soft: p(0xeff4fc, 0x23293a),
            text: p(0x15294a, 0xf1f2fc),
            muted: p(0x596c88, 0xa5b1c7),
            border: p(0xdce5f4, 0x2c3345),
            blue: p(0x255dde, 0xb9a9ff),
            accent: p(0x2b62ea, 0xb5a2ff),
            tint: p(0xe3edff, 0x302c4e),
            ok: p(0x00775e, 0x4dd9b4),
            warn: p(0xb45509, 0xffb86b),
            bad: p(0xbf3540, 0xff737d),
            lines: [
                p(0x3166ef, 0xac9aff),
                p(0x058577, 0x52d3bb),
                p(0x9951d4, 0x86baff),
                p(0xce781c, 0xf7b96f),
                p(0x2986bc, 0x77c6ee),
                p(0xca4580, 0xf794c0),
            ],
        }
    }
    // Node identity stays independent of sorting, health and selection.
    pub fn node(self, name: &str) -> Color32 {
        self.lines[clash_node_watch::display::node_index(name)]
    }
    pub fn card(self) -> Frame {
        Frame::new()
            .inner_margin(Margin::symmetric(19, 16))
            .corner_radius(12)
            .fill(self.surface)
            .stroke(Stroke::new(1_f32, self.border))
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
        v.panel_fill = self.bg;
        v.window_fill = self.surface;
        v.window_corner_radius = CornerRadius::same(14);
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
        style.visuals = v;
        style.animation_time = 0.125;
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
        ("bold", ["msyhbd.ttc", "msyh.ttc", "simhei.ttf"]),
    ] {
        if let Some(data) = names
            .iter()
            .find_map(|name| std::fs::read(dir.join(name)).ok())
        {
            defs.font_data
                .insert(id.into(), Arc::new(FontData::from_owned(data)));
            if id == "cn" {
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
    ctx.set_fonts(defs);
}
pub fn font(sz: f32) -> FontId {
    FontId::new(sz, FontFamily::Name("title".into()))
}
pub fn title(ui: &mut Ui, label: &str) {
    ui.label(RichText::new(label).font(font(16.)));
}
pub fn small(ui: &mut Ui, c: Colors, label: impl Into<String>) {
    ui.label(RichText::new(label).color(c.muted).size(12.5));
}
pub fn button(ui: &mut Ui, c: Colors, label: &str, primary: bool) -> bool {
    if matches!(
        label,
        "立即测速" | "锁定节点" | "解除锁定" | "暂停监测" | "恢复监测" | "运行对照"
    ) {
        let ink = if primary { c.on_accent } else { c.text };
        let (rect, resp) = ui.allocate_exact_size(vec2(101., 34.), Sense::click());
        let p = ui.painter();
        let hover = resp.hovered() || resp.has_focus();
        let fill = if primary {
            if hover {
                c.accent.lerp_to_gamma(c.text, 0.10)
            } else {
                c.accent
            }
        } else if hover {
            c.tint
        } else {
            c.surface
        };
        let strength = ui
            .ctx()
            .animate_bool_with_time(resp.id.with("hover"), hover, 0.1);
        let base = if primary { c.accent } else { c.surface };
        let over = if primary {
            c.accent.lerp_to_gamma(c.text, 0.12)
        } else {
            c.tint
        };
        let fill = if resp.is_pointer_button_down_on() {
            fill.lerp_to_gamma(c.text, 0.13)
        } else {
            base.lerp_to_gamma(over, strength)
        };
        p.rect_filled(rect, 8, fill);
        p.rect_stroke(
            rect,
            8,
            (1., if hover || primary { c.blue } else { c.border }),
            StrokeKind::Inside,
        );
        let pos = rect.left_center() + vec2(17., 0.);
        let path = |points: &[(f32, f32)]| {
            p.add(Shape::line(
                points.iter().map(|(x, y)| pos + vec2(*x, *y)).collect(),
                Stroke::new(1.6_f32, ink),
            ));
        };
        match label {
            "立即测速" => path(&[
                (1., -7.),
                (-5., 1.),
                (-1., 1.),
                (-1., 7.),
                (6., -1.),
                (1., -1.),
                (1., -7.),
            ]),
            "暂停监测" => {
                path(&[(-3., -5.), (-3., 5.)]);
                path(&[(3., -5.), (3., 5.)]);
            }
            "锁定节点" | "解除锁定" => {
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
                    (3., if label == "锁定节点" { -2. } else { -4. }),
                ]);
            }
            _ => path(&[(-4., -6.), (5., 0.), (-4., 6.), (-4., -6.)]),
        }
        text(p, pos.x + 14., pos.y, Align2::LEFT_CENTER, label, 14., ink);
        return resp.on_hover_cursor(CursorIcon::PointingHand).clicked();
    }
    let text = RichText::new(label).color(if primary { c.on_accent } else { c.text });
    ui.add(
        Button::new(text)
            .min_size(vec2(60., 34.))
            .corner_radius(7)
            .fill(if primary { c.accent } else { c.surface })
            .stroke(Stroke::new(
                1_f32,
                if primary { c.accent } else { c.border },
            )),
    )
    .on_hover_cursor(CursorIcon::PointingHand)
    .clicked()
}
pub fn segment(ui: &mut Ui, c: Colors, label: &str, selected: bool) -> bool {
    ui.add(
        Button::new(
            RichText::new(label)
                .size(13.)
                .color(if selected { c.blue } else { c.muted }),
        )
        .min_size(vec2(34., 26.))
        .corner_radius(6)
        .fill(if selected {
            c.tint
        } else {
            Color32::TRANSPARENT
        })
        .stroke(Stroke::NONE),
    )
    .on_hover_cursor(CursorIcon::PointingHand)
    .clicked()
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
    let fill = c.surface.lerp_to_gamma(col, 0.115);
    let w = ui
        .painter()
        .layout_no_wrap(s.into(), FontId::proportional(12.5), col)
        .size()
        .x
        + 31.;
    let (r, res) = ui.allocate_exact_size(vec2(w, 24.), Sense::hover());
    let p = ui.painter();
    p.rect_filled(r, 7, fill);
    p.circle_filled(r.left_center() + vec2(12., 0.), 3.2, col);
    text(
        p,
        r.left() + 22.,
        r.center().y,
        Align2::LEFT_CENTER,
        s,
        12.5,
        col,
    );
    res
}
pub fn heading(ui: &mut Ui, c: Colors, id: usize, name: &str) {
    ui.horizontal(|ui| {
        let (r, _) = ui.allocate_exact_size(vec2(21., 23.), Sense::hover());
        icon(ui.painter(), r.center(), id, c.blue);
        title(ui, name);
    });
}
pub fn gradient(p: &Painter, r: Rect, top: Color32, bot: Color32) {
    let mut m = Mesh::default();
    for (v, c) in [
        (r.left_top(), top),
        (r.right_top(), top),
        (r.right_bottom(), bot),
        (r.left_bottom(), bot),
    ] {
        m.colored_vertex(v, c);
    }
    m.add_triangle(0, 1, 2);
    m.add_triangle(0, 2, 3);
    p.add(Shape::mesh(m));
}
pub fn guide(ui: &mut Ui, c: Colors, value: impl Into<String>) {
    Frame::new()
        .fill(c.tint)
        .corner_radius(8)
        .inner_margin(Margin::symmetric(12, 9))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                dot(ui, c.blue);
                ui.label(RichText::new(value).size(13.).color(c.text));
            });
        });
}
pub fn rule(ui: &mut Ui, c: Colors) {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.), Sense::hover());
    ui.painter().hline(r.x_range(), r.top(), (1., c.border));
}
