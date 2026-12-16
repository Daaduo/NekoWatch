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
            return ("次轮改善".into(), c.muted);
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
            } else {
                ui.add_enabled_ui(
                    self.connected
                        && !self.busy
                        && !self.state.busy
                        && !self.state.current.is_empty(),
                    |ui| {
                        ui.menu_button("定时锁定", |ui| {
                            small(ui, c, format!("在用节点  {}", self.state.current));
                            for m in [15, 30, 60] {
                                if ui.button(format!("锁定 {m} 分钟")).clicked() {
                                    ui.close();
                                    self.submit(Request::LockFor(m));
                                }
                            }
                            small(ui, c, "保留测速，暂停自动切换");
                        });
                    },
                );
            }
            if !self.stale() {
                if !self.state.next_check.is_empty() {
                    tag(ui, c, &self.state.next_check, c.warn);
                } else if !self.state.locked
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
            }
        });
    }
    pub(super) fn guard_options(&mut self, ui: &mut Ui) {
        let c = self.c;
        let until = self.cfg.strategy.trial_until;
        let t = now();
        c.card().show(ui,|ui|{
            ui.set_width(ui.available_width());
            ui.horizontal_wrapped(|ui|{
                heading(ui,c,6,if self.draft.guard(){"连接保护"}else{"七天对照"});
                if self.draft.strategy.trial_until!=until {tag(ui,c,"草稿 · 待保存",c.warn);}
                if self.draft.guard() {
                    tag(ui,c,if self.cfg.guard(){"已启用"}else{"保存后接管切换"},c.ok);
                }else{
                    let trial=self.draft.strategy.trial_until;
                    if trial>t{
                        tag(ui,c,&format!("对照至 {}",dt(trial,"%m-%d %H:%M")),c.blue);
                    }else if trial>0{tag(ui,c,"七天对照已结束",c.muted);}
                    if button(ui,c,if trial>t{"停止对照"}else{"开始七天对照"},false){
                        self.draft.strategy.trial_until=if trial>t{0}else{t+WEEK};
                    }

                }
            });
            if self.draft.guard(){
                small(ui,c,"失败时加测，切换后 5 秒复核。延迟偏高先观察，确认连续失败可跳过冷却。更换切换方式可退出。");
            }else{
                small(ui,c,"对照只复用已有采样，不加测、不接管切换，到期自动停止。切换方式选「连接保护」并保存后才会接管。");
            }
            if until>0 && !self.cfg.guard(){
                let stats=&self.state.comparison;
                rule(ui,c);
                ui.horizontal_wrapped(|ui|{
                    small(ui,c,format!("同轮对照   {} 轮  ·  约 {:.1} 小时",stats.n,stats.seconds as f64/3600.));
                    small(ui,c,"先按当轮所用节点统计，再做决策。快速复核的效果无法推算。");
                });
                if !self.connected && !self.preview { small(ui,c,"后台未连接，等待刷新");return; }
                egui::Grid::new("observe-week").num_columns(5).min_col_width((ui.available_width()/5.-14.).max(80.)).show(ui,|ui|{
                    for text in ["策略","自动切换","每小时约","异常采样","其中失败"]{small(ui,c,text);}
                    ui.end_row();
                    for (label,switch,bad,failed) in [("实际",stats.real_changes,stats.real_bad,stats.real_failed),("保护模拟",stats.proposed_changes,stats.proposed_bad,stats.proposed_failed)]{
                        ui.strong(label);
                        ui.label(format!("{switch} 次"));
                        ui.label(if stats.seconds==0{"—".into()}else{format!("{:.2} 次",switch as f64*3600./stats.seconds as f64)});
                        ui.label(format!("{bad} 轮"));
                        ui.label(format!("{failed} 轮"));
                        ui.end_row();
                    }
                });
                ui.collapsing("切回比例、最长连续失败和切后达标率",|ui|{
                    Grid::new("week-detail").num_columns(5).min_col_width((ui.available_width()/5.-14.).max(80.)).show(ui,|ui|{
                        for text in ["策略","10 分钟内切回","最长失败估算","下次达标","第 3 次达标"]{small(ui,c,text);}
                        ui.end_row();
                        for (name,res,n) in [("实际",&stats.real,stats.real_changes),("保护模拟",&stats.proposed,stats.proposed_changes)]{
                            ui.label(name);
                            ui.label(ratio(res.reversals,n));
                            ui.label(format!("{} 秒",res.worst_failure_secs));
                            for [pass,all] in res.follow{ui.label(ratio(pass,all));}
                            ui.end_row();
                        }
                    });
                    for (name,res,n) in [("实际",&stats.real,stats.real_changes),("保护模拟",&stats.proposed,stats.proposed_changes)]{
                        for (k,pair) in [1,3].into_iter().zip(&res.pairs){
                            small(ui,c,format!("{name} 第 {k} 轮  {}",pair.summary(n)));
                        }
                    }
                    small(ui,c,"时长按有效采样间隔估计。切后仅统计能连续跟踪到该节点的样本，断档不补算。");
                });
            }
        });
    }
    pub(super) fn switch_outcomes(&self, ui: &mut Ui) {
        let c = self.c;
        let t = now() - 86400;
        let mut prev: Option<&Record> = None;
        let mut back = 0;
        let mut total = 0;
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
        ui.horizontal_wrapped(|ui| {
            heading(ui, c, 3, "近 24 小时");
            small(ui, c, format!("自动 {total} 次"));
            tag(
                ui,
                c,
                &format!("10 分钟内切回 {back} 次"),
                if back > 0 { c.warn } else { c.muted },
            );
            for (i, k) in ["下次", "第 3 次"].iter().enumerate() {
                small(ui, c, format!("{k}采样达标  {}", ratio(good[i], count[i])));
            }
        });
        ui.collapsing("切后收益 · 新旧节点同轮比较", |ui| {
            for (k, pair) in [1, 3].into_iter().zip(&pairs) {
                small(ui, c, format!("第 {k} 轮   {}", pair.summary(total)));
            }
            small(
                ui,
                c,
                "中位改善按原节点减新节点计算，只取双方均有响应的常规采样。正数表示延迟降低。",
            );
        });
    }
    pub(super) fn followup_rows(&self, ui: &mut Ui, r: &Record) {
        let c = self.c;
        let checks = results(&self.history, r);
        for j in [0, 2] {
            let label = if let Some(x) = checks[j]
                && x.values.contains_key(&r.before)
            {
                format!(
                    "+{} 秒    原 {}    新 {}",
                    x.at - r.at,
                    overview::latency(x, &r.before),
                    overview::latency(x, &r.current)
                )
            } else {
                "未覆盖".into()
            };
            small(ui, c, format!("切后第 {} 轮    {label}", j + 1));
        }
    }
    pub(super) fn period_quality(&self, ui: &mut Ui) {
        let c = self.c;
        ui.collapsing(
            "分时段达标率   ·   按本地时间查看当前范围",
            |ui| {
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
                Grid::new("hour-result")
                    .striped(true)
                    .min_col_width((ui.available_width() / 5. - 14.).max(82.))
                    .show(ui, |ui| {
                        for label in ["节点", "00 – 06", "06 – 12", "12 – 18", "18 – 24"]
                        {
                            small(ui, c, label);
                        }
                        ui.end_row();
                        for name in self.cfg.names() {
                            ui.label(name);
                            for (good, n) in slots.get(name).copied().unwrap_or_default() {
                                ui.label(ratio(good, n));
                            }
                            ui.end_row();
                        }
                    });
                small(
                    ui,
                    c,
                    "按各轮当时的阈值统计，排除复核和手动测速。括号内为达标数 / 样本数。",
                );
            },
        );
    }
    pub(super) fn native_help(&self, ui: &mut Ui) {
        let c = self.c;
        c.card().show(ui,|ui|{
            ui.set_width(ui.available_width());
            ui.horizontal_wrapped(|ui|{
                heading(ui,c,5,"使用帮助");
                let (s,color)=match self.state.follows_group.filter(|_|!self.stale()){
                    Some(true)=>("OpenAI 当前选择链经过节点选择",c.warn),
                    Some(false)=>("OpenAI 当前选择链独立",c.ok),
                    None=>("OpenAI 选择链未确认",c.muted),
                };
                tag(ui,c,s,color);
            });
            for (name,body) in [
                ("开会、登录、上传时怎样保持连接？","在总览或 Mini 中锁定 15、30 或 60 分钟。锁定期间继续测速，只阻止本程序自动切换。也可以锁定至本次后台退出。Clash 或服务商仍可能改变出口，选择链不代表真实请求路径或公网 IP。"),
                ("如何判断是否值得换策略？","在策略中开始七天对照并保存。对比自动切换、异常轮数和其中的失败数。切换减少而失败增多时，建议继续保留原策略。对照只使用现有样本，启用连接保护后才会额外复核。"),
                ("稳定分和备选节点怎么算？","取最近最多 10 次采样。达标率占 35%，本轮速度 25%，平均速度 15%，抖动 15%，未失败比例 10%。备选排除当前节点和本轮未达标节点，先选优先组。只有连接保护按这套评分切换。"),
                ("全部超时、检测中断或无法切换怎么办？","全部失败时用备用网址诊断，保留当前节点。请检查本地网络、Clash Verge 运行状态和选择组。锁定、暂停、手动选到名单外或无健康候选时不会自动切换。重启后台将解除本次锁定。")
            ]{ui.collapsing(name,|ui|{guide(ui,c,body);});}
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
