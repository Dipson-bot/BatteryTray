//! Battery history of one device in %LOCALAPPDATA%\BatteryTray: "utc-ticks,percent,charging,active-seconds" per
//! line, kept 90 days. active-seconds = time the device was in use since the previous point (0 when unknown).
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
/// A reading this far from the last one waits for a second one that agrees.
const JUMP: i32 = 10;
/// Readings are kept long enough to see a few whole charges of a device that lasts weeks.
const KEEP: Ticks = 90 * DAY;

/// What counts as a charge for this device: more for one whose readings swing a lot.
fn rise_for(pts: &[Point], levels: &[Point]) -> i32 {
    let step = step(pts);
    let mut swing: Vec<i32> = pts.iter().zip(levels).map(|(p, l)| (p.pct - l.pct).abs()).collect();
    swing.sort_unstable();
    let noise = if step < 5 { swing.get(swing.len() * 95 / 100).map_or(0, |n| (2 * n).min(25)) } else { 0 };
    CHARGE_RISE.max(2 * step).max(noise)
}

/// The level the device really had at each reading: the median over the time around it. Some keyboards swing 10%
/// within seconds and some mice report a wrong level for a moment after connecting; learning from single readings
/// would see a charge in every swing. Devices with coarse steps only flip between neighbours and may drain within
/// an hour (earbuds), so they get a short window. Sessions (gaps over 30 min) are not mixed.
fn settled(pts: &[Point]) -> Vec<Point> {
    let window = window_for(pts);
    (0..pts.len()).map(|i| Point { pct: median_near(pts, i, window), ..pts[i] }).collect()
}
fn window_for(pts: &[Point]) -> Ticks { if step(pts) >= 5 { 5 * MIN } else { SETTLE } }

/// The median level around reading i, weighted by how long each reading stood.
fn median_near(pts: &[Point], i: usize, window: Ticks) -> i32 {
    let weight = |i: usize| pts.get(i + 1).map_or(20 * SEC, |n| (n.t - pts[i].t).clamp(SEC, 10 * MIN));
    let joined = |i: usize| pts[i].t - pts[i - 1].t <= 30 * MIN && pts[i].charging == pts[i - 1].charging;
    let (mut a, mut b) = (i, i);
    while a > 0 && joined(a) && pts[i].t - pts[a - 1].t <= window { a -= 1 }
    while b + 1 < pts.len() && joined(b + 1) && pts[b + 1].t - pts[i].t <= window { b += 1 }
    let mut w: Vec<(i32, Ticks)> = (a..=b).map(|k| (pts[k].pct, weight(k))).collect();
    w.sort_unstable();
    let half = w.iter().map(|x| x.1).sum::<Ticks>() / 2;
    let mut sum = 0;
    w.iter().find(|x| { sum += x.1; sum >= half }).map_or(pts[i].pct, |x| x.0)
}
const SETTLE: Ticks = 30 * MIN;

/// One discharge: from a charge down to the next charge (or now), as positions in the levels.
struct Stretch { from: usize, to: usize, ended_by_charge: bool }

/// Splits the levels at every charge: the charging flag, or a rise above the lowest level since the last one.
fn stretches(pts: &[Point], rise: i32) -> Vec<Stretch> {
    let mut r = Vec::new();
    let Some(first) = pts.first() else { return r };
    let (mut start, mut low) = (0, first.pct);
    for i in 1..pts.len() {
        if pts[i].charging || pts[i].pct - low >= rise {
            r.push(Stretch { from: start, to: i - 1, ended_by_charge: true });
            (start, low) = (i, pts[i].pct);
        } else { low = low.min(pts[i].pct) }
    }
    r.push(Stretch { from: start, to: pts.len() - 1, ended_by_charge: false });
    r
}

/// A whole charge as it was used: from near full until the next charge.
pub struct Cycle { pub from: i32, pub to: i32, pub hours: f64, pub use_hours: f64 }

/// How long this device's battery lasts, learned per percent: batteries and their gauges are not even (a mouse may
/// show 80% for 13 hours and drop from 30% to 5% in two).
pub struct Learned {
    cost: [f64; 101], // hours of use from this percent to the one below
    seen: [bool; 101], // measured, not filled in with the average
    pub pace: Option<f64>, // clock hours per hour of use; None until a day has been tracked
    step: f64,
    at_level: f64, // hours of use since the current level was reached
}

impl Learned {
    /// Hours of use a full charge lasts.
    pub fn full(&self) -> f64 { self.cost[1..].iter().sum() }
    /// Hours of use left at pct. Time already spent on this level counts, up to where the next level is due.
    pub fn left(&self, pct: i32) -> f64 {
        let pct = pct.clamp(0, 100) as usize;
        let next = (pct as f64 - self.step).max(0.0) as usize;
        self.cost[1..=pct].iter().sum::<f64>() - self.at_level.min(self.cost[next + 1..=pct.max(next)].iter().sum())
    }
    /// Whether at least half of the battery was measured; before that the estimate is rough.
    pub fn sure(&self) -> bool { self.seen.iter().filter(|s| **s).count() >= 50 }
}

/// None until the battery has dropped and half an hour of use was measured.
fn learn(levels: &[Point], rise: i32) -> Option<Learned> {
    let (first, last) = (levels.first()?, levels.last()?);
    // readings from before use was tracked have no use time: clock time stands in for it
    let used: f64 = levels[1..].iter().map(|p| p.active as f64 / 3600.0).sum();
    let tracked = used >= 0.25;
    let hour = |i: usize| if tracked { levels[i].active as f64 / 3600.0 } else { hours(levels[i - 1].t, levels[i].t) };
    let (mut time, mut times, mut total, mut drop, mut at_level) = ([0.0; 101], [0.0; 101], 0.0, 0.0, 0.0);
    for s in stretches(levels, rise) {
        // the level never rises while discharging: readings that do are averaged with the ones before them
        struct Block { level: f64, weight: f64, start: f64 }
        let (mut blocks, mut t): (Vec<Block>, f64) = (vec![], 0.0);
        for i in s.from..=s.to {
            let h = if i > s.from { hour(i) } else { 0.0 };
            t += h; // use between two readings belongs to the later one
            blocks.push(Block { level: levels[i].pct as f64, weight: h.max(1e-6), start: t });
            while blocks.len() > 1 && blocks[blocks.len() - 2].level <= blocks[blocks.len() - 1].level + 0.5 {
                let b = blocks.pop().unwrap();
                let a = blocks.last_mut().unwrap();
                a.level = (a.level * a.weight + b.level * b.weight) / (a.weight + b.weight);
                a.weight += b.weight;
            }
        }
        for w in blocks.windows(2) { // from reaching one level to reaching the next
            let (h, d) = (w[1].start - w[0].start, w[0].level - w[1].level);
            (total, drop) = (total + h, drop + d);
            for p in 1..=100 {
                let part = ((p as f64).min(w[0].level) - (p as f64 - 1.0).max(w[1].level)).max(0.0);
                time[p] += part * h / d;
                times[p] += part;
            }
        }
        at_level = t - blocks.last().map_or(0.0, |b| b.start);
    }
    if drop <= 0.0 || total < 0.5 { return None }
    let mean = total / drop;
    let mut drops: Vec<i32> = levels.windows(2).map(|w| w[0].pct - w[1].pct).filter(|d| *d > 0).collect();
    drops.sort_unstable();
    let span = hours(first.t, last.t);
    Some(Learned {
        cost: std::array::from_fn(|p| (time[p] + 0.1 * mean) / (times[p] + 0.1)), // a little of the average evens out single measurements
        seen: std::array::from_fn(|p| times[p] > 0.0),
        pace: if tracked { (span >= 24.0).then(|| (span / used).max(1.0)) } else { Some(1.0) },
        step: drops.get(drops.len() / 2).map_or(1.0, |d| *d as f64),
        at_level,
    })
}

pub struct History {
    file: PathBuf,
    earlier: Vec<PathBuf>, // files of this device from before it was paired again, until they are merged into its own
    pub points: Vec<Point>,
    pub levels: Vec<Point>, // the same readings without the noise: what everything is learned from
    rise: i32, // what counts as a charge for this device
    doubt: bool, // the last reading was far off and waits for a second one
    pending_active: i32, // seconds of use not yet written with a point
}

impl History {
    /// The mouse keeps the original history.csv, so history recorded by version 1.0 carries over.
    pub fn open(key: &str) -> History {
        let dir = crate::settings::dir();
        let file = dir.join(if key == "mouse" { "history.csv".into() } else { format!("history-{key}.csv") });
        let cut = now() - KEEP;
        let earlier: Vec<PathBuf> = fs::read_dir(&dir).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| {
            let other = p.file_name().and_then(|n| n.to_str()?.strip_prefix("history-bt-")?.strip_suffix(".csv"));
            *p != file && other.zip(key.strip_prefix("bt-")).is_some_and(|(a, b)| crate::devices::same_device(a, b))
        }).collect();
        let mut points: Vec<Point> = earlier.iter().chain([&file]).flat_map(|f| fs::read_to_string(f).unwrap_or_default().lines().filter_map(parse_line).collect::<Vec<_>>()).filter(|p| p.t > cut).collect();
        points.sort_by_key(|p| p.t);
        let mut h = History { file, earlier, levels: vec![], points, rise: CHARGE_RISE, doubt: false, pending_active: 0 };
        h.settle();
        h
    }

    /// Works out the settled levels.
    fn settle(&mut self) {
        self.levels = settled(&self.points);
        self.rise = rise_for(&self.points, &self.levels);
    }

    /// One point per change, at least every 10 minutes. used = seconds of use since the last reading.
    pub fn record(&mut self, pct: i32, charging: bool, used: i32) {
        self.pending_active += used;
        let t = now();
        // some mice report a wrong level right after connecting: a jump counts once the next reading agrees
        let far = self.points.last().is_some_and(|l| !charging && !l.charging && (l.pct - pct).abs() >= JUMP);
        self.doubt = far && !self.doubt;
        if self.doubt { return }
        if self.points.last().is_some_and(|l| l.pct == pct && l.charging == charging && t - l.t < HOUR / 6) { return }
        let p = Point { t, pct, charging, active: std::mem::take(&mut self.pending_active) };
        self.points.push(p);
        self.settle();
        let _ = fs::create_dir_all(crate::settings::dir());
        // history is a nice-to-have; never stop the strip over a failed write
        if self.points.len() == 1 || !self.earlier.is_empty() || self.points[0].t < t - KEEP - 7 * DAY { // rewrite now and then to drop old points
            self.points.retain(|x| x.t >= t - KEEP);
            self.levels.retain(|x| x.t >= t - KEEP);
            if fs::write(&self.file, self.points.iter().map(line).collect::<String>()).is_ok() {
                for f in self.earlier.drain(..) { let _ = fs::rename(&f, f.with_extension("csv.old")); }
            }
        } else if let Ok(mut f) = fs::OpenOptions::new().append(true).create(true).open(&self.file) {
            let _ = f.write_all(line(&p).as_bytes());
        }
    }

    /// The level to show: the latest reading without the swings, None before the first one.
    pub fn level(&self) -> Option<i32> {
        let last = self.points.last()?;
        let mut pts: Vec<Point> = self.points[self.points.partition_point(|p| p.t < last.t - HOUR)..].to_vec();
        // the last reading has stood since it was made
        if now() - last.t <= 30 * MIN { pts.push(Point { t: now(), ..*last }) }
        Some(median_near(&pts, pts.len() - 1, window_for(&self.points)))
    }

    /// The first reading still kept.
    pub fn since(&self) -> Ticks { self.points.first().map_or_else(now, |p| p.t) }

    pub fn learned(&self) -> Option<Learned> { learn(&self.levels, self.rise) }

    /// The most recent charge that started near full and was used until the next one.
    pub fn last_full_cycle(&self) -> Option<Cycle> {
        let l = &self.levels;
        stretches(l, self.rise).into_iter().rev().find(|s| s.ended_by_charge && l[s.from].pct >= 95 && l[s.from].pct - l[s.to].pct >= 20).map(|s| Cycle {
            from: l[s.from].pct, to: l[s.to].pct, hours: hours(l[s.from].t, l[s.to].t),
            use_hours: l[s.from + 1..=s.to].iter().map(|p| p.active as f64 / 3600.0).sum(),
        })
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
    fn hist(pts: &[Point]) -> History {
        let mut h = History { file: "".into(), earlier: vec![], points: pts.to_vec(), levels: vec![], rise: 0, doubt: false, pending_active: 0 };
        h.settle();
        h
    }
    fn charges(h: &History) -> usize { stretches(&h.levels, h.rise).len() - 1 }
    /// A mouse that shows each level for its own number of hours of use, a reading every 10 minutes, 8 h of use a day.
    fn mouse(charges: usize) -> Vec<Point> {
        let one: Vec<i32> = [(100, 7), (80, 13), (60, 4), (30, 2), (5, 1)].iter().flat_map(|(l, h)| vec![*l; h * 6]).collect();
        let all: Vec<i32> = one.iter().cycle().take(one.len() * charges).copied().collect();
        let n = all.len();
        all.into_iter().enumerate().map(|(i, l)| { let k = n - 1 - i; Point { active: 600, ..p((k / 48 * 24) as f64 + (k % 48) as f64 / 6.0, l) } }).collect()
    }

    #[test] fn learns_an_uneven_battery() {
        let pts = mouse(2);
        let end = pts.len() - 6; // when the last level is reached
        let at = |hours: usize| { let i = pts.len() / 2 + hours * 6; let h = hist(&pts[..=i]); (h.learned().unwrap().left(pts[i].pct), (end - i) as f64 / 6.0) };
        for hours in [2, 9, 15, 19, 22, 25] { let (guess, real) = at(hours); assert!((guess - real).abs() < 4.0, "after {hours} h: {guess:.1} h left, really {real:.1}") }
        let l = hist(&pts).learned().unwrap();
        assert!(l.sure() && (26.0..30.0).contains(&l.full()), "{}", l.full());
        assert!((2.5..4.0).contains(&l.pace.unwrap()), "{:?}", l.pace);
    }
    #[test] fn time_left_counts_down_on_one_level() {
        let l = |n: usize| hist(&mouse(1)[..n]).learned().unwrap().left(80);
        assert!(l(60) - l(72) > 1.5, "{} then {}", l(60), l(72));
    }
    #[test] fn learns_nothing_too_early() {
        assert!(hist(&[]).learned().is_none() && hist(&[p(1.0, 80)]).learned().is_none());
        assert!(hist(&[p(3.0, 80), used(0.0, 80, 3)]).learned().is_none());
        let l = hist(&[p(5.0, 95), used(4.0, 90, 1), used(0.0, 70, 4)]).learned().unwrap(); // tracked for less than a day
        assert!(l.pace.is_none() && !l.sure() && (l.full() - 20.0).abs() < 1.0, "{}", l.full());
        assert!(l.left(0) == 0.0 && l.left(100) <= l.full());
    }
    #[test] fn full_cycle() {
        let f = hist(&[p(96.0, 100), used(72.0, 80, 4), used(48.0, 60, 4), used(24.0, 40, 4), chg(20.0, 45)]).last_full_cycle().unwrap();
        assert_eq!((f.from, f.to, f.use_hours), (100, 40, 12.0));
        assert!((f.hours - 72.0).abs() < 0.01);
    }
    #[test] fn a_lone_jump_is_not_shown() {
        let dir = std::env::temp_dir().join("BatteryTray-test");
        std::env::set_var("LOCALAPPDATA", &dir);
        let mut h = hist(&[p(20.0, 80), p(19.0, 80)]);
        h.file = dir.join("h.csv");
        h.record(9, false, 20);
        assert_eq!(h.level(), Some(80));
        h.record(80, false, 20);
        assert_eq!((h.level(), h.points.len(), h.points[2].active), (Some(80), 3, 40));
        h.record(100, false, 20); // charged while it was away: believed at the second reading
        h.record(100, false, 20);
        assert_eq!(h.points.last().unwrap().pct, 100);
        // paired again under another address: one history, and the earlier file is kept under another name
        let (old, new) = (dir.join("BatteryTray/history-bt-a1b2c3d469f6.csv"), dir.join("BatteryTray/history-bt-a1b2c3d46cf6.csv"));
        fs::create_dir_all(new.parent().unwrap()).unwrap();
        fs::write(&old, [p(9.0, 90), p(8.0, 60), p(7.0, 100), p(6.0, 90)].iter().map(line).collect::<String>()).unwrap();
        fs::write(&new, line(&p(2.0, 80))).unwrap();
        fs::write(dir.join("BatteryTray/history-bt-a1b2c3d4ffff.csv"), line(&p(3.0, 5))).unwrap(); // another device
        let mut h = History::open("bt-a1b2c3d46cf6");
        assert_eq!((h.points.len(), charges(&h)), (5, 1));
        h.record(80, false, 20);
        assert!(!old.exists() && old.with_extension("csv.old").exists());
        assert_eq!(History::open("bt-a1b2c3d46cf6").points.len(), 6);
        let _ = fs::remove_dir_all(dir);
    }
    #[test] fn charge_counts() {
        let flip: Vec<_> = (0..6).map(|i| p(1.0 - i as f64 / 6.0, if i % 2 == 0 { 60 } else { 50 })).collect(); // earbuds between two steps
        assert_eq!(charges(&hist(&flip)), 0);
        assert_eq!(charges(&hist(&[p(3.0, 60), p(2.0, 50), p(1.0, 40), p(0.0, 100)])), 1);
        assert_eq!(charges(&hist(&[p(2.0, 80), p(1.0, 79), p(0.0, 95)])), 1);
    }
    #[test] fn readings_that_swing_are_not_charges() {
        // a keyboard draining 60 -> 53 over 10 h whose readings jump up to 12% for a poll or two, every few minutes
        let keyboard: Vec<_> = (0..600).map(|m| p((600 - m) as f64 / 60.0, 60 - m * 7 / 600 + [0, 0, 0, 5, 0, -7, 0, 0, 3, 12, 0, -3][m as usize % 12])).collect();
        assert_eq!(charges(&hist(&keyboard)), 0);
        // a mouse that says 9% for one poll after reconnecting
        assert_eq!(charges(&hist(&[p(5.0, 9), p(4.995, 80), p(4.9, 80), p(4.8, 80), p(2.0, 9), p(1.995, 80), p(1.9, 80), p(1.8, 80)])), 0);
    }
    /// cargo test on_this_data -- --ignored --nocapture, with LOCALAPPDATA set to a folder that holds a copy of BatteryTray
    #[test] #[ignore] fn on_this_data() {
        for key in std::env::var("KEYS").unwrap().split(',') {
            let h = History::open(key);
            println!("== {key}: {} readings since {}, rise {}, level {:?}, {} earlier", h.points.len(), date(h.since(), true), h.rise, h.level(), h.earlier.len());
            if let Some(l) = h.learned() { println!("full {:.1} h, left {:.1} h, pace {:?}, sure {}, measured {}", l.full(), l.left(h.level().unwrap()), l.pace, l.sure(), l.seen.iter().filter(|s| **s).count()) }
            for s in stretches(&h.levels, h.rise) { let (a, b) = (h.levels[s.from], h.levels[s.to]); println!("  {} {}% -> {} {}%, use {:.1} h", date(a.t, true), a.pct, date(b.t, true), b.pct, h.levels[s.from + 1..=s.to].iter().map(|p| p.active as f64 / 3600.0).sum::<f64>()) }
        }
    }
    #[test] fn file_lines() {
        assert_eq!(parse_line("639000000000000000,80,1").map(|p| (p.pct, p.charging, p.active)), Some((80, true, 0)));
        assert_eq!(parse_line(&line(&used(0.0, 55, 1))).map(|p| (p.pct, p.active)), Some((55, 3600)));
        assert!(parse_line("639,abc,1,2").is_none() && parse_line("").is_none());
    }
}
