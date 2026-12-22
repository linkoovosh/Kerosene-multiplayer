//! LinkoArts: the world the same on every screen -- the part of it that needs no game.
//!
//! A driver's game reads its car (doors, windows, health, siren, version) into the
//! [`Ride`] it sends; every other game works out here what to change on its copy of that
//! car ([`car_changes`]), and `game::world_sync` makes the changes with the game's natives.
//! The same goes for a player's grenade: the thrower's game follows it ([`Throw`]) and
//! says where it went off, and the others set an explosion off there.

use std::time::{Duration, Instant};

use crate::proto::Ride;

/// How many doors a car has bits for in [`Ride::dr`] and [`Ride::db`].
pub const DOORS: u8 = 6;
/// How many windows a car has bits for in [`Ride::wb`].
pub const WINDOWS: u8 = 8;
/// How far health may move before a copy is given the new figure: a scrape is not worth a call.
pub const HEALTH_STEP: i16 = 25;

/// What a copy of another player's car has been given so far.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct CarLook {
    /// Whether anything has been given yet: a new copy is given everything at once.
    pub dressed: bool,
    pub dr: u8,
    pub db: u8,
    pub wb: u8,
    pub bh: Option<i16>,
    pub eh: Option<i16>,
    pub sr: bool,
    pub dd: bool,
    pub pr: u32,
}

/// One change to make on a copy.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum CarChange {
    OpenDoor(u8),
    ShutDoor(u8),
    TearDoor(u8),
    BreakWindow(u8),
    Body(f32),
    Engine(f32),
    Siren(bool),
    /// Blow it up: it was wrecked while this copy watched.
    Wreck,
    /// It was a wreck already when this copy was made: dead, without a second explosion.
    Dead,
    Preset(u32),
}

/// What turns `look` (what the copy has) into `want` (what its driver's game says), and the
/// look the copy then has.  Nothing that cannot be undone is undone: a torn-off door, a broken
/// window and a wreck stay until the copy is made again.
pub fn car_changes(look: &CarLook, want: &Ride) -> (Vec<CarChange>, CarLook) {
    let mut out = Vec::new();
    let mut next = *look;
    let first = !look.dressed;
    next.dressed = true;
    for door in 0..DOORS {
        let bit = 1u8 << door;
        let torn = want.db & bit != 0;
        if torn && look.db & bit == 0 {
            out.push(CarChange::TearDoor(door));
            next.db |= bit;
            continue;
        }
        if torn || next.db & bit != 0 {
            continue;
        }
        let open = want.dr & bit != 0;
        let was = look.dr & bit != 0;
        if open && !was {
            out.push(CarChange::OpenDoor(door));
        } else if !open && was {
            out.push(CarChange::ShutDoor(door));
        }
    }
    next.dr = want.dr & !next.db;
    for window in 0..WINDOWS {
        let bit = 1u8 << window;
        if want.wb & bit != 0 && look.wb & bit == 0 {
            out.push(CarChange::BreakWindow(window));
            next.wb |= bit;
        }
    }
    if let Some(bh) = want.bh
        && look.bh.is_none_or(|had| (had - bh).abs() >= HEALTH_STEP)
    {
        out.push(CarChange::Body(f32::from(bh)));
        next.bh = Some(bh);
    }
    if let Some(eh) = want.eh
        && look.eh.is_none_or(|had| (had - eh).abs() >= HEALTH_STEP)
    {
        out.push(CarChange::Engine(f32::from(eh)));
        next.eh = Some(eh);
    }
    if want.sr != look.sr || (first && want.sr) {
        out.push(CarChange::Siren(want.sr));
        next.sr = want.sr;
    }
    if want.pr != 0 && want.pr != look.pr {
        // The version first: a preset puts the car's parts back on.
        out.insert(0, CarChange::Preset(want.pr));
        next.pr = want.pr;
    }
    if want.dd && !look.dd {
        out.push(if first { CarChange::Dead } else { CarChange::Wreck });
        next.dd = true;
    }
    (out, next)
}

/// How long a thrown grenade is followed before it is given up on.
pub const THROW_LIFE: Duration = Duration::from_secs(12);
/// How long a throw may go without its grenade being found at all (a throw the game made
/// nothing of, a weapon that is not a projectile).
pub const THROW_FIND: Duration = Duration::from_millis(1500);

/// A grenade the local player threw, followed until it is gone: where it was last is where it
/// went off.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Throw {
    pub w: u32,
    pub since: Instant,
    pub last: Option<[f32; 3]>,
}

/// What a look at a thrown grenade says.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Thrown {
    /// Still in the air or rolling: look again.
    Flying,
    /// Gone: it went off here.
    WentOff([f32; 3]),
    /// Never found, or followed too long: forget it.
    Lost,
}

impl Throw {
    pub fn new(w: u32, now: Instant) -> Throw {
        Throw { w, since: now, last: None }
    }

    /// One look: `found` is where the game has the grenade now, `None` when it has none.
    pub fn look(&mut self, found: Option<[f32; 3]>, now: Instant) -> Thrown {
        let age = now.saturating_duration_since(self.since);
        match (found, self.last) {
            (Some(p), _) if age <= THROW_LIFE => {
                self.last = Some(p);
                Thrown::Flying
            }
            (Some(_), _) => Thrown::Lost,
            (None, Some(p)) => Thrown::WentOff(p),
            (None, None) if age <= THROW_FIND => Thrown::Flying,
            (None, None) => Thrown::Lost,
        }
    }
}

/// A player's stars as the overlay can draw them (`*` each; its font has no star).
pub fn stars(n: u8) -> String {
    "*".repeat(usize::from(n.min(5)))
}

/// LinkoArts: whether the game's rotations are read as they are taken: radians, yaw third and the
/// same as the heading. Judged on headings away from north (near it degrees and radians look
/// alike); until it is sure, and if it ever turns out otherwise, cars are turned by heading only.
#[derive(Debug, Clone, Copy)]
pub struct Turns {
    agree: u32,
    differ: u32,
}

impl Turns {
    pub const fn new() -> Turns {
        Turns { agree: 0, differ: 0 }
    }

    /// A car's rotation `r` (pitch, roll, yaw) and its heading `h`: its pitch and roll, when they
    /// can be believed.
    pub fn seen(&mut self, r: [f32; 3], h: f32) -> Option<[f32; 2]> {
        if !r.iter().all(|v| v.is_finite()) {
            return None;
        }
        let same = crate::glide::shortest_angle(r[2] - h).abs() < 0.03;
        // (Pitched steeply the heading may be read otherwise: nothing learnt there.)
        if crate::glide::shortest_angle(h).abs() > 0.3 && r[0].abs() < 0.5 {
            if same {
                self.agree = self.agree.saturating_add(1);
            } else {
                self.differ = self.differ.saturating_add(1);
            }
        }
        let sure = self.agree >= 30 && self.differ < self.agree / 20;
        (sure && r[0].abs() <= 1.6 && r[1].abs() <= 3.2).then_some([r[0], r[1]])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn car() -> Ride {
        Ride::at(0x1234, [0.0; 3], 0.0)
    }

    #[test]
    fn a_new_copy_is_given_what_its_car_has_and_nothing_else() {
        let want = Ride { dr: 0b1, wb: 0b100, bh: Some(700), eh: Some(900), sr: true, ..car() };
        let (changes, look) = car_changes(&CarLook::default(), &want);
        assert_eq!(
            changes,
            vec![
                CarChange::OpenDoor(0),
                CarChange::BreakWindow(2),
                CarChange::Body(700.0),
                CarChange::Engine(900.0),
                CarChange::Siren(true),
            ]
        );
        assert!(look.dressed);
        // The same packet again changes nothing.
        assert!(car_changes(&look, &want).0.is_empty());
        // A plain car from an older mod changes nothing on a new copy.
        assert!(car_changes(&CarLook::default(), &car()).0.is_empty());
    }

    #[test]
    fn a_door_shuts_a_torn_one_stays_off_and_a_scrape_is_not_worth_a_call() {
        let open = Ride { dr: 0b11, bh: Some(1000), ..car() };
        let (_, look) = car_changes(&CarLook::default(), &open);
        let shut = Ride { dr: 0b01, db: 0b10, bh: Some(990), ..car() };
        let (changes, look) = car_changes(&look, &shut);
        assert_eq!(changes, vec![CarChange::TearDoor(1)]);
        // The torn door is never shut or opened again, whatever is said of it.
        let (changes, _) = car_changes(&look, &Ride { dr: 0b10, db: 0, bh: Some(900), ..car() });
        assert_eq!(changes, vec![CarChange::ShutDoor(0), CarChange::Body(900.0)]);
    }

    #[test]
    fn the_version_goes_first_and_a_wreck_is_blown_up_once() {
        let (_, look) = car_changes(&CarLook::default(), &car());
        let want = Ride { pr: 0x5542_604E, sr: true, dd: true, ..car() };
        let (changes, look) = car_changes(&look, &want);
        assert_eq!(changes, vec![CarChange::Preset(0x5542_604E), CarChange::Siren(true), CarChange::Wreck]);
        assert!(car_changes(&look, &want).0.is_empty());
        // A copy made of a car already wrecked is not blown up a second time.
        let (changes, _) = car_changes(&CarLook::default(), &Ride { dd: true, ..car() });
        assert_eq!(changes, vec![CarChange::Dead]);
        // A siren turned off is turned off.
        let (changes, _) = car_changes(&look, &Ride { pr: 0x5542_604E, dd: true, ..car() });
        assert_eq!(changes, vec![CarChange::Siren(false)]);
    }

    #[test]
    fn a_grenade_goes_off_where_it_was_last_seen() {
        let t0 = Instant::now();
        let mut throw = Throw::new(7, t0);
        assert_eq!(throw.look(None, t0 + Duration::from_millis(100)), Thrown::Flying);
        assert_eq!(throw.look(Some([1.0, 2.0, 3.0]), t0 + Duration::from_millis(200)), Thrown::Flying);
        assert_eq!(throw.look(Some([4.0, 5.0, 6.0]), t0 + Duration::from_secs(2)), Thrown::Flying);
        assert_eq!(throw.look(None, t0 + Duration::from_secs(3)), Thrown::WentOff([4.0, 5.0, 6.0]));
        // One never found is given up on; one followed too long too.
        let mut nothing = Throw::new(7, t0);
        assert_eq!(nothing.look(None, t0 + THROW_FIND + Duration::from_millis(1)), Thrown::Lost);
        let mut forever = Throw::new(7, t0);
        assert_eq!(forever.look(Some([0.0; 3]), t0 + THROW_LIFE + Duration::from_millis(1)), Thrown::Lost);
    }

    #[test]
    fn stars_are_at_most_five() {
        assert_eq!(stars(0), "");
        assert_eq!(stars(3), "***");
        assert_eq!(stars(9), "*****");
    }

    #[test]
    fn a_cars_rotation_is_believed_once_it_agrees_with_its_heading() {
        let mut t = Turns::new();
        for i in 0..30 {
            let h = 1.0 + i as f32 * 0.01;
            let got = t.seen([0.1, -0.05, h], h);
            assert_eq!(got.is_some(), i == 29);
        }
        // Radians for degrees: never.
        let mut t = Turns::new();
        for _ in 0..200 {
            assert!(t.seen([5.0, 1.0, 57.3], 1.0).is_none());
        }
        // Near north they look alike: nothing is learnt.
        let mut t = Turns::new();
        for _ in 0..200 {
            assert!(t.seen([0.0, 0.0, 0.0], 0.0).is_none());
        }
    }
}
