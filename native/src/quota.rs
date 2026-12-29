//! Snapshot-based quota accounting. Never derive a new cycle from wall-clock weeks.
//! The unit is relative work per one percentage point, never a currency or a bill.
use serde_json::Value;
use std::{
    hash::{DefaultHasher, Hash, Hasher},
    time::{SystemTime, UNIX_EPOCH},
};

pub const WEEK: i64 = 604800;
const SHORT: i64 = 18000;
const SLOP: i64 = 90;
// Weekly snapshots can drift by several minutes even at unchanged usage.
const WEEK_DRIFT: u64 = 300;
pub fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
}
pub fn key(v: impl Hash) -> u64 {
    let mut h = DefaultHasher::new();
    v.hash(&mut h);
    h.finish()
}

// Preserve v1's relative input/cache/output ratios for comparable historical samples.
fn cost(model: &str, tier: &str, [input, cache, out]: [u64; 3]) -> Option<f64> {
    let (a, b, c) = match model {
        "gpt-6.3-astra" | "gpt-6.2-astra" => (8., 0.4, 40.),
        "gpt-6.2-sol" | "gpt-6.1-sol" => (2., 0.1, 10.),
        "gpt-6.1-terra" => (1., 0.05, 5.),
        "gpt-6-astra" => (10., 1., 50.),
        "gpt-6-sol" => (2., 0.2, 10.),
        "gpt-6-luna" => (0.1, 0.01, 0.5),
        "gpt-5.6-sol" | "gpt-5.5" => (5., 0.5, 30.),
        "gpt-5.6-terra" => (2., 0.2, 12.),
        "gpt-5.6-luna" => (0.2, 0.02, 1.2),
        "gpt-5.4" => (2.5, 0.25, 15.),
        _ => return None,
    };
    let multiplier = match tier {
        "priority" | "fast" => 2.,
        "ultrafast" if matches!(model, "gpt-6.2-astra" | "gpt-6.2-sol") => 6.,
        "ultrafast" => 8.,
        _ => 1.,
    };
    let (x, y) = if input > 272000 { (2., 1.5) } else { (1., 1.) };
    Some(
        (((input.checked_sub(cache)?) as f64 * a + cache as f64 * b) * x + out as f64 * c * y)
            * multiplier
            / 1e6,
    )
}

#[derive(Default, Clone, Copy, Debug, PartialEq)]
pub struct Limit {
    pub used: f64,
    pub reset: i64,
}
#[derive(Default, Clone, Copy, Debug, PartialEq)]
pub struct Row {
    pub ms: i64,
    pub plan: u64,
    pub week: Limit,
    pub short: Limit,
    pub weight: f64,
    pub steps: u32,
    pub unknown: bool,
}
#[derive(Default)]
pub struct Ledger {
    pub rows: Vec<Row>,
    pending: Row,
}
impl Ledger {
    pub fn price(&mut self, at: i64, model: &str, tier: &str, parts: Option<[u64; 3]>) {
        if model == "codex-auto-review" || model.starts_with("deepseek-") {
            return;
        }
        self.pending.ms = at / 1_000_000;
        self.pending.steps += 1;
        if let Some(n) = parts.and_then(|p| cost(model, tier, p)) {
            self.pending.weight += n
        } else {
            self.pending.unknown = true
        }
    }
    pub fn observe(&mut self, at: i64, q: &Value) {
        let mut r = std::mem::take(&mut self.pending);
        let ms = at / 1_000_000;
        if !matches!(q["limit_id"].as_str(), None | Some("" | "codex")) {
            return;
        }
        if let Some(p) = q["plan_type"].as_str().filter(|p| !p.is_empty()) {
            r.plan = key(p)
        }
        for name in ["primary", "secondary"] {
            let v = &q[name];
            let (Some(minutes), Some(used), Some(reset)) = (
                v["window_minutes"].as_i64(),
                v["used_percent"].as_f64(),
                v["resets_at"].as_i64(),
            ) else {
                continue;
            };
            if !matches!(minutes, 300 | 10080)
                || !(0.0..=100.).contains(&used)
                || reset <= ms / 1000
                || reset > ms / 1000 + 60 * minutes + 120
            {
                continue;
            }
            let limit = Limit { used, reset };
            if minutes == 300 {
                r.short = limit
            } else {
                r.week = limit
            }
        }
        if r.week.reset == 0 && r.short.reset == 0 {
            return;
        }
        // A very old unpaired request must never be carried over a log gap.
        if r.steps > 0 && (ms - r.ms).abs() > 120000 {
            r.steps = 0;
            r.weight = 0.;
            r.unknown = true
        }
        r.ms = ms;
        self.rows.push(r);
    }
}
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Summary {
    pub week: Option<Limit>,
    pub short: Option<Limit>,
    pub estimate: Option<f64>,
    pub note: &'static str,
    pub steps: u32,
    pub marks: usize,
}
impl Summary {
    pub fn expired(&self, t: i64) -> bool {
        [self.week, self.short]
            .into_iter()
            .flatten()
            .any(|l| l.reset <= t)
    }
    pub fn json(&self) -> Value {
        let limit = |v: Option<Limit>| {
            v.map(|x| serde_json::json!({"used_percent":x.used,"resets_at":x.reset}))
        };
        serde_json::json!({"week":limit(self.week),"five_hours":limit(self.short),"chat_week_percent":self.estimate,"basis":self.note,"steps":self.steps,"marks":self.marks})
    }
}

#[derive(Default)]
struct Fit {
    unit: f64,
    spread: f64,
    marks: usize,
}
fn median(xs: &mut [f64]) -> f64 {
    xs.sort_unstable_by(f64::total_cmp);
    (xs[xs.len() / 2] + xs[(xs.len() - 1) / 2]) * 0.5
}
struct Point<'a> {
    row: &'a Row,
    mine: bool,
    // Effective deadline for this replay only. Never alter the cached snapshot.
    reset: i64,
}
fn calibrate(rows: &[Point]) -> Fit {
    let mut sum = 0.;
    let mut high = -1.;
    let mut marks = Vec::new();
    let mut rates = Vec::new();
    let mut count = 0;
    for point in rows {
        let p = point.row;
        let used = p.week.used;
        if p.unknown || (high >= 0. && used - high > 1.01) {
            marks.clear()
        }
        if high >= 0.
            && used > high
            && used < 100.
            && !p.unknown
            && marks.last().is_none_or(|(n, _)| used - n >= 0.5)
        {
            for &(level, prev) in marks.iter().rev() {
                let delta = used - level;
                if delta > 10. {
                    break;
                }
                if delta >= 1. && sum > prev {
                    rates.push((sum - prev) / delta)
                }
            }
            marks.push((used, sum));
            count += 1;
        }
        if used > high {
            high = used
        }
        sum += p.weight;
    }
    if rates.is_empty() {
        return Fit::default();
    }
    let unit = median(&mut rates);
    for n in &mut rates {
        *n = (*n - unit).abs()
    }
    Fit {
        unit,
        spread: median(&mut rates) / unit,
        marks: count,
    }
}

fn compatible(a: u64, b: u64) -> bool {
    a == 0 || b == 0 || a == b
}
fn split(rows: &[Point]) -> (usize, u64) {
    let Some(last) = rows.last() else {
        return (0, 0);
    };
    let mut plan = last.row.plan;
    let mut start = rows.len() - 1;
    for i in (0..start).rev() {
        let p = rows[i].row;
        let next = rows[i + 1].row;
        if rows[i].reset.abs_diff(last.reset) > SLOP as u64
            || !compatible(plan, p.plan)
            || (p.week.used > next.week.used + 0.001
                && (p.week.used - next.week.used > 1.01 || next.ms - p.ms > 90000))
        {
            break;
        }
        if plan == 0 {
            plan = p.plan
        }
        start = i;
    }
    (start, plan)
}

// Keep independent histories for weekly and five-hour windows. A notification
// from an already superseded deadline can arrive after the replacement.
#[derive(Default)]
struct Deadlines {
    old: Vec<i64>,
    current: Limit,
    confirmed: bool,
    plan: u64,
}
impl Deadlines {
    fn accept(&mut self, mut limit: Limit, plan: u64, weekly_at: Option<i64>) -> Option<Limit> {
        if !compatible(plan, self.plan) {
            *self = Self::default();
        }
        if plan != 0 {
            self.plan = plan
        }
        if limit.reset == 0
            || self
                .old
                .iter()
                .any(|&e| e.abs_diff(limit.reset) <= SLOP as u64)
        {
            return None;
        }
        let current = self.current;
        let drift = current.reset.abs_diff(limit.reset);
        // Check retired deadlines first. A late pre-reset snapshot can have higher
        // usage, but must never be folded into the replacement window.
        if self.confirmed
            && weekly_at.is_some_and(|at| at < current.reset)
            && drift > SLOP as u64
            && drift <= WEEK_DRIFT
            && limit.used >= current.used
        {
            limit.reset = current.reset;
        }
        self.confirmed = current.reset != 0 && current.reset.abs_diff(limit.reset) <= SLOP as u64;
        if current.reset != 0 && !self.confirmed {
            if self.old.len() >= 16 {
                self.old.remove(0);
            }
            self.old.push(current.reset);
        }
        self.current = limit;
        Some(limit)
    }
}

pub fn compute(local: &[Row], others: &[Row], now: i64) -> Summary {
    let mut rows: Vec<_> = local
        .iter()
        .map(|r| (r, true))
        .chain(others.iter().map(|r| (r, false)))
        .filter(|(r, _)| r.ms / 1000 >= now - WEEK * 2 - 120 && r.ms / 1000 <= now + 60)
        .map(|(row, mine)| Point {
            row,
            mine,
            reset: row.week.reset,
        })
        .collect();
    rows.sort_by_key(|p| p.row.ms);
    let mut result = Summary {
        note: "等待周额度快照",
        ..Default::default()
    };
    let plan = rows
        .iter()
        .rev()
        .find_map(|p| (p.row.plan != 0).then_some(p.row.plan))
        .unwrap_or(0);
    let mut weekly = Deadlines::default();
    let mut short = Deadlines::default();
    rows.retain_mut(|point| {
        let r = point.row;
        if !compatible(r.plan, short.plan) {
            result.short = None;
        }
        if let Some(limit) = short.accept(r.short, r.plan, None) {
            result.short = (limit.reset > now && limit.reset <= now + SHORT + 180).then_some(limit);
        }
        let Some(week) = weekly.accept(r.week, r.plan, Some(r.ms / 1000)) else {
            return false;
        };
        point.reset = week.reset;
        true
    });
    let Some(last) = rows.last() else {
        return result;
    };
    if last.reset <= now || !compatible(last.row.plan, plan) {
        result.note = "等待新周期快照";
        return result;
    }

    let (start, plan) = split(&rows);
    let cycle = &rows[start..];
    let mut latest = Limit {
        reset: last.reset,
        used: last.row.week.used,
    };
    for point in cycle
        .iter()
        .rev()
        .take_while(|p| last.row.ms - p.row.ms <= 90000)
    {
        latest.used = latest.used.max(point.row.week.used)
    }
    result.week = Some(latest);
    let mut weight = 0.;
    let mut unknown = false;
    for point in cycle {
        if point.mine {
            let p = point.row;
            result.steps += p.steps;
            weight += p.weight;
            unknown |= p.unknown
        }
    }
    let mut fit = calibrate(cycle);
    let mut prior = false;
    // Borrow only the conversion coefficient, never steps or consumed points.
    // An early reset can replace an unexpired deadline. Require the same identified plan.
    if fit.marks < 4 && start > 0 && plan != 0 {
        let (prev, old_plan) = split(&rows[..start]);
        let old = &rows[start - 1];
        if old_plan == plan
            && last.reset > old.reset + SLOP
            && last.reset - old.reset <= WEEK + SLOP
        {
            let baseline = calibrate(&rows[prev..start]);
            if baseline.marks >= 6 && baseline.spread < 0.25 && baseline.unit > 0. {
                fit = baseline;
                prior = true;
            }
        }
    }
    result.marks = fit.marks;
    result.note = if unknown {
        "本聊用量字段不全"
    } else if result.steps == 0 {
        "本周期暂无本聊记录"
    } else if fit.marks < 3 || fit.unit <= 0. {
        "等待额度变化校准"
    } else if fit.spread > 0.45 || weight / fit.unit > 100. || weight / fit.unit > latest.used + 1.0
    {
        "样本波动过大"
    } else {
        result.estimate = Some(weight / fit.unit);
        if prior {
            "上周期系数暂估"
        } else if fit.marks < 5 {
            "本周期初步校准"
        } else {
            "本周期自动校准"
        }
    };
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    #[ignore = "reads local quota snapshots for the selected account"]
    fn replay_local_quota_history() {
        let id = std::env::var("CODEX_THREAD_ID").unwrap();
        let path = crate::route::resolve(&id).expect("no local rollout");
        let mut reader = crate::data::Reader::open(&path, &id).unwrap();
        while reader.advance(4 * 1024 * 1024).unwrap() {}
        let mut rows = crate::history::History::check(&id);
        rows.extend_from_slice(reader.rows());
        let end = now();
        rows.retain(|r| r.ms / 1000 >= end - 2 * WEEK && r.ms / 1000 <= end);
        rows.sort_by_key(|r| r.ms);
        assert!(!rows.is_empty());
        let mut counts = [0; 2];
        for pair in rows.windows(2) {
            let (a, b) = (pair[0], pair[1]);
            if !compatible(a.plan, b.plan) {
                continue;
            }
            for (i, (old, new)) in [(a.week, b.week), (a.short, b.short)]
                .into_iter()
                .enumerate()
            {
                if old.reset == 0 || new.reset <= old.reset + SLOP {
                    continue;
                }
                let mut late = a;
                late.ms = b.ms + 1;
                let s = compute(&[a], &[b, late], b.ms / 1000);
                if i == 0 {
                    assert_eq!(s.week, Some(new));
                    assert_eq!(s.steps, 0);
                    assert!(compute(&[a], &[], old.reset).week.is_none());
                } else {
                    assert_eq!(s.short, Some(new));
                    assert!(compute(&[a], &[], old.reset).short.is_none());
                }
                counts[i] += 1;
            }
        }
        println!(
            "numeric snapshots={} weekly transitions={} short transitions={}",
            rows.len(),
            counts[0],
            counts[1]
        );
    }
    fn sample(t: i64, reset: i64, used: f64, weight: f64) -> Row {
        Row {
            ms: t * 1000,
            plan: 1,
            week: Limit { used, reset },
            weight,
            steps: 1,
            ..Default::default()
        }
    }
    fn past() -> Vec<Row> {
        (0..=9)
            .map(|i| sample(1000 + i, 400000, i as f64, 10.))
            .collect()
    }
    #[test]
    fn weekly_deadline_spike_keeps_chat_steps_and_later_snapshots() {
        for offset in [96, 217, -131] {
            let mut spike = sample(1042, 400000 + offset, 9., 1.);
            spike.plan = 0;
            spike.short = Limit {
                used: 7.,
                reset: 9000,
            };
            let before = compute(&[spike], &past(), 1042);
            assert_eq!(before.week.unwrap().reset, 400000);
            assert_eq!(before.estimate, Some(0.1));
            let after = sample(1049, 400001, 10., 2.);
            let s = compute(&[spike, after], &past(), 1050);
            assert_eq!(s.week, Some(after.week));
            assert_eq!(s.short, Some(spike.short));
            assert_eq!(s.steps, 2);
            assert_eq!(s.estimate, Some(0.3));
            let peer = compute(&[after], &[past(), vec![spike]].concat(), 1050);
            assert_eq!(peer.steps, 1);
            assert_eq!(peer.estimate, Some(0.2));
        }
    }
    #[test]
    fn nearby_real_reset_rejects_late_old_week() {
        let new = sample(1042, 400096, 0., 2.);
        let confirmed = sample(1046, 400096, 0., 1.);
        let late = sample(1049, 400000, 9., 10.);
        let s = compute(&[new, confirmed, late], &past(), 1050);
        assert_eq!(s.week, Some(new.week));
        assert_eq!(s.steps, 2);
        assert_eq!(s.estimate, Some(0.3));
    }
    #[test]
    fn weekly_drift_does_not_cross_plan_expiry_or_window_boundaries() {
        for (time, delta, plan) in [(1042, 96, 2), (400001, 96, 1), (1042, 301, 1)] {
            let mut next = sample(time, 400000 + delta, 9., 1.);
            next.plan = plan;
            let s = compute(&[next], &past(), time);
            assert_eq!(s.week, Some(next.week));
            assert_eq!(s.steps, 1);
            assert_eq!(s.marks > 0, plan == 1);
        }
        let mut rows = past();
        for row in &mut rows {
            row.short = Limit {
                used: 3.,
                reset: 8000,
            };
        }
        rows[9].short.reset += 96;
        assert_eq!(compute(&rows, &[], 1010).short, Some(rows[9].short));
    }
    #[test]
    fn short_reset_rejects_delayed_snapshot_without_resetting_week() {
        let mut rows = past();
        rows[7].short = Limit {
            used: 90.,
            reset: 8000,
        };
        rows[8].short = Limit {
            used: 1.,
            reset: 17000,
        };
        rows[9].short = Limit {
            used: 92.,
            reset: 8007,
        };
        let s = compute(&rows, &[], 1010);
        assert_eq!(s.short.unwrap().used, 1.);
        assert_eq!(s.week.unwrap().used, 9.);
        assert_eq!(s.steps, 10);
        assert_eq!(compute(&rows, &[], 17000).short, None);
    }
    #[test]
    fn delayed_old_deadline_cannot_restore_pre_reset_spend() {
        let mut rows = past();
        rows.push(sample(2000, 501000, 0., 1.));
        rows.push(sample(2001, 400000, 10., 1.));
        let s = compute(&rows, &[], 2001);
        assert_eq!(s.week.unwrap().reset, 501000);
        assert_eq!(s.steps, 1);
    }
    #[test]
    fn early_reset_borrows_only_rate_and_groups_jitter() {
        let mut local = past();
        local.extend([sample(2000, 500000, 0., 1.), sample(2010, 500007, 0., 2.)]);
        let s = compute(&local, &[], 2010);
        assert_eq!(s.estimate, Some(0.3));
        assert_eq!(s.steps, 2);
        assert_eq!(s.week.unwrap().used, 0.);
        assert_eq!(s.note, "上周期系数暂估");
    }
    #[test]
    fn scheduled_rollover_and_expiry() {
        let mut h = past();
        assert_eq!(compute(&h, &[], 400000).week, None);
        h.push(sample(400030, 400030 + WEEK, 0., 1.));
        assert_eq!(compute(&h, &[], 400030).estimate, Some(0.1));
        assert_eq!(compute(&h, &[], 400030 + WEEK).estimate, None);
    }
    #[test]
    fn peer_reset_clears_inactive_chat() {
        let s = compute(&past(), &[sample(2000, 510000, 0., 1.)], 2001);
        assert_eq!((s.steps, s.estimate), (0, None));
        assert_eq!(s.week.unwrap().reset, 510000);
    }
    #[test]
    fn plan_change_and_unknown_models_do_not_borrow() {
        for plan in [0, 2] {
            let mut other = sample(2000, 510000, 0., 1.);
            other.plan = plan;
            assert_eq!(compute(&[other], &past(), 2001).estimate, None);
        }
        let mut r = sample(2000, 500000, 0., 1.);
        r.unknown = true;
        assert_eq!(compute(&[r], &past(), 2001).estimate, None);
    }
    #[test]
    fn current_rate_supersedes_baseline() {
        let mut others = past();
        others.extend((0..=5).map(|i| sample(2000 + i, 510000, i as f64, 20.)));
        let result = compute(&[sample(2010, 510000, 5., 5.)], &others, 2010);
        assert_eq!(result.note, "本周期自动校准");
        assert_eq!(result.estimate, Some(0.25));
    }
    #[test]
    fn interleaved_small_regression_is_not_a_reset() {
        let mut rows = past();
        rows.push(sample(1015, 400000, 8., 1.));
        let s = compute(&rows, &[], 1020);
        assert_eq!((s.steps, s.week.unwrap().used), (11, 9.));
        rows.push(sample(1060, 400000, 0., 1.));
        let after = compute(&rows, &[], 1061);
        assert_eq!((after.steps, after.estimate), (1, None));
    }
    #[test]
    fn windows_by_duration_and_expire_independently() {
        let mut l = Ledger::default();
        let v = json!({"primary":{"window_minutes":10080,"used_percent":11,"resets_at":350000},"secondary":{"window_minutes":300,"used_percent":46,"resets_at":10000}});
        l.observe(1_000_000_000_000, &v);
        assert_eq!(compute(&l.rows, &[], 1000).short.unwrap().used, 46.);
        let s = compute(&l.rows, &[], 10000);
        assert_eq!(s.short, None);
        assert_eq!(s.week.unwrap().used, 11.);
        let mut swapped = v.clone();
        swapped["primary"] = v["secondary"].clone();
        swapped["secondary"] = v["primary"].clone();
        l.observe(1_000_000_000_000, &swapped);
        assert_eq!(l.rows[0], l.rows[1]);
    }
    #[test]
    fn invalid_limits_are_not_zero_and_never_carry_pending_usage() {
        let mut l = Ledger::default();
        l.price(
            1_000_000_000_000,
            "gpt-6.3-astra",
            "",
            Some([10000, 2000, 10]),
        );
        let mut q = json!({"limit_id":"other","primary":{"window_minutes":10080,"used_percent":0,"resets_at":300000}});
        l.observe(1_000_000_000_000, &q);
        q["limit_id"] = json!("codex");
        q["primary"]["used_percent"] = json!(120);
        l.observe(1_001_000_000_000, &q);
        assert!(l.rows.is_empty());
        q["primary"]["used_percent"] = json!(0);
        l.observe(1_002_000_000_000, &q);
        assert_eq!(l.rows[0].steps, 0);
    }
    #[test]
    fn new_cycle_is_calibrating_without_evidence() {
        let s = compute(&[sample(1000, 400000, 0., 1.)], &[], 1000);
        assert_eq!(s.estimate, None);
        assert_eq!(s.short, None);
        assert_eq!(s.note, "等待额度变化校准");
    }
    #[test]
    fn cache_is_not_charged_twice() {
        let regular = cost("gpt-6.3-astra", "", [1000, 1000, 0]).unwrap();
        assert_eq!(regular, 0.0004);
        assert_eq!(
            cost("gpt-6.3-astra", "fast", [1000, 1000, 0]),
            Some(regular * 2.)
        );
        assert_eq!(cost("other", "", [100, 10, 1]), None);
    }
}
