//! LinkoArts: the fiber's side of a car's nitro (`crate::nitro`), in single player, a lobby and on
//! an RP server alike.
//!
//! * **Who**: `nitro=0` none; an RP server ([`crate::rp::is_rp`]): the garage's car the server
//!   fitted (marked when it is made); anywhere else: any car the player drives.
//! * **When**: the driver's seat, a car (not a boat, an aircraft, a train or a bicycle) on its
//!   wheels and not in the air, faster than 20 km/h.
//! * **The push**: held, the key adds `ACCEL × boost` m/s each second along the car
//!   (`SET_VEHICLE_FORWARD_SPEED`, its third cell on 1.0.2.1), up to the level's ceiling.
//! * **The flame**: the mod's own lights at the car's tail (`DRAW_LIGHT_WITH_RANGE`, as the
//!   police's bar: they work on 1.0.2.1), a blue core and an orange tongue, flickering, bigger by
//!   level; the others' copies too, while their packets carry `nx` ([`heard`]).
//! * **The camera** (`nitro_fx`): the game's push-in (`CamPushInNeutral`, an AnimPostFX) when a
//!   burn begins, the hand shake (JOAAT32 names on 1.0.2.1) while it burns, and the pad's rumble.
//! * **The game's own nitrous** (`nitro_native`): the car with ours gets a capacity
//!   (`_OVERRIDE_NITROUS_CAPACITY`) and its level is kept to our tank (`_SET_NITROUS_LEVEL`): the
//!   game's gauge shows it, and its own nitrous (its button, its flame and sound) burns from it
//!   (`IS_NITROUS_ACTIVE` drains our tank). On an RP server a car without tuning that has the game's
//!   own nitrous is kept empty.
//! * **The gauge** (`nitro_hud`): over the minimap (or bottom right): «НИТРО II», the key, the
//!   tank, the heat, «ПЕРЕГРЕВ».

use super::*;

use crate::nitro::{Input, Mode};

const SET_VEHICLE_FORWARD_SPEED: u64 = 0x60ED_0918_0606_D50B;
const IS_VEHICLE_ON_ALL_WHEELS: u64 = 0xD69A_B11F_F2A2_EE6A;
const IS_THIS_MODEL_A_BOAT: u64 = 0xA48B_C4EA_8663_0383;
const IS_THIS_MODEL_A_HELI: u64 = 0xB987_4E62_FB53_9C94;
const IS_THIS_MODEL_A_PLANE: u64 = 0x5350_7852_9427_C5E3;
const IS_THIS_MODEL_A_TRAIN: u64 = 0x3E12_0E8B_03F7_3707;
const IS_THIS_MODEL_A_BICYCLE: u64 = 0xD7CA_5AE9_D45F_5198;
const HAS_NITROUS: u64 = 0xCAC4_3A3D_F623_52DD;
const IS_NITROUS_ACTIVE: u64 = 0x6A3A_984C_13B3_B0E7;
const SET_NITROUS_LEVEL: u64 = 0xF860_8BD9_6BB7_A1E7;
const OVERRIDE_NITROUS_CAPACITY: u64 = 0x2004_0CD6_E831_8D64;
const DRAW_LIGHT_WITH_RANGE: u64 = 0xF206_D80B_2D26_1FB3;
const SHAKE_GAMEPLAY_CAM: u64 = 0xAFAD_FAD6_264C_E4B9;
const STOP_GAMEPLAY_CAM_SHAKING: u64 = 0x6F04_9A06_1F21_BC2D;
const PLAY_ANIMPOSTFX_STACKHASH_TIMED: u64 = 0x5EB9_1486_87FC_9B77;
const SET_CONTROL_SHAKE: u64 = 0xECA7_2F2A_B74C_7793;

/// The game's own nitrous is read and kept to the tank this often.
const NATIVE_EVERY: Duration = Duration::from_millis(150);
/// The pad rumbles in steps this long.
const RUMBLE_EVERY: Duration = Duration::from_millis(120);
/// The camera's push-in when a burn begins, ms.
const PUSH_IN_MS: u64 = 700;
/// Where the flame is: behind the car's origin, over the ground (m).
const TAIL: f32 = 2.4;
const TAIL_UP: f32 = 0.45;
/// A copy's flame is drawn this long after its last packet, and only this near.
const COPY_FRESH: Duration = Duration::from_millis(600);
const DRAW_RANGE: f32 = 200.0;

/// What the copies of the others' cars carry: the car, its nitro's level, when heard.
static COPIES: Mutex<Vec<(Entity, u8, Instant)>> = Mutex::new(Vec::new());

/// A packet of another player's car was applied to its copy.
pub(super) fn heard(car: Entity, ride: &Ride) {
    let Ok(mut copies) = COPIES.lock() else { return };
    copies.retain(|c| c.0 != car);
    if ride.nx != 0 {
        copies.push((car, ride.nx.min(3), Instant::now()));
    }
}

/// This player's car goes out with its flame while the nitro burns.
pub(super) fn outgoing(mut ride: Ride) -> Ride {
    ride.nx = crate::nitro::burning_level();
    ride
}

#[derive(Default)]
pub(super) struct NitroAct {
    mode: Mode,
    /// The last car made for a purchase or the garage, already told to `crate::nitro`.
    marked: Option<u64>,
    last: Option<Instant>,
    began: Option<Instant>,
    /// Per model: a car the nitro pushes (not a boat, an aircraft, a train, a bicycle).
    pushable: HashMap<u64, bool>,
    /// The car the game's own nitrous was given a capacity (ours).
    native_car: Option<Entity>,
    next_native: Option<Instant>,
    game_burns: bool,
    shaking: bool,
    next_rumble: Option<Instant>,
}

impl NitroAct {
    pub(super) unsafe fn tick(&mut self, hook: &Hook, cfg: &Config, ped: Entity, made: Option<Entity>, now: Instant) {
        let dt = self.last.map_or(0.0, |t| now.saturating_duration_since(t).as_secs_f32()).min(0.1);
        self.last = Some(now);
        let ms = now.saturating_duration_since(*self.began.get_or_insert(now)).as_millis();
        let mode = if !cfg.nitro {
            Mode::Off
        } else if crate::rp::is_rp() {
            Mode::Rp
        } else {
            Mode::Free
        };
        if mode != self.mode {
            unsafe { self.calm(hook) };
            self.mode = mode;
            self.marked = None;
            self.native_car = None;
            crate::nitro::set_mode(mode);
            log_line(hook, &format!("nitro: {mode:?}"));
        }
        if mode == Mode::Rp
            && let Some(car) = made.filter(Entity::valid)
            && self.marked != Some(car.a)
        {
            self.marked = Some(car.a);
            crate::nitro::attach(car.a);
        }
        if mode == Mode::Off || !ped.valid() {
            unsafe { self.calm(hook) };
            return;
        }
        let at_wheel = unsafe { vehicle_in(hook, ped) }.filter(|car| unsafe { seat_of(hook, ped, *car) } == Some(DRIVER_SEAT));
        // A car the nitro pushes, and how it goes now.
        let mut driving = None;
        let mut speed = 0.0f32;
        let mut can = false;
        if let Some(car) = at_wheel {
            let [a, b] = car.cells();
            let model = unsafe { cell(hook, id::GET_ENTITY_MODEL, &[a, b]) };
            if unsafe { self.pushable(hook, model) } {
                driving = Some(car);
                speed = f32::from_bits(unsafe { cell(hook, id::GET_ENTITY_SPEED, &[a, b]) } as u32);
                let on_wheels = unsafe { cell(hook, IS_VEHICLE_ON_ALL_WHEELS, &[a, b]) } & 0xFF != 0;
                let in_air = unsafe { cell(hook, id::IS_ENTITY_IN_AIR, &[a, b]) } & 0xFF != 0;
                can = speed.is_finite() && speed > crate::nitro::MIN_SPEED && on_wheels && !in_air;
            }
        }
        let key = crate::config::key_code(&cfg.nitro_key);
        let down = key != 0 && (unsafe { GetAsyncKeyState(key as i32) } as u16) & 0x8000 != 0;
        if cfg.nitro_native {
            unsafe { self.native(hook, driving, now) };
        } else {
            self.game_burns = false;
        }
        let out = crate::nitro::tick(Input { driving: driving.map(|c| c.a), key: down, can, game_burns: self.game_burns }, now);
        if out.overheated {
            log_line(hook, "nitro: overheated");
        }
        let level = crate::nitro::burning_level();
        if let Some(car) = driving {
            // The push.
            if let Some(spec) = out.burning
                && speed < spec.ceiling()
            {
                let to = (speed + spec.accel() * dt).min(spec.ceiling());
                let [a, b] = car.cells();
                unsafe { call(hook, SET_VEHICLE_FORWARD_SPEED, &[a, b, u64::from(to.to_bits()), 0]) };
            }
            if level != 0 {
                unsafe { flame(hook, car, level, ms) };
            }
            if cfg.nitro_fx {
                unsafe { self.camera(hook, out.started, level, now) };
            }
        }
        if level == 0 || driving.is_none() {
            unsafe { self.calm(hook) };
        }
        unsafe { copies(hook, ped, ms, now) };
        if cfg.nitro_hud != 0
            && let Some(g) = crate::nitro::gauge()
        {
            unsafe { gauge(hook, cfg, g) };
        }
    }

    /// A model the nitro pushes: not a boat, an aircraft, a train or a bicycle (asked once a model).
    unsafe fn pushable(&mut self, hook: &Hook, model: u64) -> bool {
        if model == 0 {
            return false;
        }
        if let Some(yes) = self.pushable.get(&model) {
            return *yes;
        }
        let is = |n: u64| unsafe { cell(hook, n, &[model]) } & 0xFF != 0;
        let yes = ![IS_THIS_MODEL_A_BOAT, IS_THIS_MODEL_A_HELI, IS_THIS_MODEL_A_PLANE, IS_THIS_MODEL_A_TRAIN, IS_THIS_MODEL_A_BICYCLE]
            .into_iter()
            .any(is);
        if self.pushable.len() > 256 {
            self.pushable.clear();
        }
        self.pushable.insert(model, yes);
        yes
    }

    /// The game's own nitrous: the car with ours shows our tank and burns from it; on an RP server
    /// a car without tuning has none.
    unsafe fn native(&mut self, hook: &Hook, driving: Option<Entity>, now: Instant) {
        if self.next_native.is_some_and(|t| now < t) {
            return;
        }
        self.next_native = Some(now + NATIVE_EVERY);
        self.game_burns = false;
        let Some(car) = driving else { return };
        let [a, b] = car.cells();
        let f = |v: f32| u64::from(v.to_bits());
        let ours = crate::nitro::gauge().is_some();
        if ours {
            if self.native_car != Some(car) {
                unsafe { call(hook, OVERRIDE_NITROUS_CAPACITY, &[a, b, f(1.0)]) };
                self.native_car = Some(car);
                log_line(hook, "nitro: the game's own nitrous kept to the tank");
            }
            self.game_burns = unsafe { cell(hook, IS_NITROUS_ACTIVE, &[a, b]) } & 0xFF != 0;
            let fill = crate::nitro::fill().unwrap_or(0.0);
            unsafe { call(hook, SET_NITROUS_LEVEL, &[a, b, f(fill)]) };
        } else if self.mode == Mode::Rp && unsafe { cell(hook, HAS_NITROUS, &[a, b]) } & 0xFF != 0 {
            unsafe { call(hook, SET_NITROUS_LEVEL, &[a, b, f(0.0)]) };
        }
    }

    /// The push-in when a burn begins, the shake and the rumble while it burns.
    unsafe fn camera(&mut self, hook: &Hook, started: bool, level: u8, now: Instant) {
        if level == 0 {
            return;
        }
        if started {
            unsafe { call(hook, PLAY_ANIMPOSTFX_STACKHASH_TIMED, &[u64::from(joaat("CamPushInNeutral")), PUSH_IN_MS]) };
        }
        if !self.shaking {
            let amp = 0.8 + 0.4 * level as f32;
            unsafe { call(hook, SHAKE_GAMEPLAY_CAM, &[u64::from(joaat("HAND_SHAKE")), u64::from(amp.to_bits())]) };
            self.shaking = true;
        }
        if self.next_rumble.is_none_or(|t| now >= t) {
            self.next_rumble = Some(now + RUMBLE_EVERY);
            unsafe { call(hook, SET_CONTROL_SHAKE, &[0, 150, u64::from(80 + 40 * u32::from(level))]) };
        }
    }

    /// The burn over: the shake stopped (only the one this started).
    unsafe fn calm(&mut self, hook: &Hook) {
        if self.shaking {
            unsafe { call(hook, STOP_GAMEPLAY_CAM_SHAKING, &[1]) };
            self.shaking = false;
        }
    }
}

unsafe fn light(hook: &Hook, at: [f32; 3], rgb: (u8, u8, u8), range: f32, power: f32) {
    let f = |v: f32| u64::from(v.to_bits());
    let [xy, hz] = pack(at);
    unsafe { call(hook, DRAW_LIGHT_WITH_RANGE, &[xy, hz, u64::from(rgb.0), u64::from(rgb.1), u64::from(rgb.2), f(range), f(power)]) };
}

/// The flame at the car's tail: a blue core and an orange tongue behind it, flickering.
unsafe fn flame(hook: &Hook, car: Entity, level: u8, ms: u128) {
    let at = unsafe { coords(hook, car) };
    // The game's heading: 0 is north (+y), growing to the west; ahead is (-sin, cos).
    let h = unsafe { heading(hook, car) }.to_radians();
    let back = [h.sin(), -h.cos()];
    let size = 0.8 + 0.2 * level as f32;
    // Two flickers out of step, so it never looks like a lamp.
    let t = ms as f32 / 1000.0;
    let flick = 0.75 + 0.25 * ((t * 37.0).sin() * 0.6 + (t * 23.0 + 1.3).sin() * 0.4);
    let at_tail = |d: f32| [at[0] + back[0] * d, at[1] + back[1] * d, at[2] + TAIL_UP];
    unsafe {
        light(hook, at_tail(TAIL), (70, 130, 255), 2.6 * size, 9.0 * size * flick);
        light(hook, at_tail(TAIL + 0.9 * size), (255, 120, 35), 4.0 * size, 6.0 * size * (1.6 - flick));
    }
}

/// The others' cars whose nitro burns.
unsafe fn copies(hook: &Hook, ped: Entity, ms: u128, now: Instant) {
    let copies: Vec<(Entity, u8)> = match COPIES.lock() {
        Ok(mut copies) => {
            copies.retain(|c| now.saturating_duration_since(c.2) < COPY_FRESH);
            copies.iter().map(|c| (c.0, c.1)).collect()
        }
        Err(_) => return,
    };
    if copies.is_empty() {
        return;
    }
    let me = unsafe { coords(hook, ped) };
    for (car, level) in copies {
        if !unsafe { exists(hook, car) } {
            continue;
        }
        let at = unsafe { coords(hook, car) };
        if (at[0] - me[0]).hypot(at[1] - me[1]) <= DRAW_RANGE {
            unsafe { flame(hook, car, level, ms) };
        }
    }
}

/// The key as the gauge names it.
fn key_label(name: &str) -> String {
    match name {
        "lshift" | "leftshift" => "L-SHIFT".into(),
        "rshift" | "rightshift" => "R-SHIFT".into(),
        "shift" => "SHIFT".into(),
        "lctrl" | "leftctrl" | "lcontrol" => "L-CTRL".into(),
        "lalt" | "leftalt" | "alt" => "ALT".into(),
        "space" => "SPACE".into(),
        "0" | "" => String::new(),
        other => other.to_uppercase(),
    }
}

/// «НИТРО II» and the key, the tank's bar, the heat's thin bar under it.
unsafe fn gauge(hook: &Hook, cfg: &Config, g: crate::nitro::Gauge) {
    const BURN: u32 = 0x5CE1_FFFF;
    let (width, height) = (0.142, 0.046);
    let (left, top) = if cfg.nitro_hud == 2 { (1.0 - width - 0.016, 0.885) } else { (0.016, 0.728) };
    let edge = if g.overheated {
        ink::BAD
    } else if g.burning {
        BURN
    } else {
        ink::ACCENT
    };
    let numeral = ["I", "II", "III"][usize::from(g.level.clamp(1, 3)) - 1];
    unsafe {
        rect(hook, left, top, width, height, ink::GLASS);
        rect(hook, left, top, 0.0032, height, edge);
        text(hook, &format!("НИТРО {numeral}"), left + 0.010, top + 0.005, 0.0165, ink::TEXT, 0);
        if g.overheated {
            text(hook, "ПЕРЕГРЕВ", left + width - 0.008, top + 0.005, 0.0155, ink::BAD, 2);
        } else {
            text(hook, &key_label(&cfg.nitro_key), left + width - 0.008, top + 0.005, 0.0150, ink::MUTED, 2);
        }
        // The tank.
        let (bx, by, bw, bh) = (left + 0.010, top + 0.028, width - 0.018, 0.007);
        rect(hook, bx, by, bw, bh, ink::LINE);
        let fill = if g.burning {
            BURN
        } else if g.fill >= 0.999 {
            ink::OK
        } else if g.fill < crate::nitro::MIN_START / (crate::nitro::CHARGE_S * 2.0) {
            ink::DIM
        } else {
            ink::ACCENT
        };
        rect(hook, bx, by, bw * g.fill, bh, fill);
        // The heat.
        if g.heat > 0.02 {
            let hot = if g.overheated || g.heat > 0.8 { ink::BAD } else { ink::WARN };
            rect(hook, bx, by + bh + 0.003, bw * g.heat, 0.0025, hot);
        }
    }
}
