//! LinkoArts: the police's tools on an RP server (the coordinator, 15.12; the contract
//! «РП-полиция-инструменты-договор-15.12.md»): the tablet's orders, the kit, the radio, and the
//! light bar and the spotlight of a service car.
//!
//! * F10's orders of the tablet go through as they are ([`THROUGH`]): `rp_plate_check` →
//!   `plate_check {rid, plate}`; `id` and `limit` as numbers, `on` as a boolean. What the server
//!   answers is `rp_panel`'s parts (`police`, `plate`, `person`, `anpr`, `raid`, `bodycam`,
//!   `perimeter`), written by `crate::rppanel` without this module knowing them.
//! * `kit {faction, rank, items: [{id, name, weapon: "0x…", ammo}]}`: the weapons of the kit are
//!   given by the fiber ([`kit_to_give`]); an empty list: the kit was handed back.
//! * `radio {ch, line, from: {uid, name}}`: a line of the chat; `/r text`, `/d text` send
//!   `radio {rid, ch: f|d, text}`.
//! * At the wheel on duty (`crate::rpcity::service_on_duty`): `siren_key` turns the light bar on
//!   without the siren, then with it, then off ([`Lights`]); `spot_key` the spotlight, which lights
//!   what the camera looks at. Both go out in the car's packet (`Ride.lb`, `Ride.sl`); the server
//!   passes them on only from a service on duty. `tablet_key` opens F10's «Планшет» (`open=police`).
//! * `colleagues {list: [{uid, name, p, lit}]}`: the others on duty, for the map ([`colleagues`]).
//! * `[rp]`'s `siren` (0, 1 with the siren, 2 the lights alone), `spot`, `kit_items`.
//!
//! The fiber draws and reads the keys (`game::police_act`); no game calls here.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

/// F10's orders of the tablet, the warrant and the gear: `rp_<op>` → `<op> {rid, …}`.
pub const THROUGH: [&str; 19] = [
    "rp_plate_check",
    "rp_passport_check",
    "rp_vehicle_stolen",
    "rp_plate_stolen",
    "rp_bolo_add",
    "rp_bolo_remove",
    "rp_police_call_take",
    "rp_police_call_close",
    "rp_anpr",
    "rp_warrant_issue",
    "rp_warrant_revoke",
    "rp_warrant_serve",
    "rp_raid_search",
    "rp_raid_end",
    "rp_kit_take",
    "rp_kit_return",
    "rp_radio",
    "rp_bodycam",
    "rp_bodycam_log",
];

/// Keys that are numbers to the server.
const NUMBERS: [&str; 2] = ["id", "limit"];

/// How far from its car a spotlight's point may be (a packet's farther one is not drawn).
pub const SPOT_REACH: f32 = 150.0;

fn good_name(n: &str) -> bool {
    !n.is_empty() && n.len() <= 40 && n.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

/// An F10 order of the police's tools: `None` when it is none of [`THROUGH`].
pub fn request(cmd: &str, fields: &[(String, String)]) -> Option<(&'static str, Value)> {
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
    Some((op, payload))
}

/// A weapon of the kit.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Item {
    pub weapon: u32,
    pub ammo: i32,
}

/// The light bar: 0 off, 1 on with the siren, 2 the lights alone (the packet's `lb`).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Lights {
    pub bar: u8,
    pub spot: bool,
}

#[derive(Default)]
struct State {
    /// How many things the kit has (a radio and a camera too), and its weapons for the fiber.
    items: usize,
    give: Option<Vec<Item>>,
    lights: Lights,
    /// The car the lights are on: another car, or none, and they are off.
    car: Option<u64>,
    /// The keys as they were at the last pass (siren, spot, tablet).
    keys: [bool; 3],
    /// The spotlight's point this pass.
    spot_at: Option<[f32; 3]>,
    /// The others on duty (`colleagues`): where each was, is by the server's word, and when it came.
    colleagues: Vec<(Colleague, [f32; 2], Instant)>,
}

/// One of the police on duty, for the map.
#[derive(Clone, Debug, PartialEq)]
pub struct Colleague {
    pub uid: String,
    pub at: [f32; 2],
    /// Their car's light bar or siren is on.
    pub lit: bool,
}

/// The server says where they are this often, when it changed.
const COLLEAGUES_EVERY: Duration = Duration::from_secs(2);
/// Farther than this between two words is a jump, metres.
const COLLEAGUE_JUMP: f32 = 200.0;

static STATE: Mutex<Option<State>> = Mutex::new(None);

fn state<R>(f: impl FnOnce(&mut State) -> R) -> R {
    let mut guard = STATE.lock().unwrap_or_else(|e| e.into_inner());
    f(guard.get_or_insert_with(State::default))
}

/// The server turned the game's own bar and siren off for all (`rp-server.toml`'s `[parts] siren = false`,
/// `welcome.rp.parts_off`). Not a part of [`State`]: a service's end forgets that, not this.
static SIREN_OFF: AtomicBool = AtomicBool::new(false);

/// The server's greeting (`rp`: none off an RP server, where nothing is turned off).
pub fn welcome(rp: Option<&Value>) {
    let off = rp.and_then(|r| r.get("parts_off")).and_then(Value::as_array).is_some_and(|l| l.iter().any(|p| p == "siren"));
    SIREN_OFF.store(off, Ordering::Relaxed);
}

/// Whether the game's own light bar and siren are used: `game_siren` of settings.ini, unless the server
/// turned them off; else the mod's lamps.
pub fn game_siren(cfg: &crate::config::Config) -> bool {
    cfg.game_siren && !SIREN_OFF.load(Ordering::Relaxed)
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

/// The server's `kit`: what the player now holds of the service's.
pub fn kit(payload: &Value) {
    let list = payload.get("items").and_then(Value::as_array).cloned().unwrap_or_default();
    let weapons: Vec<Item> = list
        .iter()
        .take(16)
        .filter_map(|i| {
            let weapon = weapon_of(i.get("weapon")?)?;
            Some(Item { weapon, ammo: i.get("ammo").and_then(Value::as_i64).unwrap_or(0).clamp(0, 9999) as i32 })
        })
        .collect();
    state(|s| {
        s.items = list.len().min(16);
        s.give = Some(weapons);
    });
}

/// The server's `colleagues {list: [{uid, name, p, lit}]}`: the whole list each time.
pub fn heard_colleagues(payload: &Value, now: Instant) {
    let list = payload.get("list").and_then(Value::as_array).cloned().unwrap_or_default();
    state(|s| {
        let new = list
            .iter()
            .take(256)
            .filter_map(|c| {
                let uid = c.get("uid")?.as_str()?.to_string();
                let n = |i: usize| c.get("p")?.get(i)?.as_f64().map(|v| v as f32).filter(|v| v.is_finite());
                let at = [n(0)?, n(1)?];
                // From where the mark is now to where they are.
                let from = s.colleagues.iter().find(|o| o.0.uid == uid).map(|o| glide(o, now));
                let from = from.filter(|f| (f[0] - at[0]).hypot(f[1] - at[1]) <= COLLEAGUE_JUMP).unwrap_or(at);
                let lit = c.get("lit").and_then(Value::as_bool).unwrap_or(false);
                Some((Colleague { uid, at, lit }, from, now))
            })
            .collect();
        s.colleagues = new;
    });
}

fn glide((to, from, since): &(Colleague, [f32; 2], Instant), now: Instant) -> [f32; 2] {
    let k = (now.saturating_duration_since(*since).as_secs_f32() / COLLEAGUES_EVERY.as_secs_f32()).min(1.0);
    [from[0] + (to.at[0] - from[0]) * k, from[1] + (to.at[1] - from[1]) * k]
}

/// The fiber: the colleagues on duty, each where its mark is to be now.
pub fn colleagues(now: Instant) -> Vec<Colleague> {
    state(|s| s.colleagues.iter().map(|c| Colleague { at: glide(c, now), ..c.0.clone() }).collect())
}

/// The fiber: the weapons of a kit just taken, once.
pub fn kit_to_give() -> Option<Vec<Item>> {
    state(|s| s.give.take())
}

/// The server's `radio`: the line as the chat shows it.
pub fn radio(payload: &Value) -> Option<Value> {
    let line = payload.get("line").and_then(Value::as_str).unwrap_or_default().trim();
    if line.is_empty() {
        return None;
    }
    let from = payload.get("from");
    let get = |k: &str| from.and_then(|f| f.get(k)).and_then(Value::as_str).unwrap_or_default();
    // The chat's own line («имя: текст»): who spoke with the rank, the text marked as the radio's.
    let said = payload.get("text").and_then(Value::as_str).unwrap_or_default().trim();
    let tag = if payload.get("ch").and_then(Value::as_str) == Some("d") { "[Рация, департамент]" } else { "[Рация]" };
    let name = format!("{} {}", get("rank_title"), get("name"));
    let text = if said.is_empty() || get("name").is_empty() { line.to_string() } else { format!("{tag} {said}") };
    Some(json!({
        "ch": "all", "from": get("uid"), "name": name.trim(),
        "text": text, "line": line, "at": payload.get("at").cloned().unwrap_or(Value::Null),
    }))
}

/// `/r text` (the service's channel) and `/d text` (the department's): the order's fields.
pub fn radio_fields(ch: &str, text: &str) -> Result<Vec<(String, String)>, &'static str> {
    let text = text.trim();
    if text.is_empty() {
        return Err("empty");
    }
    Ok(vec![("ch".to_string(), ch.to_string()), ("text".to_string(), text.to_string())])
}

/// The fiber, once a pass: `car` is the car this player drives on duty (none: on foot, a
/// passenger, off duty), the keys are down or not. Says what is on now and whether the tablet
/// was asked for.
pub fn tick(car: Option<u64>, siren_key: bool, spot_key: bool, tablet_key: bool) -> (Lights, bool) {
    state(|s| {
        let was = std::mem::replace(&mut s.keys, [siren_key, spot_key, tablet_key]);
        if car != s.car {
            s.car = car;
            s.lights = Lights::default();
            s.spot_at = None;
        }
        if car.is_some() {
            if siren_key && !was[0] {
                s.lights.bar = next_step(s.lights.bar);
            }
            if spot_key && !was[1] {
                s.lights.spot = !s.lights.spot;
            }
        }
        if !s.lights.spot {
            s.spot_at = None;
        }
        (s.lights, tablet_key && !was[2])
    })
}

/// The bar's next step: the lights alone, with the siren, off.
fn next_step(bar: u8) -> u8 {
    match bar {
        0 => 2,
        2 => 1,
        _ => 0,
    }
}

/// The fiber: where the spotlight's light falls this pass.
pub fn spot_at(at: Option<[f32; 3]>) {
    state(|s| s.spot_at = if s.lights.spot { at } else { None });
}

/// What the car's packet carries: `lb`, `sl`.
pub fn outgoing(car: u64) -> (u8, Option<[f32; 3]>) {
    state(|s| if s.car == Some(car) { (s.lights.bar, s.spot_at) } else { (0, None) })
}

/// Whether a packet's spotlight point is one to draw: finite and within [`SPOT_REACH`] of its car.
pub fn spot_ok(car: [f32; 3], at: [f32; 3]) -> bool {
    at.iter().all(|v| v.is_finite()) && (0..3).map(|i| (at[i] - car[i]).powi(2)).sum::<f32>() <= SPOT_REACH * SPOT_REACH
}

/// Which of the bar's lamps is lit `ms` into its cycle: red, blue, or neither (two flashes each).
pub fn flash(ms: u128) -> Option<bool> {
    match (ms / 90) % 8 {
        0 | 2 => Some(true),
        4 | 6 => Some(false),
        _ => None,
    }
}

/// `[rp]`'s keys.
pub fn status_keys() -> Vec<(&'static str, String)> {
    state(|s| {
        vec![("siren", s.lights.bar.to_string()), ("spot", u8::from(s.lights.spot).to_string()), ("kit_items", s.items.to_string())]
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn f(p: &[(&str, &str)]) -> Vec<(String, String)> {
        p.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    #[test]
    fn a_server_that_turned_the_siren_off_has_the_mods_lamps_and_the_next_one_not() {
        let _one = crate::rp::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let (on, off) = (crate::config::Config::default(), crate::config::Config { game_siren: false, ..Default::default() });
        let greeted = |rp: Value| crate::rp::welcome(Some(&json!({ "mode": "rp", "rp": rp })));
        greeted(json!({ "parts_off": ["voice", "siren"] }));
        assert!(!game_siren(&on) && !game_siren(&off));
        // An officer's shift over: still off.
        reset();
        assert!(!game_siren(&on));
        // Other parts off, a server that says nothing of them, no server: by settings.ini.
        greeted(json!({ "parts_off": ["voice"] }));
        assert!(game_siren(&on) && !game_siren(&off));
        for next in [Some(json!({ "mode": "rp", "rp": {} })), Some(json!({ "mode": "free" })), None] {
            greeted(json!({ "parts_off": ["siren"] }));
            crate::rp::welcome(next.as_ref());
            assert!(game_siren(&on), "{next:?}");
        }
    }

    #[test]
    fn the_tablets_orders_go_through_with_their_numbers() {
        assert_eq!(request("rp_plate_check", &f(&[("plate", " LE00007 ")])), Some(("plate_check", json!({ "plate": "LE00007" }))));
        assert_eq!(request("rp_police_call_take", &f(&[("id", "12")])), Some(("police_call_take", json!({ "id": 12 }))));
        assert_eq!(
            request("rp_warrant_issue", &f(&[("passport", "123456"), ("property", "bert_house"), ("reason", "Скупка краденого"), ("rid", "x")])),
            Some(("warrant_issue", json!({ "passport": "123456", "property": "bert_house", "reason": "Скупка краденого" })))
        );
        assert_eq!(request("rp_bodycam", &f(&[("on", "0")])), Some(("bodycam", json!({ "on": false }))));
        assert_eq!(request("rp_bodycam_log", &f(&[("passport", "123456"), ("limit", "50")])), Some(("bodycam_log", json!({ "passport": "123456", "limit": 50 }))));
        assert_eq!(request("rp_radio", &f(&[("ch", "d"), ("text", "Приём")])), Some(("radio", json!({ "ch": "d", "text": "Приём" }))));
        assert_eq!(request("rp_cuff", &[]), None);
        // The names are the server's ops with `rp_`, each once.
        let mut names = THROUGH.to_vec();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), THROUGH.len());
        assert!(THROUGH.iter().all(|n| n.starts_with("rp_")));
    }

    #[test]
    fn a_kit_gives_its_weapons_once_and_an_empty_one_is_handed_back() {
        let _one = crate::rp::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        reset();
        assert_eq!(kit_to_give(), None);
        kit(&json!({ "faction": "police", "rank": 2, "items": [
            { "id": "radio", "name": "Рация" },
            { "id": "baton", "name": "Дубинка", "weapon": "0x304358ED" },
            { "id": "pistol", "name": "Пистолет", "weapon": "0xC79AFBE5", "ammo": 90 },
            { "id": "odd", "weapon": "zz" }, { "id": "none", "weapon": "0x0" },
        ] }));
        assert_eq!(kit_to_give(), Some(vec![Item { weapon: 0x3043_58ED, ammo: 0 }, Item { weapon: 0xC79A_FBE5, ammo: 90 }]));
        assert_eq!(kit_to_give(), None);
        assert!(status_keys().contains(&("kit_items", "5".to_string())));
        kit(&json!({ "items": [] }));
        assert_eq!(kit_to_give(), Some(vec![]));
        assert!(status_keys().contains(&("kit_items", "0".to_string())));
        reset();
    }

    #[test]
    fn the_keys_turn_the_bar_and_the_spotlight_on_at_the_wheel_only() {
        let _one = crate::rp::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        reset();
        // On foot the keys do nothing; the tablet's key is told of once a press.
        assert_eq!(tick(None, true, true, true), (Lights::default(), true));
        assert_eq!(tick(None, true, true, true), (Lights::default(), false));
        assert_eq!(tick(None, false, false, false), (Lights::default(), false));
        // At the wheel: the lights alone, with the siren, off; a key held is one press.
        assert_eq!(tick(Some(7), true, false, false).0, Lights { bar: 2, spot: false });
        assert_eq!(tick(Some(7), true, false, false).0.bar, 2);
        tick(Some(7), false, false, false);
        assert_eq!(tick(Some(7), true, true, false).0, Lights { bar: 1, spot: true });
        spot_at(Some([1.0, 2.0, 3.0]));
        assert_eq!(outgoing(7), (1, Some([1.0, 2.0, 3.0])));
        assert_eq!(outgoing(8), (0, None));
        assert!(status_keys().contains(&("siren", "1".to_string())) && status_keys().contains(&("spot", "1".to_string())));
        tick(Some(7), false, false, false);
        assert_eq!(tick(Some(7), true, false, false).0.bar, 0);
        // Another car, or out of it: everything off.
        tick(Some(7), false, false, false);
        tick(Some(7), true, false, false);
        assert_eq!(tick(Some(9), false, false, false).0, Lights::default());
        assert_eq!(outgoing(9), (0, None));
        reset();
    }

    #[test]
    fn colleagues_glide_to_where_the_server_says_and_go_with_its_empty_list() {
        let _one = crate::rp::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        reset();
        let t = Instant::now();
        let ms = |n| t + Duration::from_millis(n);
        let said = |x: f32, lit: bool| json!({ "list": [{ "uid": "p_1", "name": "Иван", "p": [x, 5.0], "lit": lit }, { "uid": "p_2", "p": null }, { "p": [1, 2] }] });
        heard_colleagues(&said(100.0, false), t);
        assert_eq!(colleagues(t), vec![Colleague { uid: "p_1".into(), at: [100.0, 5.0], lit: false }]);
        heard_colleagues(&said(140.0, true), ms(2000));
        assert_eq!((colleagues(ms(2000))[0].at[0], colleagues(ms(3000))[0].at[0], colleagues(ms(9000))[0].at[0]), (100.0, 120.0, 140.0));
        assert!(colleagues(ms(3000))[0].lit);
        // Taken to a hospital far off: there at once.
        heard_colleagues(&said(5000.0, false), ms(9000));
        assert_eq!(colleagues(ms(9000))[0].at[0], 5000.0);
        heard_colleagues(&json!({ "list": [] }), ms(9500));
        assert!(colleagues(ms(9500)).is_empty());
        reset();
    }

    #[test]
    fn a_radio_line_is_a_chat_line_and_a_far_spot_is_not_drawn() {
        let heard = json!({ "ch": "d", "text": "Код 4", "line": "[Рация, департамент] Офицер Иван Петров: Код 4", "at": 5,
            "from": { "uid": "p_1", "name": "Иван Петров", "rank_title": "Офицер" } });
        let line = radio(&heard).unwrap();
        assert_eq!((line["text"].as_str(), line["name"].as_str(), line["from"].as_str()), (Some("[Рация, департамент] Код 4"), Some("Офицер Иван Петров"), Some("p_1")));
        // A server that sends the line alone: the line as it is.
        assert_eq!(radio(&json!({ "line": "[Рация] Диспетчер: всем постам" })).unwrap()["text"], "[Рация] Диспетчер: всем постам");
        assert_eq!(radio(&json!({ "line": "  " })), None);
        assert_eq!(radio_fields("f", "  Приём "), Ok(vec![("ch".into(), "f".into()), ("text".into(), "Приём".into())]));
        assert_eq!(radio_fields("d", " "), Err("empty"));
        assert!(spot_ok([0.0, 0.0, 0.0], [100.0, 50.0, 3.0]));
        assert!(!spot_ok([0.0, 0.0, 0.0], [200.0, 0.0, 0.0]));
        assert!(!spot_ok([0.0, 0.0, 0.0], [f32::NAN, 0.0, 0.0]));
        // Red twice, blue twice, with a dark gap between.
        let cycle: Vec<Option<bool>> = (0..8).map(|i| flash(i * 90)).collect();
        assert_eq!(cycle, vec![Some(true), None, Some(true), None, Some(false), None, Some(false), None]);
    }
}
