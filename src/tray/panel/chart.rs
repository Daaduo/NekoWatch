use super::*;
type Point = (f32, f32);
#[derive(Default)]
pub(super) struct Trace {
    pub(super) peak: u32,
    runs: Vec<Vec<Point>>,
    errors: Vec<f32>,
    last: Option<Point>,
}
pub(super) fn trace(
    s: &DisplayState,
    name: &str,
    from: i64,
    secs: i64,
    [x, y, w, h]: BoxF,
) -> Trace {
    let rows = &s.history[s.history.partition_point(|r| r.at < from)..];
    let mut t = Trace::default();
    let peak = rows
        .iter()
        .filter(|r| r.regular())
        .filter_map(|r| r.values.get(name))
        .copied()
        .max()
        .unwrap_or(0)
        .max(320);
    let peak = if w > 200. {
        peak.saturating_add(peak / 10)
    } else {
        peak
    };
    t.peak = peak;
    let mut line = Vec::new();
    let mut prev = 0;
    for r in rows.iter().filter(|r| r.regular()) {
        let px = x + w * ((r.at - from) as f32 / secs as f32).clamp(0., 1.);
        let ms = r.values.get(name).copied();
        if (ms.unwrap_or(0) == 0 || r.elapsed_since(prev).is_none()) && !line.is_empty() {
            t.runs.push(std::mem::take(&mut line));
        }
        t.last = None;
        match ms {
            Some(0) => t.errors.push(px),
            Some(v) => {
                let p = (px, y + h * (1. - v as f32 / peak as f32));
                line.push(p);
                t.last = Some(p);
            }
            None => {}
        }
        prev = r.at;
    }
    if !line.is_empty() {
        t.runs.push(line);
    }
    t
}
pub(super) fn spark(c: &Canvas, s: &DisplayState, n: &str, r: BoxF, color: u32, bad: u32) {
    let t = trace(s, n, now() - 900, 900, r);
    t.draw(c, r, color, bad);
}
impl Trace {
    pub(super) fn draw(&self, c: &Canvas, [x, y, w, h]: BoxF, color: u32, bad: u32) {
        let large = w > 125.;
        let t = self;
        if t.runs.is_empty() && t.errors.is_empty() {
            for i in 0..8 {
                let at = x + w * i as f32 / 8.;
                c.line((at, y + h / 2.), (at + 3., y + h / 2.), 1., color);
            }
            return;
        }
        if large && h > 0. && t.runs.iter().any(|line| line.len() >= 2) {
            // Keep the stroke usable even if the optional fill is unavailable.
            let _ = c.shade_trace(&t.runs, y, y + h, color);
        }
        for line in &t.runs {
            let radius = if large { 1.0 } else { 0.78 };
            for v in line.windows(2) {
                c.line(v[0], v[1], 2. * radius, color);
            }
            for &(a, b) in line {
                c.circle(a, b, if line.len() == 1 { 1.65 } else { radius }, color);
            }
        }
        for &at in &t.errors {
            let d = if large { 2.6 } else { 1.8 };
            c.line((at - d, y + h - 2. * d), (at + d, y + h), 1.45, bad);
            c.line((at - d, y + h), (at + d, y + h - 2. * d), 1.45, bad);
        }
        if let Some((a, b)) = t.last {
            c.circle(a, b, if large { 3.1 } else { 2.2 }, color);
        }
    }
}
pub(super) fn probe(
    s: &DisplayState,
    n: &str,
    end: i64,
    x: f32,
    r: BoxF,
) -> Option<(f32, u32, String)> {
    let [left, _, width, _] = r;
    let start = end - 900;
    let at = start + ((x - left) / width * 900.).round() as i64;
    let rows = &s.history[s.history.partition_point(|v| v.at < start)..];
    let row = rows
        .iter()
        .filter(|v| v.regular() && v.values.contains_key(n))
        .min_by_key(|v| v.at.abs_diff(at))?;
    if row.at.abs_diff(at) > (row.interval / 2 + 5) {
        return None;
    }
    let px = left + width * ((row.at - start) as f32 / 900.).clamp(0., 1.);
    let ms = row.values[n];
    let val = if ms == 0 {
        row.errors
            .get(n)
            .map_or("失败".to_owned(), |why| model::compact(why, 8))
    } else {
        reading(Some(ms))
    };
    Some((px, ms, format!("{}  {val}", dt(row.at, "%T"))))
}
#[cfg(test)]
mod tests {
    use super::*;
    use clash_node_watch::store::Record;
    #[test]
    fn failures_and_gaps_are_not_connected() {
        let mut state = DisplayState::default();
        for (t, m) in [
            (100, 240),
            (160, 270),
            (220, 0),
            (280, 400),
            (640, 275),
            (700, 0),
        ] {
            let mut r = Record {
                at: t,
                interval: 60,
                ..Default::default()
            };
            r.values.insert("A".to_string(), m);
            std::sync::Arc::make_mut(&mut state.history).push(r);
        }
        let t = trace(&state, "A", 100, 600, [0., 0., 100., 30.]);
        assert_eq!(t.runs.iter().map(Vec::len).collect::<Vec<_>>(), [2, 1, 1]);
        assert_eq!(t.errors.len(), 2);
        assert!(t.last.is_none());
        let rect = [0., 0., 900., 80.];
        assert_eq!(probe(&state, "A", 1000, 60., rect).unwrap().1, 270);
        assert_eq!(probe(&state, "A", 1000, 120., rect).unwrap().1, 0);
        assert!(probe(&state, "A", 1000, 350., rect).is_none());
        assert!(probe(&state, "A", 2600, 0., rect).is_none());
    }
}
