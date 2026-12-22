//! LinkoArts: the fiber's side of the police's tools on an RP server (`crate::police`).
//!
//! * The kit's weapons are given as the kept ones are (`progress_act::give_weapon`). This build
//!   has no native that takes one weapon away, so a kit handed back stays in the hands.
//! * At the wheel on duty the keys turn the light bar and the spotlight on: the mod's own lights
//!   (`DRAW_LIGHT_WITH_RANGE`, the game's: walls hide them): the bar is a red and a blue lamp over
//!   the roof, flashing in turn; the spotlight is a light where the line the camera looks along
//!   first hits something ([`probe`]), so the mouse turns it. They are drawn on any car, a plain
//!   one too. With `siren_native` named in settings.ini the siren's sound is turned on with the
//!   bar; without it the sound is the game's own (the horn of a police car).
//! * `game_siren=1` (settings.ini; the default, not seen in the game yet): the car's own light bar and siren in
//!   place of the lamps ([`game_siren`]), on this car and on the others' copies. A car whose bar the
//!   game did not light, or that has none ([`PoliceAct::own_bar`]), keeps the lamps. The calls are
//!   ViceNativeELS's (`src/main.cpp`, © 2026 paulohenriquekavasouza, MIT licence).
//! * The others' cars carry `lb` and `sl` in their packets ([`heard`]): the same lamps are drawn
//!   on their copies, while the packets keep coming.

use super::*;

const GET_FINAL_RENDERED_CAM_COORD: u64 = 0x13D4_BE90_ACAD_1FDA;
const GET_FINAL_RENDERED_CAM_ROT: u64 = 0x7A22_D935_9FD9_7A42;
const DRAW_LIGHT_WITH_RANGE: u64 = 0xF206_D80B_2D26_1FB3;

/// The game's own siren: `(car, mute)`, then `(car, on)`: the lights and the sound; whether they are on.
const SET_VEHICLE_HAS_MUTED_SIRENS: u64 = 0xA8F2_1F3C_1960_BF50;
const SET_VEHICLE_SIREN: u64 = 0x1B91_07B9_A2DD_FF65;
const IS_VEHICLE_SIREN_ON: u64 = 0x2BD8_340A_7E06_12F6;
const IS_VEHICLE_SIREN_AUDIO_ON: u64 = 0xC320_47AE_EAF9_E21B;
/// `(car, pattern)`: whether the car's lights have it. One with none of these has no bar of its own.
const HAS_LIGHT_PATTERN: u64 = 0xFC9D_0AD9_7D30_A03C;
const LIGHT_PATTERNS: [u32; 4] = [0x4033_CB99, 0xD3E0_33B7, 0x30A1_42F2, 0x4B14_9EA1];
/// A car's version may be put on a while after it: its lights are looked for again this often. The
/// game's siren is given this long before the log says whether it is on.
const PATTERNS_EVERY: Duration = Duration::from_secs(2);
const SIREN_TOLD: Duration = Duration::from_secs(1);

/// The bar's lamps: over the car's origin, to its sides, how far they shine and how bright.
const BAR_HEIGHT: f32 = 1.5;
const BAR_HALF: f32 = 0.45;
const BAR_RANGE: f32 = 14.0;
const BAR_POWER: f32 = 18.0;
/// How far the spotlight reaches, and how often its line is probed.
const SPOT_FAR: f32 = 90.0;
const SPOT_EVERY: Duration = Duration::from_millis(50);
/// A copy's lamps are drawn this long after its last packet, and only this near.
const COPY_FRESH: Duration = Duration::from_millis(1500);
const DRAW_RANGE: f32 = 250.0;

/// What the copies of the others' cars carry: the car, its bar, its spotlight's point, when heard.
static COPIES: Mutex<Vec<(Entity, u8, Option<[f32; 3]>, Instant)>> = Mutex::new(Vec::new());

/// A packet of another player's car was applied to its copy.
pub(super) fn heard(car: Entity, ride: &Ride) {
    let Ok(mut copies) = COPIES.lock() else { return };
    copies.retain(|c| c.0 != car);
    if ride.lb != 0 || ride.sl.is_some() {
        copies.push((car, ride.lb, ride.sl, Instant::now()));
    }
}

/// The car's own lights and siren on or off; `quiet`: the lights alone. The sound is said first, so
/// that a quiet bar does not wail for a moment.
pub(super) unsafe fn game_siren(hook: &Hook, car: Entity, on: bool, quiet: bool) {
    let [a, b] = car.cells();
    unsafe {
        call(hook, SET_VEHICLE_HAS_MUTED_SIRENS, &[a, b, u64::from(quiet)]);
        call(hook, SET_VEHICLE_SIREN, &[a, b, u64::from(on)]);
    }
}

/// This player's car goes out with its bar and its spotlight (and the siren with the bar's first step).
pub(super) fn outgoing(car: Option<Entity>, mut ride: Ride) -> Ride {
    if let Some(car) = car {
        let (lb, sl) = crate::police::outgoing(car.a);
        ride.lb = lb;
        ride.sl = sl;
        ride.sr |= lb == 1;
    }
    ride
}

#[derive(Default)]
pub(super) struct PoliceAct {
    rp: bool,
    began: Option<Instant>,
    next_probe: Option<Instant>,
    spot: Option<[f32; 3]>,
    /// The car whose siren this pass turned on (`siren_native`, `game_siren`), and the bar's step.
    siren: Option<(Entity, u8)>,
    /// It was turned on by the game's own calls ([`crate::police::game_siren`]): off by them too.
    by_game: bool,
    /// When the log says what the game made of it.
    siren_told: Option<Instant>,
    /// Whether the cars near have lights of their own, and when each is looked at again.
    patterns: HashMap<(u64, u64), (bool, Instant)>,
    /// The copies whose siren is quiet.
    quiet: HashMap<(u64, u64), bool>,
}

/// What the siren is to be turned to, from what it is: the car left to turn off, the one to turn on
/// (`true`) or to make louder or quieter (`false`).
type Turn = (Option<Entity>, Option<(Entity, u8, bool)>);
fn turn(was: Option<(Entity, u8)>, want: Option<(Entity, u8)>) -> Turn {
    let off = was.filter(|w| want.is_none_or(|n| n.0 != w.0)).map(|w| w.0);
    let on = want.filter(|n| was != Some(*n)).map(|n| (n.0, n.1, was.is_none_or(|w| w.0 != n.0)));
    (off, on)
}

impl PoliceAct {
    pub(super) unsafe fn tick(&mut self, hook: &Hook, cfg: &Config, spawner: &mut create::Spawner, ped: Entity, now: Instant) {
        if !crate::rp::is_rp() {
            if self.rp {
                if let Some((car, _)) = self.siren.filter(|s| unsafe { exists(hook, s.0) }) {
                    unsafe { world_sync::siren(hook, cfg, car, false, false) };
                }
                *self = PoliceAct::default();
                crate::police::reset();
                if let Ok(mut copies) = COPIES.lock() {
                    copies.clear();
                }
            }
            return;
        }
        self.rp = true;
        if !ped.valid() {
            return;
        }
        // LinkoArts: not while the save's own weapons are taken off (`crate::progress`).
        if !crate::progress::cleaning() && let Some(items) = crate::police::kit_to_give() {
            for i in &items {
                unsafe { progress_act::give_weapon(hook, spawner, ped, crate::progress::Weapon { id: i.weapon, ammo: i.ammo }) };
            }
            log_line(hook, &format!("police: the kit's weapons given: {}", items.len()));
        }
        let down = |name: &str| {
            let key = crate::config::key_code(name);
            key != 0 && (unsafe { GetAsyncKeyState(key as i32) } as u16) & 0x8000 != 0
        };
        let duty = crate::rpcity::service_on_duty();
        let driving = if duty {
            unsafe { vehicle_in(hook, ped) }.filter(|car| unsafe { seat_of(hook, ped, *car) } == Some(DRIVER_SEAT))
        } else {
            None
        };
        let (lights, tablet) =
            crate::police::tick(driving.map(|c| c.a), down(&cfg.siren_key), down(&cfg.spot_key), duty && down(&cfg.tablet_key));
        if tablet {
            crate::places::open_page("police");
        }
        let ms = now.duration_since(*self.began.get_or_insert(now)).as_millis();
        // The siren: the game's own with either step (quiet with the lights alone), or the native
        // settings.ini names with the sound's; off when that ends (a siren the game's own key turned
        // on is left alone).
        let ours = crate::police::game_siren(cfg);
        // Turned off for all (another server, `[parts]`) with the bar on: out as it was lit.
        if self.by_game && !ours {
            self.by_game = false;
            if let Some((car, _)) = self.siren.take().filter(|s| unsafe { exists(hook, s.0) }) {
                unsafe { game_siren(hook, car, false, false) };
            }
        }
        let wailing = driving.filter(|_| lights.bar == 1 || (ours && lights.bar == 2)).map(|c| (c, lights.bar));
        if wailing != self.siren {
            let (off, on) = turn(self.siren, wailing);
            if let Some(car) = off.filter(|c| unsafe { exists(hook, *c) }) {
                unsafe { world_sync::siren(hook, cfg, car, false, false) };
            }
            match on {
                Some((car, bar, true)) => unsafe { world_sync::siren(hook, cfg, car, true, bar == 2) },
                Some((car, bar, false)) => unsafe { mute(hook, car, bar == 2) },
                None => {}
            }
            self.siren = wailing;
            self.by_game = ours && wailing.is_some();
            self.siren_told = ours.then(|| now + SIREN_TOLD);
        }
        if self.siren_told.is_some_and(|t| now >= t) {
            self.siren_told = None;
            if let Some((car, step)) = self.siren {
                let [a, b] = car.cells();
                let yes = |n: u64| (unsafe { cell(hook, n, &[a, b]) } & 0xFF) != 0;
                log_line(hook, &format!(
                    "police: the game's siren, step {step}: on {}, its sound {}; the car {} a bar of its own",
                    yes(IS_VEHICLE_SIREN_ON), yes(IS_VEHICLE_SIREN_AUDIO_ON),
                    if unsafe { self.own_bar(hook, cfg, car, now) } { "has" } else { "shows no" }
                ));
            } else {
                log_line(hook, "police: the game's siren off");
            }
        }
        if let Some(car) = driving {
            let at = unsafe { coords(hook, car) };
            if lights.bar != 0 && !unsafe { self.own_bar(hook, cfg, car, now) } {
                unsafe { bar(hook, car, at, ms) };
            }
            if lights.spot {
                if self.next_probe.is_none_or(|t| now >= t) {
                    self.next_probe = Some(now + SPOT_EVERY);
                    self.spot = unsafe { aim(hook, car) }.filter(|p| crate::police::spot_ok(at, *p));
                }
                if let Some(p) = self.spot {
                    unsafe { spot(hook, at, p) };
                }
            } else {
                self.spot = None;
            }
            crate::police::spot_at(self.spot);
        } else {
            self.spot = None;
        }
        // The others' cars.
        let copies: Vec<(Entity, u8, Option<[f32; 3]>)> = match COPIES.lock() {
            Ok(mut copies) => {
                copies.retain(|c| now.saturating_duration_since(c.3) < COPY_FRESH);
                copies.iter().map(|c| (c.0, c.1, c.2)).collect()
            }
            Err(_) => Vec::new(),
        };
        if ours {
            // From the lights alone to the siren and back; the first of it is `dress_ride`'s.
            self.quiet.retain(|k, _| copies.iter().any(|c| (c.0.a, c.0.b) == *k));
            for (car, lb, _) in copies.iter().filter(|c| c.1 != 0) {
                if self.quiet.insert((car.a, car.b), *lb == 2).is_some_and(|was| was != (*lb == 2)) && unsafe { exists(hook, *car) } {
                    unsafe { mute(hook, *car, *lb == 2) };
                }
            }
        }
        self.patterns.retain(|_, p| now < p.1 + PATTERNS_EVERY);
        if copies.is_empty() {
            return;
        }
        let me = unsafe { coords(hook, ped) };
        for (car, lb, sl) in copies {
            if !unsafe { exists(hook, car) } {
                continue;
            }
            let at = unsafe { coords(hook, car) };
            if (at[0] - me[0]).hypot(at[1] - me[1]) > DRAW_RANGE {
                continue;
            }
            if lb != 0 && !unsafe { self.own_bar(hook, cfg, car, now) } {
                unsafe { bar(hook, car, at, ms) };
            }
            if let Some(p) = sl.filter(|p| crate::police::spot_ok(at, *p)) {
                unsafe { spot(hook, at, p) };
            }
        }
    }
}

impl PoliceAct {
    /// Whether the game lights `car`'s own bar now: the mod's lamps are not drawn then.
    unsafe fn own_bar(&mut self, hook: &Hook, cfg: &Config, car: Entity, now: Instant) -> bool {
        if !crate::police::game_siren(cfg) {
            return false;
        }
        let [a, b] = car.cells();
        let yes = |n: u64, cells: &[u64]| (unsafe { cell(hook, n, cells) } & 0xFF) != 0;
        if !yes(IS_VEHICLE_SIREN_ON, &[a, b]) {
            return false;
        }
        let known = self.patterns.get(&(a, b)).filter(|p| now < p.1).map(|p| p.0);
        known.unwrap_or_else(|| {
            let has = LIGHT_PATTERNS.iter().any(|p| yes(HAS_LIGHT_PATTERN, &[a, b, u64::from(*p)]));
            self.patterns.insert((a, b), (has, now + PATTERNS_EVERY));
            has
        })
    }
}

/// The siren's sound off or on again, its lights as they are.
unsafe fn mute(hook: &Hook, car: Entity, quiet: bool) {
    let [a, b] = car.cells();
    unsafe { call(hook, SET_VEHICLE_HAS_MUTED_SIRENS, &[a, b, u64::from(quiet)]) };
}

unsafe fn light(hook: &Hook, at: [f32; 3], rgb: (u8, u8, u8), range: f32, power: f32) {
    let f = |v: f32| u64::from(v.to_bits());
    let [xy, hz] = pack(at);
    unsafe { call(hook, DRAW_LIGHT_WITH_RANGE, &[xy, hz, u64::from(rgb.0), u64::from(rgb.1), u64::from(rgb.2), f(range), f(power)]) };
}

/// The bar's lamp lit now: red over the left of the roof, blue over the right.
unsafe fn bar(hook: &Hook, car: Entity, at: [f32; 3], ms: u128) {
    let Some(red) = crate::police::flash(ms) else { return };
    // The game's heading, radians: 0 is north (+y), growing to the west; the car's right is (cos, sin).
    let h = unsafe { heading(hook, car) };
    let side = if red { -BAR_HALF } else { BAR_HALF };
    let lamp = [at[0] + h.cos() * side, at[1] + h.sin() * side, at[2] + BAR_HEIGHT];
    unsafe { light(hook, lamp, if red { (255, 24, 24) } else { (36, 72, 255) }, BAR_RANGE, BAR_POWER) };
}

/// Where the line the rendered camera looks along first hits something that is not the car.
unsafe fn aim(hook: &Hook, car: Entity) -> Option<[f32; 3]> {
    // Every native answers in the same buffer: each is copied before the next is called.
    let read = |native: u64, args: &[u64]| {
        let r = unsafe { call(hook, native, args) };
        (!r.is_null()).then(|| unsafe { unpack([*r, *r.add(1)]) })
    };
    let at = read(GET_FINAL_RENDERED_CAM_COORD, &[])?;
    let rot = read(GET_FINAL_RENDERED_CAM_ROT, &[2])?;
    if at == [0.0; 3] || !at.iter().chain(&rot).all(|v| v.is_finite()) {
        return None;
    }
    // The way the camera looks: the reading of its rotation with the car ahead (`places_act`'s:
    // radians or degrees, 16.12).
    let (ahead, _) = super::places_act::ahead_toward(rot, at, unsafe { coords(hook, car) });
    let far = [at[0] + ahead[0] * SPOT_FAR, at[1] + ahead[1] * SPOT_FAR, at[2] + ahead[2] * SPOT_FAR];
    let hit = unsafe { probe(hook, at, far, car) }.unwrap_or(far);
    // A little off the wall, so that the light is not in it.
    Some([hit[0] - ahead[0] * 0.5, hit[1] - ahead[1] * 0.5, hit[2] - ahead[2] * 0.5])
}

/// The spotlight: a white light where it falls, wider the farther, and the lamp's glow on the car.
unsafe fn spot(hook: &Hook, car: [f32; 3], at: [f32; 3]) {
    let far = (0..3).map(|i| (at[i] - car[i]).powi(2)).sum::<f32>().sqrt();
    unsafe {
        light(hook, at, (255, 250, 235), (5.0 + far * 0.08).min(13.0), 30.0);
        light(hook, [car[0], car[1], car[2] + 1.3], (255, 250, 235), 3.0, 6.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_siren_is_turned_on_once_made_louder_as_it_is_and_off_with_its_car() {
        let (a, b) = (Entity { a: 1, b: 2 }, Entity { a: 3, b: 4 });
        assert_eq!(turn(None, Some((a, 2))), (None, Some((a, 2, true))));
        assert_eq!(turn(Some((a, 2)), Some((a, 1))), (None, Some((a, 1, false))), "the lights stay lit");
        assert_eq!(turn(Some((a, 1)), None), (Some(a), None));
        assert_eq!(turn(Some((a, 1)), Some((b, 1))), (Some(a), Some((b, 1, true))));
        assert_eq!(turn(Some((a, 1)), Some((a, 1))), (None, None));
    }
}
