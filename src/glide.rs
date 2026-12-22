//! LinkoArts: another player drawn where their packets say, a moment late and on the sender's clock.
//!
//! The author's mod drew a double between the last two packets by when they *landed*: a packet held
//! up on the way and the ones that landed on its heels read as a stop and a leap, a late one threw
//! the double back to the last network spot, and a car's speed was a packet's metres over the
//! milliseconds since the one before it (two in one burst: 60 m/s). «Чужие машины прыгают
//! туда-сюда» (the owner, 22.12).
//!
//! Here every packet says when its player stood there ([`Move::ts`], the sender's own clock), and
//! the double is drawn on that clock:
//! * [`Clock`] keeps the playhead behind the newest packet by as much as this link needs (its
//!   packets' spacing and its jitter, measured), and only ever moves it forward;
//! * [`Path`] is the line through the packets, smooth in place and in speed, carried on a little
//!   past the newest one when the next is late; what a late packet proves wrong is worked off over
//!   a few frames, never backwards along the way;
//! * a teleport is a cut: there at once ([`Drawn::cut`]).
//!
//! No game calls here: the tests at the end drive it, and the arithmetic it replaced, over a bad
//! network.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

/// Where a car is, as its driver's packet says.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CarAt {
    pub m: u64,
    pub p: [f32; 3],
    pub h: f32,
    /// Pitch and roll, radians, when the sender's mod says them.
    pub tilt: Option<[f32; 2]>,
}

/// One packet of a player's, as it landed.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Move {
    /// The sender's clock when they stood there, ms (`None`: a mod that does not say).
    pub ts: Option<u32>,
    /// When it landed here.
    pub at: Instant,
    pub p: [f32; 3],
    pub h: f32,
    pub car: Option<CarAt>,
}

impl Move {
    /// A player's state packet that landed at `at`.
    pub fn of(state: &crate::proto::State, at: Instant) -> Move {
        Move {
            ts: (state.ts != 0).then_some(state.ts),
            at,
            p: state.p,
            h: state.h,
            car: state.v.map(|r| CarAt { m: r.m, p: r.p, h: r.h, tilt: r.rt.map(|t| t.map(|x| f32::from(x) / 1000.0)) }),
        }
    }
}

/// This mod's clock at `at`, ms, for [`crate::proto::State::ts`]; never 0.
pub fn stamp(at: Instant) -> u32 {
    static FROM: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    let from = *FROM.get_or_init(|| at);
    (at.saturating_duration_since(from).as_millis() as u32).wrapping_add(1).max(1)
}

/// What is drawn this frame.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Drawn {
    pub p: [f32; 3],
    pub h: f32,
    pub tilt: Option<[f32; 2]>,
    /// Metres a second, along the line drawn.
    pub v: [f32; 3],
    /// Not a move from the last frame's spot but a new spot: put it there.
    pub cut: bool,
}

// ---- The playhead ----------------------------------------------------------

/// How long the link's packets are remembered to judge it, seconds.
const WINDOW: f64 = 4.0;
/// Of a hundred packets, this many are to be here before the playhead needs them.
const IN_TIME: f64 = 0.95;
/// And this much sooner than just in time (a frame).
const SPARE: f64 = 0.015;
/// The most the playhead waits for a link's worst packets past its usual spacing.
const JITTER_MOST: f64 = 0.35;
/// How fast the playhead changes its distance, seconds a second: played this much slower to fall
/// back, faster to catch up; and faster still when it is far too late (a player come near).
const FALL_BACK: f64 = 0.15;
const CATCH_UP: f64 = 0.06;
const CATCH_UP_FAR: f64 = 0.25;
/// A silence this long (or a clock that jumped) starts over.
const SILENCE: f64 = 5.0;

/// The sender's clock as it is played here.
#[derive(Debug, Clone)]
struct Clock {
    /// The newest packet: the sender's seconds.
    newest: Option<f64>,
    /// Lately landed: when (local seconds), how late the playhead had to be for it to be in time,
    /// how long it took to come (with the clocks' difference in it), the time since the one before.
    lately: VecDeque<(f64, f64, f64, f64)>,
    /// Local seconds less the sender's, at the playhead.
    lag: Option<f64>,
    /// What `lag` moves toward.
    want: f64,
    last: Option<f64>,
}

impl Clock {
    fn new() -> Clock {
        Clock { newest: None, lately: VecDeque::new(), lag: None, want: 0.0, last: None }
    }

    /// A packet of the sender's second `t` landed at the local second `at`.
    fn heard(&mut self, t: f64, at: f64) {
        let Some(before) = self.newest.replace(t) else {
            self.want = at - t + 0.1;
            self.lag = Some(self.want);
            return;
        };
        while self.lately.front().is_some_and(|l| at - l.0 > WINDOW) || self.lately.len() >= 128 {
            self.lately.pop_front();
        }
        self.lately.push_back((at, at - before, at - t, t - before));
        let nth = |mut v: Vec<f64>, share: f64| {
            v.sort_by(f64::total_cmp);
            v[((v.len() - 1) as f64 * share).round() as usize]
        };
        let need = nth(self.lately.iter().map(|l| l.1).collect(), IN_TIME);
        let way = self.lately.iter().map(|l| l.2).fold(f64::INFINITY, f64::min);
        let spacing = nth(self.lately.iter().map(|l| l.3).collect(), 0.5);
        self.want = (need + SPARE).min(way + spacing + JITTER_MOST);
    }

    /// The sender's second drawn at the local second `now`; never less than the last one given.
    fn play(&mut self, now: f64) -> f64 {
        let Some(lag) = self.lag.as_mut() else { return 0.0 };
        let dt = (now - self.last.replace(now).unwrap_or(now)).clamp(0.0, 0.25);
        let off = self.want - *lag;
        *lag += if off > 0.0 {
            off.min(FALL_BACK * dt)
        } else {
            off.max(-(if off < -0.4 { CATCH_UP_FAR } else { CATCH_UP }) * dt)
        };
        now - *lag
    }

    /// When the packet of the sender's second `t` would have landed on a link with no jitter.
    fn landed(&self, t: f64) -> f64 {
        let way = self.lately.iter().map(|l| l.2).fold(f64::INFINITY, f64::min);
        if way.is_finite() { t + way } else { t + self.want - 0.1 }
    }
}

// ---- The line through the packets ------------------------------------------

/// How a kind of thing moves.
#[derive(Debug, Clone, Copy)]
struct Kind {
    /// Farther than this from one packet to the next, and faster than `fastest`: a teleport.
    leap: f32,
    fastest: f32,
    /// Carried on past the newest packet this long at most, seconds (slowing to a stop).
    ahead: f32,
    /// What a late packet proves wrong is worked off in about this long, seconds.
    ease: f32,
    /// More wrong than this: put right at once.
    snap: f32,
}

const FOOT: Kind = Kind { leap: 8.0, fastest: 60.0, ahead: 0.2, ease: 0.15, snap: 5.0 };
const CAR: Kind = Kind { leap: 15.0, fastest: 150.0, ahead: 0.35, ease: 0.3, snap: 20.0 };

#[derive(Debug, Clone, Copy)]
struct Knot {
    t: f64,
    p: [f32; 3],
    h: f32,
    tilt: Option<[f32; 2]>,
}

#[derive(Debug, Clone)]
struct Path {
    kind: Kind,
    knots: VecDeque<Knot>,
    /// The sender's second drawn last, and what was drawn.
    t: f64,
    drawn: Option<Drawn>,
    /// What is drawn less what the line says: worked off.
    off: [f32; 3],
    off_h: f32,
    cut: bool,
}

fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn len(a: [f32; 3]) -> f32 {
    dot(a, a).sqrt()
}

impl Path {
    fn new(kind: Kind) -> Path {
        Path { kind, knots: VecDeque::new(), t: 0.0, drawn: None, off: [0.0; 3], off_h: 0.0, cut: true }
    }

    fn clear(&mut self) {
        *self = Path::new(self.kind);
    }

    fn push(&mut self, k: Knot) {
        if let Some(last) = self.knots.back() {
            let dt = (k.t - last.t) as f32;
            if dt <= 0.0 {
                return;
            }
            let d = len(sub(k.p, last.p));
            if d > self.kind.leap && d / dt > self.kind.fastest {
                self.clear();
            }
        }
        // Nothing drawn moves because a packet landed: what it changes at the spot drawn now is
        // kept as an error and worked off.
        let before = self.drawn.and_then(|_| self.line(self.t));
        self.knots.push_back(k);
        while self.knots.len() > 64 || (self.knots.len() > 3 && self.knots[2].t < self.t) {
            self.knots.pop_front();
        }
        if let (Some(b), Some(a)) = (before, self.line(self.t)) {
            for i in 0..3 {
                self.off[i] += b.p[i] - a.p[i];
            }
            self.off_h = shortest_angle(self.off_h + b.h - a.h);
        }
    }

    /// The mean speed between knots `i` and `i + 1`, by axis.
    fn slope(&self, i: usize) -> [f32; 3] {
        let (a, b) = (&self.knots[i], &self.knots[i + 1]);
        let dt = ((b.t - a.t) as f32).max(1.0e-3);
        let d = sub(b.p, a.p);
        [d[0] / dt, d[1] / dt, d[2] / dt]
    }

    /// The speed at knot `i`: between its neighbours' (the harmonic mean, so the line never runs
    /// past a knot and back); at the newest one, the way the speed was changing goes on.
    fn speed_at(&self, i: usize) -> [f32; 3] {
        let n = self.knots.len();
        if n < 2 {
            return [0.0; 3];
        }
        if i == 0 {
            return self.slope(0);
        }
        let d0 = self.slope(i - 1);
        if i == n - 1 {
            if n < 3 {
                return d0;
            }
            let was = self.slope(i - 2);
            let mut v = [0.0; 3];
            for a in 0..3 {
                let next = d0[a] + (d0[a] - was[a]) * 0.5;
                v[a] = if next * d0[a] <= 0.0 { 0.0 } else { next.clamp(-1.2 * d0[a].abs(), 1.2 * d0[a].abs()) };
            }
            return v;
        }
        let d1 = self.slope(i);
        let mut v = [0.0; 3];
        for a in 0..3 {
            if d0[a] * d1[a] > 0.0 {
                v[a] = 2.0 * d0[a] * d1[a] / (d0[a] + d1[a]);
            }
        }
        v
    }

    /// The line at the sender's second `t`.
    fn line(&self, t: f64) -> Option<Drawn> {
        let (first, last) = (self.knots.front()?, self.knots.back()?);
        let still = |k: &Knot| Drawn { p: k.p, h: k.h, tilt: k.tilt, ..Drawn::default() };
        if t <= first.t || self.knots.len() == 1 {
            return Some(still(first));
        }
        if t >= last.t {
            // Late: carried on, slowing to a stop.
            let v = self.speed_at(self.knots.len() - 1);
            let fade = (-((t - last.t) as f32) / self.kind.ahead).exp();
            let far = self.kind.ahead * (1.0 - fade);
            let mut d = still(last);
            for i in 0..3 {
                d.p[i] += v[i] * far;
                d.v[i] = v[i] * fade;
            }
            return Some(d);
        }
        let i = (0..self.knots.len() - 1).rev().find(|&i| self.knots[i].t <= t)?;
        let (a, b) = (&self.knots[i], &self.knots[i + 1]);
        let (va, vb) = (self.speed_at(i), self.speed_at(i + 1));
        let dt = (b.t - a.t) as f32;
        let u = ((t - a.t) as f32 / dt).clamp(0.0, 1.0);
        let (u2, u3) = (u * u, u * u * u);
        let mut d = Drawn::default();
        for x in 0..3 {
            d.p[x] = (2.0 * u3 - 3.0 * u2 + 1.0) * a.p[x]
                + (u3 - 2.0 * u2 + u) * dt * va[x]
                + (3.0 * u2 - 2.0 * u3) * b.p[x]
                + (u3 - u2) * dt * vb[x];
            d.v[x] = (6.0 * u2 - 6.0 * u) * (a.p[x] - b.p[x]) / dt
                + (3.0 * u2 - 4.0 * u + 1.0) * va[x]
                + (3.0 * u2 - 2.0 * u) * vb[x];
        }
        d.h = a.h + shortest_angle(b.h - a.h) * u;
        d.tilt = match (a.tilt, b.tilt) {
            (Some(x), Some(y)) => Some([x[0] + shortest_angle(y[0] - x[0]) * u, x[1] + shortest_angle(y[1] - x[1]) * u]),
            (_, y) => y,
        };
        Some(d)
    }

    /// Draws the sender's second `t`, `dt` seconds after the last frame.
    fn step(&mut self, t: f64, dt: f32) {
        self.t = t;
        let Some(line) = self.line(t) else {
            self.drawn = None;
            return;
        };
        let was = self.drawn;
        let mut cut = std::mem::take(&mut self.cut) || was.is_none();
        let wrong = len(self.off);
        if cut || wrong > self.kind.snap {
            cut = true;
            self.off = [0.0; 3];
            self.off_h = 0.0;
        } else if wrong > 0.0 {
            // Worked off, no faster than looks like driving a little quicker; at rest, a creep.
            let speed = len(line.v);
            let most = (1.5 + speed * 0.6) * dt;
            let step = (wrong * (1.0 - (-dt / self.kind.ease).exp())).min(most).min(wrong);
            for x in &mut self.off {
                *x -= *x * step / wrong;
            }
        }
        self.off_h *= (-dt / self.kind.ease).exp();
        let mut d = line;
        d.cut = cut;
        for i in 0..3 {
            d.p[i] += self.off[i];
        }
        d.h = (d.h + self.off_h).rem_euclid(std::f32::consts::TAU);
        if let (Some(was), false) = (was, cut) {
            // Never backwards along the way: it waits there for the line to come by.
            let speed = len(line.v);
            if speed > 0.3 {
                let back = dot(sub(d.p, was.p), line.v) / speed;
                if back < 0.0 {
                    for i in 0..3 {
                        let x = line.v[i] / speed * back;
                        d.p[i] -= x;
                        self.off[i] -= x;
                    }
                }
            }
        }
        self.drawn = Some(d);
    }
}

// ---- A player played back --------------------------------------------------

/// A player's packets played back: on foot, and their car.
#[derive(Debug, Clone)]
pub struct Playback {
    /// Local seconds are counted from here.
    from: Instant,
    clock: Clock,
    /// The newest packet: the sender's ms, and the seconds they were unrolled to.
    ts: Option<u32>,
    t: f64,
    /// For a sender that says no time: when the newest one landed, and the packets' usual spacing.
    landed: Option<f64>,
    spacing: f64,
    foot: Path,
    car: Path,
    car_m: u64,
    last: Option<f64>,
}

impl Playback {
    pub fn new(now: Instant) -> Playback {
        Playback {
            from: now,
            clock: Clock::new(),
            ts: None,
            t: 0.0,
            landed: None,
            spacing: 0.05,
            foot: Path::new(FOOT),
            car: Path::new(CAR),
            car_m: 0,
            last: None,
        }
    }

    fn secs(&self, at: Instant) -> f64 {
        match at.checked_duration_since(self.from) {
            Some(d) => d.as_secs_f64(),
            None => -self.from.duration_since(at).as_secs_f64(),
        }
    }

    fn start_over(&mut self) {
        self.clock = Clock::new();
        self.foot.clear();
        self.car.clear();
        self.landed = None;
    }

    /// A packet landed. Returns when it would have landed with no jitter, for who counts by
    /// arrivals (`legs::Pacer`); `None` for one already heard.
    pub fn heard(&mut self, m: &Move) -> Option<Instant> {
        let at = self.secs(m.at);
        match m.ts {
            Some(ts) => {
                let gone = self.ts.map(|was| ts.wrapping_sub(was) as i32);
                match gone {
                    // The same frame of the sender's sent again (their game stood still).
                    Some(0) => return None,
                    Some(ms) if ms < 0 && ms > -1000 => return None,
                    Some(ms) if (0..(SILENCE * 1000.0) as i32).contains(&ms) => self.t += f64::from(ms) / 1000.0,
                    None => self.t = at,
                    Some(_) => {
                        self.start_over();
                        self.t = at;
                    }
                }
                self.ts = Some(ts);
            }
            None => {
                // No time said: they were sent evenly, so a burst is spread out again and a late
                // one put back, the clock leaning a little to the arrivals each time.
                match self.landed {
                    Some(was) if at - was < 2.5 && at >= was => {
                        let gap = at - was;
                        self.spacing += (gap - self.spacing) * 0.05;
                        let guess = self.t + self.spacing;
                        self.t = (guess + (at - guess) * 0.1).max(self.t + 0.005);
                    }
                    Some(_) => {
                        self.start_over();
                        self.t = at;
                    }
                    None => self.t = at,
                }
                self.landed = Some(at);
            }
        }
        self.clock.heard(self.t, at);
        let t = self.t;
        self.foot.push(Knot { t, p: m.p, h: m.h, tilt: None });
        match m.car {
            Some(c) => {
                if self.car_m != c.m {
                    self.car.clear();
                    self.car_m = c.m;
                }
                self.car.push(Knot { t, p: c.p, h: c.h, tilt: c.tilt });
            }
            None if self.car_m != 0 => {
                self.car.clear();
                self.car_m = 0;
            }
            None => {}
        }
        let even = self.clock.landed(t).min(at);
        Some(if even >= 0.0 { self.from + std::time::Duration::from_secs_f64(even) } else { m.at })
    }

    /// The playhead on to `now`: once a frame, before [`Playback::foot`] and [`Playback::car`].
    pub fn frame(&mut self, now: Instant) {
        let now = self.secs(now);
        let dt = (now - self.last.replace(now).unwrap_or(now)).clamp(0.0, 0.25) as f32;
        let t = self.clock.play(now);
        self.foot.step(t, dt);
        self.car.step(t, dt);
    }

    /// The player drawn now; `None` before the first packet.
    pub fn foot(&self) -> Option<Drawn> {
        self.foot.drawn
    }

    /// Their car drawn now; `None` with no car in the newest packet.
    pub fn car(&self) -> Option<Drawn> {
        self.car.drawn
    }

    /// Whether the sender's mod says when they stood where.
    pub fn timed(&self) -> bool {
        self.ts.is_some()
    }

    /// How far behind the newest packet the playhead is, seconds (for the log).
    pub fn behind(&self) -> f32 {
        (self.t - self.foot.t) as f32
    }
}

/// A point `metres` further along the way `d` is going: a walk task aimed there never arrives, so
/// the engine keeps playing the gait. `None` when it is not going anywhere.
pub fn carrot(d: &Drawn, metres: f32) -> Option<[f32; 3]> {
    let along = (d.v[0] * d.v[0] + d.v[1] * d.v[1]).sqrt();
    if along < 0.05 {
        return None;
    }
    Some([d.p[0] + d.v[0] / along * metres, d.p[1] + d.v[1] / along * metres, d.p[2]])
}

// ---- The copy of a car, driven onto its line --------------------------------

/// What to do with the copy of a car this frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Drive {
    /// It stands where it should: the engine's own.
    Leave,
    /// This velocity.
    Push([f32; 3]),
    /// Put it there, with the line's velocity.
    Place,
}

/// How hard the velocity pulls the car onto its line, per second of error, and the most of it, m/s.
const PULL: f32 = 5.0;
const PULL_MOST: f32 = 15.0;
/// Farther off than this it is placed (a crash here, a car made anew); one that stands, sooner.
const FAR: f32 = 8.0;
const FAR_STILL: f32 = 2.0;
/// A car that stands is left alone this near its spot.
const NEAR_STILL: f32 = 0.15;

/// The copy is at `at` and should be where `d` says: driven by its velocity, so the engine turns
/// the wheels and works the springs, and placed only when far off. One that stands is put back on
/// its spot too (a player's car that pushed it: it used to stay there until its driver went on).
pub fn drive(at: [f32; 3], d: &Drawn) -> Drive {
    let e = sub(d.p, at);
    let far = len(e);
    let still = len(d.v) < 0.1;
    if d.cut || far > FAR || (still && far > FAR_STILL) {
        return Drive::Place;
    }
    if still && far < NEAR_STILL {
        return Drive::Leave;
    }
    let k = if far * PULL > PULL_MOST { PULL_MOST / far } else { PULL };
    Drive::Push([d.v[0] + e[0] * k, d.v[1] + e[1] * k, d.v[2] + e[2] * k])
}

/// A copy held up by what its driver's game does not have there (another street's car, a kerb's
/// post): it waited till it was [`FAR`] off and leapt 8 m, time and again (in the city, 22.12). Held
/// up this long and this far off, it goes through, and is solid again once back on its line.
#[derive(Debug, Clone, Copy, Default)]
pub struct Slip {
    held: Option<Instant>,
    through: Option<Instant>,
    /// Since when it has been back on its line.
    back: Option<Instant>,
}

const HELD_OFF: f32 = 1.0;
const HELD: Duration = Duration::from_millis(150);
const BACK_OFF: f32 = 0.4;
const BACK: Duration = Duration::from_millis(400);
/// Solid again after this long whatever happens.
const THROUGH_MOST: Duration = Duration::from_secs(4);

impl Slip {
    pub fn through(&self) -> bool {
        self.through.is_some()
    }

    /// This frame: `Some(true)`: let it through, `Some(false)`: solid again. `may` is asked only
    /// when it is to be let through (never beside this player: their car is to be hit).
    pub fn frame(&mut self, at: [f32; 3], d: &Drawn, now: Instant, may: impl FnOnce() -> bool) -> Option<bool> {
        let far = len(sub(d.p, at));
        if let Some(since) = self.through {
            self.back = if far < BACK_OFF { self.back.or(Some(now)) } else { None };
            let home = self.back.is_some_and(|t| now.duration_since(t) >= BACK);
            if d.cut || home || now.duration_since(since) >= THROUGH_MOST {
                *self = Slip::default();
                return Some(false);
            }
            return None;
        }
        if d.cut || far < HELD_OFF || len(d.v) < 1.0 {
            self.held = None;
            return None;
        }
        if now.duration_since(*self.held.get_or_insert(now)) < HELD || !may() {
            return None;
        }
        *self = Slip { through: Some(now), ..Slip::default() };
        Some(true)
    }
}

/// Research only: what the engine makes of a copy, frame by frame, since it was last said.
#[derive(Debug, Clone, Default)]
pub struct Measured {
    was: Option<([f32; 3], Instant)>,
    /// Which copy: from a car to the ped that got out of it is no leap.
    of: [u64; 2],
    swaps: u32,
    /// The farthest off its line; the most a frame moved it past its speed; the farthest one took
    /// it back along its way (and how many did, by more than 3 cm); its top speed; frames.
    off: f32,
    leap: f32,
    back: f32,
    backs: u32,
    fast: f32,
    cuts: u32,
    frames: u32,
}

impl Measured {
    pub fn frame(&mut self, of: [u64; 2], at: [f32; 3], d: &Drawn, now: Instant) {
        if self.of != of {
            self.swaps += u32::from(self.was.is_some());
            (self.of, self.was) = (of, None);
        }
        let Some((was, then)) = self.was.replace((at, now)) else { return };
        if d.cut {
            self.cuts += 1;
            return;
        }
        let dt = now.duration_since(then).as_secs_f32();
        let (moved, v) = (sub(at, was), len(d.v));
        self.frames += 1;
        self.off = self.off.max(len(sub(d.p, at)));
        self.leap = self.leap.max(len(moved) - v * dt);
        self.fast = self.fast.max(len(moved) / dt.max(1.0e-3));
        if v > 0.5 {
            let back = -dot(moved, d.v) / v;
            self.back = self.back.max(back);
            self.backs += u32::from(back > 0.03);
        }
    }

    /// Said, and started over.
    pub fn said(&mut self) -> String {
        let m = std::mem::take(self);
        (self.was, self.of) = (m.was, m.of);
        format!(
            "; {} frames: at most {:.2} m off, a leap of {:.2} m, {:.2} m back ({} times), {:.1} m/s, {} cuts, {} copies changed",
            m.frames, m.off, m.leap, m.back, m.backs, m.fast, m.cuts, m.swaps
        )
    }
}

/// The short way round from one heading to another, in radians.
pub fn shortest_angle(delta: f32) -> f32 {
    let tau = std::f32::consts::TAU;
    let mut d = delta.rem_euclid(tau);
    if d > std::f32::consts::PI {
        d -= tau;
    }
    d
}

#[cfg(test)]
#[path = "glide_tests.rs"]
mod tests;
