//! LinkoArts: the RP server's side of the mod (RP-0, `LinkoArts-Online-план.md`, «Этап 3»).
//! Only on a server whose `welcome.mode` is `"rp"`; elsewhere nothing here does anything.
//!
//! * 0.1 Over other players' heads: the RP name and passport number the server gives
//!   (`char_tags {tags: [{uid, name, passport}]}`) instead of the nickname.
//! * 1.3 Knockout: health at 0 is not death. The game's own death is caught at once (the
//!   player is raised where they fell, `RESURRECT_PED`, checked in game 14.12) and laid down
//!   (frozen, unhurt, hands empty) until the server says otherwise; the server is told
//!   `downed {}`. `life {state, left_s, can_hospital}` keeps it; `life {state: "alive"}` or
//!   `effect {kind: "revive"}` raises them; `teleport {p, hospital: true}` takes them to a
//!   hospital, healed. Others see them lying (`dn` in the state packet).
//! * 0.4 Admin jail: `jail {p, r, left_s}` keeps the player within `r` of `p`; out of it, back.
//! * `status.ini` `[rp]`: `mode`, `down`, `down_left`, `can_hospital`, `jail_left`.
//!
//! No natives here: the state the net thread and the game's fiber share.

use std::collections::{HashMap, HashSet};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde_json::Value;

/// The knockout's own clock when the server gives none.
pub const DOWN_DEFAULT: Duration = Duration::from_secs(180);

#[derive(Debug, Clone, PartialEq)]
pub struct Jail {
    pub p: [f32; 3],
    pub r: f32,
    pub until: Instant,
}

#[derive(Default)]
struct State {
    rp: bool,
    /// uid -> the text over their head.
    tags: HashMap<String, String>,
    /// This player is down, until (the server's clock), and may go to a hospital.
    down_until: Option<Instant>,
    can_hospital: bool,
    /// `downed {}` to send.
    tell_downed: bool,
    /// Raise the player (revive).
    raise: bool,
    /// To a hospital at this place.
    hospital: Option<[f32; 3]>,
    jail: Option<Jail>,
    /// Other players lying down, by uid.
    peers_down: HashSet<String>,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);

fn state<T>(f: impl FnOnce(&mut State) -> T) -> T {
    let mut guard = STATE.lock().unwrap_or_else(|e| e.into_inner());
    f(guard.get_or_insert_with(State::default))
}

fn pos(v: Option<&Value>) -> Option<[f32; 3]> {
    let a = v?.as_array()?;
    let p = [a.first()?.as_f64()? as f32, a.get(1)?.as_f64()? as f32, a.get(2).and_then(Value::as_f64).unwrap_or(0.0) as f32];
    p.iter().all(|x| x.is_finite()).then_some(p)
}

/// The server's greeting: an RP server or not. Anything else (no greeting, another mode) turns
/// all of this off and forgets it.
pub fn welcome(payload: Option<&Value>) {
    let rp = payload.and_then(|w| w.get("mode")).and_then(Value::as_str) == Some("rp");
    state(|s| {
        if !rp {
            *s = State::default();
        }
        s.rp = rp;
    });
}

pub fn is_rp() -> bool {
    state(|s| s.rp)
}

/// `char_tags {tags: [{uid, name, passport}]}`: the whole lobby's.
pub fn tags(payload: &Value) {
    let mut tags = HashMap::new();
    for t in payload.get("tags").and_then(Value::as_array).into_iter().flatten() {
        let uid = t.get("uid").and_then(Value::as_str).unwrap_or_default();
        let name: String = t.get("name").and_then(Value::as_str).unwrap_or_default().chars().filter(|c| !c.is_control()).take(40).collect();
        let passport: String = t.get("passport").map(|p| p.as_str().map(str::to_string).unwrap_or_else(|| p.to_string())).unwrap_or_default().chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-').take(16).collect();
        if uid.is_empty() || name.trim().is_empty() {
            continue;
        }
        let text = if passport.is_empty() { name.trim().to_string() } else { format!("{} · №{passport}", name.trim()) };
        tags.insert(uid.to_string(), text);
    }
    state(|s| {
        if s.rp {
            s.tags = tags;
        }
    });
}

/// The text over `uid`'s head on an RP server, when the server named them.
pub fn tag_of(uid: &str) -> Option<String> {
    state(|s| s.rp.then(|| s.tags.get(uid).cloned()).flatten())
}

/// `life {state, left_s, can_hospital}` (also a `char`'s `life`, `life_left_s`).
pub fn life(state_word: &str, left_s: Option<u64>, can_hospital: bool, now: Instant) {
    state(|s| {
        if !s.rp {
            return;
        }
        match state_word {
            "downed" | "down" => {
                s.down_until = Some(now + left_s.map_or(DOWN_DEFAULT, Duration::from_secs));
                s.can_hospital = can_hospital;
            }
            "alive" => {
                if s.down_until.take().is_some() {
                    s.raise = true;
                }
                s.can_hospital = false;
            }
            _ => {}
        }
    });
}

/// `effect {kind: "revive"}`.
pub fn revive() {
    state(|s| {
        if s.rp && s.down_until.take().is_some() {
            s.raise = true;
        }
    });
}

/// `teleport {p, hospital: true}`: to a hospital, healed. `false` when it is not one.
pub fn hospital(payload: &Value) -> bool {
    if payload.get("hospital").and_then(Value::as_bool) != Some(true) {
        return false;
    }
    let Some(p) = pos(payload.get("p")) else { return false };
    state(|s| {
        s.down_until = None;
        s.can_hospital = false;
        s.hospital = Some(p);
    });
    true
}

/// `jail {p, r, left_s}`; `jail {}` or `left_s` 0: free.
pub fn jail(payload: &Value, now: Instant) {
    let left = payload.get("left_s").and_then(Value::as_u64).unwrap_or(0);
    let at = pos(payload.get("p"));
    let r = payload.get("r").and_then(Value::as_f64).unwrap_or(15.0).clamp(3.0, 500.0) as f32;
    state(|s| {
        s.jail = match at {
            Some(p) if s.rp && left > 0 => Some(Jail { p, r, until: now + Duration::from_secs(left) }),
            _ => None,
        };
    });
}

/// The fiber: this player's health reached 0 on an RP server. `true`: it is a knockout (the
/// fiber raises and lays them down), `false`: not an RP server, the game's own death goes on.
pub fn fell(now: Instant) -> bool {
    state(|s| {
        if !s.rp {
            return false;
        }
        if s.down_until.is_none() {
            s.down_until = Some(now + DOWN_DEFAULT);
            s.can_hospital = false;
            s.tell_downed = true;
        }
        true
    })
}

pub fn is_down() -> bool {
    state(|s| s.down_until.is_some())
}

/// The net thread: whether to send `downed {}` now.
pub fn take_downed() -> bool {
    state(|s| std::mem::take(&mut s.tell_downed))
}

/// The fiber: raise the player now (once).
pub fn take_raise() -> bool {
    state(|s| std::mem::take(&mut s.raise))
}

/// The fiber: to a hospital now (once).
pub fn take_hospital() -> Option<[f32; 3]> {
    state(|s| s.hospital.take())
}

/// The fiber: the jail the player is held in now.
pub fn jail_now(now: Instant) -> Option<Jail> {
    state(|s| {
        if s.jail.as_ref().is_some_and(|j| now >= j.until) {
            s.jail = None;
        }
        s.jail.clone()
    })
}

/// A state packet from another player: lying down or not.
pub fn peer_down(uid: &str, down: bool) {
    state(|s| {
        if down && s.rp {
            s.peers_down.insert(uid.to_string());
        } else {
            s.peers_down.remove(uid);
        }
    });
}

pub fn is_peer_down(uid: &str) -> bool {
    state(|s| s.peers_down.contains(uid))
}

/// `status.ini`'s `[rp]`: nothing off an RP server.
pub fn status_text(now: Instant) -> String {
    state(|s| {
        if !s.rp {
            return String::new();
        }
        let left = |t: Option<Instant>| t.map_or(String::new(), |t| t.saturating_duration_since(now).as_secs().to_string());
        format!(
            "[rp]\nmode=rp\ndown={}\ndown_left={}\ncan_hospital={}\njail_left={}\n",
            u8::from(s.down_until.is_some()),
            left(s.down_until),
            u8::from(s.can_hospital),
            left(s.jail.as_ref().map(|j| j.until)),
        )
    })
}

/// The session is over.
pub fn reset() {
    state(|s| *s = State::default());
}

#[cfg(test)]
pub(crate) static TEST_LOCK: Mutex<()> = Mutex::new(());

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn nothing_of_it_off_an_rp_server() {
        // perks::check reads the knockout and the jail: its tests and these never overlap.
        let _perks = crate::perks::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _one = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let now = Instant::now();
        welcome(Some(&json!({ "server": "S" })));
        tags(&json!({ "tags": [{ "uid": "u1", "name": "Ann Lee", "passport": "123-456" }] }));
        assert_eq!(tag_of("u1"), None);
        assert!(!fell(now), "the game's own death goes on");
        assert_eq!(status_text(now), "");
        jail(&json!({ "p": [1, 2, 3], "r": 10, "left_s": 60 }), now);
        assert_eq!(jail_now(now), None);
        reset();
    }

    #[test]
    fn a_knockout_a_revive_a_hospital_and_the_jail() {
        // perks::check reads the knockout and the jail: its tests and these never overlap.
        let _perks = crate::perks::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _one = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let now = Instant::now();
        welcome(Some(&json!({ "server": "S", "mode": "rp" })));
        assert!(is_rp());
        tags(&json!({ "tags": [{ "uid": "u1", "name": "Ann Lee", "passport": "123-456" }, { "uid": "u2", "name": "Bob" }, { "uid": "", "name": "x" }] }));
        assert_eq!(tag_of("u1").as_deref(), Some("Ann Lee · №123-456"));
        assert_eq!(tag_of("u2").as_deref(), Some("Bob"));
        assert_eq!(tag_of("u3"), None);
        // Down: the server is told once.
        assert!(fell(now) && is_down());
        assert!(take_downed() && !take_downed());
        assert!(fell(now), "still down: not told again");
        assert!(!take_downed());
        life("downed", Some(120), true, now);
        assert!(status_text(now).contains("down=1\ndown_left=120\ncan_hospital=1\n"));
        assert_eq!(crate::perks::check("x", "").unwrap_err(), "downed");
        // Revived.
        life("alive", None, false, now);
        assert!(!is_down() && take_raise() && !take_raise());
        // A hospital.
        assert!(fell(now));
        assert!(!hospital(&json!({ "p": [1, 2, 3] })), "a teleport that is not a hospital");
        assert!(hospital(&json!({ "p": [10.0, 20.0, null], "hospital": true })));
        assert!(!is_down());
        assert_eq!(take_hospital(), Some([10.0, 20.0, 0.0]));
        // The jail, until its time is up.
        jail(&json!({ "p": [1, 2, 3], "r": 10, "left_s": 60 }), now);
        assert_eq!(jail_now(now).map(|j| (j.p, j.r)), Some(([1.0, 2.0, 3.0], 10.0)));
        assert!(status_text(now).contains("jail_left=60\n"));
        assert_eq!(crate::perks::check("x", "").unwrap_err(), "jailed");
        assert_eq!(jail_now(now + Duration::from_secs(61)), None);
        jail(&json!({}), now);
        assert_eq!(jail_now(now), None);
        // Others lying down.
        peer_down("u2", true);
        assert!(is_peer_down("u2"));
        peer_down("u2", false);
        assert!(!is_peer_down("u2"));
        reset();
    }
}
