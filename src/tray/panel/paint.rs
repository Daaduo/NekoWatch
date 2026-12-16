use super::*;
use chart::spark;
use glyph::{Symbol as G, icon};
use model::{Tone, compact, details};

use clash_node_watch::display::Palette;
trait PaintColors {
    fn value(self, ms: Option<u32>, limit: u32) -> u32;
    fn health(self, h: Health) -> u32;
    fn tone(self, t: Tone) -> u32;
}
impl PaintColors for Palette {
    fn value(self, ms: Option<u32>, limit: u32) -> u32 {
        match ms {
            Some(0) => self.bad,
            Some(v) if v > limit => self.warn,
            None => self.muted,
            _ => self.fg,
        }
    }
    fn health(self, h: Health) -> u32 {
        match h {
            Health::Good => self.good,
            Health::Fault => self.bad,
            Health::Attention => self.warn,
            Health::Locked => self.accent,
            _ => self.muted,
        }
    }
    fn tone(self, t: Tone) -> u32 {
        match t {
            Tone::Neutral => self.muted,
            Tone::Attention => self.warn,
            Tone::Fault => self.bad,
        }
    }
}

fn mix(a: u32, b: u32, t: f32) -> u32 {
    let ch = |shift: u32| {
        ((((a >> shift) & 255) as f32 * (1. - t) + ((b >> shift) & 255) as f32 * t).round() as u32)
            << shift
    };
    ch(16) | ch(8) | ch(0)
}
fn chart_height(height: f32) -> f32 {
    (height - 300.).clamp(135., 271.)
}
pub(super) fn plot_bounds(height: f32) -> BoxF {
    [60., 224., 296., chart_height(height) - 121.]
}
struct Sheet<'a> {
    cursor: Option<i32>,
    c: &'a mut Canvas,
    areas: &'a mut Vec<(BoxF, Action)>,
    hover: Option<&'a Action>,
    a: Palette,
    height: f32,
    keyboard: bool,
    busy: bool,
}
impl Sheet<'_> {
    fn hit(&mut self, r: BoxF, action: Action) -> bool {
        let active = self.hover == Some(&action);
        self.areas.push((r, action));
        active
    }
    fn focus(&self, r: BoxF, active: bool) {
        if active && self.keyboard {
            self.c.outline(r, 8., 1.6, self.a.accent);
        }
    }
    fn key(&mut self, r: BoxF, action: Action, sym: G, label: &str, primary: bool, disabled: bool) {
        let a = self.a;
        let on = !disabled && self.hit(r, action.clone());
        let lit = matches!(action, Action::Lock(false) | Action::Pause(false));
        let col = if disabled {
            a.muted
        } else if primary {
            a.on
        } else if lit || on {
            a.accent
        } else {
            a.fg
        };
        let bg = if primary {
            if on {
                mix(a.accent, a.fg, 0.13)
            } else {
                a.accent
            }
        } else if lit || on {
            a.tint
        } else {
            a.soft
        };
        self.c.fill(r, 5., if !primary && !on { a.bg } else { bg });
        if !primary {
            self.c.outline(r, 5., 1., a.edge);
        }
        self.focus(r, on);
        let mid = r[0] + r[2] / 2.;
        let y = r[1] + r[3] / 2.;
        let offset = if label.is_empty() {
            0.
        } else {
            label.chars().count() as f32 * 6.6 + 4.
        };
        icon(self.c, mid - offset, y, sym, col);
        self.c.text(
            [r[0] + 21., r[1], r[2] - 21., r[3]],
            label,
            13,
            primary,
            CENTER,
            col,
        );
    }
    fn header(&mut self, h: Health, mode: &Mode, pinned: bool) {
        let a = self.a;
        if *mode == Mode::List {
            self.c.logo([14., 9., 30., 30.]);
            self.c
                .text([51., 5., 145., 38.], "NekoWatch", 16, true, LEFT, a.fg);
        } else {
            let back = self.hit([9., 6., 37., 36.], Action::Cancel);
            if back {
                self.c.fill([11., 9., 32., 31.], 8., a.soft);
            }
            icon(
                self.c,
                27.,
                24.,
                G::Back,
                if back { a.accent } else { a.fg },
            );
            let title = match mode {
                Mode::Tools => "更多工具",
                Mode::Locks => "锁定节点",
                Mode::Detail { from, to } if from == to => "节点详情",
                Mode::Detail { .. } => "切换节点",
                Mode::Quit => "退出监测",
                Mode::List => "NekoWatch",
            };
            self.c
                .text([49., 5., 139., 38.], title, 16, true, LEFT, a.fg);
        }
        let is_pin = self.hit([306., 6., 36., 36.], Action::Pin);
        let show_pin = if is_pin {
            Some(if pinned {
                "取消固定"
            } else {
                "固定窗口"
            })
        } else {
            None
        };
        let hue = if show_pin.is_some() {
            a.accent
        } else {
            a.health(h)
        };
        self.c.circle(224., 24.5, 3.2, hue);
        self.c.text(
            [232., 10., 61., 29.],
            show_pin.unwrap_or(h.label()),
            12,
            true,
            CENTER,
            hue,
        );
        if is_pin || pinned {
            self.c.fill(
                [308., 9., 32., 30.],
                7.,
                if pinned { a.tint } else { a.soft },
            );
        }
        icon(
            self.c,
            324.,
            24.,
            G::Pin,
            if is_pin || pinned { a.accent } else { a.muted },
        );
        let close = self.hit([346., 5., 37., 38.], Action::Close);
        if close {
            self.c
                .fill([349., 9., 31., 30.], 7., mix(a.bg, a.bad, 0.15));
        }
        icon(
            self.c,
            364.,
            24.,
            G::Close,
            if close { a.bad } else { a.muted },
        );
    }
    fn hero(&mut self, s: &DisplayState, p: &Preferences, message: Option<&(String, bool, i64)>) {
        let v = &s.snapshot;
        let n = &v.current;
        let a = self.a;
        let limit = s.config.as_ref().map_or(500, |cfg| cfg.monitor.max_latency);
        let name = if n.is_empty() { "等待节点" } else { n };
        let active = self.hit([14., 51., 364., 79.], Action::Detail);
        self.focus([14., 51., 364., 79.], active);
        self.c.text(
            [21., 49., 218., 28.],
            &compact(name, 25),
            15,
            true,
            LEFT,
            if active { a.accent } else { a.fg },
        );
        let countdown = if p.countdown && v.due > 0 && !v.paused {
            let t = (v.due - now()).max(0);
            if t == 0 {
                "检测中…".into()
            } else {
                format!(
                    "{t} 秒后{}",
                    if v.next_check.is_empty() {
                        "检测"
                    } else {
                        "复核"
                    }
                )
            }
        } else {
            String::new()
        };
        self.c.text(
            [235., 49., 136., 28.],
            &countdown,
            13,
            false,
            RIGHT,
            a.muted,
        );
        let ms = latency(s, n);
        let col = if fresh(s) {
            a.value(ms, limit)
        } else {
            a.muted
        };
        let value = measured(s, n);
        self.c.text(
            [20., 77., 189., 49.],
            &value,
            if value.chars().count() > 8 { 26 } else { 34 },
            true,
            LEFT,
            col,
        );
        if p.trends {
            spark(self.c, s, n, [220., 86., 148., 31.], a.accent, a.bad);
        }
        let (mut status, tone) = model::summary(s);
        let mut ink = a.tone(tone);
        if let Some((msg, ok, until)) = message
            && (*until >= now() || (self.busy && msg.starts_with("正在锁定")))
        {
            status = msg.clone();
            ink = if *ok { a.fg } else { a.bad };
        }
        self.c.text(
            [21., 126., 350., 29.],
            &compact(&status, 48),
            13,
            false,
            LEFT,
            ink,
        );
        self.c.line((20., 161.), (372., 161.), 1., a.edge);
    }
    fn list(&mut self, s: &DisplayState, cap: usize, page: &mut usize) {
        let a = self.a;
        let v = &s.snapshot;
        let mut y = HEADER;
        if let Some(c) = &s.config {
            let pages = c.names().count().div_ceil(cap).max(1);
            *page = (*page).min(pages - 1);
            let start = *page * cap;
            let mut cursor = 0;
            for (title, list) in [
                ("优先节点", &c.nodes.primary),
                ("备用节点", &c.nodes.backup),
            ] {
                let first = cursor;
                cursor += list.len();
                if first >= start + cap || cursor <= start || list.is_empty() {
                    continue;
                }
                self.c.text(
                    [20., y, 97., GROUP],
                    &format!("{title}   {}", list.len()),
                    12,
                    true,
                    LEFT,
                    a.muted,
                );
                let paged = pages > 1 && y == HEADER;
                self.c.line(
                    (105., y + 13.5),
                    (if paged { 254. } else { 371. }, y + 13.5),
                    1.,
                    a.edge,
                );
                if paged {
                    self.c.text(
                        [256., y, 49., GROUP],
                        &format!("{}/{pages}", *page + 1),
                        12,
                        false,
                        CENTER,
                        a.muted,
                    );
                    for (x, d, g) in [(307., -1, G::Back), (342., 1, G::Arrow)] {
                        let ok = if d < 0 { *page > 0 } else { *page + 1 < pages };
                        let r = [x, y, 32., GROUP];
                        if ok && self.hit(r, Action::Page(d)) {
                            self.c.fill(r, 7., a.soft);
                        }
                        icon(
                            self.c,
                            x + 16.,
                            y + 13.,
                            g,
                            if ok { a.accent } else { a.muted },
                        );
                    }
                }
                y += GROUP;
                for n in list
                    .iter()
                    .skip(start.saturating_sub(first))
                    .take((start + cap) - first.max(start))
                {
                    let r = [14., y + 1., 364., ROW - 2.];
                    let active = *n == v.current;
                    let over = self.hit(r, Action::Node(n.clone()));
                    if over {
                        self.c.fill(r, 4., a.soft);
                    }
                    self.focus(r, over);

                    let missing = !v.available.contains(n) && !v.available.is_empty();
                    let val = latency(s, n);
                    let value = if missing {
                        "不可用".to_owned()
                    } else {
                        measured(s, n)
                    };
                    let faded = missing || !fresh(s);
                    let hue = if faded {
                        a.muted
                    } else {
                        a.value(val, c.monitor.max_latency)
                    };
                    let mid = y + ROW / 2.;
                    if active {
                        self.c.fill([12., mid - 8., 3., 16.], 0., a.accent);
                    }
                    self.c
                        .text([21., y, 179., ROW], &compact(n, 23), 14, active, LEFT, a.fg);
                    let status = if faded {
                        ""
                    } else if val == Some(0) {
                        "失败"
                    } else if val.is_some_and(|x| x > c.monitor.max_latency) {
                        "偏慢"
                    } else {
                        ""
                    };
                    if active {
                        self.c
                            .text([202., y, 38., ROW], "在用", 12, true, LEFT, a.accent);
                    }
                    self.c
                        .text([242., y, 38., ROW], status, 12, false, LEFT, hue);
                    self.c
                        .text([279., y, 92., ROW], &value, 14, active, RIGHT, hue);
                    y += ROW;
                }
            }
        } else {
            self.c.text(
                [22., y, 348., 80.],
                "正在等待有效的运行配置",
                14,
                false,
                CENTER,
                a.warn,
            );
        }
        let top = self.height - FOOT;
        self.c.line((16., top + 6.), (376., top + 6.), 1., a.edge);
        let off = self.busy || s.config.is_none();
        let label = if v.locked {
            "解除锁定".into()
        } else {
            format!("锁定 {}", compact(&v.current, 11))
        };
        self.key(
            [20., top + 17., 171., 35.],
            if v.locked {
                Action::Lock(false)
            } else {
                Action::LockMenu
            },
            if v.locked { G::Unlock } else { G::Lock },
            &label,
            false,
            off || (!v.locked && v.current.is_empty()),
        );
        self.key(
            [201., top + 17., 171., 35.],
            Action::Measure,
            G::Bolt,
            if self.busy {
                "处理中"
            } else {
                "立即测速"
            },
            false,
            off,
        );
        self.c.line((20., top + 65.), (372., top + 65.), 1., a.edge);
        let main = [14., top + 69., 294., 37.];
        let over = self.hit(main, Action::Main(None));
        self.focus(main, over);
        self.c.text(
            [21., top + 69., 260., 37.],
            "打开管理界面",
            14,
            false,
            LEFT,
            if over { a.accent } else { a.fg },
        );
        icon(self.c, 291., top + 87., G::Arrow, a.muted);
        self.key(
            [321., top + 71., 51., 32.],
            Action::More,
            G::More,
            "",
            false,
            false,
        );
    }
    fn plot(&mut self, s: &DisplayState, n: &str, col: u32, limit: u32) {
        let a = self.a;
        let end = now();
        let rect = plot_bounds(self.height);
        let [x, y, w, h] = rect;
        let t = chart::trace(s, n, end - 900, 900, rect);
        let at = |ms: u32| y + h * (1. - ms as f32 / t.peak as f32);
        let probe = self
            .cursor
            .and_then(|pos| chart::probe(s, n, end, pos as f32, rect));
        let header = probe
            .as_ref()
            .map_or("近 15 分钟 · ms", |(_, _, label)| label.as_str());
        self.c.text(
            [198., 182., 163., 30.],
            header,
            12,
            false,
            RIGHT,
            probe
                .as_ref()
                .map_or(a.muted, |(_, ms, _)| a.value(Some(*ms), limit)),
        );
        if h >= 35. {
            for num in [0, t.peak] {
                let py = at(num);
                self.c.text(
                    [18., py - 9., 34., 18.],
                    &num.to_string(),
                    11,
                    false,
                    RIGHT,
                    a.muted,
                );
                self.c.line((x, py), (x + w, py), 1., a.edge);
            }
            if limit < t.peak {
                let py = at(limit);
                for i in 0..37 {
                    let sx = x + i as f32 * 8.;
                    self.c
                        .line((sx, py), (sx + 4., py), 1., mix(a.card, a.warn, 0.75));
                }
                if (py - y).min(y + h - py) > 15. {
                    self.c.text(
                        [18., py - 9., 34., 18.],
                        &limit.to_string(),
                        11,
                        false,
                        RIGHT,
                        a.warn,
                    );
                }
            }
        }
        t.draw(self.c, rect, col, a.bad);
        if let Some((px, ms, _)) = probe {
            self.c.line((px, y), (px, y + h), 1., a.muted);
            let py = at(ms);
            self.c.circle(px, py, 5., a.card);
            self.c
                .circle(px, py, 3.3, if ms == 0 { a.bad } else { col });
        }
    }
    fn detail(&mut self, s: &DisplayState, from: &str, to: &str, trends: bool) {
        let a = self.a;
        let active = from == to;
        let allowed = model::can_switch(s, from, to) && !self.busy;
        let v = &s.snapshot;
        let limit = s.config.as_ref().map_or(500, |c| c.monitor.max_latency);
        let pair = if active {
            vec![(14., 364., to)]
        } else {
            vec![(14., 167., from), (211., 167., to)]
        };
        for (x, w, n) in pair {
            let col = if n == from { a.muted } else { a.accent };
            self.c.fill([x, 53., w, 111.], 12., a.card);
            let role = if n == v.current {
                "当前节点"
            } else if n == from {
                "原节点"
            } else {
                "目标节点"
            };
            self.c
                .text([x, 60., w, 23.], role, 12, false, CENTER, a.muted);
            self.c.text(
                [x + 7., 84., w - 14., 31.],
                &compact(n, if active { 38 } else { 17 }),
                16,
                true,
                CENTER,
                col,
            );
            self.c.text(
                [x, 115., w, 39.],
                &measured(s, n),
                20,
                true,
                CENTER,
                a.value(latency(s, n), limit),
            );
        }
        if !active {
            icon(self.c, 196., 109., G::Arrow, a.muted);
        }
        let chart_h = chart_height(self.height);
        self.c.fill([14., 176., 364., chart_h], 12., a.card);
        let name = compact(to, 18);
        let col = a.accent;
        self.c.circle(32., 197., 4., col);
        self.c
            .text([44., 182., 150., 30.], &name, 14, true, LEFT, a.fg);
        let stamp = v.last.as_ref().map_or("暂无采样".into(), |r| {
            format!("{} 更新", dt(r.at, "%T"))
        });
        if trends {
            self.plot(s, to, col, limit);
        } else {
            self.c.text(
                [32., 213., 324., chart_h - 102.],
                &stamp,
                13,
                false,
                CENTER,
                a.muted,
            );
        }
        let base = 176. + chart_h - 61.;
        self.c.line((28., base), (364., base), 1., a.edge);
        let m = details(s, to);
        for (i, label) in ["1 小时达标", "P95", "失败次数"].iter().enumerate() {
            let x = 22. + i as f32 * 116.;
            self.c
                .text([x, base + 5., 116., 21.], label, 12, false, CENTER, a.muted);
            self.c
                .text([x, base + 24., 116., 28.], &m[i], 15, true, CENTER, a.fg);
        }
        let (note, tone) = if v.current != from {
            ("实际线路已经改变，请返回重新查看".into(), Tone::Attention)
        } else if active {
            model::summary(s)
        } else {
            model::notice(s, to)
        };
        let note_y = base + 70.;
        self.c.text(
            [14., note_y, 364., 24.],
            &compact(&note, 46),
            13,
            true,
            CENTER,
            a.tone(tone),
        );
        let extra = if active {
            let since = now() - 3600;
            let count = s.history[s.history.partition_point(|r| r.at < since)..]
                .iter()
                .filter(|r| r.regular() && r.values.contains_key(to))
                .count();
            let rating = v.quality.get(to).map_or("—".into(), |x| x.to_string());
            format!("{stamp}  ·  1 小时 {count} 次  ·  稳定分 {rating}")
        } else if fresh(s) && v.current == from {
            match (latency(s, from), latency(s, to)) {
                (Some(x), Some(y)) if x > 0 && y > 0 && x != y => format!(
                    "最近一次测量  ·  目标{} {} ms",
                    if y < x { "快" } else { "慢" },
                    x.abs_diff(y)
                ),
                _ => format!("{}  ·  阈值 {limit} ms", stamp),
            }
        } else {
            format!("{}  ·  阈值 {limit} ms", stamp)
        };
        self.c.text(
            [14., note_y + 23., 364., 22.],
            &extra,
            12,
            false,
            CENTER,
            a.muted,
        );
        self.key(
            [14., self.height - 54., 146., 40.],
            Action::Cancel,
            G::Back,
            if active { "返回列表" } else { "取消" },
            false,
            false,
        );
        if active {
            self.key(
                [168., self.height - 54., 210., 40.],
                Action::Main(Some(2)),
                G::Chart,
                "查看历史分析",
                true,
                false,
            );
        } else {
            self.key(
                [168., self.height - 54., 210., 40.],
                Action::Confirm,
                G::History,
                if allowed {
                    "确认切换"
                } else {
                    "暂不可切换"
                },
                allowed,
                !allowed,
            );
        }
    }
    fn tools(&mut self, s: &DisplayState) {
        let a = self.a;
        let dy = ((self.height - 135.) / 12.).min(41.);
        let mut y = 51.;
        for (i, (action, g, name)) in [
            (
                Action::Pause(!s.snapshot.paused),
                if s.snapshot.paused { G::Play } else { G::Pause },
                if s.snapshot.paused {
                    "恢复监测"
                } else {
                    "暂停监测"
                },
            ),
            (Action::Main(Some(3)), G::History, "切换记录"),
            (Action::Main(Some(1)), G::Panel, "节点管理"),
            (Action::Main(Some(2)), G::Chart, "历史分析"),
            (Action::Main(Some(4)), G::Sliders, "策略配置"),
            (Action::Main(Some(5)), G::Gear, "系统设置"),
            (Action::Tools(Tool::Log), G::File, "查看监测日志"),
            (Action::Tools(Tool::Stats), G::Chart, "查看测速统计"),
            (Action::Tools(Tool::Directory), G::Folder, "打开数据目录"),
            (Action::Tools(Tool::Config), G::File, "编辑配置文件"),
            (Action::Tools(Tool::Startup), G::Folder, "打开启动文件夹"),
            (Action::AskExit, G::Power, "退出本次监测"),
        ]
        .into_iter()
        .enumerate()
        {
            if i == 0 || i == 6 {
                let group = if i == 0 {
                    "管理界面"
                } else {
                    "文件与工具"
                };
                self.c
                    .text([21., y, 280., 24.], group, 12, true, LEFT, a.muted);
                y += 26.;
            }
            if i == 11 {
                self.c.line((19., y + 5.), (373., y + 5.), 1., a.edge);
                y += 12.;
            }
            let r = [14., y, 364., dy - 2.];
            let mid = y + dy * 0.5 - 1.;
            let over = self.hit(r, action);
            let ink = if i == 11 {
                a.bad
            } else if over {
                a.accent
            } else {
                a.fg
            };
            if over {
                self.c.fill(
                    r,
                    8.,
                    if i == 11 {
                        mix(a.bg, a.bad, 0.11)
                    } else {
                        a.tint
                    },
                );
            }
            self.focus(r, over);
            icon(
                self.c,
                34.,
                mid,
                g,
                if i == 11 || over { ink } else { a.muted },
            );
            self.c
                .text([56., y, 276., dy - 2.], name, 14, false, LEFT, ink);
            icon(self.c, 355., mid, G::Arrow, a.muted);
            y += dy;
        }
    }
    fn locks(&mut self, s: &DisplayState) {
        let a = self.a;
        self.c.fill([14., 56., 364., 94.], 12., a.card);
        self.c.text(
            [30., 67., 330., 31.],
            &compact(&s.snapshot.current, 32),
            17,
            true,
            LEFT,
            a.fg,
        );
        self.c.text(
            [30., 101., 330., 31.],
            "继续测速，暂时停止自动切换。",
            14,
            false,
            LEFT,
            a.muted,
        );
        for (i, (action, label)) in [
            (Action::LockFor(15), "锁定 15 分钟"),
            (Action::LockFor(30), "锁定 30 分钟"),
            (Action::LockFor(60), "锁定 60 分钟"),
            (Action::Lock(true), "锁定至后台退出"),
        ]
        .into_iter()
        .enumerate()
        {
            self.key(
                [17., 158. + i as f32 * 52., 358., 43.],
                action,
                G::Lock,
                label,
                false,
                self.busy || s.snapshot.locked,
            );
        }
        self.c.text(
            [18., 378., 356., 26.],
            "可随时解除。锁定无法保证公网 IP 不变。",
            12,
            false,
            CENTER,
            a.muted,
        );
        self.key(
            [17., self.height - 61., 358., 40.],
            Action::Cancel,
            G::Arrow,
            "返回",
            false,
            false,
        );
    }
    fn quit(&mut self) {
        let a = self.a;
        let y = self.height / 2.;
        self.c.circle(196., y - 83., 26., mix(a.bg, a.bad, 0.13));
        icon(self.c, 196., y - 83., G::Power, a.bad);
        self.c.text(
            [18., y - 50., 356., 36.],
            "退出本次监测？",
            19,
            true,
            CENTER,
            a.fg,
        );
        self.c.text(
            [18., y - 4., 356., 24.],
            "测速和自动切换将停止，本次锁定也会解除。",
            14,
            false,
            CENTER,
            a.fg,
        );
        self.c.text(
            [18., y + 21., 356., 24.],
            "登录启动选项保持不变。",
            13,
            false,
            CENTER,
            a.muted,
        );
        self.key(
            [21., y + 74., 167., 38.],
            Action::Cancel,
            G::Back,
            "取消",
            true,
            false,
        );
        self.key(
            [204., y + 74., 167., 38.],
            Action::Exit,
            G::Power,
            "确认退出",
            false,
            self.busy,
        );
    }
}
impl Panel {
    pub fn draw(&mut self, p: &Preferences, s: &DisplayState, busy: bool) {
        let height = self.height();
        let Some(c) = self.canvas.as_mut() else {
            return;
        };
        self.areas.clear();
        let a = Palette::new(self.dark);
        c.begin(a.edge);
        c.fill([1., 1., WIDTH - 2., height - 2.], 6., a.bg);
        let mut sheet = Sheet {
            c,
            areas: &mut self.areas,
            hover: self.hover.as_ref(),
            cursor: self.cursor,
            keyboard: self.keyboard,
            a,
            height,
            busy,
        };
        sheet.header(health(s), &self.mode, self.pinned);
        match &self.mode {
            Mode::List => {
                sheet.hero(s, p, self.message.as_ref());
                sheet.list(s, self.cap, &mut self.page);
            }
            Mode::Tools => sheet.tools(s),
            Mode::Locks => sheet.locks(s),
            Mode::Quit => sheet.quit(),
            Mode::Detail { from, to } => sheet.detail(s, from, to, p.trends),
        }
        if !c.finish() {
            self.hide(false);
        }
    }
}
