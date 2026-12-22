//! LinkoArts: what the other players look like, as an RP server tells it (the owner, 22.12: «видно
//! созданных персонажей игроками … полностью вплоть до лица и размеров и одежды»).
//!
//! An RP player stays Lucia or Jason to the game and wears their base over them, head to shoes
//! (Kerosene's `wear_model`). The same hero in the same pieces is therefore them on another screen.
//! `welcome.rp.peer_looks: true`: the server sends `peer_looks {list: [{uid, hero, look, now}]}`, at the
//! join everyone's at once, then whoever's changes. From it, not from the player's own packets:
//!
//! * the model the double is made of: `hero`, or the base itself when the packets say that one (a base
//!   put on as a model of its own); never anything else a packet names;
//! * the head: the saved look's, whatever list of clothes the packets carry;
//! * the body and the face, once a whole look is saved.
//!
//! The clothes are the packets' (bought, a uniform's), or `now`, then the saved ones, until one comes.
//! With no such server everything is the packets', as before.
//!
//! No natives here: the slot of a piece is asked through the caller.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde_json::Value;

use crate::{face::Face, shape::Shape};

/// The game's categories of a head (the names' hashes): `heads`, `altheads`, `proxyheads`.
const HEADS: [u32; 3] = [0x378A_D10C, 0xC43C_D230, 0x6132_6BC9];

#[derive(Debug, Clone, Default, PartialEq)]
struct Look {
    hero: u64,
    model: u64,
    worn: Vec<u64>,
    now: Vec<u64>,
    shape: Option<Shape>,
    face: Option<Face>,
}

impl Look {
    fn parse(entry: &Value) -> Option<(String, Look)> {
        let uid = entry.get("uid")?.as_str()?.to_string();
        let hero = u64::from_str_radix(entry.get("hero")?.as_str()?, 16).ok().filter(|k| *k != 0)?;
        let saved = crate::account::Look::parse(entry.get("look")?);
        let now = entry.get("now").and_then(|w| serde_json::from_value::<Vec<String>>(w.clone()).ok()).map(|w| crate::outfit::from_wire(&w));
        Some((
            uid,
            Look { hero, model: saved.model, worn: saved.outfit.unwrap_or_default(), now: now.unwrap_or_default(), shape: saved.shape, face: saved.face },
        ))
    }

    /// A look saved in the editor, not just a sex's preset (a model and no more).
    fn whole(&self) -> bool {
        !self.worn.is_empty() || self.shape.is_some() || self.face.is_some()
    }
}

#[derive(Default)]
struct State {
    /// The server tells the looks.
    on: bool,
    looks: HashMap<String, Look>,
    /// Whose own model is not in memory yet: the model, since when, when it is said next.
    waits: HashMap<String, (u64, Instant, Instant)>,
}

/// A model not in memory for this long is said in the log, then this often.
const WAIT_SAID: Duration = Duration::from_secs(5);
const WAIT_AGAIN: Duration = Duration::from_secs(60);

/// A player's own model `key` is in memory (`ready`) or still waited for; how long it has been, when
/// that is to be said. Nobody is drawn in their place, so without a word they were just not there
/// (22.12: a test player of a model this game has not got).
pub fn waited(uid: &str, key: u64, ready: bool, now: Instant) -> Option<Duration> {
    state(|s| {
        if ready {
            s.waits.remove(uid);
            return None;
        }
        let w = s.waits.entry(uid.to_string()).or_insert((key, now, now + WAIT_SAID));
        if w.0 != key {
            *w = (key, now, now + WAIT_SAID);
        }
        (now >= w.2).then(|| {
            w.2 = now + WAIT_AGAIN;
            now.duration_since(w.1)
        })
    })
}

static STATE: Mutex<Option<State>> = Mutex::new(None);

fn state<T>(f: impl FnOnce(&mut State) -> T) -> T {
    let mut guard = STATE.lock().unwrap_or_else(|e| e.into_inner());
    f(guard.get_or_insert_with(State::default))
}

/// A server's greeting (its `rp` part), or none.
pub fn welcome(rp: Option<&Value>) {
    let on = rp.and_then(|r| r.get("peer_looks")).and_then(Value::as_bool) == Some(true);
    state(|s| {
        s.on = on;
        // Greeted again while in (a setting changed): those told of stay.
        if !on {
            s.looks.clear();
        }
    });
}

/// The server's `peer_looks`.
pub fn told(payload: &Value) {
    let list = payload.get("list").and_then(Value::as_array).map(|l| l.iter().filter_map(Look::parse).collect::<Vec<_>>());
    state(|s| s.looks.extend(list.unwrap_or_default()));
}

pub fn left(uid: &str) {
    state(|s| {
        s.looks.remove(uid);
        s.waits.remove(uid);
    });
}

/// Another lobby: its players come with their looks again.
pub fn clear() {
    state(|s| {
        s.looks.clear();
        s.waits.clear();
    });
}

/// Whether the server told this player's look.
pub fn known(uid: &str) -> bool {
    state(|s| s.looks.contains_key(uid))
}

/// Whether the looks go between the players: `outfit_sync` of the settings, and always where the server
/// tells them (22.12, in the game: without the setting everyone was a plain Lucia or Jason to the others).
pub fn synced(setting: bool) -> bool {
    setting || state(|s| s.on)
}

/// How often this player's own look is said again unchanged: rarely when the server tells newcomers.
pub fn again_after(usual: Duration) -> Duration {
    if state(|s| s.on) { Duration::from_secs(60) } else { usual }
}

/// The model a player's double is made of; `said`: what their packets name (0: nothing).
pub fn body(uid: &str, said: u64) -> u64 {
    state(|s| match s.looks.get(uid) {
        Some(l) if said != 0 && said == l.model => said,
        Some(l) => l.hero,
        None => said,
    })
}

/// The base a player told by the server wears over their hero: its own pieces are known to the game
/// only while its model is in memory.
pub fn base(uid: &str) -> Option<u64> {
    state(|s| s.looks.get(uid).filter(|l| l.model != 0 && l.model != l.hero).map(|l| l.model))
}

/// The clothes a player's double wears: `said` by their packets, the head by the server. `slot`: the
/// category of a piece (its low half), 0 for one the game does not know.
pub fn clothes(uid: &str, said: Option<Vec<u64>>, mut slot: impl FnMut(u32) -> u32) -> Option<Vec<u64>> {
    let Some(look) = state(|s| s.looks.get(uid).cloned()) else { return said };
    let on = said.filter(|k| !k.is_empty()).or_else(|| Some(look.now).filter(|k| !k.is_empty()));
    let Some(on) = on else { return Some(look.worn).filter(|k| !k.is_empty()) };
    let mut head = |k: &u64| HEADS.contains(&slot(*k as u32));
    let own: Vec<u64> = look.worn.iter().copied().filter(&mut head).collect();
    let same = |a: &[u64], b: &[u64]| a.len() == b.len() && a.iter().all(|x| b.iter().any(|y| *x as u32 == *y as u32));
    let theirs: Vec<u64> = on.iter().copied().filter(&mut head).collect();
    if own.is_empty() || same(&own, &theirs) {
        return Some(on);
    }
    Some(own.into_iter().chain(on.into_iter().filter(|k| !theirs.contains(k))).collect())
}

/// The body and the face: the saved look's once there is a whole one, else the packets'.
pub fn shape(uid: &str, said: Option<Shape>) -> Option<Shape> {
    state(|s| match s.looks.get(uid) {
        Some(l) if l.whole() => l.shape.clone(),
        _ => said,
    })
}

pub fn face(uid: &str, said: Option<Face>) -> Option<Face> {
    state(|s| match s.looks.get(uid) {
        Some(l) if l.whole() => l.face.clone(),
        _ => said,
    })
}

/// A double's create ended badly. Running out of time says nothing of the model (22.12: a player was
/// drawn as a guard, then as a man off the beach, as the world was slow to come), and a player's own
/// model is never swapped for a stranger's: only the usual one, refused outright, gives way to the next.
pub fn next_model(own: bool, why: &str) -> bool {
    !own && !why.starts_with("not done after")
}

/// How long after a failed dressing it is tried again: always again, less and less often.
pub fn dress_again(tries: u8) -> Duration {
    Duration::from_secs(match tries {
        0 | 1 => 3,
        2 => 10,
        3 => 30,
        _ => 60,
    })
}

/// A double told by the server is not shown before its clothes are on (it would stand there as Lucia
/// or Jason): `made` ago it was made, `dressed` ago the game took the clothes. After [`BARE_MOST`] it
/// is shown as it is: a body nobody sees could shoot.
pub fn shown(made: Duration, dressed: Option<Duration>) -> bool {
    dressed.is_some_and(|d| d >= Duration::from_millis(500)) || made >= BARE_MOST
}

pub const BARE_MOST: Duration = Duration::from_secs(20);

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_player_whose_model_never_comes_is_told_of_in_the_log() {
        let (t, s) = (Instant::now(), Duration::from_secs);
        let at = |n: u64, key: u64, ready: bool| waited("waits-for-model", key, ready, t + s(n));
        assert_eq!(at(0, 7, false), None);
        assert_eq!(at(4, 7, false), None, "a usual wait is not said");
        assert_eq!(at(5, 7, false), Some(s(5)));
        assert_eq!(at(6, 7, false), None, "once, not every frame");
        assert_eq!(at(65, 7, false), Some(s(65)));
        assert_eq!(at(66, 8, false), None, "another model: its own wait");
        assert_eq!(at(71, 8, false), Some(s(5)));
        assert_eq!(at(72, 8, true), None);
        assert_eq!(at(200, 8, false), None, "it came, and went out again: from the start");
        left("waits-for-model");
    }

    /// The state is one for the process: a test at a time.
    static ONE: Mutex<()> = Mutex::new(());

    const LUCIA: u64 = 0x6B13_B6B4_3F95_9856;
    /// Heads in the tests are the items from 0x100 to 0x1FF.
    fn slot(item: u32) -> u32 {
        if (0x100..0x200).contains(&item) { HEADS[0] } else { 0x864B_03AE }
    }

    fn setup(look: Value, now: Option<Value>) -> std::sync::MutexGuard<'static, ()> {
        let g = ONE.lock().unwrap_or_else(|e| e.into_inner());
        welcome(Some(&json!({ "peer_looks": true })));
        let mut e = json!({ "uid": "p1", "hero": format!("{LUCIA:016X}"), "look": look });
        if let Some(now) = now {
            e["now"] = now;
        }
        told(&json!({ "list": [e, { "uid": "bad" }, 7] }));
        g
    }

    #[test]
    fn the_model_is_the_servers_whatever_the_packets_say() {
        let _g = setup(json!({ "m": "00000000000000AA", "w": ["101"] }), None);
        assert_eq!(body("p1", 0), LUCIA);
        assert_eq!(body("p1", 0xDEAD), LUCIA, "another's model named in a packet");
        assert_eq!(body("p1", 0xAA), 0xAA, "the base put on as a model of its own");
        assert_eq!((body("p2", 0xDEAD), known("p2")), (0xDEAD, false), "nobody the server told of: as before");
        assert_eq!((base("p1"), base("p2")), (Some(0xAA), None), "kept in memory for its pieces");
        left("p1");
        assert!(!known("p1"));
    }

    #[test]
    fn the_clothes_are_what_is_worn_now_and_the_head_the_saved_one() {
        let _g = setup(json!({ "m": "AA", "w": ["101", "1", "2"] }), Some(json!(["101", "3"])));
        assert_eq!(clothes("p1", None, slot), Some(vec![0x101, 3]), "who came later: what is worn now, nothing said since");
        assert_eq!(clothes("p1", Some(vec![0x101, 4]), slot), Some(vec![0x101, 4]));
        assert_eq!(clothes("p1", Some(vec![0x177, 4]), slot), Some(vec![0x101, 4]), "somebody else's head");
        assert_eq!(clothes("p1", Some(vec![4]), slot), Some(vec![0x101, 4]), "no head at all");
        let variant = 5u64 << 32 | 0x101;
        assert_eq!(clothes("p1", Some(vec![variant, 4]), slot), Some(vec![variant, 4]), "a variant of one's own head");
        assert_eq!(clothes("p2", Some(vec![0x177]), slot), Some(vec![0x177]));
    }

    #[test]
    fn before_a_word_of_the_clothes_the_saved_ones_and_a_preset_has_none() {
        let g = setup(json!({ "m": "AA", "w": ["101", "1"] }), None);
        assert_eq!(clothes("p1", None, slot), Some(vec![0x101, 1]));
        drop(g);
        let _g = setup(json!({ "m": "AA" }), None);
        assert_eq!(clothes("p1", None, slot), None);
        assert_eq!(clothes("p1", Some(vec![0x155, 9]), slot), Some(vec![0x155, 9]), "no saved head to hold them to");
    }

    #[test]
    fn the_body_the_height_and_the_face_are_the_saved_ones() {
        let said = Shape { size: Some(0.2), controls: vec![(1, 1.0)] };
        let g = setup(json!({ "m": "AA", "w": ["101"], "b": "27|12:250", "h": "abc:20,0,0,0,0,0" }), None);
        assert_eq!(shape("p1", Some(said.clone())).unwrap().size, Some(0.027));
        assert_eq!(face("p1", None).unwrap().bones.len(), 1);
        drop(g);
        let _g = setup(json!({ "m": "AA" }), None);
        assert_eq!(shape("p1", Some(said.clone())), Some(said), "a preset, never saved: the packets'");
    }

    #[test]
    fn a_slow_create_never_turns_a_player_into_somebody_else() {
        assert!(!next_model(false, "not done after 300 passes") && !next_model(false, "not done after 90 s"));
        assert!(!next_model(true, "the game refused it"), "a player's own model is asked for again");
        assert!(next_model(false, "the game refused it"));
    }

    #[test]
    fn a_double_is_hidden_until_dressed_and_dressing_is_never_given_up() {
        let s = Duration::from_secs;
        assert!(!shown(s(3), None) && !shown(s(3), Some(Duration::from_millis(100))));
        assert!(shown(s(3), Some(s(1))) && shown(BARE_MOST, None));
        assert_eq!([1, 2, 3, 4, 255].map(|t| dress_again(t).as_secs()), [3, 10, 30, 60, 60]);
    }

    #[test]
    fn where_the_server_tells_the_looks_no_setting_turns_them_off() {
        let _g = setup(json!({ "m": "AA" }), None);
        assert!(synced(false) && synced(true));
        welcome(None);
        assert!(!synced(false) && synced(true), "elsewhere as the player set it");
    }

    #[test]
    fn one_repeats_oneself_rarely_only_where_the_server_tells_newcomers() {
        let _g = setup(json!({ "m": "AA" }), None);
        assert_eq!(again_after(Duration::from_secs(6)).as_secs(), 60);
        welcome(None);
        assert_eq!((again_after(Duration::from_secs(6)).as_secs(), known("p1")), (6, false));
    }
}
