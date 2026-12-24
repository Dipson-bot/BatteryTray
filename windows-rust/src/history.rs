//! Battery history of one device in %LOCALAPPDATA%\BatteryTray: "utc-ticks,percent,charging,active-seconds" per
//! line, kept 7 days. active-seconds = time the device was in use since the previous point (0 when unknown).
use std::{fs, io::Write, path::PathBuf};
use windows::Win32::{Foundation::*, System::{SystemInformation::GetSystemTimeAsFileTime, Time::*}};

/// 100 ns ticks since year 1, UTC: the unit the files have always used.
pub type Ticks = i64;
pub const SEC: Ticks = 10_000_000;
pub const HOUR: Ticks = 3600 * SEC;
pub const DAY: Ticks = 24 * HOUR;
const FILETIME_BASE: Ticks = 504_911_232_000_000_000; // year 1601 in ticks

pub fn now() -> Ticks {
    let f = unsafe { GetSystemTimeAsFileTime() };
    ((f.dwHighDateTime as i64) << 32 | f.dwLowDateTime as i64) + FILETIME_BASE
}

pub fn hours(from: Ticks, to: Ticks) -> f64 { (to - from) as f64 / HOUR as f64 }

/// "27 Nov 2026" in local time, with ", 14:05" when asked.
pub fn date(t: Ticks, time: bool) -> String {
    let f = (t - FILETIME_BASE).max(0) as u64;
    let f = FILETIME { dwLowDateTime: f as u32, dwHighDateTime: (f >> 32) as u32 };
    let (mut utc, mut l) = (SYSTEMTIME::default(), SYSTEMTIME::default());
    unsafe {
        let _ = FileTimeToSystemTime(&f, &mut utc);
        let _ = SystemTimeToTzSpecificLocalTime(None, &utc, &mut l);
    }
    const M: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    let d = format!("{} {} {}", l.wDay, M[(l.wMonth.max(1) as usize - 1) % 12], l.wYear);
    if time { format!("{d}, {:02}:{:02}", l.wHour, l.wMinute) } else { d }
}

#[derive(Clone, Copy, Debug)]
pub struct Point { pub t: Ticks, pub pct: i32, pub charging: bool, pub active: i32 }

/// A rise of at least this much (or the charging flag) means the device was charged; smaller rises are reading
/// noise. Devices that report in steps (10%, 20%...) flip between two levels, so a charge must also be at least
/// two of the device's own steps.
const CHARGE_RISE: i32 = 10;
const MIN: Ticks = 60 * SEC;

/// The device's step: the smallest change seen between two readings (1 for devices that report every percent).
fn step(pts: &[Point]) -> i32 {
    pts.windows(2).map(|w| (w[1].pct - w[0].pct).abs()).filter(|d| *d > 0).min().unwrap_or(1)
}
fn rise_for(pts: &[Point]) -> i32 { CHARGE_RISE.max(2 * step(pts)) }

/// The level the device really had at each reading: the median over the time around it. Some keyboards swing 10%
/// within seconds and some mice report a wrong level for a moment after connecting; learning from single readings
/// would see a charge in every swing. Devices with coarse steps only flip between neighbours and may drain within
/// an hour (earbuds), so they get a short window. Sessions (gaps over 30 min) are not mixed.
fn settled(pts: &[Point]) -> Vec<Point> {
    let window = if step(pts) >= 5 { 5 * MIN } else { SETTLE };
    let weight = |i: usize| pts.get(i + 1).map_or(20 * SEC, |n| (n.t - pts[i].t).clamp(SEC, 10 * MIN));
    let joined = |i: usize| pts[i].t - pts[i - 1].t <= 30 * MIN;
    (0..pts.len()).map(|i| {
        let (mut a, mut b) = (i, i);
        while a > 0 && joined(a) && pts[i].t - pts[a - 1].t <= window { a -= 1 }
        while b + 1 < pts.len() && joined(b + 1) && pts[b + 1].t - pts[i].t <= window { b += 1 }
        let mut w: Vec<(i32, Ticks)> = (a..=b).map(|k| (pts[k].pct, weight(k))).collect();
        w.sort_unstable();
        let half = w.iter().map(|x| x.1).sum::<Ticks>() / 2;
        let mut sum = 0;
        let pct = w.iter().find(|x| { sum += x.1; sum >= half }).map_or(pts[i].pct, |x| x.0);
        Point { pct, ..pts[i] }
    }).collect()
}
const SETTLE: Ticks = 30 * MIN;

/// One discharge: from a charge down to the next charge (or now). Reached = the first point at the final level:
/// devices that report in steps sit on a level for days, so the drain is measured up to when the level was
/// reached, not up to now. reached_use = hours of use until then.
pub struct Stretch { pub from: Point, pub to: Point, pub use_hours: f64, pub ended_by_charge: bool, reached: Point, reached_use: f64 }
impl Stretch {
    pub fn hours(&self) -> f64 { hours(self.from.t, self.to.t) }
    pub fn drop(&self) -> i32 { self.from.pct - self.to.pct }
    fn rate_hours(&self) -> f64 { hours(self.from.t, self.reached.t) }
}

/// Splits the history at every charge into discharge stretches.
pub fn stretches(pts: &[Point]) -> Vec<Stretch> {
    let mut r = Vec::new();
    let Some(first) = pts.first() else { return r };
    let (rise, mut start, mut low) = (rise_for(pts), 0, first.pct);
    for i in 1..=pts.len() {
        // a charge: the charging flag, or a rise of at least two steps above the lowest level since the last one
        let charge = i < pts.len() && (pts[i].charging || pts[i].pct - low >= rise);
        if i < pts.len() {
            low = if charge { pts[i].pct } else { low.min(pts[i].pct) };
            if !charge { continue }
        }
        if i - 1 > start {
            let last = pts[i - 1];
            let reached = (start + 1..i).find(|&k| pts[k].pct == last.pct).unwrap_or(i - 1);
            let use_until = |end: usize| pts[start + 1..=end].iter().map(|p| p.active as f64 / 3600.0).sum(); // use between points belongs to the later one
            r.push(Stretch { from: pts[start], to: last, use_hours: use_until(i - 1), ended_by_charge: charge, reached: pts[reached], reached_use: use_until(reached) });
        }
        start = i;
    }
    r
}

/// Learned drain: % per hour of use (if use was measured) and % per clock hour, averaged over every stretch of at
/// least 30 minutes with a drop, so it improves with each discharge. None = not enough data yet.
pub fn rates(pts: &[Point]) -> (Option<f64>, Option<f64>) {
    let (mut drop, mut hrs, mut used, mut use_drop) = (0.0, 0.0, 0.0, 0.0);
    for s in stretches(pts).iter().filter(|s| s.rate_hours() >= 0.5 && s.drop() > 0) {
        drop += s.drop() as f64;
        hrs += s.rate_hours();
        if s.reached_use >= 0.25 { use_drop += s.drop() as f64; used += s.reached_use } // stretches recorded before use tracking have none
    }
    ((used > 0.0).then(|| use_drop / used), (hrs > 0.0).then(|| drop / hrs))
}

/// The most recent measured cycle that started near full and ended with a charge: exactly how long it lasted.
pub fn last_full_cycle(pts: &[Point]) -> Option<Stretch> {
    stretches(pts).into_iter().rev().find(|s| s.ended_by_charge && s.from.pct >= 95 && s.drop() >= 20)
}

pub struct History {
    file: PathBuf,
    stats: PathBuf,
    pub points: Vec<Point>,
    pub levels: Vec<Point>, // the same readings without the noise: what everything is learned from
    pending_active: i32, // seconds of use not yet written with a point
    // lifetime counters (not limited to the 7 days of points)
    pub since: Ticks,
    pub charges: i32,
    pub discharged: i32,
    counted: Ticks, // readings up to here are in the counters; a reading is counted once the ones around it are known
    low: i32, // lowest level since the last charge (-1 unknown): only new lows count as used, so flipping levels count once
}

impl History {
    /// The mouse keeps the original history.csv, so history recorded by version 1.0 carries over.
    pub fn open(key: &str) -> History {
        let dir = crate::settings::dir();
        let file = dir.join(if key == "mouse" { "history.csv".into() } else { format!("history-{key}.csv") });
        let cut = now() - 7 * DAY;
        let points = fs::read_to_string(&file).unwrap_or_default().lines().filter_map(parse_line).filter(|p| p.t > cut).collect();
        let mut h = History { file, stats: dir.join(format!("stats-{key}.txt")), levels: vec![], points, pending_active: 0, since: now(), charges: 0, discharged: 0, counted: 0, low: -1 };
        // counters from before version 2 took noise for charges: start again from the readings still on disk
        if !h.load_stats() { if let Some(p) = h.points.first() { h.since = p.t } }
        h.settle();
        h
    }

    fn load_stats(&mut self) -> bool {
        let text = fs::read_to_string(&self.stats).unwrap_or_default();
        let get = |k: &str| text.lines().filter_map(|l| l.split_once('=')).find(|(a, _)| *a == k).map(|(_, v)| v.trim());
        let num = |k: &str| get(k).and_then(|v| v.parse::<i64>().ok());
        let (Some("3"), Some(since), Some(charges), Some(discharged), Some(counted), Some(low)) =
            (get("v"), num("since"), num("charges"), num("discharged"), num("counted"), num("low")) else { return false };
        (self.since, self.charges, self.discharged, self.counted, self.low) = (since, charges as i32, discharged as i32, counted, low as i32);
        true
    }

    fn save_stats(&self) {
        let _ = fs::write(&self.stats, format!("v=3\r\nsince={}\r\ncharges={}\r\ndischarged={}\r\ncounted={}\r\nlow={}\r\n", self.since, self.charges, self.discharged, self.counted, self.low));
    }

    /// Works out the settled levels and adds the readings that are old enough to be sure of to the counters.
    fn settle(&mut self) {
        self.levels = settled(&self.points);
        self.count_until(now() - SETTLE);
    }

    fn count_until(&mut self, end: Ticks) {
        let rise = rise_for(&self.points);
        for i in 0..self.levels.len() {
            let p = self.levels[i];
            if p.t <= self.counted { continue }
            if p.t > end { break }
            let was_charging = i > 0 && self.levels[i - 1].charging;
            if self.low < 0 { self.low = p.pct }
            if !was_charging && (p.charging || p.pct - self.low >= rise) {
                self.charges += 1;
                self.low = p.pct;
            } else if p.charging {
                self.low = p.pct;
            } else if p.pct < self.low {
                self.discharged += self.low - p.pct;
                self.low = p.pct;
            }
            self.counted = p.t;
        }
    }

    /// One point per change, at least every 10 minutes. used = seconds of use since the last reading.
    pub fn record(&mut self, pct: i32, charging: bool, used: i32) {
        self.pending_active += used;
        let t = now();
        if self.points.last().is_some_and(|l| l.pct == pct && l.charging == charging && t - l.t < HOUR / 6) { return }
        let p = Point { t, pct, charging, active: std::mem::take(&mut self.pending_active) };
        self.points.push(p);
        self.settle();
        let _ = fs::create_dir_all(crate::settings::dir());
        self.save_stats();
        // history is a nice-to-have; never stop the strip over a failed write
        if self.points.len() == 1 || self.points[0].t < t - 7 * DAY { // rewrite now and then to drop old points
            self.points.retain(|x| x.t >= t - 7 * DAY);
            self.levels.retain(|x| x.t >= t - 7 * DAY);
            let _ = fs::write(&self.file, self.points.iter().map(line).collect::<String>());
        } else if let Ok(mut f) = fs::OpenOptions::new().append(true).create(true).open(&self.file) {
            let _ = f.write_all(line(&p).as_bytes());
        }
    }
}

fn line(p: &Point) -> String { format!("{},{},{},{}\r\n", p.t, p.pct, p.charging as i32, p.active) }

fn parse_line(l: &str) -> Option<Point> {
    let mut f = l.trim().split(',');
    let p = Point { t: f.next()?.parse().ok()?, pct: f.next()?.parse().ok()?, charging: f.next()? == "1", active: f.next().map_or(Some(0), |a| a.parse().ok())? };
    f.next().is_none().then_some(p)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn p(hours_ago: f64, pct: i32) -> Point { Point { t: now() - (hours_ago * HOUR as f64) as i64, pct, charging: false, active: 0 } }
    fn chg(hours_ago: f64, pct: i32) -> Point { Point { charging: true, ..p(hours_ago, pct) } }
    fn used(hours_ago: f64, pct: i32, h: i32) -> Point { Point { active: h * 3600, ..p(hours_ago, pct) } }
    fn near(a: Option<f64>, b: f64) { assert!((a.unwrap() - b).abs() < 0.01, "{a:?} != {b}") }
    fn count(pts: &[Point]) -> (i32, i32) {
        let mut h = History { file: "".into(), stats: "".into(), points: pts.to_vec(), levels: settled(pts), pending_active: 0, since: 0, charges: 0, discharged: 0, counted: 0, low: -1 };
        h.count_until(now());
        (h.charges, h.discharged)
    }

    #[test] fn drain_rate_ignores_charges_and_short_stretches() {
        near(rates(&[p(5.0, 95), p(4.0, 90), p(0.0, 70)]).1, 5.0);
        near(rates(&[p(5.0, 95), p(4.0, 90), chg(1.0 / 6.0, 100), p(0.0, 70)]).1, 5.0);
        assert!(rates(&[p(1.0 / 6.0, 80), p(0.0, 79)]).1.is_none());
    }
    #[test] fn full_cycle_and_use_rate() {
        let c = [p(96.0, 100), used(72.0, 80, 4), used(48.0, 60, 4), used(24.0, 40, 4), chg(20.0, 45)];
        let (u, h) = rates(&c);
        near(u, 5.0);
        near(h, 60.0 / 72.0);
        let f = last_full_cycle(&c).unwrap();
        assert_eq!((f.drop(), f.use_hours), (60, 12.0));
        near(Some(f.hours()), 72.0);
    }
    #[test] fn noise_and_steps() {
        near(rates(&[p(3.0, 85), p(2.0, 83), p(1.0, 85), p(0.0, 82)]).1, 1.0);
        near(rates(&[p(120.0, 100), p(72.0, 80), p(0.0, 80)]).1, 20.0 / 48.0); // stuck on a level after reaching it
    }
    #[test] fn charge_counts() {
        let flip: Vec<_> = (0..6).map(|i| p(1.0 - i as f64 / 6.0, if i % 2 == 0 { 60 } else { 50 })).collect(); // earbuds between two steps
        assert_eq!(count(&flip), (0, 10));
        assert_eq!(stretches(&flip).len(), 1);
        assert_eq!(count(&[p(3.0, 60), p(2.0, 50), p(1.0, 40), p(0.0, 100)]), (1, 20));
        assert_eq!(count(&[p(2.0, 80), p(1.0, 79), p(0.0, 95)]), (1, 1));
    }
    #[test] fn readings_that_swing_are_not_charges() {
        // a keyboard draining 60 -> 53 over 10 h whose readings jump up to 12% for a poll or two, every few minutes
        let keyboard: Vec<_> = (0..600).map(|m| p((600 - m) as f64 / 60.0, 60 - m * 7 / 600 + [0, 0, 0, 5, 0, -7, 0, 0, 3, 12, 0, -3][m as usize % 12])).collect();
        let (charges, used) = count(&keyboard);
        assert!(charges == 0 && (5..=10).contains(&used), "{charges} charges, {used}% used");
        // a mouse that says 9% for one poll after reconnecting
        assert_eq!(count(&[p(5.0, 9), p(4.995, 80), p(4.9, 80), p(4.8, 80), p(2.0, 9), p(1.995, 80), p(1.9, 80), p(1.8, 80)]), (0, 0));
    }
    #[test] fn file_lines() {
        assert_eq!(parse_line("639000000000000000,80,1").map(|p| (p.pct, p.charging, p.active)), Some((80, true, 0)));
        assert_eq!(parse_line(&line(&used(0.0, 55, 1))).map(|p| (p.pct, p.active)), Some((55, 3600)));
        assert!(parse_line("639,abc,1,2").is_none() && parse_line("").is_none());
    }
}
