//! LinkoArts: a car's nitro on an RP server (the coordinator, 15.12: a tuning bought for $ at the car
//! shop; the server says it is fitted and how many charges, the mod gives the push on a key), the
//! contract «РП-форма-нитро-мод-договор-15.12.md».
//!
//! * The server's `ok vehicle_spawn {…, nitro: {charges, boost, recharge_s}}`: the car taken out of
//!   the garage has nitro; the next car the mod puts beside the player for it carries it
//!   ([`spawned`], [`attach`]).
//! * Nitro fitted at a workshop to the car already out (`item_effect {effect: "nitro", vehicle,
//!   nitro}`, `crate::rpbiz`): that car has it at once, its charges full ([`fitted`]).
//! * At the wheel of that car, the key (`nitro_key`, left Shift by default) spends a charge: a push
//!   forward for [`PUSH`]; a charge comes back every `recharge_s`.
//! * `[rp]`'s `nitro` (`charges/max`, empty: no nitro car out) and `nitro_ready_s`.
//!
//! The fiber drives it (`game::nitro_act`); no game calls here.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde_json::Value;

/// How long one charge pushes.
pub const PUSH: Duration = Duration::from_secs(2);

/// What the server fitted.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Spec {
    pub charges: u32,
    pub boost: f32,
    pub recharge_s: u32,
}

impl Spec {
    pub fn parse(v: Option<&Value>) -> Option<Spec> {
        let v = v?;
        let charges = v.get("charges").and_then(Value::as_u64).filter(|n| *n >= 1)?.min(10) as u32;
        let boost = v.get("boost").and_then(Value::as_f64).unwrap_or(1.0).clamp(0.2, 3.0) as f32;
        let recharge_s = v.get("recharge_s").and_then(Value::as_u64).unwrap_or(60).clamp(5, 3600) as u32;
        Some(Spec { charges, boost, recharge_s })
    }
}

#[derive(Default)]
struct State {
    /// A garage's car asked for and answered: its nitro (`None`: none), for the next car made.
    pending: Option<Option<Spec>>,
    /// That car's id in the garage (`ok vehicle_spawn`'s `id`; empty: not said).
    pending_id: String,
    /// The car out with nitro: its entity's id, what it has, its charges (fractions charging).
    car: Option<(u64, Spec)>,
    /// The garage's id of the last car made for a garage's answer (empty: not said, or none).
    car_id: String,
    charges: f32,
    pushing_until: Option<Instant>,
    key_was: bool,
    last: Option<Instant>,
    /// The last car made for a garage's answer, nitro or not (nitro fitted to it later).
    last_made: Option<u64>,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);

fn state<R>(f: impl FnOnce(&mut State) -> R) -> R {
    let mut guard = STATE.lock().unwrap_or_else(|e| e.into_inner());
    f(guard.get_or_insert_with(State::default))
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
/// out for it has it now, its charges full; one asked for and not made yet carries it when made.
/// Another car's: it comes with that car's next `vehicle_spawn`.
pub fn fitted(vehicle: &str, spec: Spec) {
    let vehicle = vehicle.trim();
    state(|s| {
        let made_for = s.pending.is_none() && (s.car_id.is_empty() || vehicle.is_empty() || s.car_id == vehicle);
        if s.pending.is_some() && (s.pending_id.is_empty() || vehicle.is_empty() || s.pending_id == vehicle) {
            s.pending = Some(Some(spec));
        } else if made_for && let Some((car, _)) = s.car {
            s.car = Some((car, spec));
            s.charges = spec.charges as f32;
        } else if made_for && let Some(car) = s.last_made {
            s.car = Some((car, spec));
            s.charges = spec.charges as f32;
        }
    });
}

/// The fiber: a car was put beside the player for a purchase or the garage (`car`, its entity's
/// first cell). The garage's answer waiting gives it its nitro; any other car has none.
pub fn attach(car: u64) {
    state(|s| {
        if s.car.is_some_and(|(id, _)| id == car) {
            return;
        }
        let Some(pending) = s.pending.take() else {
            // A bought car (no garage's answer waiting): none.
            s.car = None;
            s.car_id.clear();
            s.last_made = None;
            s.pushing_until = None;
            return;
        };
        s.car_id = std::mem::take(&mut s.pending_id);
        s.last_made = Some(car);
        match pending {
            Some(spec) => {
                s.car = Some((car, spec));
                s.charges = spec.charges as f32;
            }
            None => s.car = None,
        }
        s.pushing_until = None;
    });
}

/// Off the server: no nitro car.
pub fn reset() {
    state(|s| *s = State::default());
}

/// Once a pass: `driving` is the car this player drives (its entity's first cell), `key` whether
/// the nitro key is down. The push's strength while one goes on.
pub fn tick(driving: Option<u64>, key: bool, now: Instant) -> Option<f32> {
    state(|s| {
        let dt = s.last.map_or(0.0, |t| now.duration_since(t).as_secs_f32()).min(1.0);
        s.last = Some(now);
        let (car, spec) = s.car?;
        s.charges = (s.charges + dt / spec.recharge_s as f32).min(spec.charges as f32);
        let pressed = key && !s.key_was;
        s.key_was = key;
        if driving != Some(car) {
            s.pushing_until = None;
            return None;
        }
        if s.pushing_until.is_some_and(|t| now < t) {
            return Some(spec.boost);
        }
        s.pushing_until = None;
        if pressed && s.charges >= 1.0 {
            s.charges -= 1.0;
            s.pushing_until = Some(now + PUSH);
            return Some(spec.boost);
        }
        None
    })
}

/// `[rp]`'s `nitro` (`charges/max`; empty: no nitro car out) and `nitro_ready_s` (to the next charge).
pub fn status_keys() -> Vec<(&'static str, String)> {
    state(|s| match s.car {
        Some((_, spec)) => {
            let whole = s.charges.floor();
            let ready = if whole >= spec.charges as f32 { 0.0 } else { (1.0 - (s.charges - whole)) * spec.recharge_s as f32 };
            vec![("nitro", format!("{}/{}", whole as u32, spec.charges)), ("nitro_ready_s", format!("{}", ready.ceil() as u32))]
        }
        None => vec![("nitro", String::new()), ("nitro_ready_s", String::new())],
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    static LOCK: Mutex<()> = Mutex::new(());

    #[test]
    fn the_garages_car_with_nitro_pushes_on_the_key_and_charges_again() {
        let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
        reset();
        let t0 = Instant::now();
        let at = |s: f32| t0 + Duration::from_secs_f32(s);
        spawned(&json!({ "op": "vehicle_spawn", "model": "banshee", "nitro": { "charges": 2, "boost": 1.5, "recharge_s": 10 } }));
        attach(77);
        assert_eq!(status_keys()[0].1, "2/2");
        assert_eq!(tick(Some(77), false, at(0.0)), None);
        assert_eq!(tick(Some(77), true, at(0.1)), Some(1.5), "the key: a push");
        assert_eq!(tick(Some(77), true, at(1.0)), Some(1.5), "for two seconds");
        assert_eq!(tick(Some(77), true, at(2.5)), None, "held: not a second charge");
        assert_eq!(tick(Some(77), false, at(2.6)), None);
        assert_eq!(tick(Some(77), true, at(2.7)), Some(1.5), "pressed again: the second");
        assert_eq!(tick(Some(77), false, at(5.0)), None);
        assert_eq!(tick(Some(77), true, at(5.1)), None, "none left");
        assert_eq!(status_keys()[0].1, "0/2");
        for i in 0..16 {
            assert_eq!(tick(Some(77), false, at(5.5 + i as f32 * 0.5)), None);
        }
        assert_eq!(status_keys()[0].1, "1/2", "one back after recharge_s");
        assert_eq!(tick(Some(5), true, at(13.1)), None, "another car: nothing");
    }

    #[test]
    fn a_car_without_nitro_takes_it_away() {
        let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
        reset();
        spawned(&json!({ "nitro": { "charges": 3 } }));
        attach(1);
        assert_eq!(status_keys()[0].1, "3/3");
        spawned(&json!({ "model": "faggio" }));
        attach(2);
        assert_eq!(status_keys()[0].1, "");
        attach(3);
        assert_eq!(status_keys()[0].1, "", "a bought car: none");
    }

    #[test]
    fn nitro_fitted_at_a_workshop_goes_on_the_car_out() {
        let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
        reset();
        let spec = Spec { charges: 3, boost: 1.15, recharge_s: 60 };
        // The garage's car 7 out without nitro; nitro fitted to it: at once, full.
        spawned(&json!({ "op": "vehicle_spawn", "id": 7, "model": "banshee" }));
        attach(70);
        assert_eq!(status_keys()[0].1, "");
        fitted("7", spec);
        assert_eq!(status_keys()[0].1, "3/3");
        assert_eq!(tick(Some(70), true, Instant::now()), Some(1.15));
        // Another car's (8): not this one.
        fitted("8", Spec { charges: 4, boost: 1.3, recharge_s: 45 });
        assert_eq!(status_keys()[0].1, "2/3");
        // Asked for and not made yet: the car made carries it.
        spawned(&json!({ "op": "vehicle_spawn", "id": 9, "model": "faggio" }));
        fitted("9", Spec { charges: 2, boost: 1.0, recharge_s: 90 });
        attach(90);
        assert_eq!(status_keys()[0].1, "2/2");
        // A bought car out: nitro of the garage's goes on none of it.
        attach(91);
        fitted("9", spec);
        assert_eq!(status_keys()[0].1, "");
    }
}
