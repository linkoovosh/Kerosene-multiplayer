//! LinkoArts: the RP server's fires (the owner, 15.12: «пожарная служба … пожары в мире: если игра
//! умеет поджигать или тушить — работают по-настоящему»; the contract:
//! «РП-пожарные-вода-рейнджеры-договор-15.12.md»).
//!
//! The server keeps each fire: where it is, how wide, how much of it is left (`hp`, 1–100).  Here
//! it burns for real: the fiber (`game::fire_act`) keeps the game's own flames lit on it, more of
//! them the more is left, and puts them out as it shrinks.  It is put out three ways:
//!
//! * the place's key held at its edge (`crate::places`: the server's place `fire_<n>`, its
//!   `reach` wide), which works with any build;
//! * the fire engine's water: its driver holding the trigger within reach (`how: "hose"`);
//! * a flame the water really put out while it was poured (`how: "flame"`).
//!
//! A fire the game lit by itself near this player (a burning car, a bottle thrown) is told to the
//! server (`fire_seen`), which makes a fire of it and calls the fire service.
//!
//! * `fires {list: [{id, name, pos: [x, y, z|null], radius, hp}]}`: every fire, whole each time;
//! * `fire_douse {rid, id, how}` → `ok {id, hp, how}`; `fire_seen {rid, pos}` → `ok {id}`.

use serde_json::{Value, json};
use std::collections::VecDeque;
use std::sync::Mutex;

/// The most fires kept (the server has eight at most).
const MOST: usize = 16;
/// The most ops waiting for the net thread.
const MOST_OUT: usize = 8;
/// Within this of a fire `[rp]` says it is near (F10's «Тушить»), metres.
pub const NEAR: f32 = 400.0;

#[derive(Clone, Debug, PartialEq)]
pub struct Fire {
    pub id: String,
    pub name: String,
    pub at: [f32; 2],
    /// The height the server gave; `None`: the fiber finds the ground.
    pub z: Option<f32>,
    pub radius: f32,
    pub hp: i32,
}

#[derive(Default)]
struct State {
    fires: Vec<Fire>,
    /// Changes with the list, for the fiber.
    version: u64,
    out: VecDeque<(&'static str, Value)>,
    seq: u64,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);

fn state<T>(f: impl FnOnce(&mut State) -> T) -> T {
    let mut guard = STATE.lock().unwrap_or_else(|e| e.into_inner());
    f(guard.get_or_insert_with(State::default))
}

fn line(v: &str) -> String {
    v.chars().filter(|c| !c.is_control()).take(80).collect()
}

fn parse(v: &Value) -> Option<Fire> {
    let id = v.get("id").and_then(Value::as_str).filter(|i| !i.is_empty() && i.len() <= 32)?.to_string();
    let (at, z) = crate::places::at_of(v.get("pos"))?;
    Some(Fire {
        id,
        name: line(v.get("name").and_then(Value::as_str).unwrap_or_default()),
        at,
        z,
        radius: v.get("radius").and_then(Value::as_f64).map_or(8.0, |r| r as f32).clamp(2.0, 40.0),
        hp: v.get("hp").and_then(Value::as_i64).unwrap_or(100).clamp(0, 100) as i32,
    })
}

/// `fires {list}`: every fire there is now.
pub fn set_list(list: Option<&Value>) {
    let fires: Vec<Fire> = list.and_then(Value::as_array).map_or(Vec::new(), |l| l.iter().filter_map(parse).filter(|f| f.hp > 0).take(MOST).collect());
    state(|s| {
        if s.fires != fires {
            s.fires = fires;
            s.version += 1;
        }
    });
}

pub fn reset() {
    state(|s| {
        let version = s.version + 1;
        *s = State { version, ..State::default() };
    });
}

/// The fiber: the list and the number that changes with it.
pub fn list() -> (u64, Vec<Fire>) {
    state(|s| (s.version, s.fires.clone()))
}

/// How many of the game's flames a fire is shown by: one for every fifth of it left, five at most.
pub fn flames_for(hp: i32) -> usize {
    if hp <= 0 { 0 } else { ((hp + 19) / 20).clamp(1, 5) as usize }
}

/// Where a fire's flames stand: its middle, then round it a little under half its radius out.
/// The same on every game, so each sees the fire where the others do.
pub fn flame_points(at: [f32; 2], radius: f32, n: usize) -> Vec<[f32; 2]> {
    let r = (radius * 0.45).clamp(2.5, 7.0);
    (0..n)
        .map(|i| {
            if i == 0 {
                at
            } else {
                let a = (i - 1) as f32 / 4.0 * std::f32::consts::TAU + 0.6;
                [at[0] + r * a.cos(), at[1] + r * a.sin()]
            }
        })
        .collect()
}

fn push(s: &mut State, op: &'static str, mut payload: Value) {
    if s.out.len() >= MOST_OUT {
        return;
    }
    s.seq += 1;
    payload["rid"] = json!(format!("fire-{}", s.seq));
    s.out.push_back((op, payload));
}

/// The fiber: water on a fire (`how`: `hose` from the engine, `flame` for a flame it put out).
pub fn douse(id: &str, how: &'static str) {
    state(|s| push(s, "fire_douse", json!({ "id": id, "how": how })));
}

/// The fiber: the game burns here by itself, with no fire of the server's near.
pub fn seen(at: [f32; 3]) {
    state(|s| push(s, "fire_seen", json!({ "pos": [at[0], at[1], at[2]] })));
}

/// The net thread: the next op to send.
pub fn take_out() -> Option<(&'static str, Value)> {
    state(|s| s.out.pop_front())
}

/// The server's answer to an op of this module's (`rid`: `fire-N`): what is left of the fire is
/// known at once, before the next list.  A refusal is not said: the next second asks again.
pub fn answered(payload: &Value, error: Option<&str>) {
    if error.is_some() {
        return;
    }
    let (Some(id), Some(hp)) = (payload.get("id").and_then(Value::as_str), payload.get("hp").and_then(Value::as_i64)) else { return };
    state(|s| {
        if let Some(f) = s.fires.iter_mut().find(|f| f.id == id)
            && i64::from(f.hp) != hp
        {
            f.hp = hp.clamp(0, 100) as i32;
            s.version += 1;
        }
        s.fires.retain(|f| f.hp > 0);
    });
}

fn flat(a: [f32; 2], b: [f32; 3]) -> f32 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)).sqrt()
}

/// The fire nearest to `me` and how far its middle is.
pub fn nearest(me: [f32; 3]) -> Option<(Fire, f32)> {
    state(|s| s.fires.iter().map(|f| (f.clone(), flat(f.at, me))).min_by(|a, b| a.1.total_cmp(&b.1)))
}

/// `[rp]`'s keys: `fires` (how many burn), and the one near this player: `fire_id`, `fire_name`,
/// `fire_hp` (what is left, 1–100), `fire_dist_m`; empty when none is within [`NEAR`].
pub fn rp_keys() -> String {
    let me = crate::places::me();
    let count = state(|s| s.fires.len());
    let near = me.and_then(nearest).filter(|(_, d)| *d <= NEAR);
    match near {
        Some((f, d)) => format!("fires={count}\nfire_id={}\nfire_name={}\nfire_hp={}\nfire_dist_m={:.0}\n", f.id, f.name, f.hp, d),
        None => format!("fires={count}\nfire_id=\nfire_name=\nfire_hp=\nfire_dist_m=\n"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_servers_fires_are_read_and_the_nearest_named() {
        let _rp = crate::rp::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        reset();
        crate::places::reset();
        let v0 = list().0;
        set_list(Some(&json!([
            { "id": "fire_1", "name": "АЗС Xero,\nСалтон", "pos": [100.0, 0.0, null], "radius": 12.0, "hp": 60 },
            { "id": "fire_2", "name": "Лес", "pos": [5000.0, 0.0, 3.5], "radius": 900.0, "hp": 250 },
            { "id": "fire_3", "name": "Потушен", "pos": [0.0, 0.0, 0.0], "hp": 0 },
            { "id": "", "pos": [0.0, 0.0, 0.0] },
            { "id": "fire_9" }
        ])));
        let (v1, fires) = list();
        assert!(v1 > v0);
        assert_eq!(fires.len(), 2, "one put out, one unnamed and one with no place are not kept");
        assert_eq!((fires[0].id.as_str(), fires[0].z, fires[0].hp, fires[0].radius), ("fire_1", None, 60, 12.0));
        assert_eq!((fires[1].z, fires[1].hp, fires[1].radius), (Some(3.5), 100, 40.0));
        // The same list again: nothing for the fiber to do.
        set_list(Some(&json!([
            { "id": "fire_1", "name": "АЗС Xero,\nСалтон", "pos": [100.0, 0.0, null], "radius": 12.0, "hp": 60 },
            { "id": "fire_2", "name": "Лес", "pos": [5000.0, 0.0, 3.5], "radius": 900.0, "hp": 250 }
        ])));
        assert_eq!(list().0, v1);
        assert!(rp_keys().starts_with("fires=2\nfire_id=\n"), "where this player is is not known yet");
        crate::places::set_me([40.0, 0.0, 0.0]);
        assert_eq!(rp_keys(), "fires=2\nfire_id=fire_1\nfire_name=АЗС Xero,Салтон\nfire_hp=60\nfire_dist_m=60\n");
        crate::places::set_me([2000.0, 0.0, 0.0]);
        assert_eq!(rp_keys(), "fires=2\nfire_id=\nfire_name=\nfire_hp=\nfire_dist_m=\n", "none within reach");
        // The server's answer to water: what is left at once; put out: gone.
        answered(&json!({ "op": "fire_douse", "rid": "fire-1", "id": "fire_1", "hp": 48, "how": "hose" }), None);
        assert_eq!(list().1[0].hp, 48);
        answered(&json!({ "op": "fire_douse", "rid": "fire-2", "id": "fire_1", "hp": 10 }), Some("rate_limited"));
        assert_eq!(list().1[0].hp, 48, "a refusal changes nothing");
        answered(&json!({ "op": "fire_douse", "rid": "fire-3", "id": "fire_1", "hp": 0 }), None);
        assert_eq!(list().1.len(), 1);
        reset();
        assert!(list().1.is_empty());
        crate::places::reset();
    }

    #[test]
    fn a_fire_has_a_flame_for_every_fifth_of_it() {
        assert_eq!([0, 1, 20, 21, 60, 81, 100].map(flames_for), [0, 1, 1, 2, 3, 5, 5]);
        let p = flame_points([10.0, 20.0], 12.0, 5);
        assert_eq!(p.len(), 5);
        assert_eq!(p[0], [10.0, 20.0], "the middle first");
        for q in &p[1..] {
            let d = ((q[0] - 10.0).powi(2) + (q[1] - 20.0).powi(2)).sqrt();
            assert!((d - 5.4).abs() < 0.01, "{d}");
        }
        // A small one keeps its flames apart; a wide one does not throw them past the ring.
        let small = flame_points([0.0, 0.0], 2.0, 2);
        assert!((small[1][0].hypot(small[1][1]) - 2.5).abs() < 0.01);
        let wide = flame_points([0.0, 0.0], 40.0, 2);
        assert!((wide[1][0].hypot(wide[1][1]) - 7.0).abs() < 0.01);
        assert_eq!(flame_points([1.0, 2.0], 12.0, 3)[..2], flame_points([1.0, 2.0], 12.0, 2)[..], "the same on every game, whatever is left");
    }

    #[test]
    fn water_and_a_fire_seen_go_to_the_server_with_their_own_rid() {
        let _rp = crate::rp::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        reset();
        douse("fire_1", "hose");
        seen([1.0, 2.0, 3.0]);
        let (op, p) = take_out().unwrap();
        assert_eq!((op, p["id"].as_str(), p["how"].as_str()), ("fire_douse", Some("fire_1"), Some("hose")));
        assert!(p["rid"].as_str().unwrap().starts_with("fire-"));
        let (op, p) = take_out().unwrap();
        assert_eq!((op, p["pos"][1].as_f64()), ("fire_seen", Some(2.0)));
        assert!(take_out().is_none());
        // Never a queue without an end (the net thread away).
        for _ in 0..50 {
            douse("fire_1", "hose");
        }
        assert_eq!(std::iter::from_fn(take_out).count(), MOST_OUT);
        reset();
    }
}
