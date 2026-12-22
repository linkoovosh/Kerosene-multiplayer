//! LinkoArts: a garage's car on an RP server comes back as it was left, stands at its place, and
//! is the owner's (the coordinator, 22.12, «гаражи»; the server's `garage.rs`).
//!
//! * `ok vehicle_spawn {id, plate, look {parts, eng, body, dirt, km}, spot {p, h}}` ([`spawned`]):
//!   the car made for that grant ([`take_made`]) is made at its place (when the player is near
//!   it) and gets its look, its plate, and is the player's (`game::garage_act`).
//! * While it is driven: its mileage counted here ([`moved`]); every [`LOOK_EVERY`] and before it
//!   is put away its look is read and sent (`vehicle_look`, [`take_out`]); `vehicle_store` carries
//!   where it stands ([`store_where`]). Put away (`ok vehicle_store`): the fiber takes it out of the
//!   world ([`take_stored`]): its parked copy is the server's to show.
//! * `garage_cars {list}` ([`set_parked`]): the parked cars near, drawn as locked copies.
//! * `car_look {id, parts}` ([`car_look`]): the parts of another player's car out, for its copy
//!   (its packets carry `gl`, its garage id).
//!
//! Reading and fitting parts follows Real Garages for GTA VI (korpsicle, MIT). No game calls here.

use std::collections::{HashMap, VecDeque};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

/// The look is read and sent this often while the car is driven.
pub const LOOK_EVERY: Duration = Duration::from_secs(10);
/// A step longer than this in one pass is not driven (a teleport, a respawn), metres.
pub const MOST_STEP: f32 = 50.0;
/// The car is made at its place when the player is at most this far from it, metres.
pub const SPOT_NEAR: f32 = 150.0;

/// What a car looks like and has done.
#[derive(Debug, Clone, PartialEq)]
pub struct Look {
    pub parts: Vec<u32>,
    pub eng: u8,
    pub body: u8,
    pub dirt: u8,
    pub km: f64,
}

impl Default for Look {
    fn default() -> Self {
        Look { parts: Vec::new(), eng: 100, body: 100, dirt: 0, km: 0.0 }
    }
}

fn part_of(v: &Value) -> Option<u32> {
    match v {
        Value::Number(n) => n.as_u64().and_then(|n| u32::try_from(n).ok()).or_else(|| n.as_i64().map(|n| n as i32 as u32)),
        Value::String(s) => u32::from_str_radix(s.trim().trim_start_matches("0x"), 16).ok(),
        _ => None,
    }
}

impl Look {
    pub fn parse(v: Option<&Value>) -> Look {
        let Some(v) = v else { return Look::default() };
        let pct = |k: &str, d: u8| v.get(k).and_then(Value::as_f64).map_or(d, |f| f.clamp(0.0, 100.0) as u8);
        Look {
            parts: v.get("parts").and_then(Value::as_array).map(|a| a.iter().filter_map(part_of).filter(|p| *p != 0).collect()).unwrap_or_default(),
            eng: pct("eng", 100),
            body: pct("body", 100),
            dirt: pct("dirt", 0),
            km: v.get("km").and_then(Value::as_f64).filter(|f| f.is_finite() && *f >= 0.0).unwrap_or(0.0),
        }
    }
}

/// A car to be made: its garage id, plate, look and place.
#[derive(Debug, Clone, PartialEq)]
pub struct Made {
    pub id: i64,
    pub plate: String,
    pub look: Look,
    pub spot: Option<([f32; 3], f32)>,
}

/// A parked car to draw.
#[derive(Debug, Clone, PartialEq)]
pub struct Parked {
    pub id: i64,
    pub model: String,
    pub plate: String,
    pub look: Look,
    pub p: [f32; 3],
    pub h: f32,
    pub mine: bool,
}

#[derive(Default)]
struct State {
    /// `garage-<rid>` → the car the next grant makes.
    pending: HashMap<String, Made>,
    /// The garage's car out in this game: its id, the entity's first cell, its look so far.
    mine: Option<(i64, u64, Look)>,
    last_p: Option<[f32; 3]>,
    /// Where the car out stands now (for `vehicle_store`).
    at: Option<([f32; 3], f32)>,
    next_look: Option<Instant>,
    outbox: VecDeque<(&'static str, Value)>,
    stored: Vec<i64>,
    parked: Vec<Parked>,
    parked_rev: u64,
    /// Parked cars called out: not drawn from now (the real one is made at their place).
    hidden: Vec<i64>,
    looks: HashMap<i64, Vec<u32>>,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);

fn state<R>(f: impl FnOnce(&mut State) -> R) -> R {
    let mut g = STATE.lock().unwrap_or_else(|e| e.into_inner());
    f(g.get_or_insert_with(State::default))
}

fn text(v: &Value, k: &str) -> String {
    v.get(k).map(|x| match x {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        _ => String::new(),
    })
    .unwrap_or_default()
}

/// `ok vehicle_spawn` for the grant `garage-<rid>`.
pub fn spawned(grant: &str, payload: &Value) {
    // Turned off by the server (`[parts] garage = false`): the car is made beside the player as before.
    if !crate::rp::part_on("garage") {
        return;
    }
    let Some(id) = payload.get("id").and_then(Value::as_i64) else { return };
    let spot = payload.get("spot").and_then(|s| {
        let p = s.get("p")?.as_array()?;
        let f = |i: usize| p.get(i).and_then(Value::as_f64).map(|v| v as f32);
        Some(([f(0)?, f(1)?, f(2).unwrap_or(0.0)], s.get("h").and_then(Value::as_f64).unwrap_or(0.0) as f32))
    });
    let made = Made { id, plate: text(payload, "plate"), look: Look::parse(payload.get("look")), spot };
    state(|s| {
        s.pending.retain(|_, m| m.id != id);
        s.pending.insert(grant.to_string(), made);
        if !s.hidden.contains(&id) {
            s.hidden.push(id);
            s.parked_rev += 1;
        }
    });
}

/// The fiber: the grant `grant` is being made: its car, if a garage's.
pub fn take_made(grant: &str) -> Option<Made> {
    state(|s| s.pending.remove(grant))
}

/// The fiber: the garage's car `id` is in the world as `entity`, with `look`.
pub fn made(id: i64, entity: u64, look: Look) {
    state(|s| {
        s.mine = Some((id, entity, look));
        s.last_p = None;
        s.next_look = None;
    });
}

/// The garage's car out in this game: its id and entity.
pub fn mine() -> Option<(i64, u64)> {
    state(|s| s.mine.as_ref().map(|m| (m.0, m.1)))
}

/// The fiber, once a pass: the car out stands at `p`, heading `h`, `driven` by this player. The
/// mileage grows by what it moved (a jump past [`MOST_STEP`] does not count). True: its look is
/// due to be read and sent.
pub fn moved(p: [f32; 3], h: f32, driven: bool, now: Instant) -> bool {
    state(|s| {
        let Some(m) = s.mine.as_mut() else { return false };
        if let Some(was) = s.last_p {
            let d = ((p[0] - was[0]).powi(2) + (p[1] - was[1]).powi(2) + (p[2] - was[2]).powi(2)).sqrt();
            if driven && d.is_finite() && d <= MOST_STEP {
                m.2.km += f64::from(d);
            }
        }
        s.last_p = Some(p);
        s.at = Some((p, h));
        if !driven {
            return false;
        }
        match s.next_look {
            Some(t) if now < t => false,
            _ => {
                s.next_look = Some(now + LOOK_EVERY);
                true
            }
        }
    })
}

/// The fiber read the car's look (`parts`, `eng`, `body`, `dirt`): sent with the mileage.
pub fn looked(parts: Vec<u32>, eng: u8, body: u8, dirt: u8) {
    state(|s| {
        let Some(m) = s.mine.as_mut() else { return };
        m.2 = Look { parts, eng, body, dirt, km: m.2.km };
        let l = &m.2;
        let mut payload = json!({ "id": m.0, "parts": l.parts, "eng": l.eng, "body": l.body, "dirt": l.dirt, "km": l.km.round() });
        // Where it stands: a crash or a drop keeps it there for its owner (the server's `garage.rs`).
        if let Some((p, h)) = s.at {
            payload["pos"] = json!(p);
            payload["h"] = json!(h);
        }
        s.outbox.retain(|(op, p)| !(*op == "vehicle_look" && p["id"] == payload["id"]));
        s.outbox.push_back(("vehicle_look", payload));
    })
}

/// The net thread: a look to send.
pub fn take_out() -> Option<(&'static str, Value)> {
    state(|s| s.outbox.pop_front())
}

/// `vehicle_store`'s payload: where the car out stands, when it is this one.
pub fn store_where(payload: &mut Value) {
    let id = payload.get("id").and_then(|v| v.as_i64().or_else(|| v.as_str().and_then(|t| t.parse().ok())));
    state(|s| {
        if let (Some((mine, _, _)), Some((p, h))) = (s.mine.as_ref(), s.at)
            && Some(*mine) == id
        {
            payload["pos"] = json!(p);
            payload["h"] = json!(h);
        }
    });
}

/// `ok vehicle_store {id}`: the car goes out of the world (its parked copy is shown).
pub fn stored(payload: &Value) {
    let Some(id) = payload.get("id").and_then(Value::as_i64) else { return };
    state(|s| {
        if s.mine.as_ref().is_some_and(|m| m.0 == id) {
            s.stored.push(id);
        }
    });
}

/// `vehicle_gone {id}` (the police or a tow took it while out): out of the world, as put away.
pub fn gone(payload: &Value) {
    stored(payload);
}

/// The fiber: a car put away to take out of the world (and forget).
pub fn take_stored() -> Option<(i64, u64)> {
    state(|s| {
        let id = s.stored.pop()?;
        let m = s.mine.take().filter(|m| m.0 == id)?;
        s.at = None;
        s.last_p = None;
        Some((id, m.1))
    })
}

/// The fiber: the car out is gone (wrecked, deleted, a new one made instead).
pub fn forget() {
    state(|s| {
        s.mine = None;
        s.at = None;
        s.last_p = None;
    });
}

/// `garage_cars {list}`.
pub fn set_parked(payload: &Value) {
    let off = !crate::rp::part_on("garage");
    let list: Vec<Parked> = payload
        .get("list")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|c| {
                    let p = c.get("p")?.as_array()?;
                    let f = |i: usize| p.get(i).and_then(Value::as_f64).map(|v| v as f32);
                    Some(Parked {
                        id: c.get("id")?.as_i64()?,
                        model: text(c, "model"),
                        plate: text(c, "plate"),
                        look: Look::parse(Some(c)),
                        p: [f(0)?, f(1)?, f(2).unwrap_or(0.0)],
                        h: c.get("h").and_then(Value::as_f64).unwrap_or(0.0) as f32,
                        mine: c.get("mine").and_then(Value::as_bool) == Some(true),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    let list = if off { Vec::new() } else { list };
    state(|s| {
        s.hidden.retain(|id| list.iter().any(|p| p.id == *id));
        if s.parked != list {
            s.parked = list;
            s.parked_rev += 1;
        }
    });
}

/// The parked cars to draw, and a number that grows with each change.
pub fn parked() -> (u64, Vec<Parked>) {
    state(|s| (s.parked_rev, s.parked.iter().filter(|p| !s.hidden.contains(&p.id)).cloned().collect()))
}

/// `car_look {id, parts}`.
pub fn car_look(payload: &Value) {
    let Some(id) = payload.get("id").and_then(Value::as_i64) else { return };
    let parts = Look::parse(Some(payload)).parts;
    state(|s| {
        if s.looks.len() > 512 {
            s.looks.clear();
        }
        s.looks.insert(id, parts);
    });
}

/// The parts of another player's car out, by its garage id.
pub fn look_of(id: i64) -> Option<Vec<u32>> {
    state(|s| s.looks.get(&id).cloned())
}

/// The garage id the car this player drives goes out with (`Ride.gl`).
pub fn outgoing_id(car: u64) -> u64 {
    state(|s| s.mine.as_ref().filter(|m| m.1 == car).map_or(0, |m| m.0.max(0) as u64))
}

/// Off the RP server: nothing kept.
pub fn reset() {
    state(|s| *s = State::default());
}

#[cfg(test)]
pub(crate) static TEST_LOCK: Mutex<()> = Mutex::new(());

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_garage_car_spawned_is_made_at_its_place_with_its_look() {
        let _g = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        reset();
        spawned(
            "garage-r1",
            &json!({ "op": "vehicle_spawn", "id": 7, "plate": "LE00007", "model": "blista2",
                "look": { "parts": [17, "0x22"], "eng": 61, "body": 70, "dirt": 40, "km": 300 },
                "spot": { "property": "garage_fleeca", "p": [-1391.0, 1084.0, 31.5], "h": 90.0 } }),
        );
        assert_eq!(take_made("garage-r0"), None);
        let m = take_made("garage-r1").unwrap();
        assert_eq!((m.id, m.plate.as_str(), m.look.parts.clone(), m.look.eng, m.look.km), (7, "LE00007", vec![17, 0x22], 61, 300.0));
        assert_eq!(m.spot, Some(([-1391.0, 1084.0, 31.5], 90.0)));
        assert_eq!(take_made("garage-r1"), None, "made once");
    }

    #[test]
    fn its_mileage_counts_what_was_driven_and_its_look_goes_every_ten_seconds() {
        let _g = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        reset();
        let t0 = Instant::now();
        made(7, 70, Look { km: 1000.0, ..Look::default() });
        assert!(moved([0.0, 0.0, 0.0], 0.0, true, t0), "the first look at once");
        assert!(!moved([30.0, 40.0, 0.0], 0.0, true, t0 + Duration::from_secs(1)));
        assert!(!moved([3030.0, 40.0, 0.0], 0.0, true, t0 + Duration::from_secs(2)), "a jump: not driven");
        assert!(!moved([3030.0, 50.0, 0.0], 0.0, false, t0 + Duration::from_secs(3)), "not at its wheel: not counted");
        assert!(moved([3030.0, 60.0, 0.0], 0.0, true, t0 + Duration::from_secs(11)));
        looked(vec![5], 50, 60, 10);
        let (op, p) = take_out().unwrap();
        assert_eq!((op, p["id"].as_i64(), p["km"].as_f64(), p["parts"].clone()), ("vehicle_look", Some(7), Some(1060.0), json!([5])));
        assert_eq!(p["pos"], json!([3030.0, 60.0, 0.0]), "where it stands goes with it");
        // Put away: where it stands goes with the order; then it is taken out of the world.
        let mut order = json!({ "id": 7 });
        store_where(&mut order);
        assert_eq!(order["pos"], json!([3030.0, 60.0, 0.0]));
        let mut other = json!({ "id": 8 });
        store_where(&mut other);
        assert!(other.get("pos").is_none(), "another car: not said");
        stored(&json!({ "id": 7 }));
        assert_eq!(take_stored(), Some((7, 70)));
        assert_eq!(mine(), None);
    }

    /// `[parts] garage = false`: as before the garages (a car made beside the player, nothing parked).
    #[test]
    fn turned_off_the_garage_is_as_before() {
        let _g = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        reset();
        crate::rp::set_parts_off(&["garage"]);
        spawned("garage-r1", &json!({ "id": 7, "look": { "parts": [1] }, "spot": { "p": [1.0, 2.0, 3.0] } }));
        assert_eq!(take_made("garage-r1"), None, "made as before");
        set_parked(&json!({ "list": [{ "id": 3, "model": "blista2", "p": [1.0, 2.0, 3.0] }] }));
        assert!(parked().1.is_empty(), "nothing parked drawn");
        crate::rp::set_parts_off(&[]);
        reset();
    }

    #[test]
    fn parked_cars_and_the_looks_of_others() {
        let _g = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        reset();
        set_parked(&json!({ "list": [{ "id": 3, "model": "blista2", "plate": "LE00003", "parts": [1, 2], "eng": 61, "p": [1.0, 2.0, 3.0], "h": 45.0, "mine": true }] }));
        let (rev, list) = parked();
        assert_eq!((list.len(), list[0].look.parts.clone(), list[0].mine, list[0].look.eng), (1, vec![1, 2], true, 61));
        set_parked(&json!({ "list": [{ "id": 3, "model": "blista2", "plate": "LE00003", "parts": [1, 2], "eng": 61, "p": [1.0, 2.0, 3.0], "h": 45.0, "mine": true }] }));
        assert_eq!(parked().0, rev, "the same: no change");
        set_parked(&json!({ "list": [] }));
        assert_eq!(parked(), (rev + 1, vec![]));
        car_look(&json!({ "id": 9, "parts": [0x11] }));
        assert_eq!(look_of(9), Some(vec![0x11]));
        made(4, 40, Look::default());
        assert_eq!((outgoing_id(40), outgoing_id(41)), (4, 0));
        // A parked car called out: no longer drawn at once, before the server's next list.
        set_parked(&json!({ "list": [{ "id": 3, "model": "blista2", "p": [1.0, 2.0, 3.0] }] }));
        let (rev, list) = parked();
        assert_eq!(list.len(), 1);
        spawned("garage-r9", &json!({ "id": 3, "model": "blista2" }));
        let (rev2, list) = parked();
        assert!(rev2 > rev && list.is_empty());
        set_parked(&json!({ "list": [] }));
        set_parked(&json!({ "list": [{ "id": 3, "model": "blista2", "p": [1.0, 2.0, 3.0] }] }));
        assert_eq!(parked().1.len(), 1, "parked again later: drawn again");
    }
}
