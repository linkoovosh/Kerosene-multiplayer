//! LinkoArts: the fiber's side of the police's tools on an RP server (`crate::police`).
//!
//! * The kit's weapons are given as the kept ones are (`progress_act::give_weapon`). This build
//!   has no native that takes one weapon away, so a kit handed back stays in the hands.
//! * At the wheel on duty the keys turn the light bar and the spotlight on. The game of 1.0.2.1
//!   has no native for a car's siren or a searchlight, so both are the mod's own lights
//!   (`DRAW_LIGHT_WITH_RANGE`, the game's: walls hide them): the bar is a red and a blue lamp over
//!   the roof, flashing in turn; the spotlight is a light where the line the camera looks along
//!   first hits something ([`probe`]), so the mouse turns it. They are drawn on any car, a plain
//!   one too. With `siren_native` named in settings.ini the siren's sound is turned on with the
//!   bar's first step; without it the sound is the game's own (the horn of a police car).
//! * The others' cars carry `lb` and `sl` in their packets ([`heard`]): the same lamps are drawn
//!   on their copies, while the packets keep coming.

use super::*;

const GET_FINAL_RENDERED_CAM_COORD: u64 = 0x13D4_BE90_ACAD_1FDA;
const GET_FINAL_RENDERED_CAM_ROT: u64 = 0x7A22_D935_9FD9_7A42;
const DRAW_LIGHT_WITH_RANGE: u64 = 0xF206_D80B_2D26_1FB3;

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
    /// The car whose siren this pass turned on (`siren_native`).
    siren: Option<Entity>,
}

impl PoliceAct {
    pub(super) unsafe fn tick(&mut self, hook: &Hook, cfg: &Config, spawner: &mut create::Spawner, ped: Entity, now: Instant) {
        if !crate::rp::is_rp() {
            if self.rp {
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
        if let Some(items) = crate::police::kit_to_give() {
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
        // The siren's sound, where settings.ini names a native for it: on with the bar's first
        // step, off when that ends (a siren the game's own key turned on is left alone).
        let wailing = driving.filter(|_| lights.bar == 1);
        if wailing != self.siren {
            if let Some(car) = self.siren.filter(|c| unsafe { exists(hook, *c) }) {
                unsafe { world_sync::siren(hook, cfg, car, false) };
            }
            if let Some(car) = wailing {
                unsafe { world_sync::siren(hook, cfg, car, true) };
            }
            self.siren = wailing;
        }
        if let Some(car) = driving {
            let at = unsafe { coords(hook, car) };
            if lights.bar != 0 {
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
            if lb != 0 {
                unsafe { bar(hook, car, at, ms) };
            }
            if let Some(p) = sl.filter(|p| crate::police::spot_ok(at, *p)) {
                unsafe { spot(hook, at, p) };
            }
        }
    }
}

unsafe fn light(hook: &Hook, at: [f32; 3], rgb: (u8, u8, u8), range: f32, power: f32) {
    let f = |v: f32| u64::from(v.to_bits());
    let [xy, hz] = pack(at);
    unsafe { call(hook, DRAW_LIGHT_WITH_RANGE, &[xy, hz, u64::from(rgb.0), u64::from(rgb.1), u64::from(rgb.2), f(range), f(power)]) };
}

/// The bar's lamp lit now: red over the left of the roof, blue over the right.
unsafe fn bar(hook: &Hook, car: Entity, at: [f32; 3], ms: u128) {
    let Some(red) = crate::police::flash(ms) else { return };
    // The game's heading: 0 is north (+y), growing to the west; the car's right is (cos, sin).
    let h = unsafe { heading(hook, car) }.to_radians();
    let side = if red { -BAR_HALF } else { BAR_HALF };
    let lamp = [at[0] + h.cos() * side, at[1] + h.sin() * side, at[2] + BAR_HEIGHT];
    unsafe { light(hook, lamp, if red { (255, 24, 24) } else { (36, 72, 255) }, BAR_RANGE, BAR_POWER) };
}

/// Where the line the rendered camera looks along first hits something that is not the car.
unsafe fn aim(hook: &Hook, car: Entity) -> Option<[f32; 3]> {
    let at = unsafe { call(hook, GET_FINAL_RENDERED_CAM_COORD, &[]) };
    let rot = unsafe { call(hook, GET_FINAL_RENDERED_CAM_ROT, &[2]) };
    if at.is_null() || rot.is_null() {
        return None;
    }
    let at = unsafe { unpack([*at, *at.add(1)]) };
    let rot = unsafe { unpack([*rot, *rot.add(1)]) };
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
