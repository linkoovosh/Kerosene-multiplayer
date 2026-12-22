//! LinkoArts: the criminal world of an RP server (the server's `crime` module; the contract is
//! «РП-криминал-договор-15.12.md»).
//!
//! * The pages (`crime`, `gang`, `turfs`, `market`, `heist`, `crimes`, `incident`, `frisk`) come as
//!   parts of `rp_panel` and the places (a till, a dealer, a vault's door) in `places`: both are
//!   shown by `crate::rppanel` and `crate::places` without this module.
//! * F10's orders go through as they are ([`THROUGH`]): `rp_gang_create` → `gang_create`. Where
//!   an order is about a player (`rp_gang_invite`, `rp_frisk`) and names none, it is the one
//!   named in `name`, else the nearest, as `/cuff` has it.
//! * `crime_gear {weapons: [{id, title, weapon: "0x…", ammo}], mask, gloves}`: what of the black
//!   market's this character carries. The fiber gives the weapons that are not on the body
//!   (`game::crime_act`); one that left the list (taken at a search, thrown away) loses its ammo:
//!   this build has no native that takes one weapon away.

use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::Mutex;

/// F10's orders sent through as they are: `rp_<op>` → `<op>`.
pub const THROUGH: [&str; 31] = [
    "rp_crime",
    "rp_crime_places",
    "rp_gang_create",
    "rp_gang_invite",
    "rp_gang_accept",
    "rp_gang_decline",
    "rp_gang_leave",
    "rp_gang_kick",
    "rp_gang_rank",
    "rp_gang_deposit",
    "rp_gang_withdraw",
    "rp_gang_stash_put",
    "rp_gang_stash_take",
    "rp_gang_base_buy",
    "rp_gang_disband",
    "rp_war_declare",
    "rp_heist_talk",
    "rp_heist_release",
    "rp_heist_surrender",
    "rp_alarm_buy",
    "rp_market_buy",
    "rp_market_sell",
    "rp_market_tip",
    "rp_launder",
    "rp_mask",
    "rp_item_drop",
    "rp_brew",
    "rp_crimes",
    "rp_incident",
    "rp_frisk",
    "rp_wanted_clear",
];

/// Keys that are numbers to the server (it takes them as text too).
const NUMBERS: [&str; 3] = ["rank", "amount", "n"];
/// Orders about a player near: without a `uid` it is the one named, else the nearest.
const ABOUT_PLAYER: [&str; 2] = ["rp_gang_invite", "rp_frisk"];

fn good_name(n: &str) -> bool {
    !n.is_empty() && n.len() <= 40 && n.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

/// An F10 (or chat) order of the criminal world: `None` when it is none of [`THROUGH`].
/// `near` is who stands near (uid, name, metres), `tags` the names over heads («Имя №паспорт»).
pub fn request(
    cmd: &str,
    fields: &[(String, String)],
    near: &[(String, String, f32)],
    tags: &HashMap<String, String>,
) -> Option<Result<(&'static str, Value), String>> {
    let op = THROUGH.iter().find(|c| **c == cmd)?.strip_prefix("rp_")?;
    let mut payload = json!({});
    for (k, v) in fields {
        if !good_name(k) || k == "rid" {
            continue;
        }
        let v = v.trim();
        payload[k.as_str()] = if k == "on" {
            json!(matches!(v, "1" | "yes" | "true" | "on"))
        } else if NUMBERS.contains(&k.as_str()) && let Ok(n) = v.parse::<i64>() {
            json!(n)
        } else {
            json!(v)
        };
    }
    if ABOUT_PLAYER.contains(&cmd) && payload.get("uid").and_then(Value::as_str).unwrap_or_default().is_empty() {
        let get = |k: &str| payload.get(k).and_then(Value::as_str).unwrap_or_default().to_string();
        let (name, passport) = (get("name").to_lowercase(), get("passport"));
        let uid = if !passport.is_empty() {
            let mark = format!("№{passport}");
            tags.iter().find(|(_, t)| t.ends_with(&mark)).map(|(u, _)| u.clone()).ok_or("no_player")
        } else if !name.is_empty() {
            near.iter().find(|(_, n, _)| n.to_lowercase().contains(&name)).map(|(u, _, _)| u.clone()).ok_or("too_far")
        } else {
            near.first().map(|(u, _, _)| u.clone()).ok_or("too_far")
        };
        match uid {
            Ok(uid) => {
                payload = json!({ "uid": uid });
            }
            Err(code) => return Some(Err(code.to_string())),
        }
    }
    Some(Ok((op, payload)))
}

/// The server's `ok` of an order: one with `open: "crime_…"` (the dealer's key held: `crime_market`,
/// the gang's stash: `crime_stash`) opens that page of Home / F10, as a place with a menu does.
///
/// So does a house one was given the key to: its E sends `property_buy`, and the server, which sells
/// no house one may enter, answers `open: "property"` with the house's id.
pub fn answered(payload: &Value) -> bool {
    if payload.get("open").and_then(Value::as_str) == Some("property") {
        let Some(id) = payload.get("id").and_then(Value::as_str).filter(|i| good_name(i)) else { return false };
        crate::places::open_at("property", id);
        return true;
    }
    match payload.get("open").and_then(Value::as_str).filter(|p| p.starts_with("crime") && good_name(p)) {
        Some(page) => {
            crate::places::open_page(page);
            true
        }
        None => false,
    }
}

/// A weapon of the black market's.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Item {
    pub weapon: u32,
    pub ammo: i32,
}

#[derive(Default)]
struct State {
    /// The weapons the character has, as the server last said.
    weapons: Vec<Item>,
    /// Those that left the list since the fiber last asked.
    gone: Vec<u32>,
    /// A list came since the fiber last looked: what is missing is given at once.
    fresh: bool,
    mask: bool,
    gloves: bool,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);

fn state<R>(f: impl FnOnce(&mut State) -> R) -> R {
    let mut guard = STATE.lock().unwrap_or_else(|e| e.into_inner());
    f(guard.get_or_insert_with(State::default))
}

pub fn reset() {
    state(|s| *s = State::default());
}

fn weapon_of(v: &Value) -> Option<u32> {
    match v {
        Value::String(s) => u32::from_str_radix(s.trim().trim_start_matches("0x").trim_start_matches("0X"), 16).ok(),
        Value::Number(n) => n.as_u64().and_then(|n| u32::try_from(n).ok()),
        _ => None,
    }
    .filter(|w| *w != 0)
}

/// The server's `crime_gear`: the whole of what the character carries of the black market's.
pub fn gear(payload: &Value) {
    let weapons: Vec<Item> = payload
        .get("weapons")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .take(16)
        .filter_map(|i| {
            let weapon = weapon_of(i.get("weapon")?)?;
            Some(Item { weapon, ammo: i.get("ammo").and_then(Value::as_i64).unwrap_or(0).clamp(0, 9999) as i32 })
        })
        .collect();
    let flag = |k: &str| payload.get(k).and_then(Value::as_bool).unwrap_or(false);
    state(|s| {
        for old in &s.weapons {
            if !weapons.iter().any(|w| w.weapon == old.weapon) && !s.gone.contains(&old.weapon) {
                s.gone.push(old.weapon);
            }
        }
        s.gone.retain(|g| !weapons.iter().any(|w| w.weapon == *g));
        s.weapons = weapons;
        s.fresh = true;
        s.mask = flag("mask");
        s.gloves = flag("gloves");
    });
}

/// The fiber: the weapons to have on the body, and whether the list is new since the last look.
pub fn weapons() -> (Vec<Item>, bool) {
    state(|s| (s.weapons.clone(), std::mem::take(&mut s.fresh)))
}

/// The fiber: the weapons that left the list, once.
pub fn weapons_gone() -> Vec<u32> {
    state(|s| std::mem::take(&mut s.gone))
}

/// `[rp]` of status.ini: what the mod itself knows (the pages' keys come in `rp_panel`).
pub fn status_keys() -> Vec<(&'static str, String)> {
    state(|s| {
        vec![
            ("crime_weapons", s.weapons.len().to_string()),
            ("crime_mask_on", u8::from(s.mask).to_string()),
            ("crime_gloves", u8::from(s.gloves).to_string()),
        ]
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The state is one for the process: the tests that touch it go one at a time.
    static ONE: Mutex<()> = Mutex::new(());

    fn fields(list: &[(&str, &str)]) -> Vec<(String, String)> {
        list.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    #[test]
    fn the_orders_are_named_once_and_go_through_without_the_prefix() {
        let mut names = THROUGH.to_vec();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), THROUGH.len());
        assert!(THROUGH.iter().all(|n| n.starts_with("rp_")));
        // None of them is one `crate::rppanel` sends through already.
        assert!(THROUGH.iter().all(|n| !crate::rppanel::THROUGH.contains(n)));
        let none = HashMap::new();
        let (op, p) = request("rp_gang_create", &fields(&[("name", " Vagos "), ("tag", "VGS"), ("kind", "gang"), ("rid", "x")]), &[], &none)
            .unwrap()
            .unwrap();
        assert_eq!(op, "gang_create");
        assert_eq!(p, json!({ "name": "Vagos", "tag": "VGS", "kind": "gang" }));
        assert!(request("rp_duty", &[], &[], &none).is_none());
        assert!(request("gang_create", &[], &[], &none).is_none());
    }

    #[test]
    fn numbers_go_as_numbers_and_on_as_a_boolean() {
        let none = HashMap::new();
        let (op, p) = request("rp_market_buy", &fields(&[("item", "raw"), ("n", "5")]), &[], &none).unwrap().unwrap();
        assert_eq!((op, p), ("market_buy", json!({ "item": "raw", "n": 5 })));
        let (_, p) = request("rp_gang_rank", &fields(&[("passport", "123456"), ("rank", "4")]), &[], &none).unwrap().unwrap();
        assert_eq!(p, json!({ "passport": "123456", "rank": 4 }));
        let (_, p) = request("rp_launder", &fields(&[("amount", "все")]), &[], &none).unwrap().unwrap();
        assert_eq!(p, json!({ "amount": "все" }));
        let (op, p) = request("rp_mask", &fields(&[("on", "1")]), &[], &none).unwrap().unwrap();
        assert_eq!((op, p), ("mask", json!({ "on": true })));
        let (_, p) = request("rp_mask", &fields(&[("on", "0")]), &[], &none).unwrap().unwrap();
        assert_eq!(p, json!({ "on": false }));
        // A bad key is dropped, not sent.
        let (_, p) = request("rp_incident", &fields(&[("id", "7"), ("Bad Key", "x")]), &[], &none).unwrap().unwrap();
        assert_eq!(p, json!({ "id": "7" }));
    }

    #[test]
    fn an_order_about_a_player_finds_them_near() {
        let near = vec![("u2".to_string(), "Иван Петров".to_string(), 2.0), ("u3".to_string(), "Анна Смирнова".to_string(), 4.0)];
        let tags: HashMap<String, String> = [("u3".to_string(), "Анна Смирнова №654321".to_string())].into();
        let uid = |f: &[(&str, &str)]| request("rp_frisk", &fields(f), &near, &tags).unwrap().map(|(_, p)| p["uid"].as_str().unwrap().to_string());
        assert_eq!(uid(&[]), Ok("u2".into()));
        assert_eq!(uid(&[("name", "смирн")]), Ok("u3".into()));
        assert_eq!(uid(&[("passport", "654321")]), Ok("u3".into()));
        assert_eq!(uid(&[("uid", "u9")]), Ok("u9".into()));
        // The name it was found by is not sent.
        assert_eq!(request("rp_frisk", &fields(&[("name", "петр")]), &near, &tags).unwrap().unwrap().1, json!({ "uid": "u2" }));
        assert_eq!(uid(&[("name", "никто")]), Err("too_far".into()));
        assert_eq!(uid(&[("passport", "111111")]), Err("no_player".into()));
        assert_eq!(request("rp_gang_invite", &[], &[], &tags).unwrap(), Err("too_far".into()));
        // The others are about no player: nobody near is no refusal.
        assert!(request("rp_gang_leave", &[], &[], &tags).unwrap().is_ok());
    }

    #[test]
    fn the_dealers_answer_opens_its_page() {
        let _one = crate::rp::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        crate::places::reset();
        assert!(!answered(&json!({ "op": "market_buy", "rid": "1", "item": "raw" })));
        assert!(!answered(&json!({ "op": "x", "open": "bank" })));
        assert!(!answered(&json!({ "op": "property_buy", "open": "property" })), "no house named");
        assert!(!answered(&json!({ "op": "property_buy", "open": "property", "id": "a\nopen=bank" })));
        assert!(!answered(&json!({ "op": "x", "open": "crime market\nopen=bank" })));
        assert!(crate::places::rp_keys().starts_with("open=\n"));
        assert!(answered(&json!({ "op": "market", "rid": "2", "open": "crime_market" })));
        assert_eq!(crate::places::rp_keys(), "open=crime_market\nopen_seq=1\nopen_id=\n");
        assert!(answered(&json!({ "op": "gang_stash", "open": "crime_stash" })));
        assert_eq!(crate::places::rp_keys(), "open=crime_stash\nopen_seq=2\nopen_id=\n");
        crate::places::reset();
    }

    /// 22.12: E at a house one was given the key to opened nothing.
    #[test]
    fn a_house_one_has_the_key_to_opens_its_page() {
        let _one = crate::rp::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        crate::places::reset();
        assert!(answered(&json!({ "op": "property_buy", "rid": "chat-place-1", "id": "house_d", "owned": false, "key": true, "open": "property" })));
        assert_eq!(crate::places::rp_keys(), "open=property\nopen_seq=1\nopen_id=house_d\n");
        crate::places::reset();
    }

    #[test]
    fn the_gear_is_the_whole_list_and_what_left_it_is_told_once() {
        let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
        reset();
        gear(&json!({ "weapons": [
            { "id": "w_pistol", "title": "Пистолет", "weapon": "0x7F0243FE", "ammo": 60 },
            { "id": "w_knife", "title": "Нож", "weapon": "0x6A3089E9", "ammo": 0 },
            { "id": "bad", "weapon": "zz" },
            { "id": "none" }
        ], "mask": true, "gloves": false }));
        let (list, fresh) = weapons();
        assert_eq!(list, vec![Item { weapon: 0x7F02_43FE, ammo: 60 }, Item { weapon: 0x6A30_89E9, ammo: 0 }]);
        assert!(fresh);
        assert!(!weapons().1);
        assert!(weapons_gone().is_empty());
        assert!(status_keys().contains(&("crime_mask_on", "1".to_string())));
        // The pistol is taken at a search: it is gone once; the knife stays.
        gear(&json!({ "weapons": [{ "id": "w_knife", "weapon": 0x6A30_89E9u32, "ammo": 0 }], "mask": false }));
        assert_eq!(weapons().0, vec![Item { weapon: 0x6A30_89E9, ammo: 0 }]);
        assert_eq!(weapons_gone(), vec![0x7F02_43FE]);
        assert!(weapons_gone().is_empty());
        // Taken and bought again before the fiber looked: not gone.
        gear(&json!({ "weapons": [] }));
        gear(&json!({ "weapons": [{ "weapon": "0x6A3089E9" }] }));
        assert!(weapons_gone().is_empty());
        reset();
        assert_eq!(weapons(), (Vec::new(), false));
    }
}
