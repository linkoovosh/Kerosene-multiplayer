//! LinkoArts: a player's progress kept on the server (the owner's decision of 14.12: «нужно
//! сохранять прогресс игроков на сервере! и место где они были»).
//!
//! * Out: `progress {pos, heading, health, armor, weapons: [{id, ammo}], current}` every 30 s and
//!   before the lobby is left, on a server with accounts only. The game's fiber makes the
//!   snapshot ([`set_snapshot`]); never of a dead player, one under the map, or before what the
//!   server kept was put back (the spawn point would overwrite the place).
//! * In: the `profile` of `auth_ok` carries `progress` (or at least `position`) — [`received`].
//!   Once per entry into a server (a reconnect does not move the player back), when the player
//!   is in the world, the fiber puts it back ([`take_restore`]): the place with ground under the
//!   feet, the heading, health, armour, the weapons with their ammo, and a notice.
//!
//! No natives here: the wire format, the checks and the state the fiber and the net thread share.

use std::collections::HashSet;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

/// How often the progress goes to the server.
pub const EVERY: Duration = Duration::from_secs(30);
/// A snapshot older than this is not sent (the fiber stopped making them: dead, loading…).
pub const FRESH: Duration = Duration::from_secs(10);
/// The most weapons kept.
pub const WEAPONS: usize = 40;
pub const AMMO_MOST: i32 = 9999;
pub const HEALTH_MOST: i32 = 1000;
pub const ARMOR_MOST: i32 = 200;
/// Below this the player has fallen out of the world.
pub const LOWEST: f32 = -50.0;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Weapon {
    pub id: u32,
    pub ammo: i32,
}

/// What is kept of a player.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Progress {
    pub pos: Option<[f32; 3]>,
    /// Radians, as this game's `GET_ENTITY_HEADING` gives it.
    pub heading: Option<f32>,
    pub health: Option<i32>,
    pub armor: Option<i32>,
    pub weapons: Vec<Weapon>,
    /// The weapon in hand, 0 none.
    pub current: u32,
}

fn pos_ok(p: [f32; 3]) -> bool {
    p.iter().all(|v| v.is_finite() && v.abs() < 100_000.0) && p[2] > LOWEST
}

impl Progress {
    /// The wire's `progress`, values held in their ranges.
    pub fn value(&self) -> Value {
        let mut v = json!({
            "weapons": self.weapons.iter().take(WEAPONS)
                .map(|w| json!({ "id": w.id, "ammo": w.ammo.clamp(0, AMMO_MOST) })).collect::<Vec<_>>(),
            "current": self.current,
        });
        if let Some(p) = self.pos.filter(|p| pos_ok(*p)) {
            v["pos"] = json!(p);
        }
        if let Some(h) = self.heading.filter(|h| h.is_finite()) {
            v["heading"] = json!(h);
        }
        if let Some(hp) = self.health {
            v["health"] = json!(hp.clamp(0, HEALTH_MOST));
        }
        if let Some(ar) = self.armor {
            v["armor"] = json!(ar.clamp(0, ARMOR_MOST));
        }
        v
    }

    /// What a server kept: `progress` of a profile, or its `position` alone (an older server).
    /// `None` when there is nothing to put back.
    pub fn from_profile(profile: &Value) -> Option<Progress> {
        let num = |v: &Value, k: &str| v.get(k).and_then(Value::as_f64);
        let pos_of = |v: Option<&Value>| {
            let a = v?.as_array()?;
            let p = [a.first()?.as_f64()? as f32, a.get(1)?.as_f64()? as f32, a.get(2)?.as_f64()? as f32];
            pos_ok(p).then_some(p)
        };
        let p = profile.get("progress").filter(|p| p.is_object());
        let Some(p) = p else {
            let pos = pos_of(profile.get("position"))?;
            return Some(Progress { pos: Some(pos), ..Progress::default() });
        };
        let weapons = p
            .get("weapons")
            .and_then(Value::as_array)
            .map(|list| {
                list.iter()
                    .filter_map(|w| {
                        let id = w.get("id").and_then(Value::as_u64).filter(|id| *id > 0 && *id <= u64::from(u32::MAX))? as u32;
                        let ammo = w.get("ammo").and_then(Value::as_i64).unwrap_or(0).clamp(0, i64::from(AMMO_MOST)) as i32;
                        Some(Weapon { id, ammo })
                    })
                    .take(WEAPONS)
                    .collect()
            })
            .unwrap_or_default();
        let got = Progress {
            pos: pos_of(p.get("pos")).or_else(|| pos_of(profile.get("position"))),
            heading: num(p, "heading").map(|h| h as f32).filter(|h| h.is_finite()),
            health: num(p, "health").map(|h| (h as i64).clamp(0, i64::from(HEALTH_MOST)) as i32).filter(|h| *h > 0),
            armor: num(p, "armor").map(|a| (a as i64).clamp(0, i64::from(ARMOR_MOST)) as i32),
            weapons,
            current: p.get("current").and_then(Value::as_u64).filter(|c| *c <= u64::from(u32::MAX)).unwrap_or(0) as u32,
        };
        (got != Progress::default()).then_some(got)
    }
}

#[derive(Default)]
struct State {
    /// The fiber's latest snapshot and when it was made.
    snapshot: Option<(Progress, Instant)>,
    /// What the server kept, waiting for the fiber to put it back.
    restore: Option<Progress>,
    /// The entries (server and account) already put back in this game.
    restored: HashSet<String>,
    /// What the server kept was put back (or there was nothing): snapshots may go out.
    settled: bool,
    /// The server kept a `progress`: it says «Вы там, где вышли» itself once the player is back.
    server_says: bool,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);

fn state<T>(f: impl FnOnce(&mut State) -> T) -> T {
    let mut guard = STATE.lock().unwrap_or_else(|e| e.into_inner());
    f(guard.get_or_insert_with(State::default))
}

/// The sign-in's `profile` (`auth_ok`): what this entry is to get back, once. `entry` names the
/// server and the account, so a reconnect of the same entry puts nothing back.
pub fn received(entry: &str, profile: &Value) {
    state(|s| {
        if s.restored.contains(entry) {
            s.settled = true;
            return;
        }
        s.restored.insert(entry.to_string());
        s.restore = Progress::from_profile(profile);
        s.server_says = profile.get("progress").is_some_and(Value::is_object);
        // Nothing kept: what the player has now is the progress from the start.
        s.settled = s.restore.is_none();
        s.snapshot = None;
    });
}

/// The fiber: what to put back now, once.
pub fn take_restore() -> Option<Progress> {
    state(|s| s.restore.take())
}

/// Whether the server says «Вы там, где вышли» itself (it kept a `progress`); an older server
/// that kept only the position does not, and the mod says it.
pub fn server_says_back() -> bool {
    state(|s| s.server_says)
}

/// Whether something is waiting to be put back.
pub fn restore_waiting() -> bool {
    state(|s| s.restore.is_some())
}

/// The fiber: it is put back (or could not be); snapshots may go out from now.
pub fn restored() {
    state(|s| s.settled = true);
}

/// The fiber: this player now. Ignored until what the server kept was put back.
pub fn set_snapshot(progress: Progress, now: Instant) {
    state(|s| {
        if s.settled {
            s.snapshot = Some((progress, now));
        }
    });
}

/// The fiber: no snapshot is good now (dead, under the map, loading).
pub fn clear_snapshot() {
    state(|s| s.snapshot = None);
}

/// The net thread: the `progress` payload to send now, if there is a fresh snapshot.
pub fn payload(now: Instant) -> Option<Value> {
    state(|s| {
        let (p, at) = s.snapshot.as_ref()?;
        (now.saturating_duration_since(*at) <= FRESH && s.settled).then(|| p.value())
    })
}

/// The session ended without a sign-in: nothing kept waits.
pub fn signed_out() {
    state(|s| {
        s.restore = None;
        s.snapshot = None;
        s.settled = false;
    });
}

#[cfg(test)]
pub(crate) static TEST_LOCK: Mutex<()> = Mutex::new(());

#[cfg(test)]
pub(crate) fn reset() {
    let mut guard = STATE.lock().unwrap_or_else(|e| e.into_inner());
    *guard = None;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kept() -> Progress {
        Progress {
            pos: Some([100.5, -20.0, 7.25]),
            heading: Some(1.5),
            health: Some(180),
            armor: Some(50),
            weapons: vec![Weapon { id: 0x1B06_D571, ammo: 120 }, Weapon { id: 0x7D03_1916, ammo: 99_999 }],
            current: 0x1B06_D571,
        }
    }

    #[test]
    fn the_wire_holds_its_ranges_and_reads_back() {
        let v = kept().value();
        assert_eq!(v["pos"], json!([100.5, -20.0, 7.25]));
        assert_eq!(v["weapons"][1]["ammo"], 9999, "ammo held in range");
        let back = Progress::from_profile(&json!({ "progress": v })).unwrap();
        assert_eq!(back.weapons[1].ammo, 9999);
        assert_eq!((back.pos, back.heading, back.health, back.armor, back.current), (kept().pos, kept().heading, kept().health, kept().armor, kept().current));
        // Under the map: not sent, not put back.
        let under = Progress { pos: Some([1.0, 2.0, -80.0]), ..kept() };
        assert!(under.value().get("pos").is_none());
        assert_eq!(Progress::from_profile(&json!({ "progress": { "pos": [1.0, 2.0, -80.0] } })), None);
        // An older server: its position alone.
        assert_eq!(Progress::from_profile(&json!({ "position": [5.0, 6.0, 7.0] })).unwrap().pos, Some([5.0, 6.0, 7.0]));
        assert_eq!(Progress::from_profile(&json!({ "position": null })), None);
        assert_eq!(Progress::from_profile(&json!({})), None);
        // Junk weapons are left out; health 0 (died) is not put back.
        let p = Progress::from_profile(&json!({ "progress": { "health": 0, "weapons": [{ "id": 0 }, { "id": -3 }, { "id": 5, "ammo": -1 }] } })).unwrap();
        assert_eq!((p.health, p.weapons), (None, vec![Weapon { id: 5, ammo: 0 }]));
    }

    #[test]
    fn it_is_put_back_once_per_entry_and_sent_only_after() {
        let _one = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        reset();
        let now = Instant::now();
        received("S|1", &json!({ "progress": kept().value() }));
        set_snapshot(kept(), now);
        assert_eq!(payload(now), None, "not before the place is put back: the spawn point would win");
        assert!(restore_waiting());
        assert!(server_says_back());
        assert_eq!(take_restore().map(|p| p.pos), Some(kept().pos));
        assert!(take_restore().is_none(), "once");
        restored();
        set_snapshot(kept(), now);
        assert_eq!(payload(now).unwrap()["health"], 180);
        assert_eq!(payload(now + FRESH + Duration::from_secs(1)), None, "a stale snapshot is not sent");
        clear_snapshot();
        assert_eq!(payload(now), None);
        // A reconnect of the same entry: nothing put back, snapshots go on.
        received("S|1", &json!({ "progress": kept().value() }));
        assert!(!restore_waiting());
        set_snapshot(kept(), now);
        assert!(payload(now).is_some());
        received("S|3", &json!({ "position": [1.0, 2.0, 3.0] }));
        assert!(!server_says_back(), "an older server: the mod says it");
        assert!(take_restore().is_some());
        restored();
        // Another account with nothing kept: snapshots at once.
        received("S|2", &json!({ "progress": null }));
        assert!(!restore_waiting());
        set_snapshot(kept(), now);
        assert!(payload(now).is_some());
        signed_out();
        assert_eq!(payload(now), None);
        reset();
    }
}
