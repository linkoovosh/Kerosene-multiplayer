//! LinkoArts: the game's own story kept off on an RP server (the owner, 19.12: «вырезать все
//! активные сюжетные триггеры… полностью удалить дом Джейсона и Люсии»). The base save is the game
//! finished to 100 % (the story cannot be cut out of the game, so it is played to its end), and
//! what is left of it is kept quiet here.
//!
//! The server says `welcome.story`: `"off"` or `"on"`; without the field it is off on an RP server
//! (`mode: "rp"`) and on elsewhere. While it is off:
//! - at the heroes' house ([`HOUSES`]) the game's "do it" keys are kept from it (the fiber,
//!   `game::story_off`): its wardrobe, bed and fridge are not for an RP character;
//! - the swap between the two heroes is refused (`crate::lead::order`: `story_off`).
//!
//! The script threads of the heroes' house ([`HOUSE`]) are NOT ended for players: tried in the game
//! on 19.12 with the 100 % save, `TERMINATE_THREAD` on them crashed the game 47 s later (the game's
//! own abort with `DF844FC3` starting again), and a thread asked to exit (`_REQUEST_THREAD_EXIT`) is
//! started again at once. Ending them stays a research order (`story_debug`'s `storyoff 1`).
//!
//! No natives here: what the net thread and the game's fiber share. `status.ini` `[account]`:
//! `story=on|off`.

use serde_json::Value;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

static OFF: AtomicBool = AtomicBool::new(false);
static ENDED: AtomicU32 = AtomicU32::new(0);
/// Research only: the house's threads ended (crashes the game, see above).
static END_THREADS: AtomicBool = AtomicBool::new(false);

/// The script name hashes (`_GET_HASH_OF_THREAD`) of the heroes' house, seen in the game with the
/// 100 % save on 19.12 at (-2352, -5530) and gone away from it. `6853100B` runs there too but is
/// the game's own everywhere (seen on 15.12 «всегда»), so it is left.
pub const HOUSE: [u32; 3] = [0xDF84_4FC3, 0x77ED_AB43, 0x44B0_B194];

/// The heroes' houses: x, y, z and the reach (m) within which the game's own actions are kept off.
/// The one of the 100 % save: the burnt house, its wardrobe, bed and fridge still on the map.
pub const HOUSES: [([f32; 3], f32); 1] = [([-2352.0, -5530.0, 7.0], 30.0)];

/// Whether `p` is at one of the heroes' houses (any floor of it).
pub fn at_house(p: [f32; 3]) -> bool {
    HOUSES.iter().any(|(h, r)| (p[0] - h[0]).hypot(p[1] - h[1]) <= *r && (p[2] - h[2]).abs() <= 25.0)
}

/// Where one standing at a heroes' house is put: 4 m outside its reach, the way they came from
/// (east of it for one at its very middle). `None`: not at a house.
pub fn out_of_house(p: [f32; 3]) -> Option<[f32; 2]> {
    let (h, r) = HOUSES.iter().find(|(h, r)| (p[0] - h[0]).hypot(p[1] - h[1]) <= *r && (p[2] - h[2]).abs() <= 25.0)?;
    let (dx, dy) = (p[0] - h[0], p[1] - h[1]);
    let d = dx.hypot(dy);
    let (ux, uy) = if d < 0.5 { (1.0, 0.0) } else { (dx / d, dy / d) };
    Some([h[0] + ux * (r + 4.0), h[1] + uy * (r + 4.0)])
}

/// The RP way in (the server's spawn, door 4 of the airport's arrivals) and the reach around it
/// within which the save's own vehicles are taken away (`story_off`).
pub const WAY_IN: [f32; 3] = [-2240.8, -652.4, 3.2];
pub const WAY_IN_REACH: f32 = 15.0;

/// The save's own vehicles taken from the way in, by model key (found in the game).
/// The population type of the heroes' own vehicle the save brings along (19.12: by door 4 it was the Sanchez in one start,
/// an SUV in the next, both 8; the street's traffic and parked cars are 1-6).
pub const HEROES_OWN: u32 = 8;

pub const LEFTOVERS: [u64; 1] = [
    // `sanchez`: the heroes' motorbike, parked by door 4 in every start from the 100 % save (19.12, population 8).
    0x10D3_23D5_55AC_74DB,
];

/// The game's controls kept from it at a house while the story is off (GTA's names, hashed as
/// `places_act` does): what its prompts there are answered with.
pub const HOUSE_CONTROLS: [&str; 4] = ["INPUT_CONTEXT", "INPUT_CONTEXT_SECONDARY", "INPUT_TALK", "INPUT_PICKUP"];

/// How far from the player the heroes' own vehicles are taken out of sight, m (22.12: anywhere,
/// not only at the way in).
pub const HEROES_CAR_REACH: f32 = 60.0;

/// The game's own phone (the heroes' contacts, their calls and their cars) kept from the player
/// while the story is off: the RP phone is F10's.
pub const PHONE_CONTROL: &str = "INPUT_PHONE";

/// The decorator the game sets on a car registered to the heroes (found by Real Garages VI, MIT).
pub const REGISTERED: u32 = 0x05C8_8851;

/// A vehicle near the player, as `game::story_off` sees it.
#[derive(Debug, Clone, Copy, Default)]
pub struct Car {
    /// Drawn by the multiplayer (others' cars, the garages', the street's).
    pub ours: bool,
    pub empty: bool,
    /// This player has sat in it: theirs now, whatever the game takes it for.
    pub used: bool,
    pub population: u32,
    /// The game's own mark of a car registered to the heroes ([`REGISTERED`]).
    pub registered: bool,
    pub model: u64,
    pub from_player: f32,
    pub from_way_in: f32,
}

/// Whether the heroes' cars are hidden wherever they stand. Off (23.12): what this mod makes has
/// their population type, 8, and the courier's own van was hidden and locked. A car too many in the
/// street is better than a player's lost. The motorbike by the airport's door is let be too: a player's
/// own of that model, made there, could not be told from it before they sat on it.
pub const HEROES_CARS_HIDDEN: bool = false;

/// Whether it is the save's own, to be out of sight.
pub fn heroes_car(c: &Car) -> bool {
    let near = c.from_player <= HEROES_CAR_REACH || c.from_way_in <= WAY_IN_REACH;
    let theirs = c.registered || c.population == HEROES_OWN || (c.from_way_in <= WAY_IN_REACH && LEFTOVERS.contains(&c.model));
    HEROES_CARS_HIDDEN && near && theirs && c.empty && !c.ours && !c.used
}

static AT_HOUSE: AtomicBool = AtomicBool::new(false);

/// The fiber says whether the player is at a house with the story off (`status.ini`).
pub fn seen_at_house(at: bool) {
    AT_HOUSE.store(at, Ordering::Relaxed);
}

/// Whether a thread of this script is ended while the story is off.
pub fn doomed(hash: u32) -> bool {
    HOUSE.contains(&hash)
}

/// What a greeting says of the story: off or not.
pub fn off_in(payload: Option<&Value>) -> bool {
    let Some(w) = payload else { return false };
    match w.get("story").and_then(Value::as_str).map(str::trim) {
        Some(s) if s.eq_ignore_ascii_case("off") => true,
        Some(s) if s.eq_ignore_ascii_case("on") => false,
        _ => w.get("mode").and_then(Value::as_str) == Some("rp"),
    }
}

/// The server's greeting (none: left, or no greeting).
pub fn welcome(payload: Option<&Value>) {
    OFF.store(off_in(payload), Ordering::Relaxed);
    AT_HOUSE.store(false, Ordering::Relaxed);
    END_THREADS.store(false, Ordering::Relaxed);
    ENDED.store(0, Ordering::Relaxed);
}

/// Out of the server by the player's own choice: the game is its own again (its phone, its cars).
/// A research order's stays.
pub fn left() {
    if !END_THREADS.load(Ordering::Relaxed) {
        OFF.store(false, Ordering::Relaxed);
        AT_HOUSE.store(false, Ordering::Relaxed);
    }
}

/// Research only (`story_debug`'s `storyoff`): off or on with no server.
pub fn force(off: bool) {
    OFF.store(off, Ordering::Relaxed);
    END_THREADS.store(off, Ordering::Relaxed);
}

/// Whether the fiber ends the house's threads: never by a server's word.
pub fn ends_threads() -> bool {
    is_off() && END_THREADS.load(Ordering::Relaxed)
}

pub fn is_off() -> bool {
    OFF.load(Ordering::Relaxed)
}

/// The fiber ended a thread of the house.
pub fn ended() {
    ENDED.fetch_add(1, Ordering::Relaxed);
}

pub fn status_keys() -> Vec<(&'static str, String)> {
    vec![
        ("story", if is_off() { "off" } else { "on" }.to_string()),
        ("story_ended", ENDED.load(Ordering::Relaxed).to_string()),
        // 1: at the heroes' house, its actions kept off (F10 may say «Дом заброшен»).
        ("story_house", u8::from(is_off() && AT_HOUSE.load(Ordering::Relaxed)).to_string()),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_story_is_off_when_said_or_on_an_rp_server_that_says_nothing() {
        assert!(off_in(Some(&json!({ "story": "off" }))));
        assert!(off_in(Some(&json!({ "mode": "rp" }))));
        assert!(off_in(Some(&json!({ "mode": "rp", "story": " OFF " }))));
        assert!(!off_in(Some(&json!({ "mode": "rp", "story": "on" }))));
        assert!(!off_in(Some(&json!({ "server": "S" }))));
        assert!(!off_in(None));
    }

    #[test]
    fn the_heroes_cars_are_taken_wherever_they_stand_and_nobody_elses() {
        let hero = Car { empty: true, population: HEROES_OWN, from_player: 20.0, from_way_in: 4000.0, ..Car::default() };
        assert_eq!(heroes_car(&hero), HEROES_CARS_HIDDEN);
        assert_eq!(heroes_car(&Car { from_player: 90.0, from_way_in: 5.0, ..hero }), HEROES_CARS_HIDDEN, "by the airport's door");
        assert!(!heroes_car(&Car { from_player: 90.0, ..hero }), "not looked at yet");
        for population in 0..=7 {
            assert!(!heroes_car(&Car { population, ..hero }), "the street's, or the server's: {population}");
        }
        assert_eq!(heroes_car(&Car { population: 7, registered: true, ..hero }), HEROES_CARS_HIDDEN, "called up by phone, or out of a garage");
        assert!(!heroes_car(&Car { ours: true, ..hero }));
        assert!(!heroes_car(&Car { empty: false, ..hero }));
        assert!(!heroes_car(&Car { used: true, ..hero }), "one the player drives and stepped out of");
        let bike = Car { model: LEFTOVERS[0], population: 6, ..hero };
        assert!(!heroes_car(&bike), "the same model of the street's");
        assert_eq!(heroes_car(&Car { from_way_in: 3.0, ..bike }), HEROES_CARS_HIDDEN);
    }

    /// 23.12: the courier's van, population 8 as all this mod makes, was hidden and locked in 3 s.
    #[test]
    fn a_work_vehicle_is_left_alone_whatever_its_population() {
        for population in [0, 5, 7, 8, 9, 15] {
            assert!(!heroes_car(&Car { empty: true, population, from_player: 4.0, from_way_in: 4000.0, ..Car::default() }), "{population}");
            let bike = Car { empty: true, population, model: LEFTOVERS[0], from_player: 4.0, from_way_in: 3.0, ..Car::default() };
            assert!(!heroes_car(&bike), "a player's motorbike by the airport's door: {population}");
        }
    }

    #[test]
    fn the_house_is_the_burnt_one_and_not_the_street_or_the_airport() {
        assert!(at_house([-2352.0, -5530.0, 7.3]) && at_house([-2340.0, -5545.0, 4.0]));
        assert!(!at_house([-2269.0, -5700.0, 5.0]), "where the 100 % save starts");
        assert!(!at_house([-2240.8, -652.4, 3.2]), "the airport's way out");
        assert!(!at_house([-2352.0, -5530.0, 80.0]), "a helicopter over it");
    }

    #[test]
    fn only_the_houses_threads_are_ended() {
        assert!(doomed(0xDF84_4FC3) && doomed(0x77ED_AB43) && doomed(0x44B0_B194));
        // The game's own, everywhere and by the clock.
        assert!(!doomed(0x5B5E_EFFE) && !doomed(0x6853_100B) && !doomed(0x71BD_9CF7));
    }

    #[test]
    fn the_swap_between_the_heroes_is_refused_while_it_is_off() {
        // The swap's own tests and net's greetings read and set this: the same locks, the same order.
        let _perks = crate::perks::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _rp = crate::rp::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _lead = crate::lead::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        welcome(Some(&json!({ "mode": "rp" })));
        assert_eq!(crate::lead::order("7"), Err("story_off".to_string()));
        // Out by the player's own choice: the game's own again. A line lost is not that: it stays off.
        left();
        assert!(!is_off() && crate::lead::order("9") != Err("story_off".to_string()));
        welcome(None);
        assert_ne!(crate::lead::order("8"), Err("story_off".to_string()));
        crate::lead::reset();
    }

    #[test]
    fn leaving_turns_it_on_again_and_the_count_starts_over() {
        // The swap's own tests and net's greetings read and set this: the same locks, the same order.
        let _perks = crate::perks::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _rp = crate::rp::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _lead = crate::lead::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        welcome(Some(&json!({ "mode": "rp" })));
        ended();
        assert!(is_off() && !ends_threads(), "a server never has the threads ended");
        seen_at_house(true);
        let keys = |a: &str, b: &str, c: &str| {
            vec![("story", a.to_string()), ("story_ended", b.to_string()), ("story_house", c.to_string())]
        };
        assert_eq!(status_keys(), keys("off", "1", "1"));
        welcome(None);
        assert_eq!(status_keys(), keys("on", "0", "0"));
    }
}

#[cfg(test)]
mod house_tests {
    #[test]
    fn one_in_the_heroes_house_is_put_outside_it() {
        let (h, r) = super::HOUSES[0];
        assert_eq!(super::out_of_house([h[0] + r + 1.0, h[1], h[2]]), None);
        let out = super::out_of_house([h[0], h[1] - 10.0, h[2]]).unwrap();
        assert!((out[0] - h[0]).abs() < 0.01 && (out[1] - (h[1] - r - 4.0)).abs() < 0.01);
        assert!(super::out_of_house([h[0], h[1], h[2]]).is_some());
        assert!(!super::at_house([out[0], out[1], h[2]]));
    }
}
