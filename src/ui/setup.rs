use super::*;
use anyhow::{Context as _, Result, ensure};
use clash_node_watch::clash::{self, Discovery};
use std::sync::mpsc;

struct Reply {
    found: Discovery,
    saved: Option<Config>,
}
pub(super) struct Wizard {
    pub step: usize,
    data: Option<Discovery>,
    selection: Config,
    query: String,
    error: String,
    job: Option<Receiver<Result<Reply, String>>>,
    demo: bool,
    pub editing: bool,
    pub cancelled: bool,
    pub template: Option<Config>,
    pub expected: String,
}

pub(super) fn rail_width(ctx: &Context) -> f32 {
    if ctx.screen_rect().width() > 1060. {
        288.
    } else {
        232.
    }
}
fn validate(c: &Config, found: &Discovery) -> Result<()> {
    ensure!(
        c.clash.profile == found.profile && c.clash.group == found.group,
        "检测期间订阅已变化，请返回第一步重新检测"
    );
    ensure!(
        c.names().all(|n| found.nodes.contains(n)),
        "名单中有节点已失效，请重新检测"
    );
    ensure!(!c.nodes.primary.is_empty(), "至少选择一个优先节点");
    ensure!(
        (2..=16).contains(&c.names().count()),
        "请选择 2 至 16 个节点"
    );
    ensure!(c.monitor.enabled && !c.needs_profile(), "请先选择有效订阅");
    Config::parse(&toml::to_string(c)?)?;
    Ok(())
}
fn commit(home: &Paths, cfg: &Config, found: &Discovery, original: &Config) -> Result<()> {
    validate(cfg, found)?;
    let file = Config::file_for(&home.data, &cfg.clash.profile)?;
    let first = file == home.data.join("config.toml");
    let prior = Config::for_profile(&home.data, &cfg.clash.profile)?;
    if let Some(old) = &prior {
        ensure!(old == original, "订阅配置已更新，请重新打开");
    } else if first {
        ensure!(
            original.needs_profile() && Config::load(&home.data)? == *original,
            "首次配置已变化"
        );
    } else {
        ensure!(original.needs_profile(), "订阅已变化，请重新打开");
        fs::create_dir_all(home.data.join("profiles"))?;
    }
    let tmp = file.with_extension(format!("toml.{}.tmp", std::process::id()));
    fs::write(&tmp, toml::to_string_pretty(cfg)?)?;
    ensure!(
        Config::for_profile(&home.data, &cfg.clash.profile)? == prior,
        "订阅配置已变化，请重新检测"
    );
    if prior.is_some() {
        fs::copy(&file, file.with_extension("toml.bak"))?;
    }
    fs::rename(tmp, file)?;
    Ok(())
}
fn assign(c: &mut Config, name: &str, which: u8) {
    c.nodes.primary.retain(|n| n != name);
    c.nodes.backup.retain(|n| n != name);
    if which == 1 {
        c.nodes.primary.push(name.to_owned());
    }
    if which == 2 {
        c.nodes.backup.push(name.to_owned());
    }
}
pub(super) fn start_agent(home: &Paths) -> Result<()> {
    std::process::Command::new(home.app.join("ClashNodeWatchRust.exe"))
        .current_dir(&home.app)
        .spawn()
        .context("后台未能启动，请检查程序目录")?;
    Ok(())
}
pub(super) fn running() -> bool {
    let name = wide("ClashNodeWatchRust");
    !unsafe { FindWindowW(name.as_ptr(), name.as_ptr()) }.is_null()
}
impl Wizard {
    pub fn new(cfg: Config, demo: bool, ctx: &Context) -> Self {
        let mut w = Self {
            step: 0,
            data: None,
            selection: cfg,
            query: String::new(),
            error: String::new(),
            job: None,
            demo,
            editing: false,
            cancelled: false,
            template: None,
            expected: String::new(),
        };
        if demo {
            w.init(Discovery {
                controller: "示例内核".into(),
                profile: "sample".into(),
                label: "示例订阅".into(),
                group: "节点选择".into(),
                groups: vec![],
                current: "美国 2".into(),
                nodes: [
                    "美国 1",
                    "美国 2",
                    "美国 3",
                    "美国 4",
                    "日本 1",
                    "新加坡 1",
                    "德国 1",
                    "英国 1",
                ]
                .map(String::from)
                .to_vec(),
            });
        } else {
            w.run(ctx, None);
        }
        w
    }
    fn init(&mut self, found: Discovery) {
        self.query.clear();
        let c = &mut self.selection;
        let same = c.clash.profile == found.profile && c.clash.group == found.group;
        if !same && !self.demo {
            c.nodes.primary.clear();
            c.nodes.backup.clear();
        }
        c.clash.group.clone_from(&found.group);
        c.clash.profile.clone_from(&found.profile);
        c.monitor.enabled = true;
        c.nodes.primary.retain(|n| found.nodes.contains(n));
        c.nodes.backup.retain(|n| found.nodes.contains(n));
        if c.nodes.primary.is_empty()
            && found.nodes.contains(&found.current)
            && !c.nodes.backup.contains(&found.current)
        {
            c.nodes.primary.push(found.current.clone());
        }
        self.data = Some(found);
    }
    fn run(&mut self, ctx: &Context, save: Option<(Paths, Config)>) {
        if self.job.is_some() || self.demo {
            return;
        }
        self.error.clear();
        let (sender, rx) = mpsc::channel();
        self.job = Some(rx);
        let ctx = ctx.clone();
        let chosen = self.selection.clone();
        let expected = self.expected.clone();
        if save.is_none() {
            self.data = None;
        }
        std::thread::spawn(move || {
            let task = || -> Result<Reply> {
                let rt = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()?;
                let mut found = rt.block_on(clash::discover())?;
                ensure!(
                    expected.is_empty() || expected == found.profile,
                    "订阅切换中，请重新检测"
                );
                if let Some((home, original)) = save {
                    found.select(&chosen.clash.group)?;
                    ensure!(
                        clash::current_profile()? == chosen.clash.profile,
                        "订阅已切换，请重新检测"
                    );
                    commit(&home, &chosen, &found, &original)?;
                    Ok(Reply {
                        found,
                        saved: Some(chosen),
                    })
                } else {
                    Ok(Reply { found, saved: None })
                }
            };
            let _ = sender.send(task().map_err(|e| e.to_string()));
            ctx.request_repaint();
        });
    }

    pub fn show(
        &mut self,
        ctx: &Context,
        c: Colors,
        home: &Paths,
        original: &Config,
    ) -> Option<Config> {
        if let Some(rx) = &self.job {
            let result = match rx.try_recv() {
                Ok(r) => Some(r),
                Err(mpsc::TryRecvError::Disconnected) => Some(Err("识别已中断，请重新检测".into())),
                _ => None,
            };
            if let Some(result) = result {
                self.job = None;
                match result {
                    Ok(Reply {
                        saved: Some(cfg), ..
                    }) => return Some(cfg),
                    Ok(r) if !self.expected.is_empty() && self.expected != r.found.profile => {
                        self.error = "订阅已变更，请等待后台同步".into();
                    }
                    Ok(mut r) => {
                        if self.selection.clash.profile == r.found.profile {
                            let _ = r.found.select(&self.selection.clash.group);
                        }
                        self.init(r.found)
                    }
                    Err(e) => self.error = e,
                }
            }
        }
        let waiting = self.job.is_some();
        if waiting && self.step == 2 && ctx.input(|i| i.viewport().close_requested()) {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
        }
        let mut save = false;
        SidePanel::left("guide-steps")
            .resizable(false)
            .exact_width(rail_width(ctx))
            .show_separator_line(false)
            .frame(
                Frame::new()
                    .fill(c.nav)
                    .inner_margin(Margin::symmetric(24, 27)),
            )
            .show(ctx, |ui| {
                ui.label(
                    RichText::new(if self.editing {
                        "订阅设置"
                    } else if self.template.is_some() {
                        "配置新订阅"
                    } else {
                        "开始使用"
                    })
                    .font(font(22.))
                    .color(c.text),
                );
                ui.add_space(25.);
                for (i, (label, hint)) in [
                    ("连接 Clash", "读取当前订阅"),
                    ("选择节点", "设置优先与备用"),
                    ("确认策略", "启用后台监测"),
                ]
                .iter()
                .enumerate()
                {
                    let (r, _) =
                        ui.allocate_exact_size(vec2(ui.available_width(), 84.), Sense::hover());
                    let p = ui.painter();
                    let at = r.left_top() + vec2(15., 17.);
                    let active = i == self.step;
                    if i < 2 {
                        p.line_segment(
                            [at + vec2(0., 20.), at + vec2(0., 64.)],
                            (1.5, if i < self.step { c.ok } else { c.border }),
                        );
                    }
                    p.circle_filled(
                        at,
                        15.,
                        if active {
                            c.accent
                        } else if i < self.step {
                            c.ok
                        } else {
                            c.border
                        },
                    );
                    text(
                        p,
                        at.x,
                        at.y,
                        Align2::CENTER_CENTER,
                        (i + 1).to_string(),
                        14.,
                        if i <= self.step { c.on_accent } else { c.muted },
                    );
                    label_at(
                        p,
                        at + vec2(29., -2.),
                        Align2::LEFT_CENTER,
                        *label,
                        15.,
                        if active { c.accent } else { c.text },
                    );
                    text(
                        p,
                        at.x + 29.,
                        at.y + 22.,
                        Align2::LEFT_CENTER,
                        *hint,
                        12.,
                        c.muted,
                    );
                }
                ui.with_layout(Layout::bottom_up(Align::LEFT), |ui| {
                    small(ui, c, "设置与历史记录保存在本机");
                });
            });
        TopBottomPanel::bottom("guide-controls")
            .exact_height(84.)
            .frame(
                Frame::new()
                    .fill(c.surface)
                    .inner_margin(Margin::symmetric(26, 14)),
            )
            .show(ctx, |ui| {
                if !self.error.is_empty() && (self.step != 0 || self.data.is_some()) {
                    ui.colored_label(c.bad, &self.error);
                } else if self.step == 1 {
                    if let Some(d) = &self.data {
                        match validate(&self.selection, d) {
                            Ok(()) => small(ui, c, "建议为当前使用的节点保留一个位置。"),
                            Err(e) => small(ui, c, e.to_string()),
                        }
                    }
                } else {
                    small(
                        ui,
                        c,
                        if self.step == 2 {
                            "确认后将重新核对订阅和节点，再开始监测。"
                        } else {
                            "仅连接本机 Clash，不保存订阅链接。"
                        },
                    );
                }
                ui.add_space(4.);
                ui.horizontal(|ui| {
                    ui.add_enabled_ui(!waiting, |ui| {
                        if self.step > 0 && button(ui, c, "上一步", false) {
                            self.step -= 1;
                            self.error.clear();
                        }
                        if self.step == 0 && button(ui, c, "重新检测", false) {
                            self.run(ctx, None);
                        }
                    });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let ok = self.data.as_ref().is_some_and(|f| {
                            self.step == 0 || validate(&self.selection, f).is_ok()
                        });
                        ui.add_enabled_ui(!waiting && ok, |ui| {
                            let label = if waiting {
                                "正在核对…"
                            } else {
                                ["选择监测节点", "下一步", "确认并启用"][self.step]
                            };
                            if button(ui, c, label, true) {
                                if self.step == 2 {
                                    save = true;
                                } else {
                                    self.step += 1;
                                }
                            }
                        });
                        if !waiting
                            && button(
                                ui,
                                c,
                                if self.editing {
                                    "取消"
                                } else {
                                    "稍后配置"
                                },
                                false,
                            )
                        {
                            if self.editing {
                                self.cancelled = true;
                            } else {
                                ctx.send_viewport_cmd(ViewportCommand::Close);
                            }
                        }
                    });
                });
            });
        CentralPanel::default()
            .frame(
                Frame::new()
                    .fill(c.bg)
                    .inner_margin(Margin::symmetric(32, 24)),
            )
            .show(ctx, |ui| {
                ui.set_width(ui.available_width());
                ui.label(
                    RichText::new(
                        ["连接本机 Clash", "选择参与监测的节点", "确认自动切换策略"][self.step],
                    )
                    .font(font(25.))
                    .color(c.text),
                );
                ui.add_space(6.);
                small(
                    ui,
                    c,
                    [
                        "跟随 Clash 当前订阅。每份订阅单独保存策略、名单和历史。",
                        "可选择 2 至 16 个节点。优先节点都不达标时，再从备用节点中选择。",
                        "仅保存到当前订阅，切回此订阅时自动恢复。",
                    ][self.step],
                );
                ui.add_space(18.);
                match self.step {
                    0 => {
                        vertical_scroll().show(ui, |ui| self.connection(ui, c));
                    }
                    1 => self.nodes(ui, c),
                    _ => self.confirm(ui, c),
                }
            });
        if save {
            self.run(ctx, Some((home.clone(), original.clone())));
        }
        None
    }

    fn connection(&mut self, ui: &mut Ui, c: Colors) {
        ui.scope(|ui| {
            ui.set_width(ui.available_width());
            let status = if self.data.is_some() { c.ok } else { c.warn };
            Frame::new()
                .inner_margin(18)
                .corner_radius(10)
                .fill(status.gamma_multiply(0.11))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        if self.job.is_some() {
                            super::style::pending(ui, c);
                        } else {
                            dot(ui, if self.data.is_some() { c.ok } else { c.warn });
                        }
                        title(
                            ui,
                            if self.job.is_some() {
                                "正在连接…"
                            } else if self.data.is_some() {
                                "已连接 Clash"
                            } else {
                                "检测未通过"
                            },
                        );
                    });
                });
            ui.add_space(14.);
            if let Some(d) = &self.data {
                line(ui, c, "内核连接", &d.controller);
                line(ui, c, "当前订阅", &d.label);
                let mut group = d.group.clone();
                ui.horizontal(|ui| {
                    small(ui, c, "受控策略组");
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ComboBox::from_id_salt("subscription-selector")
                            .width(230.)
                            .truncate()
                            .selected_text(&group)
                            .show_ui(ui, |ui| {
                                for g in &d.groups {
                                    ui.selectable_value(
                                        &mut group,
                                        g.name.clone(),
                                        format!("{}  ·  {} 个节点", g.name, g.nodes.len()),
                                    );
                                }
                            });
                    });
                });
                if d.group != group {
                    let mut other = d.clone();
                    if other.select(&group).is_ok() {
                        self.init(other);
                    }
                    return;
                }
                line(ui, c, "可选节点", &format!("{} 个", d.nodes.len()));
                line(ui, c, "当前使用", &d.current);
                if !d.nodes.contains(&d.current) {
                    ui.colored_label(
                        c.warn,
                        "当前选项不是可监测的实际节点。请在 Clash 的这个组中选中一个名单内节点。",
                    );
                }
            } else if !self.error.is_empty() {
                ui.colored_label(c.bad, &self.error);
                ui.add_space(12.);
                if self.error.contains("NEKOWATCH_CLASH_DIR") {
                    small(ui, c, "在 Windows 用户环境变量中将 NEKOWATCH_CLASH_DIR 设为含订阅索引的文件夹路径，退出托盘后重新启动。");
                } else {
                    small(ui, c, "处理后点击「重新检测」。");
                }
            } else {
                for (num, name, hint) in [
                    (
                        "01",
                        "启动 Clash Verge 或 Rev",
                        "保持本机客户端运行并选择订阅。",
                    ),
                    ("02", "确认使用规则模式", "请先在 Clash 中切换到规则模式。"),
                    (
                        "03",
                        "检查策略组",
                        "应为手动选择组，并包含至少两个代理节点。",
                    ),
                ] {
                    ui.horizontal(|ui| {
                        ui.colored_label(c.accent, num);
                        ui.vertical(|ui| {
                            title(ui, name);
                            small(ui, c, hint);
                        });
                    });
                    ui.add_space(8.);
                }
            }
        });
        ui.add_space(6.);
        small(ui, c, "仅管理选中的手动策略组。其他组和分流规则不变。");
    }
    fn nodes(&mut self, ui: &mut Ui, c: Colors) {
        let Some(found) = &self.data else {
            return;
        };
        let cfg = &mut self.selection;
        ui.horizontal(|ui| {
            ui.add(
                TextEdit::singleline(&mut self.query)
                    .hint_text("搜索节点名称")
                    .desired_width(185.),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if button(ui, c, "清空", false) {
                    cfg.nodes.primary.clear();
                    cfg.nodes.backup.clear();
                }
                tag(ui, c, &format!("备用  {}", cfg.nodes.backup.len()), c.blue);
                tag(ui, c, &format!("优先  {}", cfg.nodes.primary.len()), c.ok);
            });
        });
        ui.add_space(9.);
        Frame::new().show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 3.;
            let q = self.query.to_lowercase();
            let list = found
                .nodes
                .iter()
                .filter(|n| n.to_lowercase().contains(&q))
                .collect::<Vec<_>>();
            if list.is_empty() {
                small(ui, c, "没有匹配的节点");
            }
            vertical_scroll()
                .max_height((ui.available_height() - 15.).max(130.))
                .auto_shrink([false, true])
                .show_rows(ui, 34., list.len(), |ui, range| {
                    for i in range {
                        let n = list[i];
                        let group = if cfg.nodes.primary.contains(n) {
                            1
                        } else if cfg.nodes.backup.contains(n) {
                            2
                        } else {
                            0
                        };
                        ui.push_id(n, |ui| {
                            ui.allocate_ui_with_layout(
                                vec2(ui.available_width(), 34.),
                                Layout::left_to_right(Align::Center),
                                |ui| {
                                    dot(
                                        ui,
                                        if group == 1 {
                                            c.ok
                                        } else if group == 2 {
                                            c.blue
                                        } else {
                                            c.border
                                        },
                                    );
                                    let w = (ui.available_width() - 288.).max(82.);
                                    ui.allocate_ui_with_layout(
                                        vec2(w, 30.),
                                        Layout::left_to_right(Align::Center),
                                        |ui| {
                                            ui.add(Label::new(n).truncate()).on_hover_text(n);
                                        },
                                    );
                                    if *n == found.current {
                                        tag(ui, c, "使用中", c.ok);
                                    }
                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        segment_bar(ui, c, |ui| {
                                            for (g, label) in
                                                [(1, "优先"), (2, "备用"), (0, "忽略")]
                                            {
                                                let can = g == 0
                                                    || group != 0
                                                    || cfg.names().count() < 16;
                                                if ui
                                                    .add_enabled_ui(can, |ui| {
                                                        segment(ui, c, label, g == group)
                                                    })
                                                    .inner
                                                    && g != group
                                                {
                                                    assign(cfg, n, g);
                                                }
                                            }
                                        });
                                    });
                                },
                            );
                        });
                    }
                });
        });
    }
    fn confirm(&mut self, ui: &mut Ui, c: Colors) {
        let cfg = &mut self.selection;
        vertical_scroll().show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.scope(|ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    title(ui, "监测名单");
                    if let Some(found) = &self.data {
                        let label = format!("{}  ·  {}", found.label, found.group);
                        ui.add(Label::new(RichText::new(&label).color(c.muted)).truncate())
                            .on_hover_text(label);
                    }
                });
                ui.add_space(7.);
                line(ui, c, "优先节点", &cfg.nodes.primary.join("、"));
                line(
                    ui,
                    c,
                    "备用节点",
                    &if cfg.nodes.backup.is_empty() {
                        "未设置".to_owned()
                    } else {
                        cfg.nodes.backup.join("、")
                    },
                );
                if self
                    .data
                    .as_ref()
                    .is_some_and(|d| !cfg.names().any(|n| *n == d.current))
                {
                    ui.colored_label(
                        c.warn,
                        "当前节点未在名单中，需在 Clash 选中名单中的节点后才会自动切换。",
                    );
                }
            });
            ui.add_space(14.);
            ui.scope(|ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    title(ui, "触发条件");
                    small(ui, c, cfg.strategy.mode.title());
                    if let Some(t) = &self.template
                        && ui.link("复制首个订阅的监测策略").clicked()
                    {
                        cfg.monitor = t.monitor.clone();
                        cfg.monitor.enabled = true;
                        cfg.strategy = t.strategy.clone();
                        cfg.strategy.trial_until = 0;
                        cfg.probe = t.probe.clone();
                    }
                });
                ui.add_space(8.);
                let m = &mut cfg.monitor;
                ui.horizontal(|ui| {
                    ui.colored_label(c.muted, "检测间隔");
                    ui.add_space((ui.available_width() - 194.).max(0.));
                    ui.add_sized(
                        [175., 32.],
                        DragValue::new(&mut m.interval)
                            .range(10..=3600)
                            .suffix(" 秒"),
                    );
                });
                ui.horizontal(|ui| {
                    ui.colored_label(c.muted, "延迟阈值");
                    ui.add_space((ui.available_width() - 194.).max(0.));
                    ui.add_sized(
                        [175., 32.],
                        DragValue::new(&mut m.max_latency)
                            .range(1..=m.timeout as u32)
                            .suffix(" ms"),
                    );
                });
                ui.horizontal(|ui| {
                    ui.colored_label(c.muted, "连续异常");
                    ui.add_space((ui.available_width() - 194.).max(0.));
                    ui.add_sized(
                        [175., 32.],
                        DragValue::new(&mut m.failure_threshold)
                            .range(1..=20)
                            .suffix(" 轮"),
                    );
                });
                ui.add_space(6.);
                guide(
                    ui,
                    c,
                    "仅在当前节点属于监测名单时自动切换。详细参数可在「策略」中调整。",
                );
            });
        });
    }
}
fn line(ui: &mut Ui, c: Colors, label: &str, value: &str) {
    ui.horizontal(|ui| {
        ui.set_min_height(26.);
        ui.colored_label(c.muted, label);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.add(
                Label::new(
                    RichText::new(value)
                        .color(if label == "当前使用" {
                            c.accent
                        } else {
                            c.text
                        })
                        .size(15.),
                )
                .wrap(),
            );
        });
    });
    ui.spacing_mut().item_spacing.y = 5.;
    rule(ui, c);
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn assign_nodes_and_recheck_membership() {
        let mut c = config::defaults();
        c.clash.profile = "fixture".into();
        c.monitor.enabled = true;
        let mut f = Discovery {
            controller: "示例内核".into(),
            profile: c.clash.profile.clone(),
            label: "测试订阅".into(),
            group: c.clash.group.clone(),
            groups: vec![],
            nodes: c.names().cloned().collect(),
            current: "美国 2".into(),
        };
        assert!(validate(&c, &f).is_ok());
        assign(&mut c, "美国 1", 2);
        assert!(!c.nodes.primary.contains(&"美国 1".into()));
        assert_eq!(c.nodes.backup.len(), 3);
        assign(&mut c, "美国 2", 0);
        assert!(validate(&c, &f).is_err());
        assign(&mut c, "美国 2", 1);
        f.profile = "different".into();
        assert!(validate(&c, &f).is_err());
        f.profile = c.clash.profile.clone();
        f.nodes.pop();
        assert!(validate(&c, &f).is_err());
    }
    #[test]
    fn wizard_commits_once_only_to_disabled_example() {
        let root =
            std::env::temp_dir().join(format!("watch-onboard-{}-{}", std::process::id(), now()));
        fs::create_dir(&root).unwrap();
        let home = Paths::for_app(&root);
        home.prepare().unwrap();
        let original = Config::load(&home.data).unwrap();
        let mut c = original.clone();
        c.clash.profile = "example_user".into();
        c.monitor.enabled = true;
        let f = Discovery {
            controller: "示例内核".into(),
            profile: c.clash.profile.clone(),
            label: "测试订阅".into(),
            group: c.clash.group.clone(),
            groups: vec![],
            nodes: c.names().cloned().collect(),
            current: "美国 1".into(),
        };
        commit(&home, &c, &f, &original).unwrap();
        assert!(commit(&home, &c, &f, &original).is_err());
        assert_eq!(Config::load(&home.data).unwrap(), c);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn second_subscription_selects_group_and_saves_without_overwriting_first() {
        let root = std::env::temp_dir().join(format!("watch-second-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let home = Paths::for_app(&root);
        home.prepare().unwrap();
        let first = config::EXAMPLE.replace("REPLACE_ME", "CaseId");
        fs::write(home.data.join("config.toml"), &first).unwrap();
        let ctx = Context::default();
        let mut w = Wizard::new(config::defaults(), true, &ctx);
        w.demo = false;
        let mut d = Discovery {
            controller: "示例内核".into(),
            profile: "caseid".into(),
            label: "第二份".into(),
            group: "🚀节点选择".into(),
            current: "A".into(),
            nodes: vec!["A".into(), "B".into()],
            groups: vec![clash::Selector {
                name: "地区".into(),
                current: "C".into(),
                nodes: vec!["C".into(), "D".into()],
            }],
        };
        w.init(d.clone());
        assert_eq!(w.selection.nodes.primary, ["A"]);
        d.select("地区").unwrap();
        w.init(d.clone());
        assert_eq!(w.selection.nodes.primary, ["C"]);
        assign(&mut w.selection, "D", 2);
        w.selection.monitor.interval = 90;
        let base = config::defaults();
        commit(&home, &w.selection, &d, &base).unwrap();
        assert!(commit(&home, &w.selection, &d, &base).is_err());
        assert_eq!(
            Config::for_profile(&home.data, "caseid").unwrap().unwrap(),
            w.selection
        );
        assert_eq!(
            fs::read_to_string(home.data.join("config.toml")).unwrap(),
            first
        );
        assert!(Config::for_profile(&home.data, "../bad").is_err());
        assert!(
            Config::for_profile(&home.data, "missing")
                .unwrap()
                .is_none()
        );
        fs::remove_dir_all(root).unwrap();
    }
}
