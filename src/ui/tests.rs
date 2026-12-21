use super::*;
use std::sync::mpsc;

struct Harness {
    app: App,
    ctx: Context,
    cmds: Receiver<Cmd>,
    size: Vec2,
}
impl Harness {
    fn new(size: Vec2) -> Self {
        let ctx = Context::default();
        let mut app = App::new(
            &ctx,
            Paths::for_app(
                &std::env::temp_dir().join(format!("watch-ui-test-{}", std::process::id())),
            ),
            false,
            true,
        );
        app.cfg.monitor.enabled = true;
        app.cfg.clash.profile = "test_profile".into();
        app.draft = app.cfg.clone();
        app.preview = false;
        app.connected = true;
        let (tx, cmds) = mpsc::channel();
        app.tx = tx;
        app.state.current = "美国 2".into();
        app.state.available = app.cfg.names().cloned().collect();
        app.state.all = app.state.available.clone();
        let mut r = Record::new(&app.cfg, "自动切换", "连续两轮超限");
        r.before = "美国 1".into();
        r.current = app.state.current.clone();
        r.at -= 3;
        for n in app.cfg.names() {
            r.values
                .insert(n.clone(), if *n == r.before { 805 } else { 233 });
        }
        app.history = Arc::new(vec![r.clone()]);
        app.state.last = Some(r.clone());
        app.events = Arc::new(vec![r]);
        Self {
            app,
            ctx,
            cmds,
            size,
        }
    }
    fn frame(&mut self, events: Vec<Event>) -> Vec<(String, Pos2)> {
        let out = self.ctx.run(
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, self.size)),
                events,
                ..Default::default()
            },
            |ctx| self.app.draw(ctx),
        );
        out.shapes
            .into_iter()
            .filter_map(|e| {
                if let Shape::Text(v) = e.shape {
                    let p = v.pos + v.galley.size() * 0.5;
                    if e.clip_rect.contains(p) {
                        return Some((v.galley.job.text.clone(), p));
                    };
                }
                None
            })
            .collect()
    }
    fn click(&mut self, label: &str) {
        self.click_match(label, false);
    }
    fn click_last(&mut self, label: &str) {
        self.click_match(label, true);
    }
    fn click_match(&mut self, label: &str, last: bool) {
        for _ in 0..3 {
            self.frame(vec![]);
        }
        let mut list = self.frame(vec![]);
        if last {
            list.reverse();
        }
        let pos = list
            .iter()
            .find(|(s, _)| s == label)
            .unwrap_or_else(|| panic!("missing {label}: {list:?}"))
            .1;
        self.frame(vec![Event::PointerMoved(pos)]);
        for pressed in [true, false] {
            self.frame(vec![
                Event::PointerMoved(pos),
                Event::PointerButton {
                    pos,
                    button: PointerButton::Primary,
                    pressed,
                    modifiers: Modifiers::default(),
                },
            ]);
        }
        self.frame(vec![Event::PointerGone]);
    }
    fn no_command(&self) {
        assert!(!self.cmds.try_iter().any(|m| matches!(m, Cmd::Call(_))));
    }
}
#[test]
fn split_overview_fits_actions_and_last_switch_without_scrolling() {
    for (size, compare) in [vec2(930., 630.), vec2(1120., 682.), vec2(1250., 830.)]
        .into_iter()
        .flat_map(|s| [(s, false), (s, true)])
    {
        let mut h = Harness::new(size);
        h.app.compare = compare;
        h.app.cfg.strategy.trial_until = now() + 86400;
        h.app.draft = h.app.cfg.clone();
        for _ in 0..4 {
            h.frame(vec![]);
        }
        let positions = |labels: &[(String, Pos2)], label: &str| {
            labels
                .iter()
                .find(|(s, _)| s == label)
                .unwrap_or_else(|| panic!("{size:?}: missing {label}"))
                .1
        };
        let labels = h.frame(vec![]);
        let action = positions(&labels, "立即测速");
        let mut prev = 0.;
        for label in ["暂停监测", "锁定 美国 2", "定时", "立即测速"] {
            let p = positions(&labels, label);
            assert!(
                (p.y - action.y).abs() < 1. && p.x > prev && p.x < size.x,
                "{size:?}: {label} {p:?}"
            );
            prev = p.x;
        }
        let last = positions(&labels, "连续两轮超限");
        assert!(last.y < size.y - 14. && last.y > positions(&labels, "查看七天对照").y);
        h.frame(vec![
            Event::PointerMoved(pos2(size.x - 60., 200.)),
            Event::MouseWheel {
                unit: MouseWheelUnit::Point,
                delta: vec2(0., -120.),
                modifiers: Modifiers::default(),
            },
        ]);
        for _ in 0..5 {
            h.frame(vec![]);
        }
        let after = positions(&h.frame(vec![]), "立即测速");
        assert!(
            (after.y - action.y).abs() < 0.5,
            "{size:?}: {action:?} -> {after:?}"
        );
    }
}

#[test]
fn timed_lock_menu_submits_only_one_request() {
    let mut h = Harness::new(vec2(930., 630.));
    h.click("定时");
    h.click("锁定 30 分钟");
    assert!(
        h.cmds
            .try_iter()
            .any(|m| matches!(m, Cmd::Call(Request::LockFor(30))))
    );
    h.no_command();
}
#[test]
fn guard_and_week_are_drafts_until_saved() {
    let mut h = Harness::new(vec2(930., 630.));
    h.click("策略");
    h.click("高级参数");
    assert_eq!(h.app.report, Report::Advanced);
    h.click("返回策略");
    h.click("七天对照");
    assert_eq!(h.app.report, Report::Week);
    h.click("开始七天对照");
    assert!(h.app.draft.strategy.trial_until > now() + 604700);
    assert_eq!(h.app.cfg.strategy.trial_until, 0);
    h.click("停止对照");
    h.click("返回策略");
    h.click("稳定优先");
    h.click("连接保护");
    assert!(h.app.draft.guard() && !h.app.cfg.guard());
    assert_eq!(h.app.draft.strategy.trial_until, 0);
    h.no_command();
}
#[test]
fn all_pages_in_narrow_and_normal_windows() {
    for size in [vec2(930., 630.), vec2(1250., 830.)] {
        let mut h = Harness::new(size);
        h.click("美国 1");
        assert_eq!(h.app.observed(), "美国 1");
        assert_eq!(h.app.state.current, "美国 2");
        h.click("跟随当前");
        assert_eq!(h.app.observed(), "美国 2");
        h.click("对比");
        assert!(h.app.compare);
        h.click("单线");
        h.click("节点");
        assert_eq!(h.app.page, 1);
        h.click("详情");
        assert!(h.app.node_detail.is_some());
        h.click("×");
        assert!(h.app.node_detail.is_none());
        h.click("分析");
        assert_eq!(h.app.page, 2);
        // The legend toggles a series. The health table below it solos a node.
        assert!(h.app.hidden.is_empty());
        h.click("美国 3");
        assert!(h.app.hidden.contains("美国 3"));
        assert_eq!(h.app.hidden.len(), 1);
        h.click("全部对比");
        if size.y > 800. {
            h.click_last("美国 3");
            assert_eq!(h.app.hidden.len(), 3);
            assert!(!h.app.hidden.contains("美国 3"));
            h.click("全部对比");
        }
        h.click("15 分钟");
        assert_eq!(h.app.range, 0);
        h.click("记录");
        assert_eq!(h.app.page, 3);
        h.click("未覆盖");
        assert!(h.app.selected.is_some());
        h.click("关闭");
        h.click("策略");
        h.click("稳定优先");
        h.click("最低延迟");
        assert_eq!(h.app.draft.strategy.mode, Mode::Fastest);
        assert_eq!(h.app.cfg.strategy.mode, Mode::Stable);
        h.click("运行对照");
        assert!(h.app.sim.is_some());
        assert_eq!(h.app.report, Report::Simulation);
        h.click("返回编辑");
        assert_eq!(h.app.report, Report::Main);
        assert_eq!(h.app.draft.strategy.mode, Mode::Fastest);
        h.click("撤销编辑");
        assert_eq!(h.app.cfg, h.app.draft);
        h.click("设置");
        assert_eq!(h.app.page, 5);
        h.app.capture = true;
        h.click("暗夜");
        assert!(h.app.dark);
        h.click("雾蓝");
        assert!(!h.app.dark);
        h.click("总览");
        assert_eq!(h.app.page, 0);
        h.no_command();
    }
}
#[test]
fn controls_emit_only_the_requested_action() {
    let mut h = Harness::new(vec2(930., 630.));
    h.click("立即测速");
    assert!(matches!(h.cmds.try_recv(), Ok(Cmd::Call(Request::Measure))));
    h.no_command();
    h.app.busy = false;
    h.click("锁定 美国 2");
    assert!(matches!(
        h.cmds.try_recv(),
        Ok(Cmd::Call(Request::Lock(true)))
    ));
    h.no_command();
    h.app.busy = false;
    h.click("暂停监测");
    assert!(matches!(
        h.cmds.try_recv(),
        Ok(Cmd::Call(Request::Pause(true)))
    ));
    h.no_command();
    h.app.busy = false;
    h.click("节点");
    h.click("切换");
    h.no_command();
    h.click("×");
    assert!(h.app.confirm.is_none());
    h.no_command();
    h.click("切换");
    h.click("确认切换");
    assert!(
        matches!(h.cmds.try_recv(),Ok(Cmd::Call(Request::Switch{from,to})) if from=="美国 2" && to=="美国 1")
    );
    h.no_command();
}
#[test]
fn switching_and_saving_require_confirmation() {
    let mut h = Harness::new(vec2(1250., 830.));
    h.click("节点");
    h.click("切换");
    assert!(matches!(h.app.confirm, Some(Request::Switch { .. })));
    h.no_command();
    h.click("取消");
    h.no_command();
    h.click("策略");
    h.click("稳定优先");
    h.click("综合评分");
    h.click("保存并应用");
    assert!(matches!(h.app.confirm, Some(Request::Save { .. })));
    h.no_command();
    h.click("确认应用");
    assert!(matches!(
        h.cmds.try_recv(),
        Ok(Cmd::Call(Request::Save { .. }))
    ));
    h.no_command();
}
#[test]
fn browsing_never_edits_live_order_or_switches_nodes() {
    let mut h = Harness::new(vec2(1250., 830.));
    let before = h.app.cfg.clone();
    h.click("优先节点   2");
    assert!(h.app.folded[0]);
    h.click("优先节点   2");
    assert!(!h.app.folded[0]);
    h.click("节点");
    h.click("名单顺序");
    h.click("延迟优先");
    assert_eq!(h.app.node_sort, 1);
    h.click("异常");
    assert_eq!(h.app.node_filter, 1);
    h.app.node_query = "美国 2".into();
    h.frame(vec![]);
    assert!(
        h.frame(vec![])
            .iter()
            .any(|(s, _)| s == "该组没有匹配的节点")
    );
    h.click("清除");
    assert_eq!((h.app.node_sort, h.app.node_filter), (0, 0));
    assert!(h.app.node_query.is_empty());
    assert_eq!(h.app.cfg, before);
    assert_eq!(h.app.draft, before);
    h.no_command();
}
#[test]
fn invalid_draft_is_blocked_and_revert_works_offline() {
    let mut h = Harness::new(vec2(930., 630.));
    h.click("策略");
    h.app.draft.monitor.max_latency = h.app.draft.monitor.timeout as u32 + 1;
    h.click("保存并应用");
    assert!(h.app.confirm.is_none());
    h.app.connected = false;
    h.click("撤销编辑");
    assert_eq!(h.app.cfg, h.app.draft);
    h.no_command();
}
#[test]
fn missing_or_timed_out_probes_have_no_latency_delta() {
    let h = Harness::new(vec2(980., 680.));
    let mut r = h.app.events[0].clone();
    assert_eq!(dashboard::delta(&r), Some(572));
    r.values.insert(r.before.clone(), 0);
    assert_eq!(dashboard::delta(&r), None);
    r.values.remove(&r.before);
    assert_eq!(dashboard::delta(&r), None);
    r.values.insert(r.before.clone(), 120);
    assert_eq!(dashboard::delta(&r), Some(-113));
    r.kind = "切换未确认".into();
    assert_eq!(dashboard::delta(&r), None);
}
#[test]
fn closing_a_dirty_window_preserves_draft_until_confirmed() {
    let mut h = Harness::new(vec2(930., 630.));
    h.click("策略");
    h.click("稳定优先");
    h.click("最低延迟");
    let mut input = RawInput::default();
    input
        .viewports
        .get_mut(&ViewportId::ROOT)
        .unwrap()
        .events
        .push(ViewportEvent::Close);
    let out = h.ctx.run(input, |ctx| h.app.draw(ctx));
    assert!(
        out.viewport_output[&ViewportId::ROOT]
            .commands
            .contains(&ViewportCommand::CancelClose)
    );
    h.click("继续编辑");
    assert_eq!(h.app.draft.strategy.mode, Mode::Fastest);
    h.app.close_draft = true;
    h.click("放弃并关闭");
    assert_eq!(h.app.cfg, h.app.draft);
    h.no_command();
}

#[test]
fn tray_exit_closes_client_even_with_unsaved_draft() {
    let mut h = Harness::new(vec2(930., 630.));
    h.click("策略");
    h.click("稳定优先");
    h.click("最低延迟");
    assert_ne!(h.app.cfg, h.app.draft);
    titlebar::set_exiting(true);
    let mut input = RawInput::default();
    input
        .viewports
        .get_mut(&ViewportId::ROOT)
        .unwrap()
        .events
        .push(ViewportEvent::Close);
    let out = h.ctx.run(input, |ctx| h.app.draw(ctx));
    titlebar::set_exiting(false);
    let cmds = &out.viewport_output[&ViewportId::ROOT].commands;
    assert!(cmds.contains(&ViewportCommand::Close));
    assert!(!cmds.contains(&ViewportCommand::CancelClose));
}

#[test]
fn inspecting_a_different_node_preserves_lock_target_until_ack() {
    let mut h = Harness::new(vec2(930., 630.));
    h.click("美国 1");
    h.click("锁定 美国 2");
    assert!(h.app.locking && !h.app.state.locked);
    assert!(matches!(
        h.cmds.try_recv(),
        Ok(Cmd::Call(Request::Lock(true)))
    ));
    assert!(h.frame(vec![]).iter().any(|(x, _)| x == "正在锁定…"));
}

#[test]
fn motion_tracks_events_and_respects_static_mode() {
    let ctx = eframe::egui::Context::default();
    let frame = |time: f64, level: u8, key: usize| {
        let mut value = 0.;
        let _ = ctx.run(
            eframe::egui::RawInput {
                time: Some(time),
                ..Default::default()
            },
            |ctx| {
                ctx.data_mut(|d| d.insert_temp(eframe::egui::Id::new("motion-level"), level));
                value = super::style::reveal(ctx, "test", key, 0.4);
            },
        );
        value
    };
    assert_eq!(frame(0., 2, 1), 0.);
    assert!((0.5..1.).contains(&frame(0.2, 2, 1)));
    assert_eq!(frame(0.3, 2, 2), 0.);
    assert_eq!(frame(0.8, 2, 2), 1.);
    assert_eq!(frame(0.9, 0, 3), 1.);
    assert_eq!(frame(1., 1, 4), 0.);
    assert_eq!(frame(1.17, 1, 4), 1.);
}

#[test]
fn appearance_choices_are_independent() {
    let mut h = Harness::new(vec2(1120., 682.));
    h.app.capture = true;
    h.click("设置");
    h.click("暗夜");
    h.click("等宽数字");
    h.click("经典卡片");
    assert_eq!(h.app.theme_id, 2);
    assert_eq!(h.app.tray_options.digits, 2);
    assert_eq!(h.app.tray_options.layout, 1);
    h.click("暖白");
    assert_eq!(h.app.theme_id, 3);
    assert_eq!(h.app.tray_options.theme, 0);
    h.click("双栏");
    h.click("总览");
    assert_eq!(h.app.tray_options.layout, 0);
    h.no_command();
}

#[test]
fn report_navigation_preserves_filters_and_does_not_switch_nodes() {
    for size in [vec2(930., 630.), vec2(1120., 682.)] {
        let mut h = Harness::new(size);
        h.click("分析");
        h.click("6 小时");
        h.click("稳定性排名");
        assert!(h.app.report == Report::Ranking);
        h.click("返回分析");
        h.click("采样覆盖与快速复核  ›");
        assert!(h.app.report == Report::Samples);
        h.click("返回分析");
        assert_eq!(h.app.range, 2);
        h.click("记录");
        h.click("自动");
        h.click("切后收益");
        assert!(h.app.report == Report::Outcomes);
        h.click("返回切换记录");
        assert_eq!(h.app.filter, 1);
        h.click("节点");
        h.click("详情");
        h.click("24 小时");
        assert_eq!(h.app.range, 3);
        h.click("×");
        assert!(h.app.node_detail.is_none());
        assert_eq!(h.app.state.current, "美国 2");
        h.no_command();
    }
}

#[test]
fn setting_switches_do_not_issue_monitor_commands() {
    for size in [vec2(930., 630.), vec2(1120., 682.)] {
        let mut h = Harness::new(size);
        h.app.capture = true;
        h.click("设置");
        h.click("托盘与 Mini");
        let original = h.app.tray_options.clone();
        h.click("检测倒计时");
        assert_ne!(h.app.tray_options.countdown, original.countdown);
        h.click("节点趋势图");
        assert_ne!(h.app.tray_options.trends, original.trends);
        h.click("通知");
        h.click("提示声音");
        assert_ne!(h.app.tray_options.sound, original.sound);
        h.no_command();
    }
}

#[test]
fn week_status_opens_directly_from_dashboard() {
    let mut h = Harness::new(vec2(1120., 682.));
    h.app.cfg.strategy.trial_until = now() + 86400;
    h.app.draft = h.app.cfg.clone();
    h.click("查看七天对照");
    assert_eq!(h.app.report, Report::Week);
    assert_eq!(h.app.page, 4);
    h.no_command();
}

#[test]
fn switching_profiles_clears_old_history_draft_and_confirmation() {
    let mut h = Harness::new(vec2(930., 630.));
    let (tx, rx) = mpsc::channel();
    h.app.rx = rx;
    h.app.draft.monitor.interval = 300;
    h.app.confirm = Some(Request::Switch {
        from: "美国 2".into(),
        to: "美国 1".into(),
    });
    h.app.node_detail = Some("美国 1".into());
    h.app.focus = Some("美国 2".into());
    let mut other = h.app.cfg.clone();
    other.clash.profile = "second".into();
    other.clash.group = "🚀节点选择".into();
    let state = Snapshot {
        profile: other.clash.profile.clone(),
        ..Default::default()
    };
    tx.send(Update::Status(
        Box::new(state),
        Some(Box::new(other.clone())),
    ))
    .unwrap();
    h.app.poll();
    assert!(h.app.history.is_empty() && h.app.events.is_empty());
    assert!(h.app.confirm.is_none() && h.app.focus.is_none() && h.app.node_detail.is_none());
    assert_eq!(h.app.draft, other);
    h.no_command();
    h.app.submit(Request::Measure);
    assert!(
        matches!(h.cmds.try_recv(),Ok(Cmd::Call(Request::Scoped{target,..})) if target==other.clash)
    );
}

#[test]
fn dirty_dots_track_each_section_independently() {
    let mut h = Harness::new(vec2(1120., 682.));
    assert!(!h.app.page_dirty(1) && !h.app.page_dirty(4) && !h.app.page_dirty(5));
    h.app.draft.strategy.mode = Mode::Fastest;
    assert!(!h.app.page_dirty(1) && h.app.page_dirty(4) && !h.app.page_dirty(5));
    h.app.draft = h.app.cfg.clone();
    h.app.draft.nodes.backup.reverse();
    assert!(h.app.page_dirty(1) && !h.app.page_dirty(4) && !h.app.page_dirty(5));
    h.app.draft = h.app.cfg.clone();
    h.app.draft.strategy.retention = 14;
    assert!(!h.app.page_dirty(1) && !h.app.page_dirty(4) && h.app.page_dirty(5));
}

#[test]
fn ivory_primary_action_matches_accent_and_shortcuts_route_cleanly() {
    for theme in 1..=3 {
        let c = Colors::get(theme);
        assert_eq!(c.action(), c.accent);
    }
    let mut h = Harness::new(vec2(1120., 682.));
    let key = |k: Key, ctrl: bool| {
        vec![Event::Key {
            key: k,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers {
                ctrl,
                command: ctrl,
                ..Default::default()
            },
        }]
    };
    h.frame(key(Key::Num3, true));
    assert_eq!(h.app.page, 2);
    h.frame(key(Key::F5, false));
    assert!(matches!(h.cmds.try_recv(), Ok(Cmd::Call(Request::Measure))));
    h.app.busy = false;
    h.frame(key(Key::L, true));
    assert!(matches!(
        h.cmds.try_recv(),
        Ok(Cmd::Call(Request::Lock(true)))
    ));
    h.app.busy = false;
    h.app.draft.strategy.mode = Mode::Fastest;
    h.frame(key(Key::S, true));
    assert!(matches!(h.app.confirm, Some(Request::Save { .. })));
    // Shortcuts must pause while a confirmation modal is open.
    h.frame(key(Key::Num1, true));
    assert_eq!(h.app.page, 2);
}
