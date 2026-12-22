//! LinkoArts: one place for a player knocked out on an RP server: where their own game has them.
//!
//! The others' double was put down once, where the first «lies» packet said, and never looked at
//! again: a body still sliding, one a medic carried off, one the game or a car pushed lay in two
//! places, and the raised player stood up somewhere else («подхожу к лежащему вплотную, поднимаю, а
//! он оказывается совсем в другом месте», the owner, 22.12). Now the knocked-out player's packets
//! decide: the double is frozen and held on their newest spot ([`off`]); their own game freezes
//! them once they have come to rest ([`Settle`]) and stands them up where they lay ([`Stood`]).
//!
//! No game calls here.

use std::time::{Duration, Instant};

/// A double this far off its player's spot is put back on it: across, and up or down (a lying ped's
/// own height may differ a little).
const ACROSS: f32 = 0.15;
const UP: f32 = 0.5;

/// Whether a double at `at` is off the spot `to`; `going`: the body is being moved (carried off),
/// and followed closely.
pub fn off(at: [f32; 3], to: [f32; 3], going: bool) -> bool {
    across(at, to) > if going { 0.02 } else { ACROSS } || (at[2] - to[2]).abs() > UP
}

fn across(a: [f32; 3], b: [f32; 3]) -> f32 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)).sqrt()
}

/// How a lying double is moved: seen in game (22.12) that a frozen one in its lying scenario does
/// not take a placement that keeps its tasks, and stayed 2.5 m behind a body that slid.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Way {
    /// Placed as it is, its tasks kept.
    #[default]
    Kept,
    /// Let go first, then placed with its tasks kept; frozen again once there.
    Loose,
    /// Placed for good, which ends its scenario, and laid down again: at most once a second.
    Again,
}

/// Keeps a double on its body's spot, by the first [`Way`] that is seen to work.
#[derive(Debug, Clone, Copy, Default)]
pub struct Hold {
    way: Way,
    since: Option<Instant>,
    again: Option<Instant>,
}

/// A placement not seen after this long did not take.
const TOOK: Duration = Duration::from_millis(200);

impl Hold {
    pub fn way(&self) -> Way {
        self.way
    }

    /// This frame: how to move the double from `at` to `to`; `None`: nothing to do.
    pub fn next(&mut self, at: [f32; 3], to: [f32; 3], going: bool, now: Instant) -> Option<Way> {
        if !off(at, to, going) {
            self.since = None;
            return None;
        }
        let since = *self.since.get_or_insert(now);
        // (One that takes is never this far off a body moving at a walk.)
        if now.duration_since(since) >= TOOK && off(at, to, false) && self.way != Way::Again {
            self.way = if self.way == Way::Kept { Way::Loose } else { Way::Again };
            self.since = Some(now);
        }
        if self.way == Way::Again {
            if !off(at, to, false) || self.again.is_some_and(|t| now.duration_since(t) < Duration::from_secs(1)) {
                return None;
            }
            self.again = Some(now);
        }
        Some(self.way)
    }
}

/// Still for this long is at rest (lying down itself moves a body, over a second or so); frozen all
/// the same after [`Settle::LONGEST`].
const REST: Duration = Duration::from_millis(800);
const REST_STEP: f32 = 0.05;

/// A body coming to rest: thrown out of a car, off a roof, down a slope. Frozen at once it hung in
/// the air where its health ran out.
#[derive(Debug, Clone, Copy)]
pub struct Settle {
    since: Instant,
    at: [f32; 3],
    still: Instant,
}

impl Settle {
    const LONGEST: Duration = Duration::from_secs(5);

    pub fn new(at: [f32; 3], now: Instant) -> Settle {
        Settle { since: now, at, still: now }
    }

    /// Whether the body, at `at` now, may be frozen.
    pub fn rests(&mut self, at: [f32; 3], now: Instant) -> bool {
        if across(at, self.at) > REST_STEP || (at[2] - self.at[2]).abs() > REST_STEP {
            self.at = at;
            self.still = now;
        }
        now.duration_since(self.still) >= REST || now.duration_since(self.since) >= Settle::LONGEST
    }
}

/// Farther than this off its spot a body has not been laid there but has gone.
const GONE: f32 = 0.6;
/// Lying down may itself move a body this far (1.7 m seen).
const LAID_OFF: f32 = 2.5;
/// Farther than this it was put elsewhere (a teleport): that is its spot now.
const ELSEWHERE: f32 = 30.0;

/// Where this player's own body came to rest. Seen 22.12: knocked out but on its feet it went 12 m in
/// three minutes, frozen as it was. It is put back, whether or not any way laid it down.
#[derive(Debug, Clone, Copy, Default)]
pub struct Spot {
    at: Option<[f32; 3]>,
    laid: bool,
    /// Set down by whoever moved it: its spot is where it comes to rest again.
    down: Option<Settle>,
    moved: bool,
}

impl Spot {
    /// The body, at `at` now: where to put it back, if it has gone. `rests`: it has come to rest;
    /// `done`: laid down, or nothing more is tried ([`Lay::done`]); `moved`: somebody moves it (a
    /// stretcher, a car, a teleport): the old spot is forgotten.
    pub fn back(&mut self, at: [f32; 3], rests: bool, done: bool, moved: bool, now: Instant) -> Option<[f32; 3]> {
        if moved {
            *self = Spot { moved: true, ..Spot::default() };
            return None;
        }
        let Some(spot) = self.at else {
            if rests && (!self.moved || self.down.get_or_insert_with(|| Settle::new(at, now)).rests(at, now)) {
                *self = Spot { at: Some(at), laid: done, ..Spot::default() };
            }
            return None;
        };
        let off = across(at, spot);
        if off > ELSEWHERE || (done && !self.laid && off <= LAID_OFF) {
            *self = Spot { at: Some(at), laid: done, ..Spot::default() };
            return None;
        }
        self.laid = done;
        (off > if done { GONE } else { LAID_OFF }).then_some(spot)
    }
}

/// A head this high over the body's middle is a standing one's (it is 0.63 m; lying about none).
const HEAD_UP: f32 = 0.35;
/// How long lying down may take before the body is looked at, and how often it is then.
const LAID: Duration = Duration::from_millis(2500);
const LOOK: Duration = Duration::from_millis(500);

/// Whether a body lies, by its head and not by the game's word: seen 22.12, the passed-out scenario
/// was «in use» by the ped's flag while the body stood, their own and the double alike. One that
/// stands is laid down the next of `ways`; frozen only once it lies.
#[derive(Debug, Clone, Copy)]
pub struct Lay {
    way: usize,
    /// Ways tried since it last lay.
    tried: usize,
    look: Instant,
    /// `None`: not known yet.
    lies: Option<bool>,
    since: Instant,
    /// Stood up as soon as it was frozen: this one is not frozen any more.
    loose: bool,
}

/// What a look at the body found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Seen {
    /// Not looked at, or as before.
    Same,
    /// It lies now.
    Lies,
    /// It stands: to be laid down so.
    Down(usize),
    /// No way laid it down: left as it is.
    Stands,
}

impl Lay {
    /// Laid down `way` just now.
    pub fn new(way: usize, now: Instant) -> Lay {
        Lay { way, tried: 1, look: now + LAID, lies: None, since: now, loose: false }
    }

    pub fn way(&self) -> usize {
        self.way
    }

    /// It lies, or nothing more can be done: it may be frozen and held.
    pub fn done(&self) -> bool {
        self.lies.is_some()
    }

    pub fn may_freeze(&self) -> bool {
        self.done() && !self.loose
    }

    pub fn due(&self, now: Instant) -> bool {
        now >= self.look
    }

    /// `head`: the head's height over the body's middle, if the game says; `ways`: how many there are.
    pub fn look(&mut self, head: Option<f32>, ways: usize, now: Instant) -> Seen {
        if !self.due(now) {
            return Seen::Same;
        }
        self.look = now + LOOK;
        // (Not told: taken for lying, as before there was a look.)
        if head.is_none_or(|h| h < HEAD_UP) {
            self.tried = 0;
            if self.lies.replace(true) == Some(true) {
                return Seen::Same;
            }
            self.since = now;
            return Seen::Lies;
        }
        match self.lies {
            // Got up by itself (a key, a push): the way that worked, again.
            Some(true) => {
                self.tried = 1;
                self.loose |= now.duration_since(self.since) < Duration::from_millis(1500);
            }
            Some(false) => return Seen::Same,
            None if self.tried >= ways => {
                self.lies = Some(false);
                return Seen::Stands;
            }
            None => {
                self.way = (self.way + 1) % ways;
                self.tried += 1;
            }
        }
        self.lies = None;
        self.look = now + LAID;
        Seen::Down(self.way)
    }
}

/// Raised: where the player lay, held against what getting up does to them for a moment.
#[derive(Debug, Clone, Copy)]
pub struct Stood {
    at: [f32; 3],
    until: Instant,
}

impl Stood {
    pub fn new(at: [f32; 3], now: Instant) -> Stood {
        Stood { at, until: now + Duration::from_millis(250) }
    }

    /// The spot to put them back on, when getting up moved them off it. Too short a while for a
    /// player to have walked that far.
    pub fn back(&self, at: [f32; 3], now: Instant) -> Option<[f32; 3]> {
        let gone = across(at, self.at).max((at[2] - self.at[2]).abs());
        // (Farther than getting up throws anyone: moved on purpose, to a hospital or a jail.)
        (now < self.until && gone > 1.5 && gone < 10.0).then_some(self.at)
    }

    pub fn over(&self, now: Instant) -> bool {
        now >= self.until
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::glide::{Move, Playback};

    #[test]
    fn a_body_thrown_is_frozen_when_it_lies_not_in_the_air() {
        let t0 = Instant::now();
        let mut s = Settle::new([0.0, 0.0, 10.0], t0);
        let mut frozen = None;
        for i in 1..200 {
            let t = i as f32 * 0.033;
            // Falls 10 m, then slides to a stop.
            let z = (10.0 - 4.9 * t * t).max(0.0);
            let x = 6.0 * t.min(2.0);
            if s.rests([x, 0.0, z], t0 + Duration::from_secs_f32(t)) {
                frozen = Some((x, z));
                break;
            }
        }
        assert_eq!(frozen, Some((12.0, 0.0)));
        // Never at rest (in the water): frozen after a while.
        let mut s = Settle::new([0.0; 3], t0);
        assert!(!s.rests([1.0; 3], t0 + Duration::from_secs(1)));
        assert!(s.rests([2.0; 3], t0 + Duration::from_secs(5)));
    }

    /// A player falls, slides 6 m, is carried 30 m by a medic and lies there. `held`: as now; else
    /// as before, the double put down at the first packet that says «lies».
    fn farthest(held: bool) -> f32 {
        let base = Instant::now();
        let at = |t: f32| base + Duration::from_secs_f32(t);
        let own = |t: f32| [(t * 6.0).min(6.0) + ((t - 5.0) * 3.0).clamp(0.0, 30.0), 0.0, 0.0];
        let (mut play, mut double) = (Playback::new(base), None::<[f32; 3]>);
        for f in 0..1200 {
            let t = f as f32 / 60.0;
            if f % 3 == 0 {
                play.heard(&Move { ts: Some((t * 1000.0) as u32), at: at(t), p: own(t), h: 0.0, car: None });
            }
            play.frame(at(t));
            let to = play.foot().unwrap().p;
            match &mut double {
                None => double = Some(to),
                Some(d) if held && off(*d, to, false) => *d = to,
                Some(_) => {}
            }
        }
        across(double.unwrap(), own(20.0))
    }

    #[test]
    fn the_double_lies_where_the_player_does() {
        assert!(farthest(false) > 30.0, "the test no longer shows the fault");
        assert!(farthest(true) < 0.2, "got {}", farthest(true));
    }

    /// Bodies the game lays down only the ways in `works`: how each ends, and after how many tries.
    #[test]
    fn a_body_that_stands_is_laid_down_another_way() {
        let t0 = Instant::now();
        let run = |works: &[usize]| {
            let (mut lay, mut way, mut tries, mut said) = (Lay::new(0, t0), 0, 1, Vec::new());
            for f in 0..1200 {
                let head = if works.contains(&way) { -0.1 } else { 0.63 };
                match lay.look(Some(head), 5, t0 + Duration::from_millis(33 * f)) {
                    Seen::Same => {}
                    Seen::Down(w) => (way, tries) = (w, tries + 1),
                    s => said.push(s),
                }
            }
            (lay.way(), tries, said, lay.done())
        };
        assert_eq!(run(&[0]), (0, 1, vec![Seen::Lies], true));
        assert_eq!(run(&[3]), (3, 4, vec![Seen::Lies], true));
        // None works: every way once, then left alone.
        assert_eq!(run(&[]), (4, 5, vec![Seen::Stands], true));
        // Up by itself: laid down the same way again.
        let mut lay = Lay::new(2, t0);
        let at = |s: f32| t0 + Duration::from_secs_f32(s);
        assert_eq!(lay.look(Some(0.6), 5, at(1.0)), Seen::Same, "still lying down");
        assert_eq!(lay.look(Some(0.0), 5, at(3.0)), Seen::Lies);
        assert!(lay.may_freeze());
        assert_eq!(lay.look(Some(0.6), 5, at(6.0)), Seen::Down(2));
        assert!(!lay.done());
        // Up at once after it was frozen: never frozen again.
        assert_eq!(lay.look(Some(0.0), 5, at(9.0)), Seen::Lies);
        assert!(lay.may_freeze());
        assert_eq!(lay.look(Some(0.6), 5, at(9.6)), Seen::Down(2));
        assert_eq!(lay.look(Some(0.0), 5, at(13.0)), Seen::Lies);
        assert!(lay.done() && !lay.may_freeze());
        // The game does not say where the head is: as before.
        assert_eq!(Lay::new(0, t0).look(None, 5, at(3.0)), Seen::Lies);
    }

    /// The game as seen 22.12: a lying double takes only the ways in `takes`. A body slides 3 m in
    /// 3 s and lies there.
    fn held(takes: &[Way]) -> (f32, usize) {
        let base = Instant::now();
        let (mut hold, mut double, mut laid) = (Hold::default(), [0.0f32; 3], 0);
        for f in 0..600 {
            let t = f as f32 / 60.0;
            let to = [t.min(3.0), 0.0, 0.0];
            if let Some(way) = hold.next(double, to, t < 3.0, base + Duration::from_secs_f32(t)) {
                laid += usize::from(way == Way::Again);
                if takes.contains(&way) {
                    double = to;
                }
            }
        }
        (across(double, [3.0, 0.0, 0.0]), laid)
    }

    #[test]
    fn a_lying_double_reaches_its_body_whichever_way_the_game_takes() {
        for takes in [&[Way::Kept, Way::Loose, Way::Again][..], &[Way::Loose, Way::Again]] {
            let (gap, laid) = held(takes);
            assert!(gap <= ACROSS && laid == 0, "{gap} m, laid down again {laid} times");
        }
        let (gap, laid) = held(&[Way::Again]);
        assert!(gap <= ACROSS && (1..=5).contains(&laid), "{gap} m, laid {laid} times");
    }

    #[test]
    fn a_raised_player_stands_where_they_lay() {
        let t0 = Instant::now();
        let s = Stood::new([5.0, 5.0, 1.0], t0);
        assert_eq!(s.back([5.3, 5.0, 1.2], t0 + Duration::from_millis(50)), None);
        assert_eq!(s.back([9.0, 5.0, 1.0], t0 + Duration::from_millis(50)), Some([5.0, 5.0, 1.0]));
        assert_eq!(s.back([9.0, 5.0, 1.0], t0 + Duration::from_millis(300)), None, "walked off");
        assert_eq!(s.back([900.0, 5.0, 1.0], t0 + Duration::from_millis(50)), None, "taken to a hospital");
        assert!(s.over(t0 + Duration::from_millis(300)));
    }

    #[test]
    fn a_body_on_its_feet_does_not_walk_away() {
        let t = Instant::now();
        let at = |x: f32| [x, 0.0, 0.0];
        let mut spot = Spot::default();
        // Thrown out of a car it goes where it goes; where it rests is its spot.
        assert_eq!(spot.back(at(0.0), false, false, false, t), None);
        assert_eq!(spot.back(at(5.0), true, false, false, t), None);
        // The pose moves it as it lies down: that is not going away.
        assert_eq!(spot.back(at(6.7), true, false, false, t), None);
        assert_eq!(spot.back(at(6.7), true, true, false, t), None);
        // Then a step is a step too far, laid down or not.
        assert_eq!(spot.back(at(7.0), true, true, false, t), None);
        assert_eq!(spot.back(at(7.5), true, true, false, t), Some(at(6.7)));
        assert_eq!(spot.back(at(9.9), false, false, false, t), Some(at(6.7)));
        // Put elsewhere at once (a teleport): that is its spot.
        assert_eq!(spot.back(at(900.0), true, true, false, t), None);
        assert_eq!(spot.back(at(901.0), true, true, false, t), Some(at(900.0)));
    }

    /// The medics' case (22.12): fell at A, carried to B, set down while still being caught up with.
    #[test]
    fn a_body_set_down_by_a_medic_stays_where_it_was_set_down() {
        let t = Instant::now();
        let at = |x: f32| [x, 0.0, 0.0];
        let ms = |n: u64| t + Duration::from_millis(n);
        let mut spot = Spot::default();
        assert_eq!(spot.back(at(0.0), true, true, false, t), None);
        for i in 0..100 {
            assert_eq!(spot.back(at(i as f32 * 0.2), true, true, true, ms(i * 30)), None, "carried");
        }
        // Set down, 3.6 m behind the medic and still sliding; then at rest.
        for i in 0..20 {
            assert_eq!(spot.back(at(20.0 + i as f32 * 0.18), true, true, false, ms(3000 + i * 30)), None);
        }
        for i in 0..40 {
            assert_eq!(spot.back(at(23.42), true, true, false, ms(3600 + i * 30)), None);
        }
        // There it is held: not at A, not where the stretcher let go.
        assert_eq!(spot.back(at(24.5), true, true, false, ms(5000)), Some(at(23.42)));
    }
}
