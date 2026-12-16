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
        for _ in 0..3 {
            self.frame(vec![]);
        }
        let list = self.frame(vec![]);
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
fn timed_lock_menu_submits_only_one_request() {
    let mut h = Harness::new(vec2(930., 630.));
    h.click("定时锁定");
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
    h.click("开始七天对照");
    assert!(h.app.draft.strategy.trial_until > now() + 604700);
    assert_eq!(h.app.cfg.strategy.trial_until, 0);
    h.click("停止对照");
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
        h.click("关闭");
        assert!(h.app.node_detail.is_none());
        h.click("分析");
        assert_eq!(h.app.page, 2);
        h.click("美国 3");
        assert_eq!(h.app.hidden.len(), 3);
        h.click("全部对比");
        assert!(h.app.hidden.is_empty());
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
        h.click("撤销编辑");
        assert_eq!(h.app.cfg, h.app.draft);
        h.click("设置");
        assert_eq!(h.app.page, 5);
        h.app.capture = true;
        h.click("深色主题");
        assert!(h.app.dark);
        h.click("浅色主题");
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
    h.click("确认");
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
    h.click("确认");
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
