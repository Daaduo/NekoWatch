use super::*;
use chrono::{Local, TimeZone, Timelike};
use clash_node_watch::protection::{Paired, WEEK, in_return_window};

fn results<'a>(rows: &'a [Record], r: &Record) -> [Option<&'a Record>; 3] {
    let mut out = [None; 3];
    let first = rows.partition_point(|x| x.at < r.at);
    let Some(start) = rows[first..]
        .iter()
        .take_while(|x| x.at == r.at)
        .position(|x| x.kind == r.kind && x.current == r.current && x.before == r.before)
        .map(|i| first + i + 1)
    else {
        return out;
    };
    let mut at = r.at;
    let mut index = 0;
    for x in rows[start..].iter().filter(|x| x.kind != "手动测速") {
        if !x.sample()
            || x.kind == "切换未确认"
            || x.before != r.current
            || x.elapsed_since(at).is_none()
            || !x.values.contains_key(&r.current)
        {
            break;
        }
        at = x.at;
        if x.regular() {
            out[index] = Some(x);
            index += 1;
        }
        if index == 3 || x.switched() {
            break;
        }
    }
    out
}
pub(super) fn outcome_label(history: &[Record], r: &Record, c: Colors) -> (String, Color32) {
    if r.kind == "切换未确认" {
        return ("未确认".into(), c.bad);
    }
    if !r.switched() {
        return ("详情".into(), c.muted);
    }
    let before = history.partition_point(|x| x.at < r.at);
    if r.kind == "自动切换"
        && history[..before]
            .iter()
            .rev()
            .find(|x| x.switched() || matches!(x.kind.as_str(), "外部变更" | "切换未确认"))
            .is_some_and(|x| {
                x.kind == "自动切换"
                    && x.before == r.current
                    && x.current == r.before
                    && in_return_window(x.at, r.at)
            })
    {
        return ("10 分钟内切回".into(), c.warn);
    }
    if let Some(x) = results(history, r)[0]
        && let Some(&a) = x.values.get(&r.before)
    {
        let b = x.values[&r.current];
        if b == 0 {
            return ("次轮失败".into(), c.bad);
        }
        if a == 0 || b < a {
            return ("次轮改善".into(), c.ok);
        }
        if a < b {
            return ("次轮变慢".into(), c.warn);
        }
        return ("次轮持平".into(), c.muted);
    }
    ("未覆盖".into(), c.muted)
}
fn passed(r: &Record) -> bool {
    r.values
        .get(&r.before)
        .is_some_and(|x| *x > 0 && *x <= r.limit)
}
fn ratio(good: usize, n: usize) -> String {
    if n == 0 {
        "—".into()
    } else {
        format!("{:.0}%  ({good}/{n})", good as f64 * 100. / n as f64)
    }
}
impl App {
    pub(super) fn timer_menu(&mut self, ui: &mut Ui) {
        let c = self.c;
        ui.add_enabled_ui(
            self.connected && !self.busy && !self.state.busy && !self.state.current.is_empty(),
            |ui| {
                let resp = action_button(ui, c, "定时", ActionIcon::Timer, TIMER_WIDTH, false)
                    .on_hover_text("定时锁定");
                Popup::menu(&resp)
                    .align(RectAlign::BOTTOM_END)
                    .gap(6.)
                    .frame(
                        Frame::popup(ui.style())
                            .inner_margin(10)
                            .corner_radius(10)
                            .fill(c.surface),
                    )
                    .show(|ui| {
                        ui.set_width(170.);
                        ui.spacing_mut().item_spacing = vec2(6., 4.);
                        ui.spacing_mut().button_padding = vec2(10., 6.);
                        title(ui, "定时锁定");
                        ui.add(
                            Label::new(
                                RichText::new(format!("在用节点  {}", self.state.current))
                                    .color(c.muted)
                                    .size(12.5),
                            )
                            .truncate(),
                        )
                        .on_hover_text(&self.state.current);
                        for m in [15, 30, 60] {
                            if ui
                                .add_sized(
                                    [ui.available_width(), 32.],
                                    Button::new(format!("锁定 {m} 分钟")),
                                )
                                .clicked()
                            {
                                ui.close();
                                self.submit(Request::LockFor(m));
                            }
                        }
                        small(ui, c, "保留测速，暂停自动切换");
                    });
            },
        );
    }
    pub(super) fn connection_bar(&mut self, ui: &mut Ui) {
        let c = self.c;
        ui.horizontal_wrapped(|ui| {
            if self.state.locked {
                let label = if self.state.lock_until > 0 {
                    format!(
                        "锁定剩余 {} 分钟 · {} 解除",
                        ((self.state.lock_until - now()).max(0) + 59) / 60,
                        dt(self.state.lock_until, "%H:%M")
                    )
                } else {
                    "本次运行已锁定".into()
                };
                tag(ui, c, &label, c.warn);
            }
            if !self.stale() {
                if !self.state.next_check.is_empty() {
                    tag(ui, c, &self.state.next_check, c.warn);
                } else if self.tray_options.layout != 0
                    && !self.state.locked
                    && self.state.level == 0
                    && (self.state.status.contains("正常") || self.preview)
                    && self.state.last.as_ref().is_some_and(|r| {
                        r.values
                            .get(&self.state.current)
                            .is_some_and(|v| *v > 0 && *v <= r.limit)
                    })
                {
                    small(ui, c, "在用节点正常，保持当前线路");
                }
                if self.state.follows_group == Some(true) {
                    tag(ui, c, "OpenAI 随组切换", c.warn);
                }
            }
            if self.cfg.strategy.trial_until > now()
                && !self.cfg.guard()
                && ui.link("查看七天对照").clicked()
            {
                self.screen(4);
                self.report = Report::Week;
            }
        });
    }
    pub(super) fn guard_options(&mut self, ui: &mut Ui) {
        let c = self.c;
        let until = self.cfg.strategy.trial_until;
        let t = now();
        ui.set_width(ui.available_width());
        ui.horizontal_wrapped(|ui| {
            if self.draft.strategy.trial_until != until {
                tag(ui, c, "草稿 · 待保存", c.warn);
            }
            if self.draft.guard() {
                tag(
                    ui,
                    c,
                    if self.cfg.guard() {
                        "已启用"
                    } else {
                        "保存后接管切换"
                    },
                    c.ok,
                );
            } else {
                let trial = self.draft.strategy.trial_until;
                if trial > t {
                    tag(
                        ui,
                        c,
                        &format!("对照至 {}", dt(trial, "%m-%d %H:%M")),
                        c.blue,
                    );
                } else if trial > 0 {
                    tag(ui, c, "七天对照已结束", c.muted);
                }
                if button(
                    ui,
                    c,
                    if trial > t {
                        "停止对照"
                    } else {
                        "开始七天对照"
                    },
                    false,
                ) {
                    self.draft.strategy.trial_until = if trial > t { 0 } else { t + WEEK };
                }
            }
        });
        if self.draft.guard() {
            small(
                ui,
                c,
                "失败时加测，切换后 5 秒复核。延迟偏高先观察，确认连续失败可跳过冷却。更换切换方式可退出。",
            );
        } else {
            small(
                ui,
                c,
                "对照只复用已有采样，不加测、不接管切换，到期自动停止。切换方式选「连接保护」并保存后才会接管。",
            );
        }
        if until > 0 && !self.cfg.guard() {
            let elapsed = (WEEK - (until - t).clamp(0, WEEK)) as f32 / 86400.;
            let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 7.), Sense::hover());
            let width = (rect.width() + 6.) / 7.;
            for day in 0..7 {
                let bar = Rect::from_min_size(
                    rect.min + vec2(day as f32 * width, 0.),
                    vec2(width - 6., 7.),
                );
                ui.painter().rect_filled(
                    bar,
                    4,
                    if elapsed > day as f32 {
                        c.accent
                    } else {
                        c.soft
                    },
                );
            }
            let stats = &self.state.comparison;
            rule(ui, c);
            ui.horizontal_wrapped(|ui| {
                small(
                    ui,
                    c,
                    format!(
                        "同轮对照   {} 轮  ·  约 {:.1} 小时",
                        stats.n,
                        stats.seconds as f64 / 3600.
                    ),
                );
                small(
                    ui,
                    c,
                    "先按当轮所用节点统计，再做决策。快速复核的效果无法推算。",
                );
            });
            if !self.connected && !self.preview {
                small(ui, c, "后台未连接，等待刷新");
                return;
            }
            ui.spacing_mut().item_spacing.y = 4.;
            report_row(
                ui,
                c,
                &["策略", "自动切换", "每小时约", "异常采样", "其中失败"],
                true,
            );
            for (label, switch, bad, failed) in [
                (
                    "实际",
                    stats.real_changes,
                    stats.real_bad,
                    stats.real_failed,
                ),
                (
                    "保护模拟",
                    stats.proposed_changes,
                    stats.proposed_bad,
                    stats.proposed_failed,
                ),
            ] {
                let hourly = if stats.seconds == 0 {
                    "—".into()
                } else {
                    format!("{:.2} 次", switch as f64 * 3600. / stats.seconds as f64)
                };
                report_row(
                    ui,
                    c,
                    &[
                        label,
                        &format!("{switch} 次"),
                        &hourly,
                        &format!("{bad} 轮"),
                        &format!("{failed} 轮"),
                    ],
                    false,
                );
            }
            ui.add_space(12.);
            title(ui, "切回与恢复");
            let entries = [
                ("实际", &stats.real, stats.real_changes),
                ("保护模拟", &stats.proposed, stats.proposed_changes),
            ];
            report_row(
                ui,
                c,
                &[
                    "策略",
                    "10 分钟内切回",
                    "最长失败估算",
                    "下次达标",
                    "第 3 次达标",
                ],
                true,
            );
            for (name, res, n) in entries {
                let follow = res.follow.map(|[pass, all]| ratio(pass, all));
                report_row(
                    ui,
                    c,
                    &[
                        name,
                        &ratio(res.reversals, n),
                        &format!("{} 秒", res.worst_failure_secs),
                        &follow[0],
                        &follow[1],
                    ],
                    false,
                );
            }
            ui.add_space(6.);
            small(
                ui,
                c,
                "时长按有效采样间隔估计。切后仅统计能连续跟踪到该节点的样本，断档不补算。",
            );
            ui.collapsing("同轮样本明细", |ui| {
                for (name, res, n) in entries {
                    for (k, pair) in [1, 3].into_iter().zip(&res.pairs) {
                        small(ui, c, format!("{name} 第 {k} 轮  {}", pair.summary(n)));
                    }
                }
            });
        }
    }
    pub(super) fn switch_outcomes(&self, ui: &mut Ui) {
        let c = self.c;
        let t = now() - 86400;
        let mut prev: Option<&Record> = None;
        let mut back = 0;
        let mut total = 0_usize;
        let mut good = [0; 2];
        let mut count = [0; 2];
        let mut pairs = [Paired::default(), Paired::default()];
        let rows = &self.history;
        for r in &rows[rows.partition_point(|x| x.at < t)..] {
            if matches!(r.kind.as_str(), "手动切换" | "外部变更" | "切换未确认") {
                prev = None;
            }
            if r.kind != "自动切换" {
                continue;
            }
            total += 1;
            if prev.is_some_and(|x| {
                in_return_window(x.at, r.at) && x.before == r.current && x.current == r.before
            }) {
                back += 1;
            }
            prev = Some(r);
            let checks = results(rows, r);
            for (i, j) in [0, 2].into_iter().enumerate() {
                if let Some(x) = checks[j] {
                    pairs[i].add(x, &r.before, &r.current);
                    count[i] += 1;
                    good[i] += usize::from(passed(x));
                }
            }
        }
        ui.add_space(22.);
        ui.columns(4, |cols| {
            for (col, (name, value, color)) in cols.iter_mut().zip([
                ("自动切换", total.to_string(), c.text),
                (
                    "10 分钟内切回",
                    back.to_string(),
                    if back > 0 { c.accent } else { c.text },
                ),
                ("次轮达标", data::rate(good[0], count[0]), c.ok),
                ("第 3 轮达标", data::rate(good[1], count[1]), c.ok),
            ]) {
                small(col, c, name);
                col.label(
                    RichText::new(value)
                        .font(digits(self.tray_options.digits, 32.))
                        .color(color),
                );
            }
        });
        ui.add_space(20.);
        title(ui, "新旧节点同轮比较");
        report_row(
            ui,
            c,
            &[
                "常规采样",
                "两端有记录",
                "仅新达标",
                "仅旧达标",
                "未覆盖",
                "中位改善",
            ],
            true,
        );
        for (k, pair) in [1, 3].into_iter().zip(&pairs) {
            report_row(
                ui,
                c,
                &[
                    &format!("第 {k} 轮"),
                    &pair.count.to_string(),
                    &pair.only_new.to_string(),
                    &pair.only_old.to_string(),
                    &total.saturating_sub(pair.count).to_string(),
                    &pair
                        .median_gain
                        .map_or("—".to_owned(), |x| format!("{x:+.1} ms")),
                ],
                false,
            );
            small(
                ui,
                c,
                format!(
                    "失败次数    原节点 {}    新节点 {}",
                    pair.old_failed, pair.new_failed
                ),
            );
        }
        ui.add_space(18.);
        Frame::new()
            .fill(c.soft)
            .corner_radius(12)
            .inner_margin(20)
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                title(ui, "如何看改善值");
                ui.label(
                    "原节点延迟减去新节点延迟。正数表示换线后更快，只统计双方都响应的常规采样。",
                );
                small(
                    ui,
                    c,
                    "中途再次换线或数据不全时标为未覆盖。命令回读确认只代表已经切换。",
                );
            });
    }
    pub(super) fn followup_rows(&self, ui: &mut Ui, r: &Record) {
        let c = self.c;
        let checks = results(&self.history, r);
        ui.add_space(12.);
        title(ui, "切后收益");
        report_row(ui, c, &["常规采样", "原节点", "目标节点", "降低"], true);
        for j in [0, 2] {
            let label = format!("第 {} 轮", j + 1);
            if let Some(x) = checks[j]
                && let Some(&a) = x.values.get(&r.before)
            {
                let b = x.values[&r.current];
                let diff = if a > 0 && b > 0 {
                    format!("{} ms", i64::from(a) - i64::from(b))
                } else {
                    "—".into()
                };
                report_row(
                    ui,
                    c,
                    &[
                        &label,
                        &overview::latency(x, &r.before),
                        &overview::latency(x, &r.current),
                        &diff,
                    ],
                    false,
                );
            } else {
                report_row(ui, c, &[&label, "未覆盖", "—", "—"], false);
            }
        }
    }
    pub(super) fn period_quality(&self, ui: &mut Ui) {
        let c = self.c;
        title(ui, "分时段达标率");
        ui.scope(|ui| {
            let mut slots = std::collections::BTreeMap::new();
            for r in self.visible().iter().filter(|r| r.regular()) {
                let Some(at) = Local.timestamp_opt(r.at, 0).single() else {
                    continue;
                };
                let index = at.hour() as usize / 6;
                for (key, ms) in &r.values {
                    let slot = &mut slots.entry(key).or_insert([(0_usize, 0_usize); 4])[index];
                    slot.0 += usize::from(*ms > 0 && *ms <= r.limit);
                    slot.1 += 1;
                }
            }
            report_row(
                ui,
                c,
                &[
                    "节点",
                    "00 – 06 时",
                    "06 – 12 时",
                    "12 – 18 时",
                    "18 – 24 时",
                ],
                true,
            );
            for name in self.cfg.names() {
                let values = slots
                    .get(name)
                    .copied()
                    .unwrap_or_default()
                    .map(|(good, n)| ratio(good, n));
                report_row(
                    ui,
                    c,
                    &[name, &values[0], &values[1], &values[2], &values[3]],
                    false,
                );
            }
            small(
                ui,
                c,
                "按各轮当时的阈值统计，排除复核和手动测速。括号内为达标数 / 样本数。",
            );
        });
    }
    pub(super) fn native_help(&self, ui: &mut Ui) {
        let c = self.c;
        ui.scope(|ui|{
            ui.set_width(ui.available_width());
            let (s,color)=match self.state.follows_group.filter(|_|!self.stale()){
                    Some(true)=>("OpenAI 当前选择链经过受控组",c.warn),
                    Some(false)=>("OpenAI 当前选择链独立",c.ok),
                    None=>("OpenAI 选择链未确认",c.muted),
                };
                Frame::new().inner_margin(16).corner_radius(10).fill(color.gamma_multiply(0.1)).show(ui,|ui|{
                    ui.set_width(ui.available_width());
                    ui.colored_label(color,s);
                    small(ui,c,"仅管理当前订阅选定的策略组。实际请求路径取决于分流规则和代理链。");
                });
            for (i,(name,body)) in [
                ("总览布局、外观与快捷键怎么用？","可在「设置 → 外观」实时预览并切换双栏、经典卡片、仪表盘三种总览布局，以及雾蓝、暗夜、暖白主题、数字字体与动效强度。主窗口支持键盘快捷键：Ctrl+1~6 切换页面，F5 或 Ctrl+R 立即测速，Ctrl+L 锁定或解除当前节点，Ctrl+S 打开保存确认。"),
                ("托盘、Mini 与退出有什么区别？","左键托盘猫头展开或收起 Mini，右键打开快捷菜单，中键可立即测速一次。关闭主窗口或 Mini 后，后台仍会继续监测；在托盘菜单或 Mini 中确认「退出监测」时，后台托盘与主窗口会同步完全退出。"),
                ("开会、登录、上传时怎样保持连接？","在总览或 Mini 中锁定 15、30 或 60 分钟，或锁定至本次后台退出。锁定期间继续测速，只阻止本程序自动切换，到期后自动恢复。Clash 或服务商仍可能改变出口，选择链不代表真实请求路径或公网 IP。"),
                ("多订阅如何自动跟随？","在 Clash Verge / Verge Rev 更换订阅后，NekoWatch 会自动跟随并恢复对应订阅的策略、名单和历史。首次遇到新订阅时按向导确认受控策略组并挑选 2 至 16 个实际节点，之后也可在「节点 → 订阅设置」重新选择策略组。"),
                ("如何判断是否值得换策略？稳定分怎么算？","在策略页开启七天对照并保存，可在保留当前策略的前提下记录连接保护的模拟路径。稳定分取最近最多 10 次常规采样：达标率 35%，本轮速度 25%，平均速度 15%，抖动 15%，未失败比例 10%。仅「连接保护」按这套评分切线。"),
                ("全部超时、检测中断或在线更新失败怎么办？","全部节点失败时用备用网址诊断并保留当前节点，请检查本地网络、Clash 运行状态和规则模式。在线更新直接从 GitHub 公开 Releases 获取并校验 SHA-256，安装前会备份原程序至 updates/backup-*；若升级异常可从该目录恢复，个人数据保留在 data 目录。")
            ].into_iter().enumerate(){ui.add_space(6.);CollapsingHeader::new(RichText::new(name).font(font(15.))).default_open(i==0).show(ui,|ui|{small(ui,c,body);});rule(ui,c);}
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn followups_skip_extra_probes_and_break_on_unknown_selection() {
        let c = config::defaults();
        let mut r = Record::new(&c, "自动切换", "");
        r.at = 100;
        r.before = "A".into();
        r.current = "B".into();
        r.values.insert("A".into(), 610);
        r.values.insert("B".into(), 240);
        let mut rows = vec![r.clone()];
        for t in [105, 120, 165, 225, 285] {
            let mut x = r.clone();
            x.at = t;
            x.before = x.current.clone();
            x.kind = if t == 120 { "手动测速" } else { "测速" }.into();
            if t == 105 {
                x.check = "切后复核".into();
            }
            rows.push(x);
        }
        assert_eq!(
            results(&rows, &r).map(|x| x.map(|s| s.at)),
            [Some(165), Some(225), Some(285)]
        );
        rows[4].kind = "切换未确认".into();
        assert!(results(&rows, &r)[2].is_none());
    }
}
