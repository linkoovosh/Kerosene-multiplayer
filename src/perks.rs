//! LinkoArts: what the Home menu sells for Mur tokens and what it is in the game
//! (`LinkoArts-Online-план.md`, «Этап 2 (14.12)»).
//!
//! * `perks.ini` is the list: cars, boats and bikes (`spawn_car`), helicopters and planes
//!   (`spawn_air`), places (`teleport_place`). The same file sits in `mods\Multi\` and in the
//!   server's settings; the server lets a `buy` through only with an `arg` from it.
//! * Before `buy`, [`check`] (beside `shop::check_buy`, which checks the waypoint) says whether the
//!   purchase can be carried out here: the model or the place is in the list, nothing else is
//!   under way, `perks=1`. A purchase that cannot be carried out is never paid for.
//! * The server's `ok { op: "buy", item, arg, grant }` is taken once per grant by `crate::shop`
//!   and handed to the fiber through `Shared::take_grants`; [`act_of`] says what the grant is to
//!   do, `game::perks_act` does it and answers with `Shared::grant_done` (`status.ini`'s `grant…`).
//!
//! This half has no natives: the list, what a purchase does, and two flags the fiber sets.

use std::path::Path;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

pub const SPAWN_CAR: &str = crate::shop::SPAWN_CAR;
pub const SPAWN_AIR: &str = crate::shop::SPAWN_AIR;
pub const TELEPORT_PLACE: &str = crate::shop::TELEPORT_PLACE;
pub const TELEPORT_WAYPOINT: &str = crate::shop::TELEPORT_WAYPOINT;

/// The list the mod ships with: written to `mods\Multi\perks.ini` when the file is missing.
pub const DEFAULT: &str = include_str!("../perks.ini");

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

/// What a paid `item` with `arg` does, or why it cannot be done (`no_model`, `no_place`,
/// `failed` for an item that is none of the four).
pub fn act_of(item: &str, arg: &str) -> Result<Act, &'static str> {
    let perks = list();
    let arg = arg.trim();
    match item {
        SPAWN_CAR | SPAWN_AIR => {
            if !plain(arg) {
                return Err("no_model");
            }
            // Paid for: a model the server knows and this list does not is still made.
            let kind = perks.vehicle(arg).map_or(if item == SPAWN_AIR { Kind::Heli } else { Kind::Car }, |v| v.kind);
            Ok(Act::Spawn { model: arg.to_ascii_lowercase(), kind })
        }
        TELEPORT_PLACE => perks.place(arg).map(|p| Act::Place { p: p.p, heading: p.heading }).ok_or("no_place"),
        TELEPORT_WAYPOINT => Ok(Act::Waypoint),
        _ => Err("failed"),
    }
}

static LIST: Mutex<Option<Perks>> = Mutex::new(None);
/// `perks=0` in settings.ini: nothing is carried out here, so nothing is sold.
static OFF: AtomicBool = AtomicBool::new(false);
/// A purchase is waiting for the fiber or under way.
static BUSY: AtomicBool = AtomicBool::new(false);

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
    if let Ok(mut list) = LIST.lock() {
        *list = Some(perks);
    }
    counts
}

/// The list as read (the shipped one before [`load`]).
pub fn list() -> Perks {
    LIST.lock().ok().and_then(|l| l.clone()).unwrap_or_else(|| Perks::parse(DEFAULT))
}

/// The fiber: `perks` of settings.ini.
pub fn set_enabled(on: bool) {
    OFF.store(!on, Ordering::Relaxed);
}

/// The fiber: a purchase is waiting or under way.
pub fn set_busy(busy: bool) {
    BUSY.store(busy, Ordering::Relaxed);
}

/// Whether `item` with `arg` can be bought from this game now, as far as this list goes (the
/// waypoint is `shop::check_buy`'s): `perks_off`, `bad_arg` (not in `perks.ini`, or a model of
/// the other section), `busy` (an earlier purchase is still being carried out).
pub fn check(item: &str, arg: &str) -> Result<(), String> {
    if OFF.load(Ordering::Relaxed) {
        return Err("perks_off".into());
    }
    if !list().sells(item, arg.trim()) {
        return Err("bad_arg".into());
    }
    if BUSY.load(Ordering::Relaxed) {
        return Err("busy".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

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
        assert_eq!(perks.place("airport").expect("airport").p[2], 0.0);
        assert!(perks.sells(SPAWN_CAR, "banshee") && !perks.sells(SPAWN_AIR, "banshee"));
        assert!(!perks.sells(SPAWN_CAR, "maverick"), "a helicopter is not sold as a car");
        assert!(perks.sells(TELEPORT_WAYPOINT, "") && !perks.sells(TELEPORT_WAYPOINT, "x"));
        // Every model and place id is one the server and command.ini take.
        for v in perks.car.iter().chain(&perks.air) {
            assert!(plain(&v.model) && crate::shop::good_arg(&v.model), "{}", v.model);
            assert!(!v.category.is_empty(), "{}", v.model);
        }
        for p in &perks.place {
            assert!(crate::shop::good_arg(&p.id), "{}", p.id);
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
    fn a_purchase_is_checked_and_turned_into_what_it_does() {
        assert_eq!(check(SPAWN_CAR, "banshee"), Ok(()));
        assert_eq!(check(SPAWN_AIR, "banshee"), Err("bad_arg".into()));
        assert_eq!(check(TELEPORT_PLACE, "nowhere"), Err("bad_arg".into()));
        assert_eq!(check(TELEPORT_WAYPOINT, ""), Ok(()));
        assert_eq!(act_of(SPAWN_CAR, "Banshee"), Ok(Act::Spawn { model: "banshee".into(), kind: Kind::Car }));
        assert_eq!(act_of(SPAWN_AIR, "dodo"), Ok(Act::Spawn { model: "dodo".into(), kind: Kind::Plane }));
        assert_eq!(act_of(SPAWN_AIR, "unlisted"), Ok(Act::Spawn { model: "unlisted".into(), kind: Kind::Heli }));
        assert_eq!(act_of(SPAWN_CAR, "a b"), Err("no_model"));
        assert!(matches!(act_of(TELEPORT_PLACE, "airport"), Ok(Act::Place { .. })));
        assert_eq!(act_of(TELEPORT_PLACE, "moon"), Err("no_place"));
        assert_eq!(act_of(TELEPORT_WAYPOINT, ""), Ok(Act::Waypoint));
        assert_eq!(act_of("character_edit", ""), Err("failed"));
    }

    #[test]
    fn a_missing_file_is_written_from_the_shipped_list() {
        let dir = std::env::temp_dir().join(format!("perks-test-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let _ = std::fs::remove_file(dir.join("perks.ini"));
        let (car, air, place) = load(&dir);
        assert!(car > 200 && air > 15 && place >= 20);
        assert_eq!(std::fs::read_to_string(dir.join("perks.ini")).unwrap(), DEFAULT);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
