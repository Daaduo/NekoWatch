use super::*;
use crate::{config::defaults, policy::Action::*};
fn sample(c: &Config, v: [u32; 4]) -> Samples {
    c.names().cloned().zip(v).collect()
}
fn run(p: &mut Policy, c: &Config, t: u64, i: usize, v: [u32; 4], rapid: bool) -> Action {
    p.evaluate(
        c,
        c.names().nth(i).unwrap(),
        &sample(c, v),
        Duration::from_secs(t),
        rapid,
    )
}
#[test]
fn rapid_slow_response_does_not_turn_a_spike_into_a_failure() {
    let c = defaults().protection();
    let mut p = Policy::default();
    assert_eq!(run(&mut p, &c, 0, 0, [0, 222, 95, 88], false), Wait(1));
    assert_eq!(run(&mut p, &c, 8, 0, [530, 222, 95, 88], true), Wait(1));
    assert_eq!((p.failed, p.bad), (0, 1));
    assert_eq!(run(&mut p, &c, 68, 0, [250, 222, 95, 88], false), Keep);
    assert_eq!((p.failed, p.bad), (0, 0));
    for i in 1..=2 {
        assert_eq!(
            run(&mut p, &c, 68 + i * 60, 0, [520, 220, 91, 80], false),
            Wait(i as u32)
        );
    }
    assert_eq!(
        run(&mut p, &c, 248, 0, [0, 220, 91, 80], false),
        Switch(c.nodes.primary[1].clone())
    );
}
#[test]
fn cool_down_blocks_congestion_but_not_proven_outage() {
    let c = defaults().protection();
    let mut p = Policy::default();
    assert_eq!(run(&mut p, &c, 0, 0, [0, 190, 90, 80], false), Wait(1));
    assert_eq!(
        run(&mut p, &c, 8, 0, [0, 190, 90, 80], true),
        Switch(c.nodes.primary[1].clone())
    );
    for t in [13, 73, 133] {
        let action = run(&mut p, &c, t, 1, [211, 701, 81, 93], t == 13);
        assert!(!matches!(action, Switch(_)));
    }
    assert!(p.reason.contains("冷却"));
    assert_eq!(run(&mut p, &c, 193, 1, [201, 0, 95, 90], false), Keep);
    assert_eq!(
        run(&mut p, &c, 201, 1, [201, 0, 95, 90], true),
        Switch(c.nodes.primary[0].clone())
    );
    assert_eq!(run(&mut p, &c, 206, 0, [333, 220, 90, 85], true), Keep);
    assert_eq!(p.limit, 4);
}
#[test]
fn return_to_previous_waits_one_more_round_and_respects_missing_peers() {
    let mut c = defaults().protection();
    c.strategy.cooldown = 0;
    let mut p = Policy::default();
    run(&mut p, &c, 0, 0, [0, 201, 88, 99], false);
    run(&mut p, &c, 8, 0, [0, 201, 88, 99], true);
    for i in 1..=3 {
        assert_eq!(
            run(&mut p, &c, 8 + i * 60, 1, [211, 600, 80, 94], false),
            Wait(i as u32)
        );
    }
    assert_eq!(p.limit, 4);
    assert_eq!(
        run(&mut p, &c, 248, 1, [211, 600, 80, 94], false),
        Switch(c.nodes.primary[0].clone())
    );
    let one = Samples::from([(c.nodes.primary[0].clone(), 0)]);
    for t in [300, 308] {
        p.assess(&c, &c.nodes.primary[0], &one, Duration::from_secs(t));
    }
    assert_eq!(
        p.assess(&c, &c.nodes.primary[0], &one, Duration::from_secs(310)),
        NoCandidate
    );
    assert_eq!(run(&mut p, &c, 520, 0, [0, 211, 88, 77], false), Wait(1));
}
#[test]
fn score_favors_consistency_and_excludes_ineligible_nodes() {
    let c = defaults().protection();
    let mut p = Policy::default();
    for i in 0..9 {
        run(&mut p, &c, i * 60, 2, [0, 220, 150, 50], false);
    }
    let v = [180, 220, 590, 50];
    run(&mut p, &c, 540, 2, v, false);
    let q = p.ratings(&c);
    assert!(q[&c.nodes.primary[1]] > q[&c.nodes.primary[0]]);
    assert_eq!(
        suggest(&c, &c.nodes.backup[0], &sample(&c, v), &q),
        Some(c.nodes.primary[1].clone())
    );
    assert_eq!(
        suggest(&c, &c.nodes.backup[0], &sample(&c, [0, 501, 550, 95]), &q),
        Some(c.nodes.backup[1].clone())
    );
    assert_eq!(rating(&VecDeque::from([0; 10]), 500), 0);
}
#[test]
fn trial_follows_its_own_path_and_stops_at_expiry() {
    let mut c = defaults();
    c.strategy.trial_until = 360;
    let a = c.nodes.primary[0].clone();
    let b = c.nodes.primary[1].clone();
    let mut trial = Trial::default();
    let mut stats = Comparison::default();
    for t in 1..=6 {
        let mut r = Record::new(&c, if t == 2 { "自动切换" } else { "测速" }, "");
        r.at = t * 60;
        r.before = if t <= 2 { a.clone() } else { b.clone() };
        r.current = if t < 2 { a.clone() } else { b.clone() };
        r.values = sample(&c, [if t <= 3 { 580 } else { 0 }, 220, 88, 95]);
        let old = r.current.clone();
        trial.observe(&c, &mut r);
        assert_eq!(old, r.current);
        if t == 3 {
            assert_eq!((&r.trial_node, &r.trial_to), (&a, &b));
        }
        if t == 6 {
            assert!(r.trial_node.is_empty());
        }
        stats.observe(&r);
    }
    assert_eq!(
        (stats.n, stats.real_changes, stats.proposed_changes),
        (5, 1, 1)
    );
    assert_eq!((stats.real_bad, stats.proposed_bad), (2, 3));
    assert_eq!(stats.real.follow, [[1, 1], [1, 1]]);
    assert_eq!(stats.proposed.follow, [[1, 1], [0, 0]]);
    assert_eq!(stats.seconds, 240);
}
#[test]
fn interruption_breaks_stats_and_simulated_streak() {
    let mut c = defaults();
    c.strategy.trial_until = 2000;
    let mut trial = Trial::default();
    let mut stats = Comparison::default();
    let mut r = Record::new(&c, "测速", "");
    r.before = c.nodes.primary[0].clone();
    r.current = r.before.clone();
    for (t, v) in [
        (50, [0, 230, 91, 80]),
        (110, [0; 4]),
        (170, [0, 230, 91, 80]),
        (600, [0, 230, 91, 80]),
    ] {
        r.at = t;
        r.values = sample(&c, v);
        trial.observe(&c, &mut r);
        assert!(r.trial_to.is_empty());
        stats.observe(&r);
    }
    assert_eq!(stats.real.worst_failure_secs, 120);
    let b = c.nodes.primary[1].clone();
    r.kind = "自动切换".into();
    r.current = b;
    r.at = 660;
    stats.observe(&r);
    std::mem::swap(&mut r.current, &mut r.before);
    r.at = 720;
    stats.observe(&r);
    assert_eq!(stats.real.reversals, 1);
    assert_eq!(stats.proposed.reversals, 0);
}

#[test]
fn anchored_coverage_does_not_fill_sleep_or_the_final_sample() {
    let c = defaults();
    let a = &c.nodes.primary[0];
    let rows = [
        (10, "测速", "", 210),
        (12, "手动测速", "", 650),
        (18, "测速", "失败复核", 0),
        (78, "测速", "", 224),
        (920, "测速", "", 219),
    ]
    .map(|(at, kind, check, v)| {
        let mut r = Record::new(&c, kind, "");
        r.at = at;
        r.before = a.clone();
        r.current = a.clone();
        r.values = sample(&c, [v, 270, 201, 408]);
        r.check = check.into();
        r
    });
    let s = crate::display::stats(&rows, a);
    assert_eq!(
        (s.active, s.count, s.rechecks, s.manual, s.gaps, s.good),
        (68, 3, 1, 1, 1, 3)
    );
    assert_eq!(crate::display::stats(&rows[..1], a).active, 0);
    assert!(in_return_window(100, 699));
    assert!(!in_return_window(100, 700));
    assert!(!in_return_window(100, 99));
}
#[test]
fn pairs_distinguish_missing_failure_and_latency() {
    let c = defaults();
    let mut p = Paired::default();
    let mut r = Record::new(&c, "测速", "");
    let a = &c.nodes.primary[0];
    let b = &c.nodes.primary[1];
    for (x, y) in [(0, 220), (230, 0), (500, 400), (200, 240)] {
        r.values = sample(&c, [x, y, 45, 73]);
        p.add(&r, a, b);
    }
    r.values.remove(a);
    p.add(&r, a, b);
    assert_eq!(
        (p.count, p.only_new, p.only_old, p.old_failed, p.new_failed),
        (4, 1, 1, 1, 1)
    );
    assert_eq!(p.median_gain, Some(30.));
    r.before = b.clone();
    r.values = sample(&c, [501, 0, 500, 230]);
    assert_eq!(r.shared_bad(), 2);
}
