use super::*;
use chart::spark;
use glyph::{Symbol as G, icon};
use model::{Tone, compact, details};

#[derive(Copy, Clone)]
struct Palette {
    bg: u32,
    card: u32,
    soft: u32,
    fg: u32,
    muted: u32,
    accent: u32,
    on: u32,
    tint: u32,
    edge: u32,
    good: u32,
    bad: u32,
    warn: u32,
    colors: [u32; 6],
}
impl Palette {
    fn new(dark: bool) -> Self {
        if dark {
            Self {
                bg: 0x101420,
                card: 0x1b2132,
                soft: 0x22293c,
                fg: 0xf1f3ff,
                muted: 0xa4b0c9,
                accent: 0xb5a2ff,
                on: 0x20173d,
                tint: 0x302d4d,
                edge: 0x30394e,
                good: 0x50ddbc,
                bad: 0xff777f,
                warn: 0xffbd76,
                colors: [0xb09cff, 0x55d7bf, 0x84baff, 0xf7b96f, 0x77c6ee, 0xf794c0],
            }
        } else {
            Self {
                bg: 0xf6f9ff,
                card: 0xffffff,
                soft: 0xe9effc,
                fg: 0x15294a,
                muted: 0x566988,
                accent: 0x285fde,
                on: 0xffffff,
                tint: 0xe1ecff,
                edge: 0xd6e1f3,
                good: 0x05765c,
                bad: 0xbb3143,
                warn: 0xab5007,
                colors: [0x3166ef, 0x058577, 0x9951d4, 0xce781c, 0x2986bc, 0xca4580],
            }
        }
    }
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
}

fn mix(a: u32, b: u32, t: f32) -> u32 {
    let ch = |shift: u32| {
        ((((a >> shift) & 255) as f32 * (1. - t) + ((b >> shift) & 255) as f32 * t).round() as u32)
            << shift
    };
    ch(16) | ch(8) | ch(0)
}
impl Palette {
    fn tone(self, t: Tone) -> u32 {
        match t {
            Tone::Neutral => self.muted,
            Tone::Attention => self.warn,
            Tone::Fault => self.bad,
        }
    }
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
        self.c.fill(r, 9., bg);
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
            .fill([210., 12., 87., 25.], 12., mix(a.bg, hue, 0.12));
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
        let color = a.colors[node_index(n)];
        let ms = latency(s, n);
        let stale = !fresh(s);
        let card = [14., 49., 364., 142.];
        let on = !n.is_empty() && self.hit(card, Action::Detail);
        self.c.fill(card, 13., a.card);
        self.c.outline(
            card,
            13.,
            1.,
            if on {
                a.accent
            } else {
                mix(a.card, a.edge, 0.7)
            },
        );
        self.c.circle(33., 72., 4., color);
        self.c.text(
            [45., 56., 191., 31.],
            &if n.is_empty() {
                "等待节点".into()
            } else {
                compact(n, 21)
            },
            16,
            true,
            LEFT,
            a.fg,
        );
        let (good, total) = pass_count(s);
        let progress = if stale {
            "历史采样".into()
        } else {
            format!("{good}/{total} 达标")
        };
        let dot = if stale {
            a.muted
        } else if good == 0 {
            a.bad
        } else if good == 1 {
            a.warn
        } else {
            a.good
        };
        let nbar = total.min(6);
        for i in 0..nbar {
            let c = if i < good * nbar / total.max(1) {
                dot
            } else {
                a.edge
            };
            self.c
                .fill([283. - (nbar - i) as f32 * 6., 67., 4., 10.], 2., c);
        }
        self.c.text(
            [286., 58., 75., 28.],
            &progress,
            12,
            false,
            RIGHT,
            if stale { a.muted } else { a.fg },
        );
        let num = match ms {
            Some(t) if t > 0 => t.to_string(),
            None => "—".into(),
            _ => measured(s, n),
        };
        let size = if num.len() >= 5 { 29 } else { 36 };
        let clr = if stale { a.muted } else { a.value(ms, limit) };
        self.c
            .text([28., 82., 143., 53.], &num, size, true, LEFT, clr);
        if ms.is_some_and(|t| t > 0) {
            self.c.text(
                [35. + num.len() as f32 * size as f32 * 0.618, 97., 34., 34.],
                "ms",
                15,
                false,
                LEFT,
                a.muted,
            );
        }
        if p.trends {
            self.c.line((188., 128.), (359., 128.), 1., a.edge);
            spark(
                self.c,
                s,
                n,
                [188., 91., 169., 34.],
                if stale { a.muted } else { color },
                a.bad,
            );
        } else {
            self.c.text(
                [180., 87., 181., 40.],
                &format!("阈值  {limit} ms"),
                14,
                false,
                RIGHT,
                a.muted,
            );
        }
        let sampled = v.last.as_ref().map_or("—".into(), |r| dt(r.at, "%T"));
        self.c.text(
            [30., 132., 145., 20.],
            &format!("{sampled} 更新"),
            11,
            false,
            LEFT,
            a.muted,
        );
        if p.trends {
            self.c.text(
                [190., 132., 170., 20.],
                "近 15 分钟",
                11,
                false,
                RIGHT,
                a.muted,
            );
        }
        self.c.line((30., 156.), (362., 156.), 1., a.edge);
        let stats = details(s, n);
        self.c.text(
            [30., 157., 141., 32.],
            &format!("1 小时达标  {}", stats[0]),
            12,
            false,
            LEFT,
            a.fg,
        );
        self.c.text(
            [160., 157., 111., 32.],
            &format!("P95  {}", stats[1]),
            12,
            false,
            CENTER,
            a.fg,
        );
        self.c.text(
            [274., 157., 87., 32.],
            &format!("失败  {}", stats[2]),
            12,
            false,
            RIGHT,
            a.fg,
        );
        let (info, tone) = model::summary(s);
        let hovered = match self.hover {
            Some(Action::Node(node)) => Some(node),
            _ => None,
        };
        if let Some((msg, ok, until)) = message
            && *until >= now()
        {
            self.c.text(
                [20., 193., 352., 34.],
                &compact(msg, 46),
                12,
                false,
                LEFT,
                if *ok { a.good } else { a.bad },
            );
        } else if let Some(node) = hovered {
            let m = details(s, node);
            self.c.text(
                [20., 193., 352., 34.],
                &format!(
                    "{}  ·  1h 达标 {}    P95 {}    失败 {}",
                    compact(node, 11),
                    m[0],
                    m[1],
                    m[2]
                ),
                12,
                false,
                LEFT,
                a.colors[node_index(node)],
            );
        } else {
            let col = a.tone(tone);
            icon(self.c, 27., 210., G::Sliders, col);
            self.c.text(
                [43., 193., 208., 34.],
                &compact(&info, 30),
                12,
                false,
                LEFT,
                col,
            );
            let secs = v.due - now();
            let hint = if self.busy {
                "正在处理…".into()
            } else if health(s) == Health::Paused {
                "已暂停".into()
            } else if v.due == 0 {
                "等待检测".into()
            } else if secs <= 0 {
                "检测中…".into()
            } else if p.countdown {
                format!("{secs} 秒后检测")
            } else {
                format!("{} 检测", dt(v.due, "%T"))
            };
            let progress = if v.due > 0 {
                1. - (secs as f32
                    / s.config.as_ref().map_or(60, |c| c.monitor.interval).max(1) as f32)
                    .clamp(0., 1.)
            } else {
                0.
            };
            let cx = if p.countdown { 269. } else { 259. };
            self.c.outline([cx - 6.5, 203.5, 13., 13.], 6.5, 2., a.edge);
            for i in 0..(progress * 36.).round() as i32 {
                let at = |t: i32| {
                    let (x, y) = (t as f32 * std::f32::consts::TAU / 36.).sin_cos();
                    (cx + 6.5 * x, 210. - 6.5 * y)
                };
                self.c.line(at(i), at(i + 1), 2., a.accent);
            }
            self.c.text(
                [cx + 8., 193., 371. - cx - 8., 34.],
                &hint,
                12,
                false,
                RIGHT,
                a.muted,
            );
        }
    }
    fn list(&mut self, s: &DisplayState, p: &Preferences, cap: usize, page: &mut usize) {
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
                    if active || over {
                        self.c.fill(r, 9., if active { a.tint } else { a.soft });
                    }
                    self.focus(r, over);
                    let color = a.colors[node_index(n)];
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
                    let width = if p.trends { 104. } else { 211. };
                    let mid = y + ROW / 2.;
                    self.c.circle(32., mid, 3.9, color);
                    self.c.text(
                        [44., y, width, ROW],
                        &compact(n, if p.trends { 13 } else { 26 }),
                        14,
                        active,
                        LEFT,
                        if active { a.accent } else { a.fg },
                    );
                    if p.trends {
                        spark(
                            self.c,
                            s,
                            n,
                            [152., y + 11., 93., 17.],
                            if faded { a.muted } else { color },
                            a.bad,
                        );
                    }
                    self.c
                        .text([249., y, 89., ROW], &value, 13, true, RIGHT, hue);
                    if active {
                        self.c.circle(356., mid, 9., a.accent);
                        icon(self.c, 356., mid, G::Check, a.on);
                    } else if over {
                        icon(self.c, 356., mid, G::Arrow, a.muted);
                    }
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
        let quiet = s.config.as_ref().is_none_or(|c| !c.monitor.enabled);
        self.key(
            [14., top + 17., 116., 35.],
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
        self.key(
            [138., top + 17., 116., 35.],
            Action::Lock(!v.locked),
            if v.locked { G::Unlock } else { G::Lock },
            if v.locked {
                "解除锁定"
            } else {
                "锁定节点"
            },
            false,
            off,
        );
        self.key(
            [262., top + 17., 116., 35.],
            Action::Pause(!v.paused),
            if v.paused { G::Play } else { G::Pause },
            if v.paused {
                "继续监测"
            } else {
                "暂停监测"
            },
            false,
            off || quiet,
        );
        self.key(
            [14., top + 61., 186., 36.],
            Action::Main(None),
            G::Panel,
            "打开管理界面",
            true,
            false,
        );
        self.key(
            [208., top + 61., 107., 36.],
            Action::Main(Some(3)),
            G::History,
            "切换记录",
            false,
            false,
        );
        self.key(
            [323., top + 61., 55., 36.],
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
            let col = a.colors[node_index(n)];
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
        let col = a.colors[node_index(to)];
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
                .filter(|r| r.values.contains_key(to))
                .count();
            format!("{stamp}  ·  近 1 小时采样 {count} 次")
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
    fn tools(&mut self) {
        let a = self.a;
        let dy = ((self.height - 135.) / 10.).min(45.);
        let mut y = 51.;
        for (i, (action, g, name)) in [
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
            if i == 0 || i == 4 {
                let group = if i == 0 {
                    "管理界面"
                } else {
                    "文件与工具"
                };
                self.c
                    .text([21., y, 280., 24.], group, 12, true, LEFT, a.muted);
                y += 26.;
            }
            if i == 9 {
                self.c.line((19., y + 5.), (373., y + 5.), 1., a.edge);
                y += 12.;
            }
            let r = [14., y, 364., dy - 2.];
            let mid = y + dy * 0.5 - 1.;
            let over = self.hit(r, action);
            let ink = if i == 9 {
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
                    if i == 9 {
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
                if i == 9 || over { ink } else { a.muted },
            );
            self.c
                .text([56., y, 276., dy - 2.], name, 14, false, LEFT, ink);
            icon(self.c, 355., mid, G::Arrow, a.muted);
            y += dy;
        }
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
            "测速和自动切换将停止。",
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
        c.fill([1., 1., WIDTH - 2., height - 2.], 12., a.bg);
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
                sheet.list(s, p, self.cap, &mut self.page);
            }
            Mode::Tools => sheet.tools(),
            Mode::Quit => sheet.quit(),
            Mode::Detail { from, to } => sheet.detail(s, from, to, p.trends),
        }
        if !c.finish() {
            self.hide(false);
        }
    }
}
