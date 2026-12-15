//! LinkoArts: a car's nitro on a key, one system for single player, the online and an RP server
//! (the contract «нитро-система-договор-15.12.md»).
//!
//! * **Where**: single player and a lobby that is not RP ([`Mode::Free`]): any car the player
//!   drives, at level 2 ([`Spec::FREE`]). An RP server ([`Mode::Rp`]): only the garage's car the
//!   server fitted with nitro at a workshop (`nitro {level, charges, boost, recharge_s}` in
//!   `ok vehicle_spawn` and `item_effect`); no tuning, no nitro.
//! * **A tank**: `charges × 2 s` of burn ([`Spec::capacity`]); held, the key burns it; let go, it
//!   fills again after [`REFILL_DELAY`], from empty to full in `recharge_s`; `item_effect
//!   {effect: nitro_fill}` (a workshop's fill) fills it at once.
//! * **Heat**: [`HEAT_S`] of burn without a break overheats it: locked until it cools to
//!   [`COOL_TO`].
//! * **When**: the driver only, a car on its wheels (not in the air, not a boat or an aircraft),
//!   faster than [`MIN_SPEED`]; the fiber says so ([`Input::can`]).
//! * `[rp]`'s `nitro` (`<percent>/100`; empty: no nitro car), `nitro_ready_s`, `nitro_level`,
//!   `nitro_heat`, `nitro_on`.
//!
//! The fiber drives it (`game::nitro_act`): the push, the flame, the gauge; no game calls here.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde_json::Value;

/// Seconds of burn one of the server's charges is.
pub const CHARGE_S: f32 = 2.0;
/// The push's acceleration at a boost of 1, m/s².
pub const ACCEL: f32 = 8.0;
/// No push under this speed (m/s, 20 km/h).
pub const MIN_SPEED: f32 = 20.0 / 3.6;
/// The tank starts filling this long after the key is let go.
pub const REFILL_DELAY: Duration = Duration::from_millis(1500);
/// Seconds of burn without a break that overheat it; how fast it cools (of the whole, a
/// second); down to what it must cool to burn again.
pub const HEAT_S: f32 = 5.0;
pub const COOL_RATE: f32 = 0.25;
pub const COOL_TO: f32 = 0.35;
/// A burn starts only with this much in the tank (seconds), so an empty one does not stutter.
pub const MIN_START: f32 = 0.4;

/// What a car's nitro is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Spec {
    /// 1–3: the workshop's level (the gauge's numeral, the flame's size, the ceiling).
    pub level: u8,
    pub charges: u32,
    pub boost: f32,
    /// From empty to full, seconds.
    pub recharge_s: u32,
}

impl Spec {
    /// Single player and a lobby that is not RP: level 2 (the server's `nitro2`).
    pub const FREE: Spec = Spec { level: 2, charges: 3, boost: 1.15, recharge_s: 60 };

    pub fn parse(v: Option<&Value>) -> Option<Spec> {
        let v = v?;
        let charges = v.get("charges").and_then(Value::as_u64).filter(|n| *n >= 1)?.min(10) as u32;
        let boost = v.get("boost").and_then(Value::as_f64).unwrap_or(1.0).clamp(0.2, 3.0) as f32;
        let recharge_s = v.get("recharge_s").and_then(Value::as_u64).unwrap_or(60).clamp(5, 3600) as u32;
        // An older server says no level: by its charges (2, 3, 4 are levels 1, 2, 3).
        let level = match v.get("level").and_then(Value::as_u64) {
            Some(l) => l.clamp(1, 3) as u8,
            None => charges.saturating_sub(1).clamp(1, 3) as u8,
        };
        Some(Spec { level, charges, boost, recharge_s })
    }

    /// The tank: seconds of burn.
    pub fn capacity(&self) -> f32 {
        self.charges as f32 * CHARGE_S
    }

    /// The push, m/s².
    pub fn accel(&self) -> f32 {
        ACCEL * self.boost
    }

    /// No push past this speed (m/s): 68, 76, 84 (245, 274, 302 km/h).
    pub fn ceiling(&self) -> f32 {
        60.0 + 8.0 * self.level as f32
    }

    /// Seconds of burn back each second.
    fn refill(&self) -> f32 {
        self.capacity() / self.recharge_s as f32
    }
}

/// Who may have nitro now.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Mode {
    /// Turned off (`nitro=0`).
    #[default]
    Off,
    /// Single player, a lobby that is not RP: any car, [`Spec::FREE`].
    Free,
    /// An RP server: the garage's car with the server's tuning only.
    Rp,
}

/// One pass of the fiber.
#[derive(Debug, Clone, Copy, Default)]
pub struct Input {
    /// The car this player drives (its entity's first cell); `None`: not at a wheel.
    pub driving: Option<u64>,
    /// The nitro key is down.
    pub key: bool,
    /// That car may burn now: on its wheels, not in the air, not a boat or an aircraft, fast enough.
    pub can: bool,
    /// The game's own nitrous burns on that car (its own button): it drains the tank as ours does.
    pub game_burns: bool,
}

/// What came of a pass.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Out {
    /// Burning now: what pushes.
    pub burning: Option<Spec>,
    /// The burn began this pass (the camera's kick).
    pub started: bool,
    /// It overheated this pass (a notice).
    pub overheated: bool,
}

/// What the gauge shows.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Gauge {
    pub level: u8,
    /// 0–1.
    pub fill: f32,
    /// 0–1.
    pub heat: f32,
    pub overheated: bool,
    pub burning: bool,
}

#[derive(Default)]
struct State {
    mode: Mode,
    /// RP: a garage's car asked for and answered: its nitro (`None`: none), for the next car made.
    pending: Option<Option<Spec>>,
    /// That car's id in the garage (`ok vehicle_spawn`'s `id`; empty: not said).
    pending_id: String,
    /// RP: the car out with nitro: its entity's id and what it has.
    car: Option<(u64, Spec)>,
    /// RP: the garage's id of the last car made for a garage's answer (empty: not said, or none).
    car_id: String,
    /// RP: the last car made for a garage's answer, nitro or not (nitro fitted to it later).
    last_made: Option<u64>,
    /// The tank, seconds of burn (`None`: full, not begun).
    tank: Option<f32>,
    heat: f32,
    overheated: bool,
    burning: bool,
    /// When the last burn ended (the refill waits).
    stopped: Option<Instant>,
    last: Option<Instant>,
    /// The car driven last pass and its nitro (the gauge's).
    shown: Option<Spec>,
}

impl State {
    /// The nitro of `car` in this mode.
    fn spec_of(&self, car: Option<u64>) -> Option<Spec> {
        match self.mode {
            Mode::Off => None,
            Mode::Free => car.map(|_| Spec::FREE),
            Mode::Rp => self.car.filter(|(c, _)| Some(*c) == car).map(|(_, s)| s),
        }
    }

    /// What the tank is for, driven or not (it fills while the player is out of the car too).
    fn tank_spec(&self) -> Option<Spec> {
        match self.mode {
            Mode::Off => None,
            Mode::Free => Some(Spec::FREE),
            Mode::Rp => self.car.map(|(_, s)| s),
        }
    }

    fn fill_up(&mut self) {
        self.tank = None;
        self.heat = 0.0;
        self.overheated = false;
    }
}

static STATE: Mutex<Option<State>> = Mutex::new(None);

fn state<R>(f: impl FnOnce(&mut State) -> R) -> R {
    let mut guard = STATE.lock().unwrap_or_else(|e| e.into_inner());
    f(guard.get_or_insert_with(State::default))
}

/// The fiber says who may have nitro. Leaving the RP forgets its car.
pub fn set_mode(mode: Mode) {
    state(|s| {
        if s.mode == mode {
            return;
        }
        let rp_car = (s.pending.take(), std::mem::take(&mut s.pending_id), s.car.take(), std::mem::take(&mut s.car_id), s.last_made.take());
        *s = State { mode, ..State::default() };
        if mode == Mode::Rp {
            // The server's answers kept from before the mode was known (the first pass of a start).
            (s.pending, s.pending_id, s.car, s.car_id, s.last_made) = rp_car;
        }
    });
}

pub fn mode() -> Mode {
    state(|s| s.mode)
}

/// The server's `ok vehicle_spawn`: the car about to be made has this nitro, or none.
pub fn spawned(payload: &Value) {
    let spec = Spec::parse(payload.get("nitro"));
    let id = garage_id(payload.get("id"));
    state(|s| {
        s.pending = Some(spec);
        s.pending_id = id;
    });
}

fn garage_id(v: Option<&Value>) -> String {
    match v {
        Some(Value::Number(n)) => n.to_string(),
        Some(Value::String(t)) => t.trim().to_string(),
        _ => String::new(),
    }
}

/// Nitro fitted to the garage's car `vehicle` (a workshop's `item_effect`, `crate::rpbiz`): the car
/// out for it has it now, its tank full; one asked for and not made yet carries it when made.
/// Another car's: it comes with that car's next `vehicle_spawn`.
pub fn fitted(vehicle: &str, spec: Spec) {
    let vehicle = vehicle.trim();
    state(|s| {
        let made_for = s.pending.is_none() && (s.car_id.is_empty() || vehicle.is_empty() || s.car_id == vehicle);
        if s.pending.is_some() && (s.pending_id.is_empty() || vehicle.is_empty() || s.pending_id == vehicle) {
            s.pending = Some(Some(spec));
        } else if made_for && let Some((car, _)) = s.car {
            s.car = Some((car, spec));
            s.fill_up();
        } else if made_for && let Some(car) = s.last_made {
            s.car = Some((car, spec));
            s.fill_up();
        }
    });
}

/// A workshop's fill (`item_effect {effect: nitro_fill, vehicle?}`): the tank full and cool, when
/// it is that car's (or no car is said). False: no nitro car of that id out.
pub fn filled(vehicle: &str) -> bool {
    let vehicle = vehicle.trim();
    state(|s| {
        let ours = match s.mode {
            Mode::Free => true,
            Mode::Rp => s.car.is_some() && (vehicle.is_empty() || s.car_id.is_empty() || s.car_id == vehicle),
            Mode::Off => false,
        };
        if ours {
            s.fill_up();
        }
        ours
    })
}

/// The fiber: a car was put beside the player for a purchase or the garage (`car`, its entity's
/// first cell). The garage's answer waiting gives it its nitro; any other car has none.
pub fn attach(car: u64) {
    state(|s| {
        if s.car.is_some_and(|(id, _)| id == car) || s.last_made == Some(car) {
            return;
        }
        let Some(pending) = s.pending.take() else {
            // A bought car (no garage's answer waiting): none.
            s.car = None;
            s.car_id.clear();
            s.last_made = None;
            s.burning = false;
            return;
        };
        s.car_id = std::mem::take(&mut s.pending_id);
        s.last_made = Some(car);
        s.car = pending.map(|spec| (car, spec));
        if s.car.is_some() {
            s.fill_up();
        }
        s.burning = false;
    });
}

/// Off the server, or a reload: nothing kept.
pub fn reset() {
    state(|s| *s = State { mode: s.mode, ..State::default() });
}

/// Once a pass (every frame).
pub fn tick(input: Input, now: Instant) -> Out {
    state(|s| {
        let dt = s.last.map_or(0.0, |t| now.saturating_duration_since(t).as_secs_f32()).min(0.1);
        s.last = Some(now);
        let mut out = Out::default();
        let spec = s.spec_of(input.driving);
        s.shown = spec;
        let Some(tank_spec) = s.tank_spec() else {
            s.burning = false;
            return out;
        };
        let cap = tank_spec.capacity();
        let mut tank = s.tank.unwrap_or(cap).min(cap);
        let was = s.burning;
        let want = spec.is_some()
            && input.can
            && !s.overheated
            && (input.key || input.game_burns)
            && tank > if was { 0.0 } else { MIN_START };
        if want {
            tank = (tank - dt).max(0.0);
            s.heat = (s.heat + dt / HEAT_S).min(1.0);
            if s.heat >= 1.0 {
                s.overheated = true;
                out.overheated = true;
            }
        } else {
            // The refill waits for the key let go: held on an empty tank, no stutter of short burns.
            if was || (input.key && spec.is_some()) {
                s.stopped = Some(now);
            }
            s.heat = (s.heat - COOL_RATE * dt).max(0.0);
            if s.overheated && s.heat <= COOL_TO {
                s.overheated = false;
            }
            if s.stopped.is_none_or(|t| now.saturating_duration_since(t) >= REFILL_DELAY) {
                tank = (tank + tank_spec.refill() * dt).min(cap);
            }
        }
        s.burning = want && !s.overheated && tank > 0.0;
        if !s.burning && was && want {
            s.stopped = Some(now);
        }
        s.tank = Some(tank);
        // Pushed only by our key: the game's own nitrous pushes by itself.
        if s.burning && input.key {
            out.burning = spec;
            out.started = !was;
        }
        out
    })
}

/// Burning now (for the car's packet: `nx`, its level).
pub fn burning_level() -> u8 {
    state(|s| if s.burning { s.shown.map_or(0, |sp| sp.level) } else { 0 })
}

/// The gauge of the car driven now; `None`: no nitro at this wheel.
pub fn gauge() -> Option<Gauge> {
    state(|s| {
        let spec = s.shown?;
        let cap = s.tank_spec().unwrap_or(spec).capacity();
        Some(Gauge {
            level: spec.level,
            fill: (s.tank.unwrap_or(cap) / cap).clamp(0.0, 1.0),
            heat: s.heat,
            overheated: s.overheated,
            burning: s.burning,
        })
    })
}

/// The tank of the car out (driven or not), 0–1; `None`: no nitro car (for the game's own gauge).
pub fn fill() -> Option<f32> {
    state(|s| {
        let cap = s.tank_spec()?.capacity();
        Some((s.tank.unwrap_or(cap) / cap).clamp(0.0, 1.0))
    })
}

/// `[rp]`'s keys: `nitro` (`<percent>/100`; empty: no nitro car out), `nitro_ready_s` (to full),
/// `nitro_level`, `nitro_heat` (0–100), `nitro_on`.
pub fn status_keys() -> Vec<(&'static str, String)> {
    state(|s| match s.car.filter(|_| s.mode == Mode::Rp) {
        Some((_, spec)) => {
            let cap = spec.capacity();
            let tank = s.tank.unwrap_or(cap);
            let ready = if tank >= cap { 0.0 } else { (cap - tank) / spec.refill() };
            vec![
                ("nitro", format!("{}/100", (tank / cap * 100.0).round() as u32)),
                ("nitro_ready_s", format!("{}", ready.ceil() as u32)),
                ("nitro_level", spec.level.to_string()),
                ("nitro_heat", format!("{}", (s.heat * 100.0).round() as u32)),
                ("nitro_on", if s.burning { "1" } else { "0" }.into()),
            ]
        }
        None => ["nitro", "nitro_ready_s", "nitro_level", "nitro_heat", "nitro_on"].into_iter().map(|k| (k, String::new())).collect(),
    })
}

#[cfg(test)]
pub(crate) static TEST_LOCK: Mutex<()> = Mutex::new(());

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn hold(car: u64, key: bool) -> Input {
        Input { driving: Some(car), key, can: true, game_burns: false }
    }

    /// Passes of 50 ms from `from` to `to` seconds; the last pass's out.
    fn run(t0: Instant, from: f32, to: f32, input: Input) -> Out {
        let mut t = from;
        let mut out = Out::default();
        while t < to - 1e-4 {
            t += 0.05;
            out = tick(input, t0 + Duration::from_secs_f32(t));
        }
        out
    }

    fn fresh(mode: Mode) -> Instant {
        set_mode(Mode::Off);
        reset();
        set_mode(mode);
        let t0 = Instant::now();
        tick(Input::default(), t0);
        t0
    }

    #[test]
    fn levels_are_the_servers_numbers() {
        let l = |n: u64| {
            let (boost, recharge_s) = [(1.0, 90), (1.15, 60), (1.3, 45)][n as usize - 1];
            Spec::parse(Some(&json!({ "level": n, "charges": n + 1, "boost": boost, "recharge_s": recharge_s }))).unwrap()
        };
        assert_eq!((l(1).capacity(), l(2).capacity(), l(3).capacity()), (4.0, 6.0, 8.0));
        assert!(l(1).accel() < l(2).accel() && l(2).accel() < l(3).accel());
        assert!(l(1).ceiling() < l(3).ceiling());
        // An older server's nitro: no level, by its charges.
        assert_eq!(Spec::parse(Some(&json!({ "charges": 4, "boost": 1.3 }))).unwrap().level, 3);
        assert_eq!(Spec::parse(Some(&json!({ "charges": 0 }))), None);
        assert_eq!(Spec::parse(Some(&json!({ "charges": 50, "boost": 9.0, "recharge_s": 1, "level": 7 }))), Some(Spec { level: 3, charges: 10, boost: 3.0, recharge_s: 5 }));
        assert_eq!(Spec::FREE, l(2));
    }

    #[test]
    fn single_player_any_car_holds_burns_and_fills_again() {
        let _g = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let t0 = fresh(Mode::Free);
        assert_eq!(gauge(), None, "on foot: no gauge");
        let out = tick(hold(5, true), t0 + Duration::from_millis(50));
        assert_eq!(out.burning, Some(Spec::FREE), "any car");
        assert!(out.started);
        assert_eq!(burning_level(), 2);
        let out = run(t0, 0.05, 2.0, hold(5, true));
        assert!(out.burning.is_some() && !out.started, "held: still burning");
        let g = gauge().unwrap();
        assert!((g.fill - 4.0 / 6.0).abs() < 0.02, "2 s of 6 burnt: {}", g.fill);
        // Let go: nothing back for 1.5 s, then 6 s in 60 s.
        run(t0, 2.0, 3.4, hold(5, false));
        assert!((gauge().unwrap().fill - 4.0 / 6.0).abs() < 0.02);
        run(t0, 3.4, 13.5, hold(5, false));
        assert!((gauge().unwrap().fill - 5.0 / 6.0).abs() < 0.02, "{}", gauge().unwrap().fill);
        assert_eq!(burning_level(), 0);
    }

    #[test]
    fn not_on_the_ground_or_too_slow_no_burn_and_an_empty_tank_stops() {
        let _g = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let t0 = fresh(Mode::Free);
        let air = Input { can: false, ..hold(5, true) };
        assert_eq!(run(t0, 0.0, 1.0, air).burning, None, "in the air: none");
        assert_eq!(gauge().unwrap().fill, 1.0, "and nothing spent");
        // Bursts under the heat's limit, down to empty.
        let mut t = 1.0;
        for _ in 0..3 {
            run(t0, t, t + 2.5, hold(5, true));
            run(t0, t + 2.5, t + 4.0, hold(5, false));
            t += 4.0;
        }
        assert!(gauge().unwrap().fill < 0.01, "{}", gauge().unwrap().fill);
        assert_eq!(run(t0, t, t + 0.5, hold(5, true)).burning, None, "empty: none");
    }

    #[test]
    fn five_seconds_held_overheats_until_it_cools() {
        let _g = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let t0 = fresh(Mode::Rp);
        spawned(&json!({ "id": 3, "nitro": { "level": 3, "charges": 4, "boost": 1.3, "recharge_s": 45 } }));
        attach(30);
        let mut overheated = false;
        let mut t = 0.0;
        while t < 5.2 {
            t += 0.05;
            overheated |= tick(hold(30, true), t0 + Duration::from_secs_f32(t)).overheated;
        }
        assert!(overheated, "8 s tank, 5 s held: overheated");
        let g = gauge().unwrap();
        assert!(g.overheated && !g.burning && g.fill > 0.3);
        assert_eq!(run(t0, t, t + 1.0, hold(30, true)).burning, None, "locked while hot");
        assert_eq!(status_keys()[4].1, "0");
        // Let go: cools from 1 to 0.35 in 2.6 s.
        run(t0, t + 1.0, t + 4.0, hold(30, false));
        assert!(!gauge().unwrap().overheated);
        assert!(run(t0, t + 4.0, t + 4.2, hold(30, true)).burning.is_some(), "cool: burns again");
    }

    #[test]
    fn rp_only_the_garages_car_with_tuning() {
        let _g = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let t0 = fresh(Mode::Rp);
        assert_eq!(tick(hold(5, true), t0 + Duration::from_millis(50)).burning, None, "a car without tuning: none");
        assert_eq!(gauge(), None);
        assert_eq!(status_keys()[0].1, "");
        spawned(&json!({ "op": "vehicle_spawn", "model": "banshee", "nitro": { "level": 1, "charges": 2, "boost": 1.0, "recharge_s": 90 } }));
        attach(77);
        assert_eq!(status_keys()[0].1, "100/100");
        assert_eq!(status_keys()[2].1, "1");
        assert!(tick(hold(77, true), t0 + Duration::from_millis(100)).burning.is_some());
        assert_eq!(tick(hold(5, true), t0 + Duration::from_millis(150)).burning, None, "another car: nothing");
        // A car without nitro takes it away; a bought one too.
        spawned(&json!({ "model": "faggio" }));
        attach(2);
        assert_eq!(status_keys()[0].1, "");
        attach(3);
        assert_eq!(status_keys()[0].1, "", "a bought car: none");
    }

    #[test]
    fn a_workshop_fits_and_fills_the_car_out() {
        let _g = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let t0 = fresh(Mode::Rp);
        let spec = Spec { level: 2, charges: 3, boost: 1.15, recharge_s: 60 };
        spawned(&json!({ "op": "vehicle_spawn", "id": 7, "model": "banshee" }));
        attach(70);
        assert_eq!(status_keys()[0].1, "");
        assert!(!filled("7"), "no nitro: nothing to fill");
        fitted("7", spec);
        assert_eq!(status_keys()[0].1, "100/100");
        run(t0, 0.0, 3.0, hold(70, true));
        assert_eq!(status_keys()[0].1, "50/100");
        // Another car's (8): not this one.
        fitted("8", Spec { level: 3, charges: 4, boost: 1.3, recharge_s: 45 });
        assert_eq!(status_keys()[2].1, "2");
        assert!(!filled("8"));
        assert!(filled("7"), "the workshop's fill");
        assert_eq!(status_keys()[0].1, "100/100");
        // Asked for and not made yet: the car made carries it.
        spawned(&json!({ "op": "vehicle_spawn", "id": 9, "model": "faggio" }));
        fitted("9", Spec { level: 1, charges: 2, boost: 1.0, recharge_s: 90 });
        attach(90);
        assert_eq!(status_keys()[2].1, "1");
        // The answers before the mode was known are kept for the RP.
        set_mode(Mode::Off);
        reset();
        spawned(&json!({ "id": 4, "nitro": { "charges": 3 } }));
        set_mode(Mode::Rp);
        attach(40);
        assert_eq!(status_keys()[0].1, "100/100");
    }

    #[test]
    fn the_games_own_nitrous_drains_the_tank_without_our_push() {
        let _g = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let t0 = fresh(Mode::Free);
        let game = Input { game_burns: true, ..hold(5, false) };
        assert_eq!(run(t0, 0.0, 1.0, game).burning, None, "the game pushes, not us");
        assert!(gauge().unwrap().fill < 0.9);
        assert_eq!(burning_level(), 2, "but the others see the flame");
    }

    #[test]
    fn the_servers_own_answers_as_the_bot_got_them() {
        let _g = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let t0 = fresh(Mode::Rp);
        // The merged server's (rp-merge-all 06be57e) words, from the bot's run of 15.12.
        let effect: Value = serde_json::from_str(r#"{"amount":2,"effect":"nitro","item":"nitro2","nitro":{"boost":1.149999976158142,"charges":3,"level":2,"recharge_s":60},"vehicle":1}"#).unwrap();
        let spawn: Value = serde_json::from_str(r#"{"id":1,"model":"nightblade2","op":"vehicle_spawn","nitro":{"boost":1.2999999523162842,"charges":4,"level":3,"recharge_s":45}}"#).unwrap();
        let two = Spec::parse(effect.get("nitro")).unwrap();
        assert_eq!((two.level, two.capacity(), two.recharge_s), (2, 6.0, 60));
        spawned(&spawn);
        attach(11);
        assert_eq!(status_keys()[2].1, "3");
        fitted("1", two);
        assert_eq!(status_keys()[2].1, "2", "the workshop's on the car out");
        assert!(tick(hold(11, true), t0 + Duration::from_millis(50)).burning.is_some());
    }

    #[test]
    fn off_is_off() {
        let _g = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let t0 = fresh(Mode::Off);
        assert_eq!(run(t0, 0.0, 0.5, hold(5, true)), Out::default());
        assert_eq!(gauge(), None);
    }
}
