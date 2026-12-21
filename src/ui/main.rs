#![windows_subsystem = "windows"]
mod dashboard;
mod data;
mod manage;
mod overview;
mod protection;
mod setup;
mod style;
#[cfg(test)]
mod tests;
mod titlebar;
mod update;

use clash_node_watch::{
    config::{self, Config, Mode},
    paths::Paths,
    protocol::{Request, Snapshot},
    store::{Record, dt, now},
};
use data::{Cmd, Update};
use eframe::egui::{self, *};
use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
    sync::{
        Arc,
        mpsc::{Receiver, Sender},
    },
    time::Duration,
};
use style::*;
use windows_sys::Win32::{
    Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, GetLastError},
    System::Threading::CreateMutexW,
    UI::WindowsAndMessaging::{FindWindowW, SW_RESTORE, SetForegroundWindow, ShowWindow},
};

const TITLE: &str = "NekoWatch · 节点管理";
const PAGES: [&str; 6] = [
    "监测总览",
    "节点管理",
    "历史分析",
    "切换记录",
    "策略配置",
    "系统设置",
];
const RANGES: [(&str, i64); 6] = [
    ("15 分钟", 900),
    ("1 小时", 3600),
    ("6 小时", 21600),
    ("24 小时", 86400),
    ("7 天", 604800),
    ("30 天", 2592000),
];
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

fn app_icon() -> IconData {
    use clash_node_watch::icon::{WINDOW_SIDE, window_rgba};
    IconData {
        rgba: window_rgba(),
        width: WINDOW_SIDE,
        height: WINDOW_SIDE,
    }
}
fn main() {
    if std::env::args_os()
        .nth(1)
        .is_some_and(|arg| arg == "--version")
    {
        println!("NekoWatch {}", clash_node_watch::VERSION);
        return;
    }
    let Ok(home) = Paths::current() else {
        std::process::exit(1)
    };
    let args = std::env::args().collect::<Vec<_>>();
    let page = args
        .windows(2)
        .find(|w| w[0] == "--page")
        .and_then(|w| w[1].parse::<usize>().ok())
        .filter(|&p| p < PAGES.len());
    let capture = args.iter().any(|a| a == "--capture");
    let preview = args.iter().any(|a| a == "--preview");
    let narrow = args.iter().any(|a| a == "--compact");
    let lock = unsafe {
        CreateMutexW(
            std::ptr::null(),
            0,
            wide(r"Local\ClashNodeWatchUI").as_ptr(),
        )
    };
    if !capture && unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
        unsafe {
            // An older manager may still hold the shared single-instance mutex.
            let mut h = FindWindowW(std::ptr::null(), wide(TITLE).as_ptr());
            if h.is_null() {
                h = FindWindowW(std::ptr::null(), wide("ClashNodeWatch · 节点管理").as_ptr());
            }
            if !h.is_null() {
                if let Some(page) = page {
                    titlebar::route(h, page);
                }
                if windows_sys::Win32::UI::WindowsAndMessaging::IsIconic(h) != 0 {
                    ShowWindow(h, SW_RESTORE);
                }
                SetForegroundWindow(h);
            }
            CloseHandle(lock);
        }
        return;
    }

    if let Err(e) = home.prepare() {
        eprintln!("{e:#}");
        std::process::exit(1);
    }
    let guide = capture && preview && args.iter().any(|s| s == "--guide");
    let fresh = guide
        || (!capture && !preview && Config::load(&home.data).is_ok_and(|c| c.needs_profile()));
    let size = if narrow {
        [980., 680.]
    } else if fresh {
        [1000., 700.]
    } else {
        [1250., 830.]
    };
    let opts = eframe::NativeOptions {
        viewport: ViewportBuilder::default()
            .with_decorations(false)
            .with_resizable(true)
            .with_inner_size(size)
            .with_min_inner_size([930., 630.])
            .with_title(TITLE)
            .with_icon(app_icon()),
        centered: true,
        ..Default::default()
    };
    let result = eframe::run_native(
        TITLE,
        opts,
        Box::new(|cc| {
            titlebar::install();
            let mut app = App::new(&cc.egui_ctx, home.clone(), capture, preview);
            titlebar::set_border(app.border_color());
            if fresh {
                app.wizard = Some(setup::Wizard::new(app.cfg.clone(), guide, &cc.egui_ctx));
            } else if !capture
                && !preview
                && !setup::running()
                && let Err(e) = setup::start_agent(&home)
            {
                app.notify(e.to_string(), false);
            }
            if let Some(page) = page {
                app.screen(page);
            }
            Ok(Box::new(app))
        }),
    );
    if let Err(e) = result {
        let _ = fs::write(home.logs.join("ui-error.log"), e.to_string());
    }
    unsafe {
        CloseHandle(lock);
    }
}

struct App {
    updater: update::Updater,
    logo: TextureHandle,
    home: Paths,
    wizard: Option<setup::Wizard>,
    c: Colors,
    dark: bool,
    theme_id: u8,
    prefs_sync: i64,
    settings_page: usize,
    page: usize,
    focus: Option<String>,
    compare: bool,
    folded: [bool; 2],
    node_query: String,
    node_filter: usize,
    node_sort: usize,
    dense: bool,
    follow_system: bool,
    tray_options: clash_node_watch::display::Preferences,
    scale_percent: u8,
    range: usize,
    custom: Option<(i64, i64)>,
    date1: String,
    date2: String,
    cfg: Config,
    draft: Config,
    state: Snapshot,
    connected: bool,
    busy: bool,
    locking: bool,
    problem: String,
    db_problem: String,
    toast: Option<(String, i64, bool)>,
    tx: Sender<Cmd>,
    rx: Receiver<Update>,
    history: Arc<Vec<Record>>,
    series: overview::SeriesCache,
    events: Arc<Vec<Record>>,
    hidden: HashSet<String>,
    pick: String,
    find: String,
    filter: usize,
    selected: Option<Record>,
    confirm: Option<Request>,
    close_draft: bool,
    drag: Option<String>,
    sim: Option<(data::ResultSet, data::ResultSet, Config)>,
    capture: bool,
    preview: bool,
    shot: usize,
    frames: usize,
    node_detail: Option<String>,
    report: Report,
    detail_query: String,
    period: usize,
    conflict: bool,
    reset_plot: bool,
    chart_hover_at: Option<i64>,
    matrix_hover_at: Option<i64>,
}
#[derive(Clone, Copy, Default, PartialEq, Eq, Hash, Debug)]
enum Report {
    #[default]
    Main,
    Ranking,
    Samples,
    Outcomes,
    Week,
    Simulation,
    Advanced,
}
impl App {
    fn new(ctx: &Context, home: Paths, capture: bool, preview: bool) -> Self {
        fonts(ctx);
        let tray_options = if capture {
            clash_node_watch::display::Preferences::default()
        } else {
            clash_node_watch::display::Preferences::load(&home.data)
        };
        let selected = tray_options.desktop_choice(&home.data);
        let follow_system = !capture && selected == 4;
        let dense = !capture && home.data.join("compact.ui").is_file();
        let scale_percent = if capture {
            100
        } else {
            fs::read_to_string(home.data.join("scale.ui"))
                .ok()
                .and_then(|x| x.parse().ok())
                .filter(|v| matches!(v, 90 | 100 | 110))
                .unwrap_or(100)
        };
        let dark = if follow_system {
            ctx.system_theme() == Some(Theme::Dark)
        } else {
            !capture && selected == 2
        };
        let theme_id = if dark {
            2
        } else if !capture && selected == 1 {
            1
        } else {
            3
        };
        let c = Colors::get(theme_id);
        c.apply(ctx, dark);
        let cfg = Config::load(&home.data).unwrap_or_else(|_| config::defaults());
        let (tx, rx) = data::connect(home.clone(), ctx.clone(), preview);
        use clash_node_watch::icon::{SIDE, panel_mark};
        let logo = ctx.load_texture(
            "NekoWatch",
            ColorImage::from_rgba_unmultiplied([SIDE as usize; 2], &panel_mark(theme_id)),
            TextureOptions::LINEAR,
        );
        Self {
            updater: update::Updater::new(&home, capture || preview),
            logo,
            tray_options,
            theme_id,
            settings_page: 1,
            prefs_sync: 0,
            home,
            wizard: None,
            c,
            dark,
            page: 0,
            focus: None,
            compare: false,
            folded: [false; 2],
            node_query: String::new(),
            node_filter: 0,
            node_sort: 0,
            dense,
            follow_system,
            scale_percent,
            range: 1,
            custom: None,
            date1: dt(now() - 86400, "%Y-%m-%d"),
            date2: dt(now(), "%Y-%m-%d"),
            draft: cfg.clone(),
            cfg,
            state: Snapshot::default(),
            connected: false,
            busy: false,
            locking: false,
            problem: String::new(),
            db_problem: String::new(),
            toast: None,
            tx,
            rx,
            history: Default::default(),
            series: Default::default(),
            events: Default::default(),
            hidden: HashSet::new(),
            pick: String::new(),
            find: String::new(),
            filter: 0,
            selected: None,
            confirm: None,
            close_draft: false,
            drag: None,
            sim: None,
            capture,
            preview,
            shot: 0,
            frames: 0,
            node_detail: None,
            report: Report::Main,
            detail_query: String::new(),
            period: 0,
            conflict: false,
            reset_plot: false,
            chart_hover_at: None,
            matrix_hover_at: None,
        }
    }
    fn notify(&mut self, msg: impl Into<String>, ok: bool) {
        self.toast = Some((msg.into(), now() + 6, ok));
    }
    fn submit(&mut self, req: Request) {
        if self.preview || self.capture || self.busy || !self.connected {
            return;
        }
        self.locking = req.locks();
        self.busy = true;
        let req = if self.state.profile.is_empty() {
            req
        } else {
            Request::Scoped {
                target: self.cfg.clash.clone(),
                action: Box::new(req),
            }
        };
        let _ = self.tx.send(Cmd::Call(req));
    }
    fn reset_subscription(&mut self, next: &Config) {
        self.confirm = None;
        self.close_draft = false;
        self.conflict = false;
        self.selected = None;
        self.node_detail = None;
        self.focus = None;
        self.pick.clear();
        self.hidden.clear();
        self.node_query.clear();
        self.node_filter = 0;
        self.drag = None;
        self.report = Report::Main;
        self.sim = None;
        self.series = Default::default();
        self.history = Default::default();
        self.events = Default::default();
        self.reset_plot = true;
        self.busy = false;
        self.locking = false;
        self.toast = None;
        self.draft = next.clone();
        self.cfg = next.clone();
    }
    fn poll(&mut self) {
        while let Ok(update) = self.rx.try_recv() {
            match update {
                Update::Status(state, config) => {
                    if self.focus.as_deref() == Some(&state.current) {
                        self.focus = None;
                    }
                    let follow = !self.preview && !state.profile.is_empty();
                    if follow
                        && (self.state.profile != state.profile
                            || self.state.needs_setup != state.needs_setup)
                    {
                        self.wizard = None;
                    }
                    self.state = *state;
                    self.connected = !self.preview && config.is_some() && !self.state.needs_setup;
                    self.problem.clear();
                    if let Some(c) = config {
                        if follow && self.cfg.clash != c.clash {
                            let dirty = self.draft != self.cfg;
                            self.reset_subscription(&c);
                            if dirty {
                                self.notify("订阅已切换，未保存的改动未应用", false);
                            }
                        }
                        if *c != self.cfg {
                            if self.cfg == self.draft || *c == self.draft {
                                self.draft = (*c).clone();
                                self.conflict = false;
                            } else {
                                self.conflict = true;
                            }
                            if c.nodes != self.cfg.nodes {
                                self.focus = None;
                                self.hidden.clear();
                                self.reset_plot = true;
                                self.pick.clear();
                            }
                            self.cfg = *c;
                            self.sim = None;
                            if self.report == Report::Simulation {
                                self.report = Report::Main;
                            }
                        }
                    } else {
                        self.problem =
                            if self.state.profile.is_empty() && !self.state.status.is_empty() {
                                self.state.status.clone()
                            } else {
                                "配置无法读取，请在系统设置中检查运行配置".into()
                            };
                    }
                }
                Update::Problem(msg) => {
                    self.connected = false;
                    self.busy = false;
                    self.locking = false;
                    self.problem = msg;
                }
                Update::Message(ok, msg) => {
                    self.busy = false;
                    self.locking = false;
                    self.notify(msg, ok);
                }
                Update::Data(rows, events) => {
                    self.series = Default::default();
                    self.history = rows;
                    self.events = events;
                    self.db_problem.clear();
                }
                Update::Storage(msg) => self.db_problem = msg,
            }
        }
    }
    fn span(&mut self) {
        let (a, b) = self.custom.unwrap_or((RANGES[self.range].1, 0));
        let _ = self.tx.send(Cmd::Span(a, b));
        self.reset_plot = true;
    }
    fn window(&self) -> (i64, i64) {
        self.custom.unwrap_or_else(|| {
            let t = now();
            (t - RANGES[self.range].1, t)
        })
    }
    fn screen(&mut self, page: usize) {
        self.report = Report::Main;
        self.detail_query.clear();
        if self.page != page {
            self.page = page;
            if page != 1 {
                self.node_detail = None;
            }
            if page != 3 {
                self.selected = None;
            }
            // Show all lines for small rosters. Keep large rosters readable
            // by starting with the active and recommended nodes.
            if page == 2 && self.cfg.names().count() <= 4 {
                self.hidden.clear();
            } else if page == 2 {
                let alt = self
                    .cfg
                    .names()
                    .find(|n| **n == self.state.recommendation)
                    .or_else(|| self.cfg.names().find(|n| **n != self.state.current));
                self.hidden = self
                    .cfg
                    .names()
                    .filter(|n| **n != self.state.current && Some(*n) != alt)
                    .cloned()
                    .collect();
            } else if page == 0 {
                self.hidden.clear();
                self.compare = false;
            }
            self.find.clear();
            self.period = 0;
            self.drag = None;
            self.reset_plot = true;
            self.chart_hover_at = None;
            self.matrix_hover_at = None;
            self.sim = None;
            if page != 2 && self.custom.take().is_some() {
                self.span();
            }
        }
    }
    fn set_option(&mut self, file: &str, value: Option<&str>) {
        if self.capture {
            return;
        }
        let path = self.home.data.join(file);
        let result = if let Some(v) = value {
            fs::write(path, v)
        } else if path.is_file() {
            fs::remove_file(path)
        } else {
            Ok(())
        };
        if let Err(e) = result {
            self.notify(format!("无法保存外观设置 · {e}"), false);
        }
    }
    fn apply_theme(&mut self, ctx: &Context, id: u8) {
        use clash_node_watch::icon::{SIDE, panel_mark};
        self.logo.set(
            ColorImage::from_rgba_unmultiplied([SIDE as usize; 2], &panel_mark(id)),
            TextureOptions::LINEAR,
        );
        self.theme_id = id;
        self.dark = id == 2;
        self.c = Colors::get(id);
        self.c.apply(ctx, self.dark);
        titlebar::set_border(self.border_color());
        ctx.request_repaint();
    }
    fn preferences(&mut self, ctx: &Context) {
        if self.follow_system
            && let Some(theme) = ctx.system_theme()
            && self.dark != (theme == Theme::Dark)
        {
            self.apply_theme(ctx, if theme == Theme::Dark { 2 } else { 3 });
        }
        if self.capture {
            return;
        }
        // Mini can change its own palette while the desktop settings remain open.
        if !self.preview && now() != self.prefs_sync {
            self.prefs_sync = now();
            self.tray_options.theme =
                clash_node_watch::display::Preferences::load(&self.home.data).theme;
        }
        // Respect the minimum content size also on small screens and when moving between monitors.
        let size = ctx.screen_rect().size() * ctx.zoom_factor();
        let zoom = (f32::from(self.scale_percent) / 100.)
            .min(size.x / 930.)
            .min(size.y / 630.)
            .clamp(0.8, 1.1);
        if (ctx.zoom_factor() - zoom).abs() > 0.003 {
            ctx.set_zoom_factor(zoom);
        }
    }
    fn page_dirty(&self, page: usize) -> bool {
        match page {
            1 => self.draft.nodes != self.cfg.nodes,
            4 => {
                let mut strategy = self.draft.strategy.clone();
                strategy.retention = self.cfg.strategy.retention;
                self.draft.monitor != self.cfg.monitor
                    || self.draft.probe != self.cfg.probe
                    || strategy != self.cfg.strategy
            }
            5 => {
                self.draft.strategy.retention != self.cfg.strategy.retention
                    || self.draft.log != self.cfg.log
            }
            _ => false,
        }
    }
    fn shortcuts(&mut self, ctx: &Context) {
        if self.capture
            || self.wizard.is_some()
            || self.close_draft
            || self.confirm.is_some()
            || ctx.wants_keyboard_input()
        {
            return;
        }
        let (page, measure, toggle_lock, save) = ctx.input_mut(|i| {
            let page = [
                Key::Num1,
                Key::Num2,
                Key::Num3,
                Key::Num4,
                Key::Num5,
                Key::Num6,
            ]
            .iter()
            .position(|&k| i.consume_shortcut(&KeyboardShortcut::new(Modifiers::COMMAND, k)));
            let measure = i.consume_shortcut(&KeyboardShortcut::new(Modifiers::NONE, Key::F5))
                || i.consume_shortcut(&KeyboardShortcut::new(Modifiers::COMMAND, Key::R));
            let toggle_lock =
                i.consume_shortcut(&KeyboardShortcut::new(Modifiers::COMMAND, Key::L));
            let save = i.consume_shortcut(&KeyboardShortcut::new(Modifiers::COMMAND, Key::S));
            (page, measure, toggle_lock, save)
        });
        if let Some(target) = page {
            self.screen(target);
        } else if measure && self.connected && !self.busy {
            self.submit(Request::Measure);
        } else if toggle_lock
            && self.connected
            && !self.busy
            && (self.state.locked || !self.state.current.is_empty())
        {
            self.submit(Request::Lock(!self.state.locked));
        } else if save && self.cfg != self.draft && self.connected && !self.busy && !self.conflict {
            let valid = toml::to_string(&self.draft)
                .map_err(anyhow::Error::from)
                .and_then(|v| Config::parse(&v))
                .is_ok();
            if valid {
                self.confirm = Some(Request::Save {
                    old: Box::new(self.cfg.clone()),
                    new: Box::new(self.draft.clone()),
                });
            }
        }
    }
    fn draft_bar(&mut self, ctx: &Context) {
        let progress = reveal(ctx, "save-bar", self.cfg != self.draft, 0.22);
        if !matches!(self.page, 1 | 4 | 5) || self.cfg == self.draft {
            return;
        }
        let c = self.c;
        let check = toml::to_string(&self.draft)
            .map_err(anyhow::Error::from)
            .and_then(|v| Config::parse(&v));
        TopBottomPanel::bottom("edits")
            .frame(
                Frame::new()
                    .fill(c.surface)
                    .inner_margin(Margin::symmetric(22, 10))
                    .stroke(Stroke::new(1_f32, c.border)),
            )
            .show(ctx, |ui| {
                ui.multiply_opacity(0.35 + 0.65 * progress);
                ui.horizontal(|ui| {
                    let (msg, col) = if self.conflict {
                        ("配置已在外部更改，请撤销后重新编辑".to_owned(), c.warn)
                    } else if let Err(e) = &check {
                        (e.to_string(), c.bad)
                    } else if !self.connected {
                        ("后台未连接，草稿暂时无法应用".to_owned(), c.warn)
                    } else {
                        ("修改尚未生效，后台继续使用原配置".to_owned(), c.muted)
                    };
                    ui.add_sized(
                        [(ui.available_width() - 260.).max(120.), 32.],
                        Label::new(RichText::new(&msg).size(13.).color(col))
                            .truncate()
                            .halign(Align::Min),
                    )
                    .on_hover_text(&msg);
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui
                            .add_enabled(
                                self.connected && !self.busy && !self.conflict && check.is_ok(),
                                Button::new(RichText::new("保存并应用").color(c.on_accent))
                                    .min_size(vec2(116., 36.))
                                    .fill(c.action())
                                    .corner_radius(7),
                            )
                            .clicked()
                        {
                            self.confirm = Some(Request::Save {
                                old: Box::new(self.cfg.clone()),
                                new: Box::new(self.draft.clone()),
                            })
                        }
                        if button(ui, c, "撤销编辑", false) {
                            self.draft = self.cfg.clone();
                            self.sim = None;
                            self.report = Report::Main;
                            self.conflict = false;
                        }
                    });
                });
            });
    }
    fn sidebar(&mut self, ctx: &Context) {
        let c = self.c;
        let slim = self.dense;
        SidePanel::left("nav")
            .exact_width(if slim { 74. } else { 84. })
            .resizable(false)
            .show_separator_line(false)
            .frame(
                Frame::new()
                    .fill(c.nav)
                    .inner_margin(Margin::symmetric(if slim { 7 } else { 9 }, 16)),
            )
            .show(ctx, |ui| {
                let h = if self.dense { 48. } else { 64. };
                let (mark, _) =
                    ui.allocate_exact_size(vec2(ui.available_width(), 58.), Sense::hover());
                ui.painter().image(
                    self.logo.id(),
                    Rect::from_center_size(mark.center() - vec2(0., 4.), Vec2::splat(40.)),
                    Rect::from_min_max(Pos2::ZERO, pos2(1., 1.)),
                    Color32::WHITE,
                );
                ui.spacing_mut().item_spacing.y = if slim { 6. } else { 11. };
                ui.add_space(6.);
                let names = ["总览", "节点", "分析", "记录", "策略", "设置"];
                for (i, short) in names.iter().enumerate() {
                    if i == 4 {
                        ui.add_space(
                            (ui.available_height() - h * 2. - ui.spacing().item_spacing.y).max(0.),
                        );
                    }
                    let (a, res) =
                        ui.allocate_exact_size(vec2(ui.available_width(), h), Sense::click());
                    let on = i == self.page;
                    res.widget_info(|| {
                        WidgetInfo::selected(WidgetType::Button, ui.is_enabled(), on, PAGES[i])
                    });
                    let p = ui.painter();
                    let color = if on { c.blue } else { c.muted };
                    let t = hover_amount(ui, &res);
                    let strength = if motion(ctx) == 0 {
                        f32::from(on)
                    } else {
                        ctx.animate_bool_with_time(res.id.with("active"), on, 0.18)
                    };
                    if strength > 0. || t > 0. {
                        p.rect_filled(
                            a,
                            14,
                            c.nav
                                .lerp_to_gamma(c.surface, (strength + 0.52 * t).min(1.)),
                        );
                    }
                    if res.has_focus() {
                        p.rect_stroke(a, 5, (1., c.blue), StrokeKind::Inside);
                    }
                    icon(p, a.center() - vec2(0., 11.), i, color);
                    text(
                        p,
                        a.center().x,
                        a.center().y + 13.,
                        Align2::CENTER_CENTER,
                        short,
                        13.,
                        color,
                    );
                    if self.page_dirty(i) {
                        p.circle_filled(a.right_top() + vec2(-7., 7.), 3., c.warn);
                    }
                    if res
                        .on_hover_cursor(CursorIcon::PointingHand)
                        .on_hover_text(format!("{}  (Ctrl+{})", PAGES[i], i + 1))
                        .clicked()
                    {
                        self.screen(i);
                    }
                }
                let x = if slim { 74. } else { 84. } - 0.5;
                ui.painter().with_clip_rect(ctx.screen_rect()).vline(
                    x,
                    ctx.screen_rect().y_range(),
                    (1_f32, c.border.gamma_multiply(0.55)),
                );
            });
        self.titlebar(ctx);
    }
    fn header(&mut self, ui: &mut Ui) {
        let c = self.c;
        let compact = ui.available_width() < 605.;
        let measure_w = if compact { 104. } else { 122. };
        let pause_w = if compact { 96. } else { 106. };
        let lock_w = if compact { 110. } else { 130. };
        let unlock = self.state.locked;
        let gap = if compact { 6. } else { 9. };
        let actions = measure_w
            + gap
            + lock_w
            + if unlock { 0. } else { TIMER_WIDTH }
            + if self.cfg.monitor.enabled {
                pause_w + gap
            } else {
                0.
            };
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            let current = &self.state.current;
            let name = if current.is_empty() {
                "等待节点"
            } else {
                current
            };
            let (status, col) = if self.state.paused {
                ("监测暂停", c.warn)
            } else if !self.cfg.monitor.enabled {
                ("监测关闭", c.muted)
            } else if self.stale() {
                ("上次在用", c.muted)
            } else if unlock {
                ("已锁定", c.accent)
            } else if self.state.level > 0 {
                ("需关注", c.warn)
            } else {
                ("当前在用", c.ok)
            };
            let available = ui.available_width() - actions - gap - if self.busy { 32. } else { 0. };
            let show_status = available >= 156.;
            let name_width = (available - if show_status { 84. + gap } else { 0. }).max(50.);
            let face = font(if compact { 21. } else { 25. });
            let natural = ui
                .painter()
                .layout_no_wrap(name.to_owned(), face.clone(), c.text)
                .size()
                .x;
            ui.add_sized(
                [name_width.min(natural + 3.), 38.],
                Label::new(RichText::new(name).font(face))
                    .truncate()
                    .halign(Align::Min),
            )
            .on_hover_text(format!("{name} · {status}"));
            if show_status {
                let t = reveal(ui.ctx(), "health", (current, status), 0.22);
                ui.scope(|ui| {
                    ui.multiply_opacity(0.4 + 0.6 * t);
                    tag(ui, c, status, col);
                });
            }
            if self.busy {
                pending(ui, c);
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add_enabled_ui(self.connected && !self.busy, |ui| {
                    let measure = if self.busy && !self.locking {
                        "处理中…"
                    } else {
                        "立即测速"
                    };
                    if action_button(ui, c, measure, ActionIcon::Measure, measure_w, true).clicked()
                    {
                        self.submit(Request::Measure);
                    }
                    ui.scope(|ui| {
                        ui.spacing_mut().item_spacing.x = 0.;
                        if !unlock {
                            self.timer_menu(ui);
                        }
                        let name = &self.state.current;
                        let label = if self.locking {
                            "正在锁定…".to_owned()
                        } else if unlock {
                            "解除锁定".into()
                        } else if name.is_empty() {
                            "锁定节点".into()
                        } else {
                            format!("锁定 {name}")
                        };
                        let tip = if unlock {
                            "解除锁定，允许自动切换".to_owned()
                        } else {
                            format!("在用节点 {name} · 锁定至后台退出")
                        };
                        let kind = if unlock {
                            ActionIcon::Unlock
                        } else {
                            ActionIcon::Lock
                        };
                        if ui
                            .add_enabled_ui(unlock || !name.is_empty(), |ui| {
                                action_button(ui, c, &label, kind, lock_w, false)
                            })
                            .inner
                            .on_hover_text(tip)
                            .clicked()
                        {
                            self.submit(Request::Lock(!unlock));
                        }
                    });
                    if self.cfg.monitor.enabled {
                        let (label, kind) = if self.state.paused {
                            ("恢复监测", ActionIcon::Play)
                        } else {
                            ("暂停监测", ActionIcon::Pause)
                        };
                        if action_button(ui, c, label, kind, pause_w, false).clicked() {
                            self.submit(Request::Pause(!self.state.paused));
                        }
                    }
                });
            });
        });
        self.notice(ui);
    }
    fn notice_text(&self) -> Option<String> {
        if self.conflict {
            Some("外部配置已变化，撤销编辑后可重新修改".to_owned())
        } else if !self.problem.is_empty() {
            Some(self.problem.clone())
        } else if !self.db_problem.is_empty() {
            Some(format!("历史数据库 · {}", self.db_problem))
        } else if !self.state.issue.is_empty() {
            Some(self.state.issue.clone())
        } else if self.state.level >= 1
            || self.state.status.contains("干预")
            || (!self.stale() && self.state.status.contains("等待下一轮"))
        {
            Some(self.state.status.clone())
        } else {
            None
        }
    }
    fn notice(&self, ui: &mut Ui) {
        let c = self.c;
        if let Some(msg) = self.notice_text() {
            ui.colored_label(c.warn, msg);
        }
        ui.add_space(if ui.ctx().screen_rect().height() < 720. {
            0.
        } else {
            3.
        });
    }
    fn dialog(&mut self, ctx: &Context) {
        let c = self.c;
        if self.close_draft {
            let modal = Modal::new(Id::new("discard"))
                .frame(c.card().inner_margin(22))
                .show(ctx, |ui| {
                    ui.set_width(400.);
                    if dialog_title(ui, c, "有未保存的修改") {
                        self.close_draft = false;
                    }
                    ui.label("关闭后将放弃这份草稿。后台会继续按已保存的配置运行。");
                    ui.add_space(14.);
                    rule(ui, c);
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if button(ui, c, "继续编辑", true) {
                            self.close_draft = false;
                        }
                        if button(ui, c, "放弃并关闭", false) {
                            self.draft = self.cfg.clone();
                            self.close_draft = false;
                            ctx.send_viewport_cmd(ViewportCommand::Close);
                        }
                    });
                });
            if modal.should_close() {
                self.close_draft = false;
            }
            return;
        }
        if let Some(req) = self.confirm.clone() {
            let modal = Modal::new(Id::new(("confirm", matches!(req, Request::Save { .. }))))
                .frame(c.card().inner_margin(20))
                .show(ctx, |ui| {
                    ui.set_width(406.);
                    ui.add_space(6.);
                    match &req {
                        Request::Save { new, .. } => {
                            if dialog_title(ui, c, "确认应用监测策略") {
                                self.confirm = None;
                            }
                            ui.label(format!(
                                "{}   ·   每 {} 秒   ·   {} ms   ·   {}",
                                new.strategy.mode.title(),
                                new.monitor.interval,
                                new.monitor.max_latency,
                                new.condition()
                            ));
                            ui.label(
                                format!(
                                    "优先    {}\\n备用    {}",
                                    new.nodes.primary.join("、"),
                                    new.nodes.backup.join("、")
                                )
                                .replace("\\n", "\n"),
                            );
                            if new.guard() {
                                ui.label(format!(
                                    "失败后 {} 秒复核，切后 5 秒复核，冷却 {} 秒。",
                                    new.strategy.recheck_secs, new.strategy.cooldown
                                ));
                            } else if new.strategy.trial_until > now() {
                                ui.label(format!(
                                    "仅对照至 {}，真实切换仍由「{}」执行。",
                                    dt(new.strategy.trial_until, "%m-%d %H:%M"),
                                    new.strategy.mode.title()
                                ));
                            } else if self.cfg.strategy.trial_until > now() {
                                ui.label("将停止七天对照，已记录的样本仍按保留期存储。");
                            }
                            if new.strategy.retention < self.cfg.strategy.retention {
                                ui.colored_label(
                                    c.warn,
                                    format!(
                                        "原始采样保留期将缩短至 {} 天，过期数据将在清理时删除。",
                                        new.strategy.retention
                                    ),
                                );
                            }
                            if !new.monitor.enabled {
                                ui.colored_label(c.warn, "自动监测将停用");
                            }
                            if new.guard() {
                                guide(ui, c, "保存后启用连接保护，由新策略实际选路。")
                            } else if new.strategy.trial_until > now() {
                                guide(ui, c, "原策略负责选路，连接保护只观察，不额外测速。")
                            }
                            guide(ui, c, "只更新本机监测配置，保存后重新累计异常次数。");
                        }
                        Request::Switch { from, to } => {
                            if dialog_title(ui, c, "确认手动切换") {
                                self.confirm = None;
                            }
                            ui.label(
                                RichText::new(format!("{from}   →   {to}"))
                                    .font(font(19.))
                                    .color(c.accent),
                            );
                            if let Some(row) = &self.state.last
                                && let (Some(&left), Some(&right)) =
                                    (row.values.get(from), row.values.get(to))
                                && left > 0
                                && right > 0
                            {
                                let delta = if left == right {
                                    "延迟相同".to_owned()
                                } else {
                                    format!(
                                        "目标节点{} {} ms",
                                        if right < left { "快" } else { "慢" },
                                        right.abs_diff(left)
                                    )
                                };
                                small(
                                    ui,
                                    c,
                                    format!(
                                        "上次采样    {left} ms   →   {right} ms    ·    {delta}"
                                    ),
                                );
                            }
                            guide(
                                ui,
                                c,
                                match self.state.follows_group {
                                    Some(true) => "OpenAI 当前跟随此组，新连接也可能换线。",
                                    Some(false) => {
                                        "OpenAI 选择链目前独立。已有连接不会被强制断开。"
                                    }
                                    None => "OpenAI 选择链待确认。切换会影响经过该组的新连接。",
                                },
                            );
                        }
                        _ => {}
                    }
                    ui.add_space(7.);
                    rule(ui, c);
                    ui.allocate_ui_with_layout(
                        vec2(ui.available_width(), 36.),
                        Layout::right_to_left(Align::Center),
                        |ui| {
                            if button(
                                ui,
                                c,
                                if matches!(req, Request::Save { .. }) {
                                    "确认应用"
                                } else {
                                    "确认切换"
                                },
                                true,
                            ) {
                                self.submit(req);
                                self.confirm = None;
                            }
                            if button(ui, c, "取消", false) {
                                self.confirm = None;
                            }
                        },
                    );
                });
            if modal.should_close() {
                self.confirm = None;
            }
        }
        if let Some((msg, t, ok)) = &self.toast
            && *t >= now()
        {
            let slide = reveal(ctx, "toast", (msg, t), 0.24);
            let lift = if matches!(self.page, 1 | 4 | 5) && self.cfg != self.draft {
                -70.
            } else {
                -19.
            };
            let tone = if *ok { c.ok } else { c.bad };
            Area::new(Id::new("toast"))
                .order(Order::Foreground)
                .anchor(Align2::CENTER_BOTTOM, vec2(0., lift + (1. - slide) * 11.))
                .show(ctx, |ui| {
                    Frame::new()
                        .corner_radius(8)
                        .inner_margin(Margin::symmetric(14, 10))
                        .fill(c.surface)
                        .stroke(Stroke::new(1_f32, tone.gamma_multiply(0.55)))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                dot(ui, tone);
                                ui.colored_label(c.text, msg);
                            });
                        });
                });
        }
    }
    fn shots(&mut self, ctx: &Context) {
        if !self.capture {
            return;
        }
        self.frames += 1;
        ctx.request_repaint_after(Duration::from_millis(40));
        if self.frames == 12 || self.frames == 50 {
            ctx.send_viewport_cmd(ViewportCommand::Screenshot(UserData::default()));
        }
        if self.frames > 120 {
            ctx.send_viewport_cmd(ViewportCommand::Close);
        }
        ctx.input(|input| {
            for evt in &input.events {
                if let Event::Screenshot { image, .. } = evt {
                    if let Ok(file) = fs::File::create(format!("screen-{}.png", self.shot)) {
                        let mut enc =
                            png::Encoder::new(file, image.width() as u32, image.height() as u32);
                        enc.set_color(png::ColorType::Rgba);
                        enc.set_depth(png::BitDepth::Eight);
                        if let Ok(mut writer) = enc.write_header() {
                            let _ = writer.write_image_data(
                                &image
                                    .pixels
                                    .iter()
                                    .flat_map(|x| x.to_array())
                                    .collect::<Vec<_>>(),
                            );
                        }
                    }
                    self.frames = 0;
                    self.shot += 1;
                }
            }
        });
        if self.frames == 0 {
            if let Some(w) = &mut self.wizard {
                if self.shot < 3 {
                    w.step = self.shot;
                } else {
                    ctx.send_viewport_cmd(ViewportCommand::Close);
                }
                return;
            }
            match self.shot {
                1..=5 => self.screen(self.shot),
                6 => {
                    self.apply_theme(ctx, 2);
                    self.screen(0);
                }
                7..=11 => self.screen(self.shot - 6),
                12 => {
                    self.screen(3);
                    self.selected = self.events.iter().find(|r| r.switched()).cloned();
                }
                13 => {
                    self.selected = None;
                    self.screen(1);
                    self.node_detail = Some(self.state.current.clone());
                }
                14 => {
                    self.node_detail = None;
                    self.screen(0);
                    self.focus = self
                        .cfg
                        .names()
                        .find(|n| **n != self.state.current)
                        .cloned();
                }
                15 => {
                    self.screen(4);
                    self.draft = self.cfg.protection();
                    self.run_simulation();
                    self.report = Report::Simulation;
                }
                16 => {
                    self.draft = self.cfg.clone();
                    self.settings_page = 5;
                    self.screen(5);
                }
                17 if self.preview => {
                    // Capture an offline example from the preview samples only.
                    self.screen(4);
                    self.report = Report::Week;
                    self.cfg.strategy.trial_until =
                        now() + clash_node_watch::protection::WEEK - 86400;
                    self.draft = self.cfg.clone();
                    let mut trial = clash_node_watch::protection::Trial::default();
                    let mut stats = clash_node_watch::protection::Comparison::default();
                    for row in self
                        .history
                        .iter()
                        .filter(|x| x.sample() && x.kind != "手动测速")
                    {
                        let mut sample = row.clone();
                        trial.observe(&self.cfg, &mut sample);
                        stats.observe(&sample);
                    }
                    self.state.comparison = stats;
                }
                _ => ctx.send_viewport_cmd(ViewportCommand::Close),
            }
        }
    }
}
impl eframe::App for App {
    fn update(&mut self, ctx: &Context, _: &mut eframe::Frame) {
        self.poll();
        if self.wizard.is_none() {
            self.updater.poll(
                ctx,
                !self.busy && self.cfg == self.draft && !self.close_draft && self.confirm.is_none(),
            );
        }
        self.preferences(ctx);
        if let Some(page) = titlebar::take_page()
            && !self.close_draft
            && self.confirm.is_none()
        {
            self.selected = None;
            self.node_detail = None;
            self.screen(page);
        }
        let level = if self.capture {
            0
        } else {
            self.tray_options.motion_level()
        };
        ctx.data_mut(|d| d.insert_temp(Id::new("motion-level"), level));
        let duration = match level {
            0 => 0.001,
            1 => 0.14,
            _ => 0.22,
        };
        if ctx.style().animation_time != duration {
            ctx.style_mut(|s| s.animation_time = duration);
        }
        ctx.request_repaint_after(Duration::from_millis(950));
        self.draw(ctx);
        self.shots(ctx);
    }
}
impl App {
    fn draw(&mut self, ctx: &Context) {
        if titlebar::exiting() {
            self.close_draft = false;
            self.wizard = None;
            ctx.send_viewport_cmd(ViewportCommand::Close);
            return;
        }
        if !self.capture && self.cfg != self.draft && ctx.input(|i| i.viewport().close_requested())
        {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            self.confirm = None;
            self.selected = None;
            self.node_detail = None;
            self.close_draft = true;
        }
        if self.state.needs_setup && self.wizard.is_none() && !self.preview && !self.capture {
            let mut w = setup::Wizard::new(config::defaults(), false, ctx);
            w.expected = self.state.profile.clone();
            w.template = Config::load(&self.home.data)
                .ok()
                .filter(|c| !c.needs_profile());
            self.wizard = Some(w);
        }
        if self.wizard.is_some() {
            self.titlebar(ctx);
            if self.wizard.as_ref().is_some_and(|w| w.cancelled) {
                self.wizard = None;
                return;
            }
            if let Some(w) = &mut self.wizard
                && let Some(cfg) = w.show(ctx, self.c, &self.home, &self.cfg)
            {
                self.wizard = None;
                self.reset_subscription(&cfg);
                self.state = Snapshot {
                    profile: cfg.clash.profile.clone(),
                    ..Default::default()
                };
                self.screen(0);
                let started = if setup::running() {
                    Ok(())
                } else {
                    setup::start_agent(&self.home)
                };
                match started {
                    Ok(()) => {
                        self.notify("配置已保存，正在连接后台", true);
                        let _ = self.tx.send(Cmd::Refresh);
                    }
                    Err(e) => self.notify(e.to_string(), false),
                }
            }
            self.window_border(ctx);
            return;
        }
        self.shortcuts(ctx);
        self.sidebar(ctx);
        self.draft_bar(ctx);
        let margin = if ctx.screen_rect().width() < 1100. {
            15
        } else {
            26
        };
        let v_margin = if self.dense || ctx.screen_rect().height() < 720. {
            13
        } else {
            22
        };
        let spacing_y = if self.dense || ctx.screen_rect().height() < 720. {
            8.
        } else {
            12.
        };
        CentralPanel::default()
            .frame(Frame::new().fill(self.c.bg).inner_margin(Margin {
                left: 0,
                right: 0,
                top: v_margin,
                bottom: 0,
            }))
            .show(ctx, |ui| {
                ui.spacing_mut().item_spacing.y = spacing_y;
                if self.page != 0 {
                    if self.notice_text().is_some() {
                        Frame::new()
                            .inner_margin(Margin::symmetric(margin, 0))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                self.notice(ui);
                            });
                    }
                } else if self.tray_options.layout != 0 {
                    Frame::new()
                        .inner_margin(Margin::symmetric(margin, 0))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            self.header(ui);
                        });
                }
                if self.report != Report::Main && ctx.input(|i| i.key_pressed(Key::Escape)) {
                    self.report = Report::Main;
                }
                vertical_scroll()
                    .id_salt((
                        "page",
                        self.page,
                        self.settings_page,
                        self.report,
                        self.node_detail.is_some(),
                        self.selected.is_some(),
                        self.tray_options.layout,
                    ))
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        Frame::new()
                            .inner_margin(Margin {
                                left: margin,
                                right: margin,
                                top: 0,
                                bottom: v_margin,
                            })
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.spacing_mut().item_spacing.y = spacing_y;
                                let open = reveal(
                                    ctx,
                                    "page",
                                    (
                                        self.page,
                                        self.theme_id,
                                        self.report,
                                        self.node_detail.is_some(),
                                        self.selected.is_some(),
                                        self.settings_page,
                                        self.tray_options.layout,
                                    ),
                                    0.31,
                                );
                                ui.multiply_opacity(0.43 + 0.57 * open);
                                match self.page {
                                    0 => self.overview(ui),
                                    1 => self.nodes(ui),
                                    2 => self.analytics(ui),
                                    3 => self.records(ui),
                                    4 => self.policy(ui),
                                    _ => self.settings(ui),
                                }
                            });
                    });
            });
        self.dialog(ctx);
        self.window_border(ctx);
    }
    fn border_color(&self) -> Color32 {
        if self.dark {
            self.c.border
        } else {
            self.c.border.lerp_to_gamma(self.c.muted, 0.12)
        }
    }
    fn window_border(&self, ctx: &Context) {
        if ctx.input(|i| i.viewport().maximized.unwrap_or(false)) {
            return;
        }
        let col = self.border_color();
        let radius = if titlebar::rounded() {
            (8.0 / ctx.zoom_factor().max(0.5)).round() as u8
        } else {
            0
        };
        ctx.layer_painter(LayerId::new(Order::Foreground, Id::new("window-border")))
            .rect_stroke(
                ctx.screen_rect(),
                CornerRadius::same(radius),
                (1_f32, col),
                StrokeKind::Inside,
            );
    }
}
fn launch(path: &Path) {
    if let Some(dir) = std::env::var_os("SystemRoot") {
        let _ = std::process::Command::new(Path::new(&dir).join(if path.is_dir() {
            "explorer.exe"
        } else {
            "System32\\notepad.exe"
        }))
        .arg(path)
        .spawn();
    }
}
