//! LinkoArts: the game's own closed areas on an RP server (22.12: the state prison made the prisoner, the
//! freed one and the officer wanted, and its towers are manned; the server's `police/zones.rs`).
//!
//! * `law_pass {zones: [{why, p: [x, y], r, everywhere, hard}]}`: where the game's law leaves this player
//!   be. Whole each time it changes; an empty list, or an older server: nowhere.
//! * `hard` (the prison): the game's wanted level is off within the circle, before it could give a star,
//!   and its police and guards do not see the player. `why`: `jailed` (`everywhere`), `freed`, `duty`.
//! * Not `hard` (a service's own house, a job's yard): stars that come there by themselves are taken off.
//! * Held (in handcuffs, serving): the wanted level is off anywhere.
//! * Stars brought from outside stay. A shot or a blow ends the pass for [`CRIME`], except in the prison
//!   for who serves or is on duty there.
//! * `why: "police"` (`everywhere`, `hard`; the server's `police/immunity.rs`): an officer, on duty or not,
//!   whatever they do. The game gives no star for its own officer killed then: [`Cops`] sees it, and
//!   `cop_npc_killed {p}` tells the server, which decides.
//! * `law_stars {stars, reason}`: the game's own stars for a kill or an escape, put on once ([`Want`]); 0: off.
//!
//! [`Watch::step`] decides, once a pass of the game's fiber (`game::rp_act`); no game calls here.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde_json::Value;

/// After a shot or a blow nothing is forgiven for this long.
pub const CRIME: Duration = Duration::from_secs(60);

#[derive(Clone, Debug, PartialEq)]
pub struct Zone {
    pub why: String,
    pub p: [f32; 2],
    pub r: f32,
    pub everywhere: bool,
    pub hard: bool,
}

impl Zone {
    fn holds(&self, at: [f32; 3]) -> bool {
        self.everywhere || (at[0] - self.p[0]).hypot(at[1] - self.p[1]) <= self.r
    }
}

static ZONES: Mutex<Vec<Zone>> = Mutex::new(Vec::new());
static WANT: Mutex<Option<Want>> = Mutex::new(None);

/// The server's `law_stars`, till the game has them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Want {
    pub stars: i32,
    /// First tried.
    since: Option<Instant>,
}

/// Tried for this long: the game may be loading, or the shield still up.
const WANT_FOR: Duration = Duration::from_secs(60);
const OFF_FOR: Duration = Duration::from_secs(5);

/// `law_stars`.
pub fn want(payload: &Value) {
    let stars = payload.get("stars").and_then(Value::as_u64).unwrap_or(0).min(5) as i32;
    *WANT.lock().unwrap_or_else(|e| e.into_inner()) = Some(Want { stars, since: None });
}

/// What to do about it with `have` stars now: `Some(n)`: raise to n, 0: take them off.
pub fn want_step(have: i32, shielded: bool, now: Instant) -> Option<i32> {
    let mut w = WANT.lock().unwrap_or_else(|e| e.into_inner());
    let one = w.as_mut()?;
    let since = *one.since.get_or_insert(now);
    let stars = one.stars;
    let (there, long) = if stars == 0 { (have == 0, OFF_FOR) } else { (have >= stars, WANT_FOR) };
    if there && !shielded || now >= since + long {
        *w = None;
        return None;
    }
    (!shielded && !there).then_some(stars)
}

/// Whether the game's officers around are watched: the game itself would not notice their killer.
pub fn watching() -> bool {
    ZONES.lock().unwrap_or_else(|e| e.into_inner()).iter().any(|z| z.why == "police")
}

/// The game's officers around, by entity: who of them was alive.
#[derive(Default)]
pub struct Cops {
    alive: std::collections::HashSet<u64>,
}

impl Cops {
    /// `seen`: (the entity, dead, this player hurt it). Those killed by this player since the last look.
    pub fn step(&mut self, seen: &[(u64, bool, bool)]) -> Vec<u64> {
        let killed = seen.iter().filter(|(e, dead, by_me)| *dead && *by_me && self.alive.contains(e)).map(|s| s.0).collect();
        self.alive = seen.iter().filter(|s| !s.1).map(|s| s.0).collect();
        killed
    }
}

fn zones_of(payload: &Value) -> Vec<Zone> {
    let one = |z: &Value| {
        let num = |v: Option<&Value>| v.and_then(Value::as_f64).map(|n| n as f32).filter(|n| n.is_finite());
        let yes = |k: &str| z.get(k).and_then(Value::as_bool) == Some(true);
        let p = z.get("p").and_then(Value::as_array);
        let at = |i: usize| num(p.and_then(|p| p.get(i)));
        let everywhere = yes("everywhere");
        let (p, r) = if everywhere { ([0.0; 2], 0.0) } else { ([at(0)?, at(1)?], num(z.get("r"))?.clamp(0.0, 1000.0)) };
        Some(Zone { why: z.get("why").and_then(Value::as_str).unwrap_or("").into(), p, r, everywhere, hard: yes("hard") })
    };
    payload.get("zones").and_then(Value::as_array).map(|l| l.iter().filter_map(one).take(256).collect()).unwrap_or_default()
}

/// `law_pass`; how many zones it has.
pub fn pass(payload: &Value) -> usize {
    let zones = zones_of(payload);
    let n = zones.len();
    *ZONES.lock().unwrap_or_else(|e| e.into_inner()) = zones;
    n
}

/// Off the server.
pub fn reset() {
    ZONES.lock().unwrap_or_else(|e| e.into_inner()).clear();
    *WANT.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

/// The zones at a point: the hard one, else the other.
pub fn zone_at(at: [f32; 3]) -> Option<Zone> {
    let zones = ZONES.lock().unwrap_or_else(|e| e.into_inner());
    zones.iter().find(|z| z.hard && z.holds(at)).or_else(|| zones.iter().find(|z| z.holds(at))).cloned()
}

/// What the fiber sees this pass.
#[derive(Clone, Debug)]
pub struct See {
    pub stars: i32,
    /// Shooting or in a fist fight now.
    pub violent: bool,
    /// In handcuffs or serving: by the mod's own word (an older server sends no `law_pass`).
    pub held: bool,
    pub zone: Option<Zone>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Do {
    /// The game's wanted level off, its police and guards blind to the player; why.
    pub shield: Option<String>,
    /// The stars of now taken off.
    pub clear: bool,
}

#[derive(Default)]
pub struct Watch {
    shield: bool,
    /// Within a zone, no stars seen since it came in: those that come now are the zone's.
    clean: bool,
    crime: Option<Instant>,
}

impl Watch {
    pub fn step(&mut self, see: &See, now: Instant) -> Do {
        if see.violent {
            self.crime = Some(now + CRIME);
        }
        if self.crime.is_some_and(|t| now >= t) {
            self.crime = None;
        }
        let out = self.decide(see);
        self.shield = out.shield.is_some();
        out
    }

    fn decide(&mut self, see: &See) -> Do {
        if see.held {
            self.clean = true;
            return Do { shield: Some("held".into()), clear: see.stars > 0 };
        }
        let Some(zone) = &see.zone else {
            self.clean = false;
            return Do::default();
        };
        let jailed = zone.why == "jailed";
        let forgiven = jailed || (zone.hard && matches!(zone.why.as_str(), "duty" | "police")) || self.crime.is_none();
        self.clean = jailed || (forgiven && (self.clean || self.shield || see.stars == 0));
        if !self.clean {
            return Do::default();
        }
        Do { shield: zone.hard.then(|| zone.why.clone()), clear: see.stars > 0 }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn zone(why: &str, hard: bool) -> Option<Zone> {
        Some(Zone { why: why.into(), p: [0.0, 0.0], r: 100.0, everywhere: false, hard })
    }

    fn see(stars: i32, zone: Option<Zone>) -> See {
        See { stars, violent: false, held: false, zone }
    }

    fn shield(why: &str, clear: bool) -> Do {
        Do { shield: Some(why.into()), clear }
    }

    #[test]
    fn the_servers_word_is_read_whole_and_a_broken_zone_is_left_out() {
        let list = zones_of(&json!({ "zones": [
            { "why": "duty", "p": [-5066.0, 1780.0], "r": 174.5, "everywhere": false, "hard": true },
            { "why": "work", "p": [1.0], "r": 80.0 },
            { "why": "jailed", "everywhere": true, "hard": true },
            { "why": "work", "p": [5.0, 6.0], "r": 80 },
        ]}));
        assert_eq!(list.len(), 3);
        assert!(list[0].hard && list[0].holds([-5000.0, 1700.0, 38.0]) && !list[0].holds([-4800.0, 1780.0, 0.0]));
        assert!(list[1].everywhere && list[1].holds([9000.0, 9000.0, 0.0]));
        assert!(!list[2].hard);
        assert!(zones_of(&json!({})).is_empty() && zones_of(&json!({ "zones": "x" })).is_empty());
    }

    #[test]
    fn who_serves_is_shielded_at_once_and_anywhere_even_with_stars() {
        let now = Instant::now();
        let mut w = Watch::default();
        assert_eq!(w.step(&see(3, zone("jailed", true)), now), shield("jailed", true));
        assert_eq!(w.step(&see(0, zone("jailed", true)), now), shield("jailed", false));
        // An older server without the pass, and handcuffs: by the mod's own word.
        let mut w = Watch::default();
        let held = See { stars: 2, violent: false, held: true, zone: None };
        assert_eq!(w.step(&held, now), shield("held", true));
        assert_eq!(w.step(&see(0, None), now), Do::default());
    }

    #[test]
    fn the_freed_and_the_officer_get_no_star_in_the_prison() {
        let now = Instant::now();
        for why in ["freed", "duty"] {
            let mut w = Watch::default();
            assert_eq!(w.step(&see(0, zone(why, true)), now), shield(why, false), "{why}");
            assert_eq!(w.step(&see(1, zone(why, true)), now), shield(why, true), "one that slipped in");
            assert_eq!(w.step(&see(0, None), now), Do::default(), "out of it the game's law again");
            assert_eq!(w.step(&see(2, None), now), Do::default());
        }
    }

    #[test]
    fn an_outsider_is_wanted_as_in_the_game() {
        let mut w = Watch::default();
        for stars in [0, 1, 3, 5] {
            assert_eq!(w.step(&see(stars, None), Instant::now()), Do::default());
        }
    }

    #[test]
    fn stars_from_outside_stay_till_they_go_out() {
        let now = Instant::now();
        for hard in [true, false] {
            let mut w = Watch::default();
            w.step(&see(3, None), now);
            assert_eq!(w.step(&see(3, zone("duty", hard)), now), Do::default());
            assert_eq!(w.step(&see(2, zone("duty", hard)), now), Do::default());
            assert_eq!(w.step(&see(0, zone("duty", hard)), now).shield.is_some(), hard);
            assert!(w.step(&see(1, zone("duty", hard)), now).clear);
        }
    }

    #[test]
    fn a_shot_or_a_blow_is_not_forgiven_but_to_the_officer_in_the_prison() {
        let now = Instant::now();
        let shot = |z: Option<Zone>| See { violent: true, ..see(0, z) };
        for (why, hard) in [("freed", true), ("work", false), ("duty", false), ("patient", false)] {
            let mut w = Watch::default();
            w.step(&see(0, zone(why, hard)), now);
            assert_eq!(w.step(&shot(zone(why, hard)), now), Do::default(), "{why}");
            assert_eq!(w.step(&see(2, zone(why, hard)), now + CRIME / 2), Do::default(), "{why}: its own stars");
            // The time is over but the stars are not: still its own.
            assert_eq!(w.step(&see(2, zone(why, hard)), now + CRIME * 2), Do::default(), "{why}");
            assert_eq!(w.step(&see(0, zone(why, hard)), now + CRIME * 2).shield.is_some(), hard);
        }
        for why in ["duty", "jailed"] {
            let mut w = Watch::default();
            w.step(&see(0, zone(why, true)), now);
            assert_eq!(w.step(&shot(zone(why, true)), now), shield(why, false));
        }
        // A shot just before the way in counts too.
        let mut w = Watch::default();
        w.step(&shot(None), now);
        assert_eq!(w.step(&see(0, zone("work", false)), now + CRIME / 2), Do::default());
        assert_eq!(w.step(&see(1, zone("work", false)), now + CRIME / 2), Do::default());
    }

    #[test]
    fn an_officer_is_never_wanted_whatever_it_does_but_stars_from_before_stay() {
        let now = Instant::now();
        let shot = |stars| See { violent: true, ..see(stars, zone("police", true)) };
        let mut w = Watch::default();
        assert_eq!(w.step(&shot(0), now), shield("police", false));
        assert_eq!(w.step(&shot(1), now), shield("police", true), "one that slipped in");
        // Joined with stars: they go out by themselves.
        let mut w = Watch::default();
        w.step(&see(3, None), now);
        assert_eq!(w.step(&see(3, zone("police", true)), now), Do::default());
        assert_eq!(w.step(&see(0, zone("police", true)), now), shield("police", false));
        // Dismissed, or the pass taken for a kill: the game's law again.
        assert_eq!(w.step(&see(0, None), now), Do::default());
        assert_eq!(w.step(&see(4, None), now), Do::default());
    }

    #[test]
    fn the_servers_stars_are_put_on_once_the_shield_is_down_and_no_more() {
        let now = Instant::now();
        assert_eq!(want_step(0, false, now), None, "none asked");
        want(&json!({ "stars": 3, "reason": "x" }));
        assert_eq!(want_step(0, true, now), None, "the shield is still up");
        assert_eq!(want_step(0, false, now), Some(3));
        assert_eq!(want_step(3, false, now), None);
        assert_eq!(want_step(1, false, now), None, "shaken off: the game's matter");
        want(&json!({ "stars": 0 }));
        assert_eq!(want_step(2, false, now), Some(0));
        assert_eq!(want_step(2, false, now + OFF_FOR), None);
        assert_eq!(want_step(2, false, now), None);
        want(&json!({ "stars": 4 }));
        want_step(0, false, now);
        assert_eq!(want_step(0, false, now + WANT_FOR), None, "not for ever");
    }

    #[test]
    fn an_officer_seen_alive_and_killed_here_is_told_once() {
        let mut c = Cops::default();
        assert!(c.step(&[(1, false, false), (2, false, true), (3, true, true)]).is_empty(), "3 lay there already");
        assert_eq!(c.step(&[(1, true, false), (2, true, true), (3, true, true)]), vec![2], "1 by somebody else");
        assert!(c.step(&[(2, true, true)]).is_empty());
    }

    #[test]
    fn a_hangar_and_a_station_take_only_the_stars_that_came_there() {
        let now = Instant::now();
        let mut w = Watch::default();
        assert_eq!(w.step(&see(0, zone("work", false)), now), Do::default());
        assert_eq!(w.step(&see(2, zone("work", false)), now), Do { shield: None, clear: true });
    }
}
