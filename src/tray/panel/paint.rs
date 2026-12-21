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
    (height - 306.).clamp(135., 436.)
}
pub(super) fn plot_bounds(height: f32) -> BoxF {
    [60., 224., 296., chart_height(height) - 144.]
}
struct Sheet<'a> {
    cursor: Option<i32>,
    c: &'a mut Canvas,
    areas: &'a mut Vec<(BoxF, Action)>,
    hover: Option<&'a Action>,
    a: Palette,
    height: f32,
    keyboard: bool,
    progress: f32,
    trends: bool,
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
        let fill = if !primary && (lit || on) {
            a.tint
        } else if disabled || !primary {
            a.soft
        } else {
            let base = match action {
                Action::Exit => a.bad,
                Action::Measure => a.accent,
                _ if a.accent == Palette::theme(3).accent => a.fg,
                _ => a.accent,
            };
            if on { mix(base, a.on, 0.13) } else { base }
        };
        self.c.fill(r, 9., fill);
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
    fn header(&mut self, h: Health, mode: &Mode, pinned: bool, theme: u8, profile: &str) {
        let a = self.a;
        if *mode == Mode::List {
            self.c.logo([14., 9., 30., 30.], theme);
            if profile.is_empty() {
                self.c
                    .text([51., 5., 145., 38.], "NekoWatch", 16, true, LEFT, a.fg);
            } else {
                self.c
                    .text([51., 2., 145., 22.], "NekoWatch", 15, true, LEFT, a.fg);
                self.c.text(
                    [51., 23., 146., 18.],
                    &compact(profile, 20),
                    11,
                    false,
                    LEFT,
                    a.muted,
                );
            }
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
                Mode::Appearance => "Mini 外观",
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
        self.c
            .fill([211., 10., 87., 29.], 12., mix(a.card, hue, 0.1));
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
        let name = if v.needs_setup {
            "新订阅待配置"
        } else if n.is_empty() {
            "等待节点"
        } else {
            n
        };
        let ink = if fresh(s) { a.accent } else { a.muted };
        self.c.fill([10., 47., 372., 150.], 12., a.bg);
        let active = self.hit([14., 51., 364., 104.], Action::Detail);
        self.focus([14., 51., 364., 104.], active);
        self.c.text(
            [21., 65., 218., 28.],
            &compact(name, 25),
            15,
            true,
            LEFT,
            if active { a.accent } else { a.fg },
        );
        let countdown = if p.countdown && v.due > 0 && fresh(s) {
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
            [235., 65., 136., 28.],
            &countdown,
            13,
            false,
            RIGHT,
            a.muted,
        );
        let ms = latency(s, n);
        let col = if fresh(s) {
            if ms.is_some_and(|v| v > 0 && v <= limit) {
                ink
            } else {
                a.value(ms, limit)
            }
        } else {
            a.muted
        };
        let y = 91. + (1. - self.progress) * 6.;
        if let Some(ms @ 1..) = ms {
            let value = ms.to_string();
            let sz = match value.len() {
                1..=3 => 56,
                4 => 46,
                5 => 38,
                _ => 25,
            };
            let width = self.c.measure_width(&value, sz, true).min(156.);
            self.c
                .text([20., y, 162., 64.], &value, sz, true, LEFT, col);
            self.c.text(
                [20. + width + 6., y + 17., 40., 52.],
                "ms",
                16,
                false,
                LEFT,
                a.muted,
            );
        } else {
            self.c
                .text([20., y, 189., 64.], &measured(s, n), 28, true, LEFT, col);
        }
        if p.trends {
            spark(self.c, s, n, [210., 99., 158., 49.], ink, a.bad);
            if self.progress < 1. {
                self.c.fill(
                    [
                        209. + 161. * self.progress,
                        96.,
                        161. * (1. - self.progress),
                        57.,
                    ],
                    0.,
                    a.bg,
                );
            }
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
            [21., 155., 350., 29.],
            &compact(&status, 48),
            13,
            false,
            LEFT,
            ink,
        );
        if p.countdown
            && v.due > 0
            && v.next_check.is_empty()
            && !v.paused
            && fresh(s)
            && let Some(cfg) = &s.config
        {
            let fraction =
                clash_node_watch::display::interval_fraction(v.due - now(), cfg.monitor.interval);
            self.c.fill([22., 192., 347., 2.5], 1., a.soft);
            self.c.fill(
                [22., 192., 347. * fraction * self.progress, 2.5],
                1.,
                a.accent,
            );
        }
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
                if pages > 1 {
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
                } else if y == HEADER {
                    y += GROUP;
                }
                for n in list
                    .iter()
                    .skip(start.saturating_sub(first))
                    .take((start + cap) - first.max(start))
                {
                    let r = [14., y + 1., 364., ROW - 2.];
                    let active = *n == v.current;
                    let over = self.hit(r, Action::Node(n.clone()));
                    if active || over {
                        self.c.fill(r, 8., if active { a.tint } else { a.soft });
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

                    self.c.text(
                        [22., y, if self.trends { 134. } else { 194. }, ROW],
                        &compact(n, 23),
                        14,
                        active,
                        LEFT,
                        a.fg,
                    );
                    if self.trends && !missing {
                        let color = if faded {
                            a.muted
                        } else if hue != a.fg {
                            hue
                        } else {
                            a.good
                        };
                        spark(self.c, s, n, [202., mid - 11., 74., 22.], color, a.bad);
                    }
                    let status = if active {
                        "在用"
                    } else if !faded && val == Some(0) {
                        "失败"
                    } else if !faded && val.is_some_and(|x| x > c.monitor.max_latency) {
                        "偏慢"
                    } else if title == "优先节点" {
                        "优先"
                    } else {
                        "备用"
                    };
                    self.c.text(
                        [if self.trends { 160. } else { 215. }, y, 36., ROW],
                        status,
                        12,
                        active,
                        LEFT,
                        if active && !faded {
                            a.accent
                        } else if hue == a.fg {
                            a.muted
                        } else {
                            hue
                        },
                    );
                    self.c.text(
                        [282., y, 89., ROW],
                        &value,
                        14,
                        active,
                        RIGHT,
                        if active && hue == a.fg { a.accent } else { hue },
                    );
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

        let off = self.busy || s.config.is_none();
        let resume = v.paused && s.config.as_ref().is_some_and(|c| c.monitor.enabled);
        let label = if resume {
            "恢复监测".into()
        } else if v.locked {
            "解除锁定".into()
        } else {
            format!("锁定 {}", compact(&v.current, 11))
        };
        self.key(
            [20., top + 17., 171., 49.],
            if resume {
                Action::Pause(false)
            } else if v.locked {
                Action::Lock(false)
            } else {
                Action::LockMenu
            },
            if resume {
                G::Play
            } else if v.locked {
                G::Unlock
            } else {
                G::Lock
            },
            &label,
            resume,
            off || (!resume && !v.locked && v.current.is_empty()),
        );
        self.key(
            [201., top + 17., 171., 49.],
            Action::Measure,
            G::Bolt,
            if self.busy {
                "处理中"
            } else {
                "立即测速"
            },
            !resume,
            off,
        );
        self.c.line((20., top + 86.), (372., top + 86.), 1., a.edge);
        let main = [14., top + 97., 148., 37.];
        let over = self.hit(main, Action::Main(None));
        self.focus(main, over);
        self.c.text(
            [21., top + 97., 116., 37.],
            "打开管理界面",
            14,
            false,
            LEFT,
            if over { a.accent } else { a.fg },
        );
        icon(self.c, 146., top + 115., G::Arrow, a.muted);
        let can_pause = !v.paused && s.config.as_ref().is_some_and(|c| c.monitor.enabled);
        let quick = [172., top + 99., 96., 32.];
        if can_pause {
            self.key(quick, Action::Pause(true), G::Pause, "暂停", false, off);
        } else {
            self.key(
                quick,
                Action::Main(Some(3)),
                G::History,
                "记录",
                false,
                false,
            );
        }
        let palette = [276., top + 99., 42., 32.];
        let active = self.hit(palette, Action::Appearance);
        self.c
            .fill(palette, 8., if active { a.tint } else { a.soft });
        self.focus(palette, active);
        self.c.circle(297., top + 115., 6.5, a.accent);
        self.c.circle(297., top + 115., 2.5, a.card);
        self.key(
            [326., top + 99., 46., 32.],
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
        if h >= 35. {
            for (i, sec) in [900, 600, 300, 0].into_iter().enumerate() {
                self.c.text(
                    [x + i as f32 * w / 3. - 24., y + h + 5., 48., 19.],
                    &dt(end - sec, "%H:%M"),
                    11,
                    false,
                    CENTER,
                    a.muted,
                );
            }
        }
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
            let col = a.fg;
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
                if active { 32 } else { 23 },
                true,
                CENTER,
                if !fresh(s) {
                    a.muted
                } else if active || n != from {
                    a.accent
                } else {
                    a.value(latency(s, n), limit)
                },
            );
        }
        if !active {
            icon(self.c, 196., 109., G::Arrow, a.muted);
        }
        let chart_h = chart_height(self.height);
        self.c.line((20., 170.), (372., 170.), 1., a.edge);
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
            self.c.text(
                [x, base + 24., 116., 28.],
                &m[i],
                if m[i].len() <= 7 { 20 } else { 15 },
                true,
                CENTER,
                a.fg,
            );
        }
        let (note, tone) = if v.current != from {
            ("实际线路已经改变，请返回重新查看".into(), Tone::Attention)
        } else if active {
            model::summary(s)
        } else {
            model::notice(s, to)
        };
        let note_y = base + 70.;
        let note_color = if active && v.current == from && health(s) == Health::Good {
            a.good
        } else if !active
            && fresh(s)
            && (latency(s, to)
                .zip(latency(s, from))
                .is_some_and(|(new, old)| new > old)
                || v.current != from)
        {
            a.warn
        } else {
            a.tone(tone)
        };
        self.c.fill(
            [14., note_y - 4., 364., 52.],
            9.,
            mix(a.bg, note_color, 0.10),
        );
        self.c.text(
            [14., note_y, 364., 24.],
            &compact(&note, 46),
            13,
            true,
            CENTER,
            note_color,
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
        let dy = ((self.height - 135.) / 12.).min(50.);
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
    fn appearance(&mut self, p: &Preferences, s: &DisplayState) {
        let a = self.a;
        let n = &s.snapshot.current;
        let small = self.height < 470.;
        let top = if small { 128. } else { 205. };
        self.c.fill([18., 59., 356., top - 68.], 12., a.nav);
        self.c
            .text([34., 62., 195., 30.], &compact(n, 20), 15, true, LEFT, a.fg);
        self.c.text(
            [34., 83., 200., top - 96.],
            &measured(s, n),
            if small { 22 } else { 32 },
            true,
            LEFT,
            a.accent,
        );
        if p.trends {
            spark(self.c, s, n, [237., top - 54., 116., 33.], a.accent, a.bad);
        }
        let step = ((self.height - top - 77.) / 4.).min(77.);
        for (i, name) in ["跟随主窗口", "雾蓝", "暗夜", "暖白"]
            .into_iter()
            .enumerate()
        {
            let y = top + step * i as f32;
            let r = [18., y, 356., step - 5.];
            let active = p.theme == i as u8;
            let over = self.hit(r, Action::Theme(i as u8));
            let mid = y + (step - 5.) / 2.;
            if active || over {
                self.c.fill(r, 10., if active { a.tint } else { a.soft });
            }
            self.focus(r, over);
            let tone = if i == 0 { a } else { Palette::theme(i as u8) };
            self.c.fill([31., mid - 12., 42., 24.], 5., tone.bg);
            self.c.outline([31., mid - 12., 42., 24.], 5., 1., a.edge);
            self.c.fill([34., mid - 9., 9., 18.], 2., tone.nav);
            self.c
                .line((47., mid - 4.), (66., mid - 4.), 2., tone.accent);
            self.c
                .line((47., mid + 4.), (60., mid + 4.), 2., tone.muted);
            self.c.text(
                [87., y, 191., step - 5.],
                name,
                15,
                active,
                LEFT,
                if active { a.accent } else { a.fg },
            );
            self.c
                .circle(343., mid, 7., if active { a.accent } else { a.edge });
            self.c
                .circle(343., mid, if active { 3. } else { 5.5 }, a.bg);
        }
        self.key(
            [19., self.height - 58., 354., 40.],
            Action::Cancel,
            G::Back,
            "完成",
            true,
            false,
        );
    }
    fn locks(&mut self, s: &DisplayState) {
        let a = self.a;
        self.c.text(
            [238., 67., 123., 31.],
            &measured(s, &s.snapshot.current),
            16,
            true,
            RIGHT,
            if fresh(s) { a.accent } else { a.muted },
        );
        self.c.text(
            [30., 67., 198., 31.],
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
                [17., 164. + i as f32 * 75., 358., 62.],
                action,
                G::Lock,
                label,
                false,
                self.busy || s.snapshot.locked,
            );
        }
        self.c.text(
            [18., 465., 356., 26.],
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
    fn quit(&mut self, theme: u8) {
        let a = self.a;
        let y = self.height / 2.;
        self.c.logo([158., y - 146., 76., 76.], theme);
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
            [21., self.height - 60., 350., 42.],
            Action::Cancel,
            G::Back,
            "取消",
            false,
            false,
        );
        self.key(
            [21., self.height - 113., 350., 42.],
            Action::Exit,
            G::Power,
            "确认退出",
            true,
            self.busy,
        );
    }
}
impl Panel {
    pub fn draw(&mut self, p: &Preferences, s: &DisplayState, busy: bool) {
        if self.scope.as_ref() != s.config.as_ref().map(|c| &c.clash) {
            self.scope = s.config.as_ref().map(|c| c.clash.clone());
            self.mode = Mode::List;
            self.pressed = None;
            self.message = None;
            self.hover = None;
            self.page = 0;
        }
        let height = self.height();
        let progress = self.transition();
        let Some(c) = self.canvas.as_mut() else {
            return;
        };
        self.areas.clear();
        let a = Palette::theme(self.theme_id);
        let frame = if self.theme_id == 2 {
            a.edge
        } else {
            mix(a.edge, a.muted, 0.14)
        };
        c.begin(frame);
        c.fill([1., 1., WIDTH - 2., height - 2.], 10., a.bg);
        c.digits = p.digits;
        c.fill([18., 45., 356., 1.], 0., a.edge);

        let mut sheet = Sheet {
            c,
            areas: &mut self.areas,
            hover: self.hover.as_ref(),
            cursor: self.cursor,
            keyboard: self.keyboard,
            progress: if self.motion == 2 { progress } else { 1. },
            trends: p.trends,
            a,
            height,
            busy,
        };
        sheet.header(
            health(s),
            &self.mode,
            self.pinned,
            self.theme_id,
            &s.snapshot.profile_name,
        );
        match &self.mode {
            Mode::List => {
                sheet.hero(s, p, self.message.as_ref());
                sheet.list(s, self.cap, &mut self.page);
            }
            Mode::Tools => sheet.tools(s),
            Mode::Locks => sheet.locks(s),
            Mode::Appearance => sheet.appearance(p, s),
            Mode::Quit => sheet.quit(self.theme_id),
            Mode::Detail { from, to } => sheet.detail(s, from, to, p.trends),
        }
        if progress < 1. {
            c.wash(
                [2., 45., WIDTH - 4., height - 47.],
                a.bg,
                (1. - progress) * 0.62,
            );
        }
        if !c.finish() {
            self.hide(false);
        }
    }
}
