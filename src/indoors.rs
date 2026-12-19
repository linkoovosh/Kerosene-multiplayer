//! LinkoArts: going into a home (the owner, 16.12: «для домов без интерьера копировать интерьер
//! какого-то дома, и вход внутрь происходит телепортом»; the server's `interior.rs`).
//!
//! * A place with `enter: true` and `enter_action` (`crate::places`): its key sends that op
//!   (`property_enter`) rather than opening the owner's page.
//! * `teleport {p: [x, y, z], h, hold: true, name, inside}`: `p` is the floor under the feet; the
//!   fiber (`game::enter_act`) keeps the player still there until the floor's collision is in, turns
//!   them `h` degrees and lets them go. Without `hold`, or to a spawn (`spawn: true`, no `z`): as
//!   before.
//! * `inside_tags {tags: [{uid, in}]}`: who of the lobby is in which home. The rooms of one kind
//!   are the same rooms for every home, so only the players whose `in` is this player's own are
//!   drawn (none and none: the street).

use serde_json::Value;
use std::collections::HashMap;
use std::sync::Mutex;

/// Where the server puts the player, to be held until the floor is there.
#[derive(Clone, Debug, PartialEq)]
pub struct Hold {
    /// The floor under the feet.
    pub p: [f32; 3],
    /// The way to face, degrees.
    pub h: Option<f32>,
    pub name: String,
}

#[derive(Default)]
struct State {
    mine: Option<String>,
    others: HashMap<String, String>,
    hold: Option<Hold>,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);

fn state<T>(f: impl FnOnce(&mut State) -> T) -> T {
    let mut guard = STATE.lock().unwrap_or_else(|e| e.into_inner());
    f(guard.get_or_insert_with(State::default))
}

/// `teleport`'s payload when it is one to hold: kept for the fiber, `true`.
pub fn hold(payload: &Value) -> bool {
    if payload.get("hold").and_then(Value::as_bool) != Some(true) || payload.get("spawn").and_then(Value::as_bool) == Some(true) {
        return false;
    }
    let Some(p) = payload.get("p").and_then(|p| serde_json::from_value::<[f32; 3]>(p.clone()).ok()).filter(|p| p.iter().all(|v| v.is_finite())) else {
        return false;
    };
    let h = payload.get("h").and_then(Value::as_f64).map(|h| h as f32).filter(|h| h.is_finite());
    let name: String = payload.get("name").and_then(Value::as_str).unwrap_or_default().chars().filter(|c| !c.is_control()).take(60).collect();
    state(|s| s.hold = Some(Hold { p, h, name }));
    true
}

/// The fiber: where to put the player, once.
pub fn take_hold() -> Option<Hold> {
    state(|s| s.hold.take())
}

/// `inside_tags`: who is in which home; `me` is this player's uid.
pub fn tags(payload: &Value, me: &str) {
    let mut others = HashMap::new();
    let mut mine = None;
    for t in payload.get("tags").and_then(Value::as_array).into_iter().flatten().take(400) {
        let (Some(uid), Some(home)) = (t.get("uid").and_then(Value::as_str), t.get("in").and_then(Value::as_str)) else { continue };
        if uid.is_empty() || home.is_empty() || home.len() > 80 {
            continue;
        }
        if uid == me {
            mine = Some(home.to_string());
        } else {
            others.insert(uid.to_string(), home.to_string());
        }
    }
    state(|s| (s.mine, s.others) = (mine, others));
}

/// Whether the player `uid` is where this player is: in the same home, or both in the street.
pub fn seen(uid: &str) -> bool {
    state(|s| s.others.get(uid) == s.mine.as_ref())
}

/// The home this player is in.
pub fn mine() -> Option<String> {
    state(|s| s.mine.clone())
}

pub fn reset() {
    state(|s| *s = State::default());
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_held_teleport_is_kept_and_those_in_other_homes_are_not_seen() {
        reset();
        // To a spawn, without a height or without `hold`: not this module's.
        assert!(!hold(&json!({ "p": [1.0, 2.0, 3.0] })));
        assert!(!hold(&json!({ "p": [1.0, 2.0, null], "hold": true })));
        assert!(!hold(&json!({ "p": [1.0, 2.0, 3.0], "hold": true, "spawn": true })));
        assert!(hold(&json!({ "p": [1.0, 2.0, 3.0], "h": 90.0, "hold": true, "name": "Дом" })));
        assert_eq!(take_hold(), Some(Hold { p: [1.0, 2.0, 3.0], h: Some(90.0), name: "Дом".into() }));
        assert_eq!(take_hold(), None);
        // In the street: everyone in the street is seen, those inside are not.
        tags(&json!({ "tags": [{ "uid": "a", "in": "house_d#1" }, { "uid": "b", "in": "house_b#2" }] }), "me");
        assert!(seen("c") && !seen("a") && !seen("b"));
        // In a home: only who is in the same one.
        tags(&json!({ "tags": [{ "uid": "a", "in": "house_d#1" }, { "uid": "b", "in": "house_b#2" }, { "uid": "me", "in": "house_d#1" }] }), "me");
        assert_eq!(mine().as_deref(), Some("house_d#1"));
        assert!(seen("a") && !seen("b") && !seen("c"));
        reset();
        assert!(seen("a"));
    }
}
