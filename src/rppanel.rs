//! LinkoArts: what the RP server shows in Home / F10 without the mod knowing each page (world-sync's
//! contract, «РП-полиция-выборы-панель-мод-договор-15.12.md»), and the orders F10 sends through.
//!
//! * `rp_panel {part, keys: {k: v}, sections: {rp_name: [{k: v}]}, marks: [{kind, name, pos,
//!   radius?}]}`: one part of the page (`election`, `exam`, `arrest`, `suspects`, …), whole each time;
//!   `keys` go into `[rp]`, each `sections` entry is a section of its own (a `pos` there gives it a
//!   `dist_m` from this player), `marks` go on the map (with a `radius`: an area, the police's search
//!   circle). No `keys`, `sections` and `marks`: the part is gone.
//! * server-core's `properties` and `vehicles` (`estate.rs`) are written as F10 0.48.26 reads them:
//!   `[rp_property]`, `[rp_owned]`, `[rp_vehicle]`, with `property=1` / `garage=1` from `welcome.rp`.
//! * F10's orders of 0.48.26 and 0.48.27 (and the city's life) go to the server as they are,
//!   without `rp_`: the keys as strings, those that are numbers as numbers, `on`, `ok` and `here`
//!   as booleans.

use serde_json::{Value, json};
use std::sync::Mutex;

/// The most parts, entries of a section and marks kept.
/// (40 to the city, the elections and the police of 15.12; the services, departments, complaints,
/// crime, businesses, jobs, the city's life and the state of the merge make ~50 more possible.)
const MOST_PARTS: usize = 96;
const MOST_ROWS: usize = 100;
const MOST_MARKS: usize = 50;

#[derive(Clone, Debug, Default, PartialEq)]
struct Part {
    keys: Vec<(String, String)>,
    sections: Vec<(String, Vec<(String, String)>, Option<[f32; 2]>)>,
    marks: Vec<Mark>,
}

/// A mark a part puts on the map: a place, or an area (`radius`).
#[derive(Clone, Debug, PartialEq)]
pub struct Mark {
    pub kind: String,
    pub name: String,
    pub at: [f32; 2],
    pub radius: Option<f32>,
}

#[derive(Default)]
struct State {
    parts: Vec<(String, Part)>,
    /// `welcome.rp.property` / `garage`: the server sells property, keeps cars.
    property: bool,
    garage: bool,
    tax_days_max: Option<i64>,
    /// Whether `properties` and `vehicles` were asked for with this character.
    asked: bool,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);

fn state<T>(f: impl FnOnce(&mut State) -> T) -> T {
    let mut guard = STATE.lock().unwrap_or_else(|e| e.into_inner());
    f(guard.get_or_insert_with(State::default))
}

fn line(v: &str) -> String {
    v.replace(['\r', '\n'], " ").trim().chars().take(400).collect()
}

fn good_name(n: &str, most: usize) -> bool {
    !n.is_empty() && n.len() <= most && n.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

/// A value as status.ini writes it: text, a number, `1`/`0` for a boolean, nothing for null.
fn scalar(v: &Value) -> Option<String> {
    match v {
        Value::String(s) => Some(line(s)),
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(u8::from(*b).to_string()),
        Value::Null => Some(String::new()),
        _ => None,
    }
}

fn pairs(v: &Value) -> Vec<(String, String)> {
    v.as_object()
        .map(|o| o.iter().filter(|(k, _)| good_name(k, 40)).filter_map(|(k, v)| scalar(v).map(|s| (k.clone(), s))).collect())
        .unwrap_or_default()
}

fn at_of(v: Option<&Value>) -> Option<[f32; 2]> {
    crate::places::at_of(v).map(|(at, _)| at)
}

fn part_of(payload: &Value) -> Part {
    let keys = payload.get("keys").map(pairs).unwrap_or_default();
    let mut sections = Vec::new();
    if let Some(o) = payload.get("sections").and_then(Value::as_object) {
        for (name, rows) in o {
            if !name.starts_with("rp_") || !good_name(name, 40) {
                continue;
            }
            for row in rows.as_array().into_iter().flatten().take(MOST_ROWS) {
                let at = at_of(row.get("pos"));
                let mut kv = pairs(row);
                kv.retain(|(k, _)| k != "pos" && k != "dist_m");
                sections.push((name.clone(), kv, at));
            }
        }
    }
    let marks = payload
        .get("marks")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .take(MOST_MARKS)
        .filter_map(|m| {
            Some(Mark {
                kind: m.get("kind").and_then(Value::as_str).unwrap_or("place").to_ascii_lowercase(),
                name: line(m.get("name").and_then(Value::as_str).unwrap_or_default()),
                at: at_of(m.get("pos"))?,
                radius: m.get("radius").and_then(Value::as_f64).map(|r| (r as f32).clamp(5.0, 2000.0)),
            })
        })
        .collect();
    Part { keys, sections, marks }
}

/// `rp_panel {part, …}`: the part whole again, or gone.
pub fn panel(payload: &Value) {
    let name = payload.get("part").and_then(Value::as_str).unwrap_or_default().to_string();
    if !good_name(&name, 32) {
        return;
    }
    let part = part_of(payload);
    put(name, part);
}

fn put(name: String, part: Part) {
    state(|s| {
        s.parts.retain(|(n, _)| *n != name);
        if part != Part::default() && s.parts.len() < MOST_PARTS {
            s.parts.push((name, part));
        }
    });
}

/// `welcome.rp`: whether the server sells property and keeps cars.
pub fn welcome(rp: Option<&Value>) {
    let property = rp.and_then(|r| r.get("property")).is_some_and(Value::is_object);
    let garage = rp.and_then(|r| r.get("garage")).is_some_and(Value::is_object);
    let days = rp.and_then(|r| r.get("property_tax_days_max")).and_then(Value::as_i64);
    state(|s| {
        *s = State { property, garage, tax_days_max: days, ..State::default() };
    });
}

pub fn reset() {
    state(|s| *s = State::default());
}

/// With the character, once: the lists Home's «Недвижимость» and «Гараж» show (the server sends
/// them only when asked).
pub fn first_asks() -> Vec<(&'static str, Value)> {
    state(|s| {
        if s.asked {
            return Vec::new();
        }
        s.asked = true;
        let mut out = Vec::new();
        if s.property {
            out.push(("properties", json!({})));
        }
        if s.garage {
            out.push(("vehicles", json!({})));
        }
        out
    })
}

fn num(v: &Value, k: &str) -> String {
    v.get(k).map_or(String::new(), |v| scalar(v).unwrap_or_default())
}

/// server-core's `properties {list, mine, tax_days_max}`: `[rp_property]` and `[rp_owned]`.
pub fn properties(payload: &Value) {
    let row = |p: &Value, keys: &[&str]| keys.iter().map(|k| (k.to_string(), num(p, k))).collect::<Vec<_>>();
    let mut part = Part::default();
    for p in payload.get("list").and_then(Value::as_array).into_iter().flatten().take(MOST_ROWS * 2) {
        let mut kv = row(p, &["id", "name", "kind", "price", "tax_day", "area"]);
        // Sold out: none free (a building's flats) or one owner's.
        let sold = p.get("sold").and_then(Value::as_bool) == Some(true) || p.get("free").and_then(Value::as_i64) == Some(0);
        kv.push(("sold".into(), u8::from(sold).to_string()));
        part.sections.push(("rp_property".into(), kv, at_of(p.get("pos"))));
    }
    for p in payload.get("mine").and_then(Value::as_array).into_iter().flatten().take(MOST_ROWS) {
        let kv = row(p, &["id", "name", "kind", "tax_day", "tax_left_s", "tax_due", "sell_price"]);
        part.sections.push(("rp_owned".into(), kv, at_of(p.get("pos"))));
    }
    if let Some(d) = payload.get("tax_days_max").and_then(Value::as_i64) {
        state(|s| s.tax_days_max = Some(d));
    }
    // Not `property`: that part is the server's own page of one property (`house.rs`).
    put("properties".into(), part);
}

/// server-core's `vehicles {list, slots, used}`: `[rp_vehicle]`.
pub fn vehicles(payload: &Value) {
    let mut part = Part::default();
    for v in payload.get("list").and_then(Value::as_array).into_iter().flatten().take(MOST_ROWS) {
        let mut kv: Vec<(String, String)> = ["id", "name", "plate", "state", "fee", "model", "sell_price"].iter().map(|k| (k.to_string(), num(v, k))).collect();
        // LinkoArts: its nitro's charges (`crate::nitro`), empty: none fitted.
        let nitro = crate::nitro::Spec::parse(v.get("nitro")).map_or(String::new(), |n| n.charges.to_string());
        kv.push(("nitro".into(), nitro));
        part.sections.push(("rp_vehicle".into(), kv, None));
    }
    for k in ["slots", "used"] {
        if let Some(n) = payload.get(k).and_then(Value::as_i64) {
            part.keys.push((format!("garage_{k}"), n.to_string()));
        }
    }
    put("vehicles".into(), part);
}

/// server-core's `car_shop {list: [{model, name, group, price}]}`: `[rp_car]` (F10 0.48.28's
/// «Автосалон»).
pub fn car_shop(payload: &Value) {
    let mut part = Part::default();
    for c in payload.get("list").and_then(Value::as_array).into_iter().flatten().take(MOST_ROWS * 3) {
        let kv = ["model", "name", "group", "price"].iter().map(|k| (k.to_string(), num(c, k))).collect();
        part.sections.push(("rp_car".into(), kv, None));
    }
    put("car_shop".into(), part);
}

/// `[rp]`'s keys: `property`, `garage`, `property_tax_days_max`, then every part's.
pub fn rp_keys() -> String {
    state(|s| {
        let mut t = format!(
            "property={}\ngarage={}\nproperty_tax_days_max={}\n",
            u8::from(s.property),
            u8::from(s.garage),
            s.tax_days_max.map_or(String::new(), |d| d.to_string())
        );
        for (_, part) in &s.parts {
            for (k, v) in &part.keys {
                t.push_str(&format!("{k}={v}\n"));
            }
        }
        t
    })
}

/// Every part's sections, with `dist_m` from `me` where an entry has a place.
pub fn sections(me: Option<[f32; 3]>) -> String {
    state(|s| {
        let mut t = String::new();
        for (_, part) in &s.parts {
            for (name, kv, at) in &part.sections {
                t.push_str(&format!("[{name}]\n"));
                for (k, v) in kv {
                    t.push_str(&format!("{k}={v}\n"));
                }
                if let (Some(at), Some(me)) = (at, me) {
                    t.push_str(&format!("dist_m={:.0}\n", ((at[0] - me[0]).powi(2) + (at[1] - me[1]).powi(2)).sqrt()));
                }
            }
        }
        t
    })
}

/// The fiber: every part's marks.
/// A key of `[rp]` some part gave (`dept` of the part `department`), the last part's.
pub fn key(name: &str) -> Option<String> {
    state(|s| s.parts.iter().rev().find_map(|(_, p)| p.keys.iter().find(|(k, _)| k == name).map(|(_, v)| v.clone())))
}

/// Whether the property `id` is this player's (`properties`' `mine`, `[rp_owned]`).
pub fn owned(id: &str) -> bool {
    state(|s| s.parts.iter().flat_map(|(_, p)| &p.sections).any(|(name, kv, _)| name == "rp_owned" && kv.iter().any(|(k, v)| k == "id" && v == id)))
}

pub fn marks() -> Vec<Mark> {
    state(|s| s.parts.iter().flat_map(|(_, p)| p.marks.clone()).collect())
}

/// A place of the server's lists (`rp_mark what=property|vehicle`): its position and name.
pub fn find(id: &str) -> Option<([f32; 2], String)> {
    state(|s| {
        s.parts.iter().flat_map(|(_, p)| &p.sections).find_map(|(_, kv, at)| {
            let at = (*at)?;
            kv.iter().any(|(k, v)| k == "id" && v == id).then(|| (at, kv.iter().find(|(k, _)| k == "name").map_or(String::new(), |(_, v)| v.clone())))
        })
    })
}

/// F10's orders sent through as they are (0.48.26: property, garage; 0.48.27: elections, the
/// licence test, applications, the arrest and the lawyer; the police's convoy): `rp_<op>` → `<op>`.
pub const THROUGH: [&str; 66] = [
    "rp_property_buy",
    "rp_property_enter",
    "rp_property_exit",
    "rp_property_sell",
    "rp_property_tax",
    "rp_properties",
    // One's own property (server `house.rs`): its page, appearing there, its storage, its keys.
    "rp_property_open",
    "rp_property_home",
    "rp_property_stash_put",
    "rp_property_stash_take",
    "rp_property_key_give",
    "rp_property_key_take",
    "rp_vehicle_spawn",
    "rp_vehicle_store",
    "rp_vehicle_buy",
    "rp_vehicle_sell",
    "rp_vehicles",
    "rp_car_shop",
    "rp_elect_nominate",
    "rp_elect_vote",
    "rp_mayor_tax",
    "rp_mayor_announce",
    "rp_mayor_chief",
    "rp_exam_start",
    "rp_exam_answer",
    "rp_exam_leave",
    "rp_faction_apply",
    "rp_application_accept",
    "rp_application_reject",
    // The newcomer's catalog (server `careers.rs`, `apply.rs`): «Кем быть», an interview, an
    // application taken back.
    "rp_services",
    "rp_application_interview",
    "rp_application_withdraw",
    "rp_lawyer_ask",
    "rp_silent",
    "rp_bail_pay",
    "rp_lawyer_accept",
    "rp_lawyer_bail",
    "rp_lawyer_reduce",
    "rp_case_book",
    "rp_case_release",
    "rp_heal",
    "rp_job_deliver",
    // The city's life (rp-city-life, «РП-город-СМИ-банк-договор-15.12.md»): the news and ads,
    // the bank's loans and savings, events, calls taken by a service, the navigator.
    "rp_news",
    "rp_news_desk",
    "rp_ad_submit",
    "rp_ad_review",
    "rp_news_post",
    "rp_news_review",
    "rp_news_remove",
    "rp_bank_info",
    "rp_loan_take",
    "rp_loan_pay",
    "rp_savings_open",
    "rp_savings_close",
    "rp_events",
    "rp_event_join",
    "rp_calls",
    "rp_call_accept",
    "rp_call_done",
    "rp_nav",
    // The services (fire, the police's units, the park's rangers): the unit, a car or a boat of the
    // station's, a 911 call taken or closed, a fire put out or reported from F10.
    "rp_unit_set",
    "rp_fleet_take",
    "rp_call_take",
    "rp_call_close",
    "rp_fire_douse",
    "rp_fire_seen",
];

/// Complaints about faction employees and internal affairs (server `complaints.rs`, F10 0.48.32):
/// sent through as they are. A list of their own, so the orders of other pages do not move with them.
pub const COMPLAINTS: [&str; 9] = [
    "rp_complaints",
    "rp_complaint_stats",
    "rp_complaint_check",
    "rp_complaint_file",
    "rp_complaint_take",
    "rp_complaint_decide",
    "rp_complaint_appeal",
    "rp_complaint_judge",
    "rp_complaint_court",
];

/// The state (server `gov/`, «РП-государство-договор-15.12.md»): offices and the treasury, laws, the court,
/// documents. Sent through as they are; a list of their own, so other pages' orders do not move with them.
/// The server reads their numbers from strings too (`id`, `value`, `min`, `term_min`, `fine`, `ok`, `yes`).
pub const GOV: [&str; 34] = [
    "rp_gov",
    "rp_gov_budget",
    "rp_gov_rate",
    "rp_gov_appoint",
    "rp_gov_dismiss",
    "rp_gov_resign",
    "rp_gov_bonus",
    "rp_gov_spend",
    "rp_benefit_claim",
    "rp_law_propose",
    "rp_law_vote",
    "rp_law_ticket",
    "rp_court",
    "rp_court_case",
    "rp_court_file",
    "rp_court_claim",
    "rp_court_appeal",
    "rp_court_take",
    "rp_court_schedule",
    "rp_court_join",
    "rp_court_open",
    "rp_court_say",
    "rp_court_evidence",
    "rp_court_bail",
    "rp_court_verdict",
    "rp_court_drop",
    "rp_court_warrant_ask",
    "rp_court_warrant_decide",
    "rp_doc_business",
    "rp_doc_business_close",
    "rp_doc_permit",
    "rp_doc_permit_decide",
    "rp_doc_gun",
    "rp_doc_gun_decide",
];

/// Keys that are numbers to the server.
const NUMBERS: [&str; 6] = ["days", "tax", "q", "rank", "amount", "seat"];

/// An F10 order sent through: `None` when it is none of [`THROUGH`].
pub fn request(cmd: &str, fields: &[(String, String)]) -> Option<(&'static str, Value)> {
    let op = THROUGH
        .iter()
        .chain(COMPLAINTS.iter())
        .chain(GOV.iter())
        .chain(crate::rpems::THROUGH.iter())
        .chain(crate::depts::THROUGH.iter())
        .find(|c| **c == cmd)?
        .strip_prefix("rp_")?;
    let mut payload = json!({});
    for (k, v) in fields {
        if !good_name(k, 40) || k == "rid" {
            continue;
        }
        let v = v.trim();
        // A garage's car is a number to the server (`vehicle_spawn {id: 7}`); a property is its name.
        let number = NUMBERS.contains(&k.as_str()) || (k == "id" && cmd.starts_with("rp_vehicle_"));
        payload[k.as_str()] = if matches!(k.as_str(), "on" | "ok" | "here") {
            json!(matches!(v, "1" | "yes" | "true" | "on"))
        } else if (number || crate::rpems::NUMBERS.contains(&k.as_str())) && let Ok(n) = v.parse::<i64>() {
            json!(n)
        } else {
            json!(v)
        };
    }
    Some((op, payload))
}

/// Lists asked for, answered by the list itself (no `ok`).
pub fn is_list(op: &str) -> bool {
    matches!(
        op,
        "properties" | "vehicles" | "car_shop" | "complaints" | "complaint_stats" | "news" | "news_desk" | "bank_info" | "events" | "calls" | "nav"
            | "services"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_panel_part_is_written_whole_and_goes_away_empty() {
        let _one = crate::rp::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        reset();
        panel(&json!({ "part": "suspects",
            "keys": { "suspects": 1, "Bad Key": 2, "nested": { "x": 1 } },
            "sections": { "rp_suspect": [{ "uid": "u2", "name": "Анна Смирнова", "stars": 3, "held": false, "pos": [3.0, 4.0, null] }], "not_rp": [{ "a": 1 }] },
            "marks": [{ "kind": "search", "name": "Поиск", "pos": [3.0, 4.0], "radius": 150 }] }));
        assert_eq!(rp_keys(), "property=0\ngarage=0\nproperty_tax_days_max=\nsuspects=1\n");
        assert_eq!(sections(Some([0.0, 0.0, 0.0])), "[rp_suspect]\nheld=0\nname=Анна Смирнова\nstars=3\nuid=u2\ndist_m=5\n");
        assert_eq!(marks(), vec![Mark { kind: "search".into(), name: "Поиск".into(), at: [3.0, 4.0], radius: Some(150.0) }]);
        panel(&json!({ "part": "suspects" }));
        assert_eq!(sections(None), "");
        assert!(marks().is_empty());
        reset();
    }

    /// The page of one's own property (server `house.rs`) is the part `property` too: it comes
    /// beside the lists of «Недвижимость», neither takes the other's place, whichever came last.
    #[test]
    fn ones_own_propertys_page_and_the_property_lists_live_side_by_side() {
        let _one = crate::rp::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        reset();
        let lists = json!({ "list": [{ "id": "h1", "name": "Дом" }], "mine": [{ "id": "house_d", "name": "Мой" }] });
        let page = json!({ "part": "property", "keys": { "property": "house_d", "property_stash": 2 },
            "sections": { "rp_property_action": [{ "id": "enter", "title": "Войти", "op": "property_enter", "on": false }] } });
        for page_last in [true, false] {
            if page_last {
                properties(&lists);
                panel(&page);
            } else {
                panel(&page);
                properties(&lists);
            }
            let t = sections(None);
            assert!(t.contains("[rp_property]\n") && t.contains("[rp_owned]\n") && t.contains("[rp_property_action]\n"), "{page_last}: {t}");
            assert!(owned("house_d") && rp_keys().contains("property=house_d\n"));
        }
        reset();
    }

    /// What is done at one's own property goes to the server as it is.
    #[test]
    fn the_orders_of_ones_own_property_go_through() {
        let f = |k: &str, v: &str| (k.to_string(), v.to_string());
        for op in ["property_open", "property_home", "property_stash_put", "property_stash_take", "property_key_give", "property_key_take"] {
            let got = request(&format!("rp_{op}"), &[f("id", "house_d"), f("passport", "222222")]);
            assert_eq!(got, Some((op, json!({ "id": "house_d", "passport": "222222" }))), "{op}");
        }
    }

    #[test]
    fn complaints_go_through_with_their_keys_and_the_lists_need_no_ok() {
        let f = |k: &str, v: &str| (k.to_string(), v.to_string());
        let (op, p) = request("rp_complaint_file", &[f("passport", "123456"), f("ago_min", "15"), f("text", "Грубость"), f("rid", "x")]).unwrap();
        assert_eq!(op, "complaint_file");
        assert_eq!(p, json!({ "passport": "123456", "ago_min": "15", "text": "Грубость" }));
        let (op, p) = request("rp_complaint_decide", &[f("id", "7"), f("verdict", "fine"), f("amount", "300")]).unwrap();
        assert_eq!((op, p["amount"].clone(), p["id"].clone()), ("complaint_decide", json!(300), json!("7")));
        assert!(request("rp_complaint_delete", &[]).is_none());
        assert!(is_list("complaints") && is_list("complaint_stats") && !is_list("complaint_file"));
    }

    #[test]
    fn the_city_lifes_orders_go_through_with_their_flags_and_numbers() {
        let f = |k: &str, v: &str| (k.to_string(), v.to_string());
        let (op, p) = request("rp_ad_review", &[f("id", "ad4"), f("ok", "1"), f("text", "Продам")]).unwrap();
        assert_eq!((op, p), ("ad_review", json!({ "id": "ad4", "ok": true, "text": "Продам" })));
        let (op, p) = request("rp_loan_take", &[f("amount", "5000"), f("days", "7"), f("pledge", "property:flat_1")]).unwrap();
        assert_eq!((op, p), ("loan_take", json!({ "amount": 5000, "days": 7, "pledge": "property:flat_1" })));
        let (op, p) = request("rp_news_post", &[f("title", "Пожар"), f("text", "Горит склад"), f("here", "1")]).unwrap();
        assert_eq!((op, p["here"].clone()), ("news_post", json!(true)));
        assert!(is_list("nav") && is_list("bank_info"));
        assert_eq!(crate::places::map_kind("atm"), "bank");
    }

    #[test]
    fn server_cores_property_and_garage_as_f10_reads_them() {
        let _one = crate::rp::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        welcome(Some(&json!({ "property": { "tax_bp": 10 }, "garage": { "impound_fee": 500 }, "property_tax_days_max": 14 })));
        assert_eq!(first_asks(), vec![("properties", json!({})), ("vehicles", json!({}))]);
        assert!(first_asks().is_empty());
        properties(&json!({ "list": [{ "id": "flat1", "name": "Квартира", "kind": "flat", "price": 90000, "tax_day": 90, "area": "Даунтаун", "pos": [1.0, 1.0, null], "free": 0 }],
            "mine": [{ "id": "g1", "name": "Бокс", "kind": "garage", "tax_day": 20, "tax_left_s": 86400, "tax_due": 0, "sell_price": 15000 }] }));
        vehicles(&json!({ "list": [{ "id": 7, "name": "Pegassi", "plate": "LA123", "state": "garage", "fee": 0, "model": "pegassi" }], "slots": 4, "used": 1 }));
        let k = rp_keys();
        assert!(k.starts_with("property=1\ngarage=1\nproperty_tax_days_max=14\n") && k.contains("garage_slots=4\ngarage_used=1\n"), "{k}");
        let t = sections(None);
        assert!(t.contains("[rp_property]\nid=flat1\nname=Квартира\nkind=flat\nprice=90000\ntax_day=90\narea=Даунтаун\nsold=1\n"), "{t}");
        assert!(t.contains("[rp_owned]\nid=g1\nname=Бокс\nkind=garage\ntax_day=20\ntax_left_s=86400\ntax_due=0\nsell_price=15000\n"), "{t}");
        assert!(t.contains("[rp_vehicle]\nid=7\nname=Pegassi\nplate=LA123\nstate=garage\nfee=0\nmodel=pegassi\nsell_price=\nnitro=\n"), "{t}");
        assert_eq!(find("flat1"), Some(([1.0, 1.0], "Квартира".to_string())));
        car_shop(&json!({ "list": [{ "model": "pegassi", "name": "Pegassi Zentorno", "group": "super", "price": 250000 }] }));
        assert!(sections(None).contains("[rp_car]\nmodel=pegassi\nname=Pegassi Zentorno\ngroup=super\nprice=250000\n"));
        reset();
    }

    #[test]
    fn f10s_orders_go_through_with_their_numbers() {
        let f = |p: &[(&str, &str)]| p.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect::<Vec<_>>();
        assert_eq!(request("rp_property_tax", &f(&[("id", "flat1"), ("days", "7")])), Some(("property_tax", json!({ "id": "flat1", "days": 7 }))));
        assert_eq!(request("rp_silent", &f(&[("on", "1")])), Some(("silent", json!({ "on": true }))));
        assert_eq!(request("rp_vehicle_spawn", &f(&[("id", "7")])), Some(("vehicle_spawn", json!({ "id": 7 }))));
        assert_eq!(request("rp_property_buy", &f(&[("id", "7")])), Some(("property_buy", json!({ "id": "7" }))));
        assert_eq!(request("rp_case_book", &f(&[("uid", "u2"), ("charges", "1.1,2.3")])), Some(("case_book", json!({ "uid": "u2", "charges": "1.1,2.3" }))));
        assert_eq!(request("rp_exam_answer", &f(&[("q", "2"), ("id", "b")])), Some(("exam_answer", json!({ "q": 2, "id": "b" }))));
        assert_eq!(request("rp_nothing", &[]), None);
        // The state's: every order of the server's `gov::OPS`, numbers as the server reads them.
        assert_eq!(GOV.len(), 34);
        assert!(GOV.iter().all(|c| c.starts_with("rp_") && !THROUGH.contains(c)));
        assert_eq!(request("rp_gov_rate", &f(&[("what", "income"), ("value", "5")])), Some(("gov_rate", json!({ "what": "income", "value": "5" }))));
        assert_eq!(request("rp_court_claim", &f(&[("passport", "123456"), ("amount", "100"), ("text", "Долг")])), Some(("court_claim", json!({ "passport": "123456", "amount": 100, "text": "Долг" }))));
        // (`ok` a boolean since the city's life; the state's `gov::flag` reads it so.)
        assert_eq!(request("rp_doc_permit_decide", &f(&[("id", "3"), ("ok", "1")])), Some(("doc_permit_decide", json!({ "id": "3", "ok": true }))));
    }

    #[test]
    fn the_services_orders_go_through() {
        let f = |kv: &[(&str, &str)]| kv.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect::<Vec<_>>();
        // The newcomer's catalog: answered by its part; an interview and an application taken back.
        assert_eq!(request("rp_services", &[]), Some(("services", json!({}))));
        assert!(is_list("services"));
        assert_eq!(request("rp_application_interview", &f(&[("id", "7"), ("in_min", "30"), ("place", "vcpd_tequesta")])), Some(("application_interview", json!({ "id": "7", "in_min": "30", "place": "vcpd_tequesta" }))));
        assert_eq!(request("rp_application_withdraw", &[]), Some(("application_withdraw", json!({}))));
        // The state's go through after the complaints'.
        assert_eq!(request("rp_court_verdict", &f(&[("id", "4"), ("text", "Виновен")])), Some(("court_verdict", json!({ "id": "4", "text": "Виновен" }))));
        assert_eq!(request("rp_unit_set", &f(&[("unit", "rescue")])), Some(("unit_set", json!({ "unit": "rescue" }))));
        assert_eq!(request("rp_fleet_take", &f(&[("kind", "engine"), ("rid", "x")])), Some(("fleet_take", json!({ "kind": "engine" }))));
        assert_eq!(request("rp_call_take", &f(&[("id", "c12")])), Some(("call_take", json!({ "id": "c12" }))));
        assert_eq!(request("rp_call_close", &f(&[("id", "c12")])), Some(("call_close", json!({ "id": "c12" }))));
        assert_eq!(request("rp_fire_douse", &[]), Some(("fire_douse", json!({}))));
        assert_eq!(request("rp_fire_seen", &[]), Some(("fire_seen", json!({}))));
    }

    #[test]
    fn the_calls_and_the_stations_cars_are_sections_of_their_own() {
        let _rp = crate::rp::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        reset();
        panel(&json!({ "part": "calls", "keys": { "calls": 1 },
            "sections": { "rp_service_call": [{ "id": "c3", "kind": "crash", "title": "ДТП", "text": "Две машины", "name": "Анна Смирнова", "pos": [30.0, 40.0, 0.0], "age_min": 2, "taken": false, "mine": false, "by": "" }] },
            "marks": [{ "kind": "crash", "name": "ДТП: Анна Смирнова", "pos": [30.0, 40.0] }] }));
        panel(&json!({ "part": "fleet", "keys": { "fleet_at": "fire_salton" },
            "sections": { "rp_fleet": [{ "kind": "engine", "title": "Пожарная машина", "model": "firetruk2", "open": true }] } }));
        panel(&json!({ "part": "units", "sections": { "rp_unit": [{ "id": "engine", "title": "Расчёт", "open": true, "on": true }, { "id": "rescue", "title": "Спасатели", "open": false, "on": false }] } }));
        assert!(rp_keys().contains("calls=1\n") && rp_keys().contains("fleet_at=fire_salton\n"));
        let s = sections(Some([0.0, 0.0, 0.0]));
        assert!(s.contains("[rp_service_call]\n") && s.contains("id=c3\n") && s.contains("title=ДТП\n") && s.contains("taken=0\n") && s.contains("dist_m=50\n"), "{s}");
        assert!(s.contains("[rp_fleet]\n") && s.contains("model=firetruk2\n") && s.contains("open=1\n"), "{s}");
        assert_eq!(s.matches("[rp_unit]").count(), 2);
        assert_eq!(marks().iter().map(|m| crate::places::map_kind(&m.kind)).collect::<Vec<_>>(), ["call"]);
        // Closed: the part comes empty and is gone.
        panel(&json!({ "part": "calls" }));
        assert!(!sections(None).contains("[rp_service_call]") && marks().is_empty());
        reset();
    }
}
