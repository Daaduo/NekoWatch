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
    period: usize,
    conflict: bool,
    reset_plot: bool,
}
impl App {
    fn new(ctx: &Context, home: Paths, capture: bool, preview: bool) -> Self {
        fonts(ctx);
        let follow_system = !capture && home.data.join("system.theme").is_file();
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
            !capture && home.data.join("dark.theme").exists()
        };
        let c = Colors::get(dark);
        c.apply(ctx, dark);
        let cfg = Config::load(&home.data).unwrap_or_else(|_| config::defaults());
        let (tx, rx) = data::connect(home.clone(), ctx.clone(), preview);
        use clash_node_watch::icon::{LOGO, SIDE};
        let logo = ctx.load_texture(
            "NekoWatch",
            ColorImage::from_rgba_unmultiplied([SIDE as usize; 2], &LOGO),
            TextureOptions::LINEAR,
        );
        Self {
            updater: update::Updater::new(&home, capture || preview),
            logo,
            tray_options: clash_node_watch::display::Preferences::load(&home.data),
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
            period: 0,
            conflict: false,
            reset_plot: false,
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
        let _ = self.tx.send(Cmd::Call(req));
    }
    fn poll(&mut self) {
        while let Ok(update) = self.rx.try_recv() {
            match update {
                Update::Status(state, config) => {
                    if self.focus.as_deref() == Some(&state.current) {
                        self.focus = None;
                    }
                    self.state = *state;
                    self.connected = !self.preview;
                    self.problem.clear();
                    if let Some(c) = config {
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
                        }
                    } else {
                        self.problem = "配置无法读取，请在系统设置中检查运行配置".into();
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
        if self.page != page {
            self.page = page;
            if page == 2 {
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
    fn change_theme(&mut self, ctx: &Context, dark: bool) {
        self.dark = dark;
        self.c = Colors::get(dark);
        self.c.apply(ctx, dark);
        if !self.follow_system {
            self.set_option("dark.theme", dark.then_some("dark"));
        }
    }
    fn preferences(&mut self, ctx: &Context) {
        if self.follow_system
            && let Some(theme) = ctx.system_theme()
            && self.dark != (theme == Theme::Dark)
        {
            self.change_theme(ctx, theme == Theme::Dark);
        }
        if self.capture {
            return;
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
    fn draft_bar(&mut self, ctx: &Context) {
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
                                    .fill(c.accent)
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
                            self.conflict = false;
                        }
                    });
                });
            });
    }
    fn sidebar(&mut self, ctx: &Context) {
        let c = self.c;
        let slim = ctx.screen_rect().width() < 1100.;
        self.titlebar(ctx);
        SidePanel::left("nav")
            .exact_width(if slim { 114. } else { 146. })
            .resizable(false)
            .show_separator_line(false)
            .frame(
                Frame::new()
                    .fill(c.nav)
                    .inner_margin(Margin::symmetric(if slim { 7 } else { 9 }, 16)),
            )
            .show(ctx, |ui| {
                let h = 40.;
                let r = ui.max_rect();
                ui.painter().vline(
                    r.right() + if slim { 6. } else { 8. },
                    r.expand(16.).y_range(),
                    (1., c.border),
                );
                let names = ["总览", "节点", "分析", "记录", "策略", "设置"];
                for (i, short) in names.iter().enumerate() {
                    if i == 4 {
                        ui.add_space(
                            (ui.available_height() - h * 2. - ui.spacing().item_spacing.y).max(0.),
                        );
                    }
                    let (a, res) =
                        ui.allocate_exact_size(vec2(ui.available_width(), h), Sense::click());
                    let p = ui.painter();
                    let on = i == self.page;
                    let color = if on { c.blue } else { c.muted };
                    if on || res.hovered() || res.has_focus() {
                        p.rect_filled(a, 5, if on { c.tint } else { c.soft });
                    }
                    if res.has_focus() {
                        p.rect_stroke(a, 5, (1., c.blue), StrokeKind::Inside);
                    }
                    icon(p, a.left_center() + vec2(22., 0.), i, color);
                    text(
                        p,
                        a.left() + 44.,
                        a.center().y,
                        Align2::LEFT_CENTER,
                        short,
                        14.,
                        color,
                    );
                    if matches!(i, 1 | 4 | 5) && self.draft != self.cfg {
                        p.circle_filled(a.right_top() + vec2(-7., 7.), 3., c.warn);
                    }
                    if res
                        .on_hover_cursor(CursorIcon::PointingHand)
                        .on_hover_text(PAGES[i])
                        .clicked()
                    {
                        self.screen(i);
                    }
                }
            });
    }
    fn header(&mut self, ui: &mut Ui) {
        let c = self.c;
        ui.horizontal(|ui| {
            if self.page == 0 {
                let name = self.observed().to_owned();
                let active = name == self.state.current;
                let w = (ui.available_width() - if active { 398. } else { 460. }).clamp(85., 380.);
                let galley = ui.painter().layout_no_wrap(name.clone(), font(21.), c.text);
                ui.add_sized(
                    vec2(w.min(galley.size().x + 3.), 35.),
                    Label::new(RichText::new(&name).font(font(21.)))
                        .truncate()
                        .halign(Align::Min),
                )
                .on_hover_text(&name);
                if active {
                    tag(
                        ui,
                        c,
                        if self.stale() {
                            "上次在用"
                        } else {
                            "当前在用"
                        },
                        c.muted,
                    );
                } else {
                    tag(ui, c, "查看中", c.blue);
                    if segment(ui, c, "跟随当前", false) {
                        self.focus = None;
                        self.reset_plot = true;
                    }
                }
            } else {
                ui.label(RichText::new(PAGES[self.page]).font(font(20.)));
                if matches!(self.page, 1 | 4 | 5) && self.cfg != self.draft {
                    tag(ui, c, "未保存", c.warn);
                }
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add_enabled_ui(self.connected && !self.busy, |ui| {
                    if !matches!(self.page, 1 | 4 | 5) {
                        if button(
                            ui,
                            c,
                            if self.busy && !self.locking {
                                "处理中…"
                            } else {
                                "立即测速"
                            },
                            false,
                        ) {
                            self.submit(Request::Measure);
                        }
                        if self.cfg.monitor.enabled
                            && button(
                                ui,
                                c,
                                if self.state.paused {
                                    "恢复监测"
                                } else {
                                    "暂停监测"
                                },
                                false,
                            )
                        {
                            self.submit(Request::Pause(!self.state.paused));
                        }
                        let name = &self.state.current;
                        let short = if name.chars().count() > 12 {
                            format!("{}…", name.chars().take(11).collect::<String>())
                        } else {
                            name.clone()
                        };
                        let label = if self.locking {
                            "正在锁定…".to_owned()
                        } else if self.state.locked {
                            "解除锁定".into()
                        } else {
                            format!("锁定 {short}")
                        };
                        let unlock = self.state.locked;
                        if ui
                            .add_enabled(
                                unlock || !name.is_empty(),
                                Button::new(label).min_size(vec2(95., 34.)).fill(c.surface),
                            )
                            .on_hover_text(format!("在用节点 {name} · 锁定至后台退出"))
                            .clicked()
                        {
                            self.submit(Request::Lock(!unlock));
                        }
                    }
                });
            });
        });
        let notice = if self.conflict {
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
        };
        if let Some(msg) = notice {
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
                    heading(ui, c, 4, "有未保存的修改");
                    ui.label("关闭后将放弃这份草稿。后台会继续按已保存的配置运行。");
                    ui.add_space(5.);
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
            let modal = Modal::new(Id::new("confirm"))
                .frame(c.card().inner_margin(20))
                .show(ctx, |ui| {
                    ui.set_width(406.);
                    ui.add_space(6.);
                    match &req {
                        Request::Save { new, .. } => {
                            heading(ui, c, 4, "确认应用监测策略");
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
                            heading(ui, c, 3, "确认手动切换");
                            ui.label(format!("节点选择      {from}    →    {to}"));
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
                    ui.horizontal(|ui| {
                        if button(ui, c, "确认", true) {
                            self.submit(req);
                            self.confirm = None;
                        }
                        if button(ui, c, "取消", false) {
                            self.confirm = None;
                        }
                    });
                });
            if modal.should_close() {
                self.confirm = None;
            }
        }
        if let Some((msg, t, ok)) = &self.toast
            && *t >= now()
        {
            Area::new(Id::new("toast"))
                .order(Order::Foreground)
                .anchor(Align2::CENTER_BOTTOM, vec2(0., -19.))
                .show(ctx, |ui| {
                    Frame::new()
                        .corner_radius(8)
                        .inner_margin(12)
                        .fill(if *ok { rgb(0x145c52) } else { rgb(0xa73840) })
                        .show(ui, |ui| {
                            ui.colored_label(Color32::WHITE, msg);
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
                    self.change_theme(ctx, true);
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
                }
                16 => {
                    self.draft = self.cfg.clone();
                    self.screen(5);
                }
                17 if self.preview => {
                    // Capture an offline example from the preview samples only.
                    self.screen(4);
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
        if self.capture {
            ctx.style_mut(|s| s.animation_time = 0.01);
        }
        ctx.request_repaint_after(Duration::from_millis(950));
        self.draw(ctx);
        self.shots(ctx);
    }
}
impl App {
    fn draw(&mut self, ctx: &Context) {
        if !self.capture && self.cfg != self.draft && ctx.input(|i| i.viewport().close_requested())
        {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            self.confirm = None;
            self.selected = None;
            self.node_detail = None;
            self.close_draft = true;
        }
        if self.wizard.is_some() {
            self.titlebar(ctx);
            if let Some(w) = &mut self.wizard
                && let Some(cfg) = w.show(ctx, self.c, &self.home, &self.cfg)
            {
                self.wizard = None;
                self.draft = cfg.clone();
                self.cfg = cfg;
                self.screen(0);
                match setup::start_agent(&self.home) {
                    Ok(()) => {
                        self.notify("配置已保存，正在连接后台", true);
                        let _ = self.tx.send(Cmd::Refresh);
                    }
                    Err(e) => self.notify(e.to_string(), false),
                }
            }
            return;
        }
        self.sidebar(ctx);
        self.draft_bar(ctx);
        let margin = if ctx.screen_rect().width() < 1100. {
            15
        } else {
            26
        };
        CentralPanel::default()
            .frame(Frame::new().fill(self.c.bg).inner_margin(Margin::symmetric(
                margin,
                if self.dense || ctx.screen_rect().height() < 720. {
                    13
                } else {
                    22
                },
            )))
            .show(ctx, |ui| {
                ui.spacing_mut().item_spacing.y = if self.dense || ctx.screen_rect().height() < 720.
                {
                    8.
                } else {
                    12.
                };
                self.header(ui);
                let mut scroll = ScrollArea::vertical();
                if self.capture && self.shot == 16 {
                    scroll = scroll.vertical_scroll_offset(380.0);
                } else if self.capture && self.shot == 17 {
                    scroll = scroll.vertical_scroll_offset(315.);
                }
                scroll
                    .id_salt(("page", self.page))
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        match self.page {
                            0 => self.overview(ui),
                            1 => self.nodes(ui),
                            2 => self.analytics(ui),
                            3 => self.records(ui),
                            4 => self.policy(ui),
                            _ => self.settings(ui),
                        }
                        ui.add_space(12.);
                    });
            });
        self.dialog(ctx);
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
