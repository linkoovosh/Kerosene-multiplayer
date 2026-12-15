//! LinkoArts: what the Home menu sells for Mur tokens and what this mod does once it is paid for
//! (`LinkoArts-Online-план.md`, «Этап 2 (14.12)»).
//!
//! * `perks.ini` is the list: cars, boats and bikes (`spawn_car`), helicopters and planes
//!   (`spawn_air`), places (`teleport_place`). The same file sits in `mods\Multi\` and in the
//!   server's settings; the server lets a `buy` through only with an `arg` from it.
//! * Before `buy`, [`check`] says whether the purchase can be carried out here: the model or the
//!   place is in the list, a map waypoint is set (`teleport_waypoint`), nothing else is under way.
//!   A purchase that cannot be carried out is never paid for.
//! * The server's `ok { op: "buy", item, arg, grant }` goes to [`granted`]: the action is queued
//!   once per `grant`, and the game's fiber carries it out (`game::perks_act`).
//! * [`status_keys`] are this module's lines of `status.ini`'s `[account]`: `grant`,
//!   `grant_item`, `grant_arg`, `grant_state`, `grant_reason`, `waypoint`, `perks_busy`,
//!   `perks_file`.
//!
//! This half has no natives: it is the list, the queue and the state the fiber and F10 share.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde_json::Value;

pub const SPAWN_CAR: &str = "spawn_car";
pub const SPAWN_AIR: &str = "spawn_air";
pub const TELEPORT_PLACE: &str = "teleport_place";
pub const TELEPORT_WAYPOINT: &str = "teleport_waypoint";

/// The list the mod ships with: written to `mods\Multi\perks.ini` when the file is missing.
pub const DEFAULT: &str = include_str!("../perks.ini");

/// How many grants already carried out are remembered, so a repeated `ok` does nothing.
const REMEMBERED: usize = 64;
/// The most grants waiting at once: more is a server gone wrong.
const QUEUE_MOST: usize = 8;

/// What a vehicle of the list is, for where it is put.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Car,
    Boat,
    Heli,
    Plane,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Vehicle {
    pub model: String,
    pub title: String,
    pub category: String,
    pub kind: Kind,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Place {
    pub id: String,
    pub title: String,
    /// `z` = 0: the ground is found on arrival.
    pub p: [f32; 3],
    /// Degrees, the game's own (0 = north, counter-clockwise).
    pub heading: f32,
}

/// `perks.ini`, read.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Perks {
    pub car: Vec<Vehicle>,
    pub air: Vec<Vehicle>,
    pub place: Vec<Place>,
}

/// A model name or a place id as the list and the server take them.
fn plain(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b"_-.".contains(&b))
}

impl Perks {
    /// Reads the list. A line with `;` first, a line it cannot read and a second entry of the
    /// same id are left out; what follows a `;` on a line is a comment.
    pub fn parse(text: &str) -> Perks {
        let mut perks = Perks::default();
        let mut section = String::new();
        for line in text.lines() {
            let line = line.split(';').next().unwrap_or_default().trim();
            if line.is_empty() {
                continue;
            }
            if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
                section = name.trim().to_ascii_lowercase();
                continue;
            }
            let Some((id, rest)) = line.split_once('=') else { continue };
            let id = id.trim().to_ascii_lowercase();
            let (title, tail) = rest.split_once('|').map_or((rest, ""), |(t, r)| (t, r));
            let (title, tail) = (title.trim().to_string(), tail.trim());
            if !plain(&id) || title.is_empty() {
                continue;
            }
            match section.as_str() {
                "car" | "air" => {
                    if perks.vehicle(&id).is_some() {
                        continue;
                    }
                    let category = tail.to_string();
                    let lower = category.to_lowercase();
                    let kind = if section == "air" {
                        if lower.contains("самол") || lower.contains("plane") { Kind::Plane } else { Kind::Heli }
                    } else if lower.contains("лодк") || lower.contains("boat") {
                        Kind::Boat
                    } else {
                        Kind::Car
                    };
                    let v = Vehicle { model: id, title, category, kind };
                    if section == "car" { perks.car.push(v) } else { perks.air.push(v) }
                }
                "place" => {
                    if perks.place(&id).is_some() {
                        continue;
                    }
                    let n: Vec<f32> = tail.split(',').filter_map(|n| n.trim().parse::<f32>().ok()).collect();
                    if n.len() < 2 || n.iter().any(|n| !n.is_finite()) {
                        continue;
                    }
                    perks.place.push(Place {
                        id,
                        title,
                        p: [n[0], n[1], n.get(2).copied().unwrap_or(0.0)],
                        heading: n.get(3).copied().unwrap_or(0.0),
                    });
                }
                _ => {}
            }
        }
        perks
    }

    pub fn vehicle(&self, model: &str) -> Option<&Vehicle> {
        self.car.iter().chain(&self.air).find(|v| v.model.eq_ignore_ascii_case(model))
    }

    pub fn place(&self, id: &str) -> Option<&Place> {
        self.place.iter().find(|p| p.id.eq_ignore_ascii_case(id))
    }

    /// Whether `arg` is something `item` sells: a model of its own section, a place.
    pub fn sells(&self, item: &str, arg: &str) -> bool {
        match item {
            SPAWN_CAR => self.car.iter().any(|v| v.model.eq_ignore_ascii_case(arg)),
            SPAWN_AIR => self.air.iter().any(|v| v.model.eq_ignore_ascii_case(arg)),
            TELEPORT_PLACE => self.place(arg).is_some(),
            TELEPORT_WAYPOINT => arg.is_empty(),
            _ => false,
        }
    }
}

/// One of the four purchases this module carries out.
pub fn is_perk(item: &str) -> bool {
    matches!(item, SPAWN_CAR | SPAWN_AIR | TELEPORT_PLACE | TELEPORT_WAYPOINT)
}

/// What the fiber is to do for one grant.
#[derive(Debug, Clone, PartialEq)]
pub enum Act {
    /// A vehicle in front of the player, the player at the wheel.
    Spawn { model: String, kind: Kind },
    /// To a place of the list.
    Place { p: [f32; 3], heading: f32 },
    /// To the map's waypoint, wherever it is when the fiber gets to it.
    Waypoint,
}

/// One paid purchase waiting for the fiber.
#[derive(Debug, Clone, PartialEq)]
pub struct Grant {
    pub grant: String,
    pub item: String,
    pub arg: String,
    pub act: Act,
}

/// The newest grant: `pending` while queued or under way, then `done` or `failed` with a reason.
#[derive(Debug, Clone, Default, PartialEq)]
struct Last {
    grant: String,
    item: String,
    arg: String,
    state: &'static str,
    reason: String,
}

impl Last {
    fn new(grant: &str, item: &str, arg: &str, outcome: Option<Result<(), &str>>) -> Last {
        let (state, reason) = match outcome {
            None => ("pending", String::new()),
            Some(Ok(())) => ("done", String::new()),
            Some(Err(why)) => ("failed", why.to_string()),
        };
        Last { grant: grant.to_string(), item: item.to_string(), arg: arg.to_string(), state, reason }
    }
}

#[derive(Default)]
struct State {
    perks: Option<Perks>,
    file: Option<PathBuf>,
    queue: VecDeque<Grant>,
    /// Grants queued or carried out already, newest last.
    seen: VecDeque<String>,
    /// The grant the fiber is carrying out.
    running: Option<String>,
    /// The newest grant and how it stands (`status.ini`'s `grant…` keys).
    last: Option<Last>,
    /// The map's waypoint, as the fiber read it last.
    waypoint: Option<[f32; 3]>,
    /// The player is in the world: alive, not on a loading screen.
    in_world: bool,
    /// `perks=0` in settings.ini: nothing is carried out here, so nothing is sold.
    off: bool,
    /// The version a service's car is made in, by its grant (`set_dress`).
    dress: Vec<(String, Dress)>,
}

/// The version a service's car or boat is made in (the RP server's `ok vehicle_spawn`): `preset`
/// is a preset of the model's kit by its hash (the police's boat), `n` the number of one among the
/// kit's own (the fire engine's, by its station).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Dress {
    pub preset: Option<u32>,
    pub n: Option<u32>,
}

/// A grant's car is to be made in this version (said before [`granted`]).
pub fn set_dress(grant: &str, dress: Dress) {
    if dress == Dress::default() {
        return;
    }
    state(|s| {
        s.dress.retain(|(g, _)| g != grant);
        if s.dress.len() >= QUEUE_MOST {
            s.dress.remove(0);
        }
        s.dress.push((grant.to_string(), dress));
    });
}

/// The fiber: the version a grant's car is made in, once.
pub fn take_dress(grant: &str) -> Option<Dress> {
    state(|s| s.dress.iter().position(|(g, _)| g == grant).map(|i| s.dress.remove(i).1))
}

static STATE: Mutex<State> = Mutex::new(State {
    perks: None,
    file: None,
    queue: VecDeque::new(),
    seen: VecDeque::new(),
    running: None,
    last: None,
    waypoint: None,
    in_world: false,
    off: false,
    dress: Vec::new(),
});

fn state<T>(f: impl FnOnce(&mut State) -> T) -> T {
    let mut guard = STATE.lock().unwrap_or_else(|e| e.into_inner());
    f(&mut guard)
}

/// Reads `dir\perks.ini`, writing the shipped list there first when it is missing. Returns how
/// many entries the list has (car, air, place).
pub fn load(dir: &Path) -> (usize, usize, usize) {
    let file = dir.join("perks.ini");
    if !file.exists() {
        let _ = std::fs::write(&file, DEFAULT);
    }
    let text = std::fs::read_to_string(&file).unwrap_or_else(|_| DEFAULT.to_string());
    let perks = Perks::parse(&text);
    let counts = (perks.car.len(), perks.air.len(), perks.place.len());
    state(|s| {
        s.perks = Some(perks);
        s.file = Some(file);
    });
    counts
}

/// The list as read (the shipped one before [`load`]).
pub fn list() -> Perks {
    state(|s| s.perks.clone()).unwrap_or_else(|| Perks::parse(DEFAULT))
}

/// Whether `item` with `arg` can be bought now: why not, else `Ok`. Asked before `buy` is sent,
/// so a purchase this game cannot carry out is never paid for.
/// * `perks_off`: `perks=0` in this game's settings.ini;
/// * `bad_arg`: not in `perks.ini` (or a model of the other section);
/// * `no_waypoint`: `teleport_waypoint` with no waypoint on the map («Поставьте метку на карте»);
/// * `not_in_world`: dead, or still loading;
/// * `busy`: an earlier purchase is still being carried out.
pub fn check(item: &str, arg: &str) -> Result<(), String> {
    // LinkoArts: on an RP server nothing bought takes a player out of a knockout or the jail.
    if crate::rp::is_down() {
        return Err("downed".to_string());
    }
    if crate::rp::jail_now(std::time::Instant::now()).is_some() {
        return Err("jailed".to_string());
    }
    let perks = list();
    state(|s| {
        if s.off {
            return Err("perks_off".to_string());
        }
        if !perks.sells(item, arg) {
            return Err("bad_arg".to_string());
        }
        if !s.in_world {
            return Err("not_in_world".to_string());
        }
        if item == TELEPORT_WAYPOINT && s.waypoint.is_none() {
            return Err("no_waypoint".to_string());
        }
        if s.running.is_some() || !s.queue.is_empty() {
            return Err("busy".to_string());
        }
        Ok(())
    })
}

/// The grant's id as a string, whatever JSON type the server gave it.
fn grant_id(payload: &Value) -> Option<String> {
    match payload.get("grant")? {
        Value::String(s) if !s.is_empty() => Some(s.chars().take(64).collect()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

/// The server's `ok { op: "buy", item, arg, grant }`: the action is queued for the fiber, once
/// per grant. Returns whether it was queued (a repeat, an item of someone else's, an `ok` with no
/// grant are not).
pub fn granted(payload: &Value) -> bool {
    let item = payload.get("item").and_then(Value::as_str).unwrap_or_default();
    let arg = payload.get("arg").and_then(Value::as_str).unwrap_or_default().trim();
    let Some(grant) = grant_id(payload) else { return false };
    if !is_perk(item) {
        return false;
    }
    let perks = list();
    let act = match item {
        SPAWN_CAR | SPAWN_AIR => {
            // Paid for: a model the server knows and this list does not is still made.
            let kind = perks.vehicle(arg).map_or(if item == SPAWN_AIR { Kind::Heli } else { Kind::Car }, |v| v.kind);
            if !plain(arg) {
                return finish_unqueued(grant, item, arg, "no_model");
            }
            Act::Spawn { model: arg.to_ascii_lowercase(), kind }
        }
        TELEPORT_PLACE => match perks.place(arg) {
            Some(place) => Act::Place { p: place.p, heading: place.heading },
            None => return finish_unqueued(grant, item, arg, "no_place"),
        },
        _ => Act::Waypoint,
    };
    state(|s| {
        if s.seen.contains(&grant) || s.queue.len() >= QUEUE_MOST {
            return false;
        }
        remember(s, &grant);
        s.last = Some(Last::new(&grant, item, arg, None));
        s.queue.push_back(Grant { grant, item: item.to_string(), arg: arg.to_string(), act });
        true
    })
}

fn remember(s: &mut State, grant: &str) {
    s.seen.push_back(grant.to_string());
    while s.seen.len() > REMEMBERED {
        s.seen.pop_front();
    }
}

/// A grant that cannot be carried out at all: said in `grant_state=failed` at once, never queued.
fn finish_unqueued(grant: String, item: &str, arg: &str, why: &str) -> bool {
    state(|s| {
        if s.seen.contains(&grant) {
            return;
        }
        remember(s, &grant);
        s.last = Some(Last::new(&grant, item, arg, Some(Err(why))));
    });
    false
}

/// The fiber: the next grant to carry out, once the player is in the world.
pub fn take() -> Option<Grant> {
    state(|s| {
        if s.running.is_some() || !s.in_world {
            return None;
        }
        let grant = s.queue.pop_front()?;
        s.running = Some(grant.grant.clone());
        Some(grant)
    })
}

/// The fiber: `grant` is carried out, or could not be (`why`).
pub fn finished(grant: &Grant, outcome: Result<(), &str>) {
    state(|s| {
        if s.running.as_deref() == Some(grant.grant.as_str()) {
            s.running = None;
        }
        s.last = Some(Last::new(&grant.grant, &grant.item, &grant.arg, Some(outcome)));
    });
}

/// The fiber: what it reads of the world twice a second.
pub fn set_world(in_world: bool, waypoint: Option<[f32; 3]>) {
    state(|s| {
        s.in_world = in_world;
        s.waypoint = waypoint;
    });
}

/// `perks` of settings.ini: off, nothing can be bought from this game.
pub fn set_enabled(on: bool) {
    state(|s| s.off = !on);
}

/// The map's waypoint as last read.
pub fn waypoint() -> Option<[f32; 3]> {
    state(|s| s.waypoint)
}

fn line(text: &str) -> String {
    text.replace(['\r', '\n'], " ")
}

/// This module's lines of `status.ini`'s `[account]` (agreed with welcome-ingame): the newest
/// grant (`grant`, `grant_item`, `grant_arg`, `grant_state` = pending | done | failed,
/// `grant_reason`), the waypoint, whether a purchase is under way, where the list is.
pub fn status_keys() -> Vec<(&'static str, String)> {
    state(|s| {
        let last = s.last.clone().unwrap_or_default();
        vec![
            ("grant", line(&last.grant)),
            ("grant_item", line(&last.item)),
            ("grant_arg", line(&last.arg)),
            ("grant_state", last.state.to_string()),
            ("grant_reason", line(&last.reason)),
            ("waypoint", if s.waypoint.is_some() { "1" } else { "0" }.to_string()),
            ("perks_busy", if s.running.is_some() || !s.queue.is_empty() { "1" } else { "0" }.to_string()),
            ("perks_file", s.file.as_ref().map(|f| f.display().to_string()).unwrap_or_default()),
        ]
    })
}

#[cfg(test)]
pub(crate) fn reset() {
    state(|s| *s = State::default());
}

/// Tests share the one state: each takes this first.
#[cfg(test)]
pub(crate) static TEST_LOCK: Mutex<()> = Mutex::new(());

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_shipped_list_reads_whole() {
        let perks = Perks::parse(DEFAULT);
        assert!(perks.car.len() > 200, "{} cars", perks.car.len());
        assert!(perks.air.len() > 15);
        assert!(perks.place.len() >= 20);
        assert_eq!(perks.vehicle("banshee").map(|v| (v.title.as_str(), v.kind)), Some(("Banshee", Kind::Car)));
        assert_eq!(perks.vehicle("seashark").map(|v| v.kind), Some(Kind::Boat));
        assert_eq!(perks.vehicle("maverick").map(|v| v.kind), Some(Kind::Heli));
        assert_eq!(perks.vehicle("dodo").map(|v| v.kind), Some(Kind::Plane));
        assert!(perks.vehicle("lazer").is_none(), "an armed model is commented out");
        assert!(perks.vehicle("trailersmoker").is_none());
        assert!(perks.place("jason_house").is_none(), "the spawn is free, not a place sold");
        assert!(DEFAULT.contains("[spawn]") && DEFAULT.contains("jason_house = Дом Джейсона | -2351.5, -5530.0"));
        let airport = perks.place("airport").expect("airport");
        assert_eq!(airport.p[2], 0.0);
        assert!(perks.sells(SPAWN_CAR, "banshee") && !perks.sells(SPAWN_AIR, "banshee"));
        assert!(!perks.sells(SPAWN_CAR, "maverick"), "a helicopter is not sold as a car");
        assert!(perks.sells(TELEPORT_WAYPOINT, "") && !perks.sells(TELEPORT_WAYPOINT, "x"));
        // Every model and place id is one the server and command.ini take.
        for v in perks.car.iter().chain(&perks.air) {
            assert!(plain(&v.model), "{}", v.model);
            assert!(!v.category.is_empty(), "{}", v.model);
        }
    }

    #[test]
    fn lines_it_cannot_read_are_left_out() {
        let perks = Perks::parse(
            "[car] ; x\nbanshee = Banshee | Спортивные\nbanshee = Again | x\nbad id = X | y\nnotitle = | y\n\
             [air]\nmaverick=Maverick|Вертолёты\n[place]\nhome = Дом | 1, 2, 3, 90\nhalf = Где-то | 5\n\
             flat = Поле | 1.5, -2\n[other]\nx = y\n",
        );
        assert_eq!(perks.car.len(), 1);
        assert_eq!(perks.car[0].title, "Banshee");
        assert_eq!(perks.air[0].kind, Kind::Heli);
        assert_eq!(perks.place.len(), 2);
        assert_eq!(perks.place("home").unwrap().p, [1.0, 2.0, 3.0]);
        assert_eq!(perks.place("home").unwrap().heading, 90.0);
        assert_eq!(perks.place("flat").unwrap().p, [1.5, -2.0, 0.0]);
    }

    #[test]
    fn a_purchase_is_checked_before_and_carried_out_once() {
        let _one = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        reset();
        assert_eq!(check(SPAWN_CAR, "banshee"), Err("not_in_world".into()));
        set_world(true, None);
        assert_eq!(check(SPAWN_CAR, "banshee"), Ok(()));
        assert_eq!(check(SPAWN_AIR, "banshee"), Err("bad_arg".into()));
        assert_eq!(check(TELEPORT_PLACE, "nowhere"), Err("bad_arg".into()));
        assert_eq!(check(TELEPORT_WAYPOINT, ""), Err("no_waypoint".into()));
        assert!(status_keys().contains(&("waypoint", "0".to_string())));
        set_world(true, Some([10.0, 20.0, 0.0]));
        assert_eq!(check(TELEPORT_WAYPOINT, ""), Ok(()));
        assert!(status_keys().contains(&("waypoint", "1".to_string())));

        let ok = json!({ "op": "buy", "item": "spawn_car", "arg": "banshee", "mur_tokens": 95, "grant": 41 });
        assert!(granted(&ok));
        assert!(status_keys().contains(&("grant_state", "pending".to_string())));
        assert!(!granted(&ok), "the same grant again does nothing");
        assert_eq!(check(TELEPORT_WAYPOINT, ""), Err("busy".into()));
        assert!(!granted(&json!({ "op": "buy", "item": "character_edit", "grant": 42 })), "not ours");
        assert!(!granted(&json!({ "op": "buy", "item": "spawn_car", "arg": "banshee" })), "no grant");

        let grant = take().expect("queued");
        assert_eq!(grant.grant, "41");
        assert_eq!(grant.act, Act::Spawn { model: "banshee".into(), kind: Kind::Car });
        assert!(take().is_none(), "one at a time");
        finished(&grant, Ok(()));
        let keys = status_keys();
        for want in [("grant", "41"), ("grant_item", "spawn_car"), ("grant_arg", "banshee"), ("grant_state", "done"), ("grant_reason", "")] {
            assert!(keys.contains(&(want.0, want.1.to_string())), "{want:?}");
        }
        assert!(!granted(&ok), "carried out already");

        assert!(granted(&json!({ "item": "teleport_place", "arg": "airport", "grant": "a-7" })));
        let grant = take().unwrap();
        assert!(matches!(grant.act, Act::Place { .. }));
        finished(&grant, Err("no_ground"));
        assert!(status_keys().contains(&("grant_state", "failed".to_string())));
        assert!(status_keys().contains(&("grant_reason", "no_ground".to_string())));

        // A place this list does not have: said at once, nothing to carry out.
        assert!(!granted(&json!({ "item": "teleport_place", "arg": "moon", "grant": 43 })));
        assert!(status_keys().contains(&("grant", "43".to_string())));
        assert!(status_keys().contains(&("grant_reason", "no_place".to_string())));
        // Dead: the grant waits for the player to be back.
        assert!(granted(&json!({ "item": "teleport_waypoint", "arg": "", "grant": 44 })));
        set_world(false, None);
        assert!(take().is_none());
        set_world(true, None);
        assert_eq!(take().map(|g| g.act), Some(Act::Waypoint));
        set_enabled(false);
        assert_eq!(check(SPAWN_CAR, "banshee"), Err("perks_off".into()));
        reset();
    }

    #[test]
    fn a_missing_file_is_written_from_the_shipped_list() {
        let _one = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        reset();
        let dir = std::env::temp_dir().join(format!("perks-test-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let _ = std::fs::remove_file(dir.join("perks.ini"));
        let (car, air, place) = load(&dir);
        assert!(car > 200 && air > 15 && place >= 20);
        assert_eq!(std::fs::read_to_string(dir.join("perks.ini")).unwrap(), DEFAULT);
        std::fs::write(dir.join("perks.ini"), "[car]\nbanshee = Banshee | Спортивные\n").unwrap();
        assert_eq!(load(&dir), (1, 0, 0), "the file on disk wins");
        assert!(status_keys().iter().any(|(k, v)| *k == "perks_file" && v.ends_with("perks.ini")));
        let _ = std::fs::remove_dir_all(&dir);
        reset();
    }

    #[test]
    fn a_services_car_keeps_its_version_until_it_is_made() {
        let _one = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        reset();
        set_dress("garage-a", Dress { preset: Some(0x283E_04D0), n: None });
        set_dress("garage-b", Dress::default());
        set_dress("garage-c", Dress { preset: None, n: Some(3) });
        assert_eq!(take_dress("garage-b"), None, "a car with no version asks for none");
        assert_eq!(take_dress("garage-a"), Some(Dress { preset: Some(0x283E_04D0), n: None }));
        assert_eq!(take_dress("garage-a"), None, "once");
        assert_eq!(take_dress("garage-c"), Some(Dress { preset: None, n: Some(3) }));
        // Never a list without an end.
        for i in 0..50 {
            set_dress(&format!("garage-{i}"), Dress { preset: None, n: Some(i) });
        }
        assert_eq!(state(|s| s.dress.len()), QUEUE_MOST);
        reset();
        assert_eq!(state(|s| s.dress.len()), 0);
    }
}
