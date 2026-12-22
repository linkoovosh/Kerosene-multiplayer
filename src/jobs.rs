//! LinkoArts: the RP server's civil jobs, deeper (server-core rp-civil-jobs: `jobs.rs`, `work.rs`,
//! `taxi.rs`), the contract «РП-работы-глубже-договор-15.12.md».
//!
//! * `job_vehicle {job, model, name, plate, pos, trailer, again}`: the shift's work vehicle, put at
//!   `pos` by the fiber (`game::jobcar_act`); `job_vehicle {job, gone: true}`: taken away, once the
//!   player is out of it.
//! * `vehicle_repair {id, pos, mechanic, breakdown}`: the vehicle nearest `pos` (within
//!   [`REPAIR_REACH`]), else the one the player sits in, repaired by the fiber; to a `mechanic`,
//!   never the truck they came in; `breakdown`: the city's call's own car and no other.
//! * `breakdown {id, model, name, pos}`: the car that broke down at a city's call, put by the road at
//!   `pos`, locked and smoking; `breakdown {id, gone: true, after_s}`: taken away. It is this
//!   player's own spawn for the others, never of the street the host sends.
//! * `mech_calls`, `mech`, `job_orders`, `work`: `status.ini`'s `[rp_mech_call]`, `[rp_mech]`,
//!   `[rp_job_order]`, `[rp_job_contract]`, `[rp_job_route]`, `[rp_work]` and `[rp_work_kind]`.
//! * F10's orders ([`request`]): `rp_work`, `rp_job_orders`, `rp_job_take`, `rp_job_vehicle`,
//!   `rp_mech_call`, `rp_mech_accept`, `rp_mech_cancel`, `rp_job_rate`.
//! * What a job's point plays while its key is held ([`scenario_of`]).
//! * The employers («РП-работодатели-договор-22.12.md», server-core's `employers.rs`): this mod says
//!   in its `hello` that it has their window ([`WINDOWS`]); `employer {…}` (a base's key held, or a
//!   button of the window) is `[rp_employer]`, `[rp_employer_need]`, `[rp_employer_button]`, and
//!   with `open` the page `employer` of Home / F10; `employed {job, title}` is `[rp] job_hired`.
//!   F10's orders: `rp_employer_do {do, job}`, `rp_job_quit`, `rp_job_skip`.
//! * The taxi park's cab (server-core's `cabs.rs`): `job_vehicle` with `preset`, the version of the
//!   model it is made in (the taxi's), and `park`: beside the place, off the road. The window's
//!   buttons `rent` and `own` are `taxi_duty {car}`.
//! * A work vehicle that is a wreck is told to the server once ([`wrecked`]).
//!
//! No natives here.

use std::sync::Mutex;

use serde_json::{Value, json};

/// The windows of Home / F10 this mod opens when the server asks (`hello.windows`): with one named
/// here the server gives its bases that window's key instead of starting a shift at once.
pub const WINDOWS: [&str; 1] = ["employer"];

/// How far from the server's `pos` a vehicle is repaired, metres.
pub const REPAIR_REACH: f32 = 15.0;
/// The most entries of a list kept.
const MOST_ROWS: usize = 100;
/// The most repairs waiting for the fiber.
const MOST_REPAIRS: usize = 4;

/// The shift's work vehicle, as the server gives it.
#[derive(Debug, Clone, PartialEq)]
pub struct Car {
    pub job: String,
    pub model: String,
    pub name: String,
    pub plate: String,
    pub at: [f32; 2],
    /// The server's height; `None`: the fiber finds the ground.
    pub z: Option<f32>,
    pub trailer: Option<String>,
    pub again: bool,
    /// The version it is made in (`crate::perks::Dress`).
    pub preset: Option<u32>,
    /// Beside the place, off the road.
    pub park: bool,
    /// The nearest to the road of those: a car broken down.
    pub kerb: bool,
}

/// What the fiber is asked to do with the work vehicle.
#[derive(Debug, Clone, PartialEq)]
pub enum CarAsk {
    Make(Car),
    Gone,
}

/// A repair asked for: the call's id and where; whether this player is the mechanic; whether it is
/// the city's call's own car.
#[derive(Debug, Clone, PartialEq)]
pub struct Repair {
    pub id: String,
    pub at: Option<([f32; 2], Option<f32>)>,
    pub mechanic: bool,
    pub breakdown: bool,
}

/// What the fiber is asked to do with a city's call's car.
#[derive(Debug, Clone, PartialEq)]
pub enum BrokenAsk {
    Make { id: String, car: Car },
    Gone { id: String, after_s: u64 },
}

type Row = Vec<(String, String)>;

#[derive(Default)]
struct State {
    /// The last ask not yet taken by the fiber (a `gone` replaces a car not yet made).
    car: Option<CarAsk>,
    repairs: Vec<Repair>,
    broken: Vec<BrokenAsk>,
    /// `mech_calls.list`: each call and its place.
    mech_calls: Vec<(Row, Option<[f32; 2]>)>,
    /// The last `mech`, and how many came.
    mech: Option<Row>,
    mech_seq: u64,
    /// `job_orders` and `work`: (section, row).
    orders: Vec<(&'static str, Row)>,
    work: Vec<(&'static str, Row)>,
    /// `employer`: the window's sections, in order.
    employer: Vec<(&'static str, Row)>,
    /// `employed`: the job the character is hired at, and its title.
    hired: (String, String),
    /// The work vehicle's wreck to tell the server of.
    wreck: bool,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);

fn state<T>(f: impl FnOnce(&mut State) -> T) -> T {
    let mut guard = STATE.lock().unwrap_or_else(|e| e.into_inner());
    f(guard.get_or_insert_with(State::default))
}

/// One line of text for status.ini.
fn line(v: &str) -> String {
    v.chars().filter(|c| !c.is_control()).take(200).collect::<String>().trim().to_string()
}

/// A value as status.ini writes it: text, a number, `1`/`0` for a boolean, nothing for null.
pub(crate) fn scalar(v: Option<&Value>) -> String {
    match v {
        Some(Value::String(s)) => line(s),
        Some(Value::Number(n)) => n.to_string(),
        Some(Value::Bool(b)) => u8::from(*b).to_string(),
        _ => String::new(),
    }
}

fn row(v: &Value, keys: &[&str]) -> Row {
    keys.iter().map(|k| (k.to_string(), scalar(v.get(*k)))).collect()
}

fn list<'a>(v: &'a Value, k: &str) -> impl Iterator<Item = &'a Value> {
    v.get(k).and_then(Value::as_array).into_iter().flatten().take(MOST_ROWS)
}

/// A model's name as the game takes it: `[a-z0-9_]`, 1–32 characters.
fn model_of(v: Option<&Value>) -> Option<String> {
    let m = v?.as_str()?.trim().to_ascii_lowercase();
    (!m.is_empty() && m.len() <= 32 && m.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')).then_some(m)
}

/// Out of the RP server: nothing kept.
pub fn reset() {
    state(|s| *s = State::default());
}

/// `job_vehicle {job, model, name, plate, pos, trailer, again}` or `{job, gone: true}`.
pub fn job_vehicle(payload: &Value) {
    let ask = if payload.get("gone").and_then(Value::as_bool) == Some(true) {
        Some(CarAsk::Gone)
    } else {
        let model = model_of(payload.get("model"));
        let at = crate::places::at_of(payload.get("pos"));
        model.zip(at).map(|(model, (at, z))| {
            CarAsk::Make(Car {
                job: scalar(payload.get("job")),
                model,
                name: scalar(payload.get("name")),
                plate: scalar(payload.get("plate")).chars().filter(|c| c.is_ascii_alphanumeric() || *c == ' ').take(8).collect(),
                at,
                z,
                trailer: model_of(payload.get("trailer")),
                again: payload.get("again").and_then(Value::as_bool) == Some(true),
                preset: payload.get("preset").and_then(Value::as_u64).and_then(|p| u32::try_from(p).ok()).filter(|p| *p != 0),
                park: payload.get("park").and_then(Value::as_bool) == Some(true),
                kerb: false,
            })
        })
    };
    if let Some(ask) = ask {
        state(|s| s.car = Some(ask));
    }
}

/// The fiber: the work vehicle made for this shift is a wreck (called once a vehicle).
pub fn wrecked() {
    state(|s| s.wreck = true);
}

/// The net thread: what the jobs have to say to the server by themselves.
pub fn take_out() -> Option<(&'static str, Value)> {
    state(|s| std::mem::take(&mut s.wreck)).then(|| ("job_vehicle", json!({ "lost": true })))
}

/// `employed {job, title, place, since}` (`job: null`: nowhere).
pub fn employed(payload: &Value) {
    state(|s| s.hired = (scalar(payload.get("job")), scalar(payload.get("title"))));
}

/// `employer {id, place, job, title, …, shift, needs, buttons, open}`: the window at a base. Opened
/// by the key (`open`), else what a button of it changed.
pub fn employer(payload: &Value) {
    let mut r = row(payload, &["id", "place", "job", "title", "boss", "about", "pay", "hour_max", "level", "bonus_pct", "vehicle", "hired", "other_title"]);
    let shift = payload.get("shift").filter(|v| v.is_object());
    r.push(("on_shift".into(), u8::from(shift.is_some()).to_string()));
    r.extend(row(shift.unwrap_or(&Value::Null), &["earned", "deliveries", "carried", "pending"]));
    let mut rows = vec![("rp_employer", r)];
    rows.extend(list(payload, "needs").map(|n| ("rp_employer_need", row(n, &["id", "title", "ok", "hint"]))));
    rows.extend(list(payload, "buttons").map(|b| ("rp_employer_button", row(b, &["do", "title", "on", "why", "confirm"]))));
    state(|s| s.employer = rows);
    if payload.get("open").and_then(Value::as_bool) == Some(true) {
        // As a place with a menu opens its page (`open`, `open_id`).
        if let Some(page) = crate::places::use_of(&json!({ "action": "employer", "menu": true }), "") {
            crate::places::used(&page, &scalar(payload.get("id")));
        }
    }
}

/// The fiber: the work vehicle's next ask, once.
pub fn take_car() -> Option<CarAsk> {
    state(|s| s.car.take())
}

/// `vehicle_repair {id, pos}`.
pub fn vehicle_repair(payload: &Value) {
    let yes = |k: &str| payload.get(k).and_then(Value::as_bool) == Some(true);
    let r = Repair {
        id: scalar(payload.get("id")),
        at: crate::places::at_of(payload.get("pos")),
        mechanic: yes("mechanic"),
        breakdown: yes("breakdown"),
    };
    state(|s| {
        if s.repairs.len() < MOST_REPAIRS {
            s.repairs.push(r);
        }
    });
}

/// The fiber: the next repair, once.
pub fn take_repair() -> Option<Repair> {
    state(|s| (!s.repairs.is_empty()).then(|| s.repairs.remove(0)))
}

/// `breakdown {id, model, name, pos}` or `{id, gone: true, after_s}`.
pub fn breakdown(payload: &Value) {
    let id = scalar(payload.get("id"));
    let ask = if payload.get("gone").and_then(Value::as_bool) == Some(true) {
        Some(BrokenAsk::Gone { id, after_s: payload.get("after_s").and_then(Value::as_u64).unwrap_or(0).min(600) })
    } else {
        model_of(payload.get("model")).zip(crate::places::at_of(payload.get("pos"))).map(|(model, (at, z))| BrokenAsk::Make {
            id,
            car: Car {
                job: "mechanic".into(),
                model,
                name: scalar(payload.get("name")),
                plate: String::new(),
                at,
                z,
                trailer: None,
                again: false,
                preset: None,
                park: true,
                kerb: true,
            },
        })
    };
    if let Some(ask) = ask {
        state(|s| {
            if s.broken.len() < MOST_REPAIRS {
                s.broken.push(ask);
            }
        });
    }
}

/// The fiber: the next ask of a city's call's car, once.
pub fn take_broken() -> Option<BrokenAsk> {
    state(|s| (!s.broken.is_empty()).then(|| s.broken.remove(0)))
}

/// The shift now (`job`'s `job`; `None`: none): a mechanic's calls go with the mechanic's shift.
pub fn shift(job: Option<&str>) {
    if job != Some("mechanic") {
        state(|s| s.mech_calls.clear());
    }
}

/// `mech_calls {list: [{id, kind, title, name, pos, dist_m, age_s, npc, fee, text, vehicle}]}`.
pub fn mech_calls(payload: &Value) {
    let calls = list(payload, "list")
        .map(|c| (row(c, &["id", "kind", "title", "name", "dist_m", "age_s", "npc", "fee", "text", "vehicle"]), crate::places::at_of(c.get("pos")).map(|p| p.0)))
        .collect();
    state(|s| s.mech_calls = calls);
}

/// `mech {state, id, kind, pos, client: {name}, mechanic: {uid, name}, vehicle: {id, name}, fee?, rate?}`.
pub fn mech(payload: &Value) {
    let who = |k: &str, f: &str| payload.get(k).map_or(String::new(), |v| scalar(v.get(f)));
    let at = crate::places::at_of(payload.get("pos")).map(|p| p.0);
    let (x, y) = at.map_or((String::new(), String::new()), |p| (format!("{:.1}", p[0]), format!("{:.1}", p[1])));
    let mut r = row(payload, &["state", "id", "kind"]);
    r.extend([
        ("x".to_string(), x),
        ("y".to_string(), y),
        ("client".to_string(), who("client", "name")),
        ("mechanic".to_string(), who("mechanic", "name")),
        ("mechanic_uid".to_string(), who("mechanic", "uid")),
        ("vehicle_id".to_string(), who("vehicle", "id")),
        ("vehicle".to_string(), who("vehicle", "name")),
    ]);
    r.extend(row(payload, &["fee", "rate", "message"]));
    state(|s| {
        s.mech_seq += 1;
        s.mech = Some(r);
    });
}

/// `job_orders {job, level, list, contracts, routes}`.
pub fn job_orders(payload: &Value) {
    let job = vec![("job".to_string(), scalar(payload.get("job")))];
    let mut rows = Vec::new();
    for k in list(payload, "list") {
        let mut r = job.clone();
        r.extend(row(k, &["kind", "title", "level", "mult_pct", "xp", "fragile", "urgent", "limit_kmh", "rating", "open"]));
        rows.push(("rp_job_order", r));
    }
    for c in list(payload, "contracts") {
        rows.push(("rp_job_contract", row(c, &["id", "business", "from", "from_name", "to", "kind", "title", "level", "pay", "left_s", "open"])));
    }
    for r in list(payload, "routes") {
        rows.push(("rp_job_route", row(r, &["id", "title", "level", "stops", "open"])));
    }
    state(|s| s.orders = rows);
}

/// `work {list: [{job, title, level, xp, …, vehicle, next_vehicle, kinds}]}`.
pub fn work(payload: &Value) {
    let mut rows = Vec::new();
    for w in list(payload, "list") {
        let mut r = row(w, &["job", "title", "level", "xp", "next_xp", "bonus_pct", "orders", "rating", "rating_n", "hour_max", "licence", "profession", "has_licence"]);
        let car = |k: &str, f: &str| w.get(k).map_or(String::new(), |v| scalar(v.get(f)));
        // F10 0.48.32 shows the vehicles' names; the models beside them.
        r.extend([
            ("vehicle".to_string(), car("vehicle", "name")),
            ("vehicle_model".to_string(), car("vehicle", "model")),
            ("next_vehicle".to_string(), car("next_vehicle", "name")),
            ("next_vehicle_model".to_string(), car("next_vehicle", "model")),
            ("next_vehicle_level".to_string(), car("next_vehicle", "level")),
        ]);
        // The kinds of orders, a line each as F10 reads them: `kind = id|level|open|title`.
        for k in list(w, "kinds") {
            let open = if k.get("open").and_then(Value::as_bool).unwrap_or(false) { "1" } else { "0" };
            let line = format!("{}|{}|{open}|{}", scalar(k.get("id")), scalar(k.get("level")), scalar(k.get("title")));
            r.push(("kind".to_string(), line));
        }
        let job = scalar(w.get("job"));
        rows.push(("rp_work", r));
        for k in list(w, "kinds") {
            let mut r = vec![("job".to_string(), job.clone())];
            r.extend(row(k, &["id", "title", "level", "open"]));
            rows.push(("rp_work_kind", r));
        }
    }
    state(|s| s.work = rows);
}

/// `[rp]`'s `mech_seq` (grows with each `mech`).
pub fn rp_keys() -> String {
    state(|s| format!("mech_seq={}\njob_hired={}\njob_hired_title={}\n", s.mech_seq, s.hired.0, s.hired.1))
}

/// The sections: `[rp_work]`, `[rp_work_kind]`, `[rp_job_order]`, `[rp_job_contract]`, `[rp_job_route]`,
/// `[rp_mech_call]` (with `dist_m` from `me` when known), `[rp_mech]`.
pub fn sections(me: Option<[f32; 3]>) -> String {
    state(|s| {
        let mut t = String::new();
        let mut put = |name: &str, r: &Row| {
            t.push_str(&format!("[{name}]\n"));
            for (k, v) in r {
                t.push_str(&format!("{k}={v}\n"));
            }
        };
        for (name, r) in s.work.iter().chain(&s.orders).chain(&s.employer) {
            put(name, r);
        }
        for (r, at) in &s.mech_calls {
            let mut r = r.clone();
            if let (Some(at), Some(me)) = (at, me)
                && let Some(d) = r.iter_mut().find(|(k, _)| k == "dist_m")
            {
                d.1 = format!("{:.0}", ((at[0] - me[0]).powi(2) + (at[1] - me[1]).powi(2)).sqrt());
            }
            let (x, y) = at.map_or((String::new(), String::new()), |p| (format!("{:.1}", p[0]), format!("{:.1}", p[1])));
            r.extend([("x".to_string(), x), ("y".to_string(), y)]);
            put("rp_mech_call", &r);
        }
        if let Some(r) = &s.mech {
            put("rp_mech", r);
        }
        t
    })
}

/// Lists asked for, answered by the list itself (no `ok`).
pub fn is_list(op: &str) -> bool {
    matches!(op, "work" | "job_orders" | "mech_calls")
}

/// F10's orders of the jobs, as server ops: `None` when `cmd` is none of them; `Err`: refused at
/// once. `get` reads the order's fields.
pub fn request(cmd: &str, get: &dyn Fn(&str) -> String) -> Option<Result<(&'static str, Value), String>> {
    let id = |k: &str| get(k).parse::<u64>().ok();
    let r = match cmd {
        "rp_work" => Ok(("work", json!({}))),
        "rp_job_orders" => Ok(("job_orders", json!({}))),
        "rp_job_vehicle" => Ok(("job_vehicle", json!({}))),
        "rp_job_quit" => Ok(("job_quit", json!({}))),
        "rp_job_skip" => Ok(("job_skip", json!({}))),
        // A button of the employer's window, as the server named it.
        "rp_employer_do" => {
            let job = get("job");
            match get("do").as_str() {
                "quit" => Ok(("job_quit", json!({}))),
                "stop" => Ok(("job_stop", json!({}))),
                "vehicle" => Ok(("job_vehicle", json!({}))),
                // The taxi: a cab of the park, or one's own car.
                car @ ("rent" | "own") => Ok(("taxi_duty", json!({ "on": true, "car": car }))),
                _ if job.is_empty() => Err("no_such_job".into()),
                "hire" => Ok(("job_hire", json!({ "job": job }))),
                // What is brought is handed over by the same order at the base.
                "start" | "unload" => Ok(("job_start", json!({ "job": job }))),
                _ => Err("bad_kind".into()),
            }
        }
        "rp_mech_calls" => Ok(("mech_calls", json!({}))),
        "rp_mech_cancel" => Ok(("mech_cancel", json!({}))),
        // Another order instead of this one: a kind, a contract (a number) or a route.
        "rp_job_take" => {
            let (kind, contract, route) = (get("kind"), get("contract"), get("route"));
            if !contract.is_empty() {
                id("contract").map(|c| ("job_take", json!({ "contract": c }))).ok_or_else(|| "no_contract".to_string())
            } else if !route.is_empty() {
                Ok(("job_take", json!({ "route": route })))
            } else if !kind.is_empty() {
                Ok(("job_take", json!({ "kind": kind })))
            } else {
                Err("no_kind".into())
            }
        }
        "rp_mech_call" => {
            let kind = Some(get("kind").to_ascii_lowercase()).filter(|k| !k.is_empty()).unwrap_or_else(|| "repair".into());
            if kind != "repair" && kind != "tow" {
                Err("bad_kind".into())
            } else {
                let mut v = json!({ "kind": kind });
                let (vehicle, text) = (get("vehicle"), get("text"));
                match vehicle.parse::<i64>() {
                    Ok(n) => v["vehicle"] = json!(n),
                    Err(_) if !vehicle.is_empty() => return Some(Err("no_vehicle".into())),
                    Err(_) => {}
                }
                if !text.trim().is_empty() {
                    v["text"] = json!(text);
                }
                Ok(("mech_call", v))
            }
        }
        "rp_mech_accept" => id("id").map(|id| ("mech_accept", json!({ "id": id }))).ok_or_else(|| "no_call".to_string()),
        "rp_job_rate" => {
            let job = get("job").to_ascii_lowercase();
            let stars = id("stars").filter(|s| (1..=5).contains(s));
            let tip = get("tip");
            let tip = if tip.is_empty() { Some(0) } else { tip.parse::<i64>().ok().filter(|t| (0..=1000).contains(t)) };
            match (job.as_str(), id("id"), stars, tip) {
                ("taxi" | "mechanic", Some(id), Some(stars), Some(tip)) => {
                    let mut v = json!({ "job": job, "id": id, "stars": stars });
                    if tip > 0 {
                        v["tip"] = json!(tip);
                    }
                    Ok(("job_rate", v))
                }
                ("taxi" | "mechanic", None, _, _) => Err("no_call".into()),
                ("taxi" | "mechanic", _, None, _) => Err("bad_stars".into()),
                ("taxi" | "mechanic", _, _, None) => Err("bad_tip".into()),
                _ => Err("bad_kind".into()),
            }
        }
        _ => return None,
    };
    Some(r)
}

/// What the player plays while a job's point's key is held (`point.anim`): an in-place scenario of
/// the game's (its hash, Kerosene's scenario list «Work & Chores»), or nothing when none fits.
pub fn scenario_of(anim: &str) -> Option<u32> {
    match anim {
        // «Stand Clipboard Inventory (Male)»
        "parcel" => Some(0xD5BA_327D),
        // «Stand Sweep with Dustpan (Male)»
        "garbage" => Some(0x5D59_F505),
        // «Stand Hammer Wall (Male)»
        "build" => Some(0x9315_BEAD),
        // «Stand Drill Wall (Male)»
        "repair" => Some(0x4EDF_0519),
        // «Fishing (Male)»
        "fish" => Some(0x9BD4_50A8),
        // «Stand Rake (Male)»
        "harvest" => Some(0x37B1_4947),
        // `chop`, `bags`: none of the game's fits.
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn get<'a>(pairs: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> String + 'a {
        move |k: &str| pairs.iter().find(|(n, _)| *n == k).map(|(_, v)| v.to_string()).unwrap_or_default()
    }

    #[test]
    fn the_jobs_orders_become_the_servers_ops() {
        let r = |cmd: &str, pairs: &[(&str, &str)]| request(cmd, &get(pairs));
        assert_eq!(r("rp_work", &[]), Some(Ok(("work", json!({})))));
        assert_eq!(r("rp_job_orders", &[]), Some(Ok(("job_orders", json!({})))));
        assert_eq!(r("rp_job_vehicle", &[]), Some(Ok(("job_vehicle", json!({})))));
        assert_eq!(r("rp_job_take", &[("kind", "fragile")]), Some(Ok(("job_take", json!({ "kind": "fragile" })))));
        assert_eq!(r("rp_job_take", &[("contract", "17")]), Some(Ok(("job_take", json!({ "contract": 17 })))));
        assert_eq!(r("rp_job_take", &[("contract", "x")]), Some(Err("no_contract".into())));
        assert_eq!(r("rp_job_take", &[("route", "city")]), Some(Ok(("job_take", json!({ "route": "city" })))));
        assert_eq!(r("rp_job_take", &[]), Some(Err("no_kind".into())));
        assert_eq!(r("rp_mech_call", &[]), Some(Ok(("mech_call", json!({ "kind": "repair" })))));
        assert_eq!(r("rp_mech_call", &[("kind", "tow"), ("vehicle", "7"), ("text", "Заглохла")]), Some(Ok(("mech_call", json!({ "kind": "tow", "vehicle": 7, "text": "Заглохла" })))));
        assert_eq!(r("rp_mech_call", &[("kind", "fly")]), Some(Err("bad_kind".into())));
        assert_eq!(r("rp_mech_call", &[("vehicle", "seven")]), Some(Err("no_vehicle".into())));
        assert_eq!(r("rp_mech_accept", &[("id", "4")]), Some(Ok(("mech_accept", json!({ "id": 4 })))));
        assert_eq!(r("rp_mech_accept", &[]), Some(Err("no_call".into())));
        assert_eq!(r("rp_mech_cancel", &[]), Some(Ok(("mech_cancel", json!({})))));
        assert_eq!(r("rp_job_rate", &[("job", "taxi"), ("id", "5"), ("stars", "5"), ("tip", "50")]), Some(Ok(("job_rate", json!({ "job": "taxi", "id": 5, "stars": 5, "tip": 50 })))));
        assert_eq!(r("rp_job_rate", &[("job", "mechanic"), ("id", "5"), ("stars", "3")]), Some(Ok(("job_rate", json!({ "job": "mechanic", "id": 5, "stars": 3 })))));
        assert_eq!(r("rp_job_rate", &[("job", "taxi"), ("id", "5"), ("stars", "6")]), Some(Err("bad_stars".into())));
        assert_eq!(r("rp_job_rate", &[("job", "taxi"), ("id", "5"), ("stars", "4"), ("tip", "5000")]), Some(Err("bad_tip".into())));
        assert_eq!(r("rp_job_rate", &[("job", "bus"), ("id", "5"), ("stars", "4")]), Some(Err("bad_kind".into())));
        assert_eq!(r("rp_job_start", &[]), None, "crate::rp's own");
        assert!(is_list("work") && is_list("job_orders") && !is_list("job_take"));
    }

    #[test]
    fn the_work_vehicle_and_repairs_wait_for_the_fiber() {
        let _one = crate::rp::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        reset();
        job_vehicle(&json!({ "job": "trucker", "model": "Hauler", "name": "Hauler", "plate": "WORK123", "pos": [10.0, 20.0, null], "trailer": "trailers2", "again": false }));
        assert_eq!(
            take_car(),
            Some(CarAsk::Make(Car { job: "trucker".into(), model: "hauler".into(), name: "Hauler".into(), plate: "WORK123".into(), at: [10.0, 20.0], z: None, trailer: Some("trailers2".into()), again: false, preset: None, park: false, kerb: false }))
        );
        assert_eq!(take_car(), None, "once");
        job_vehicle(&json!({ "job": "garbage", "model": "tiptruck", "plate": "WORK1", "pos": [1.0, 2.0, 3.0], "trailer": null, "again": true }));
        job_vehicle(&json!({ "job": "garbage", "gone": true }));
        assert_eq!(take_car(), Some(CarAsk::Gone), "a gone replaces the car not yet made");
        job_vehicle(&json!({ "job": "garbage", "model": "bad model!", "pos": [1.0, 2.0, null] }));
        job_vehicle(&json!({ "job": "garbage", "model": "biff" }));
        assert_eq!(take_car(), None, "no model, no place: nothing");
        vehicle_repair(&json!({ "id": 9, "pos": [5.0, 6.0, 7.0] }));
        vehicle_repair(&json!({ "id": 10 }));
        let fix = |id: &str, at, mechanic, breakdown| Some(Repair { id: id.into(), at, mechanic, breakdown });
        assert_eq!(take_repair(), fix("9", Some(([5.0, 6.0], Some(7.0))), false, false));
        assert_eq!(take_repair(), fix("10", None, false, false));
        vehicle_repair(&json!({ "id": 11, "pos": [5.0, 6.0, null], "mechanic": true, "breakdown": true }));
        assert_eq!(take_repair(), fix("11", Some(([5.0, 6.0], None)), true, true));
        // A city's call's car: put by the road, then taken away, in the order told.
        breakdown(&json!({ "id": 11, "model": "primo", "name": "Primo", "pos": [5.0, 6.0, 7.0] }));
        breakdown(&json!({ "id": 11, "gone": true, "after_s": 45 }));
        breakdown(&json!({ "id": 12, "model": "no such!", "pos": [5.0, 6.0, 7.0] }));
        let Some(BrokenAsk::Make { id, car }) = take_broken() else { panic!("no car") };
        assert_eq!((id.as_str(), car.model.as_str(), car.at, car.park, car.kerb), ("11", "primo", [5.0, 6.0], true, true));
        assert_eq!(take_broken(), Some(BrokenAsk::Gone { id: "11".into(), after_s: 45 }));
        assert_eq!(take_broken(), None);
        assert_eq!(take_repair(), None);
        assert_eq!(scenario_of("fish"), Some(0x9BD4_50A8));
        assert_eq!(scenario_of("chop"), None);
        assert_eq!(scenario_of(""), None);
        reset();
    }

    #[test]
    fn the_mechanic_the_orders_and_work_go_to_status_ini() {
        let _one = crate::rp::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        reset();
        mech_calls(&json!({ "list": [{ "id": 4, "kind": "repair", "title": "Ремонт", "name": "Анна Смирнова", "pos": [3.0, 4.0, null],
            "dist_m": 120, "age_s": 10, "npc": false, "fee": 300, "text": "Не заводится", "vehicle": "Pegassi" }] }));
        mech(&json!({ "state": "accepted", "id": 4, "kind": "repair", "pos": [3.0, 4.0, null], "client": { "name": "Анна Смирнова" },
            "mechanic": { "uid": "u1", "name": "Иван Петров" }, "vehicle": { "id": 7, "name": "Pegassi" } }));
        job_orders(&json!({ "job": "trucker", "level": 2,
            "list": [{ "kind": "fragile", "title": "Хрупкий", "level": 2, "mult_pct": 140, "xp": 4, "fragile": true, "urgent": false, "limit_kmh": null, "rating": null, "open": true }],
            "contracts": [{ "id": 17, "business": "Порт", "from": "dock", "from_name": "Док", "to": "Порт", "kind": "heavy", "title": "Тяжёлый", "level": 3, "pay": 900, "left_s": 600, "open": false }],
            "routes": [{ "id": "city", "title": "№ 1", "level": 1, "stops": 9, "open": true }] }));
        work(&json!({ "list": [{ "job": "bus", "title": "Водитель автобуса", "level": 3, "xp": 520, "next_xp": 750, "bonus_pct": 20, "orders": 40,
            "rating": 4.5, "rating_n": 12, "hour_max": 6000, "licence": "car", "profession": null, "has_licence": true,
            "vehicle": { "model": "airbus", "name": "Airport Bus" }, "next_vehicle": { "model": "coach", "name": "Dashound", "level": 4 },
            "kinds": [{ "id": "passengers", "title": "Пассажиры", "level": 1, "open": true }] }] }));
        let t = sections(Some([0.0, 0.0, 0.0]));
        assert!(t.contains("[rp_work]\njob=bus\ntitle=Водитель автобуса\nlevel=3\nxp=520\nnext_xp=750\nbonus_pct=20\norders=40\nrating=4.5\nrating_n=12\nhour_max=6000\nlicence=car\nprofession=\nhas_licence=1\nvehicle=Airport Bus\nvehicle_model=airbus\nnext_vehicle=Dashound\nnext_vehicle_model=coach\nnext_vehicle_level=4\nkind=passengers|1|1|Пассажиры\n"), "{t}");
        assert!(t.contains("[rp_work_kind]\njob=bus\nid=passengers\ntitle=Пассажиры\nlevel=1\nopen=1\n"), "{t}");
        assert!(t.contains("[rp_job_order]\njob=trucker\nkind=fragile\ntitle=Хрупкий\nlevel=2\nmult_pct=140\nxp=4\nfragile=1\nurgent=0\nlimit_kmh=\nrating=\nopen=1\n"), "{t}");
        assert!(t.contains("[rp_job_contract]\nid=17\nbusiness=Порт\nfrom=dock\nfrom_name=Док\nto=Порт\nkind=heavy\ntitle=Тяжёлый\nlevel=3\npay=900\nleft_s=600\nopen=0\n"), "{t}");
        assert!(t.contains("[rp_job_route]\nid=city\ntitle=№ 1\nlevel=1\nstops=9\nopen=1\n"), "{t}");
        assert!(t.contains("[rp_mech_call]\nid=4\nkind=repair\ntitle=Ремонт\nname=Анна Смирнова\ndist_m=5\nage_s=10\nnpc=0\nfee=300\ntext=Не заводится\nvehicle=Pegassi\nx=3.0\ny=4.0\n"), "{t}");
        assert!(t.contains("[rp_mech]\nstate=accepted\nid=4\nkind=repair\nx=3.0\ny=4.0\nclient=Анна Смирнова\nmechanic=Иван Петров\nmechanic_uid=u1\nvehicle_id=7\nvehicle=Pegassi\nfee=\nrate=\n"), "{t}");
        assert_eq!(rp_keys(), "mech_seq=1\njob_hired=\njob_hired_title=\n");
        // The mechanic's shift over: the calls go, the last `mech` stays.
        shift(None);
        let t = sections(None);
        assert!(!t.contains("[rp_mech_call]") && t.contains("[rp_mech]"), "{t}");
        reset();
    }

    #[test]
    fn the_employers_window_opens_by_its_key_and_changes_in_place() {
        let _one = crate::rp::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        reset();
        crate::places::reset();
        let window = |open: bool, hired: bool, shift: Value| {
            json!({ "id": "builder_ocean", "place": "Стройка", "job": "builder", "title": "Строитель", "boss": "Прораб", "about": "Берёте материалы.",
                "pay": "$45 за место", "hour_max": 6000, "level": 1, "bonus_pct": 0, "vehicle": null, "hired": hired, "other_title": null, "shift": shift,
                "needs": [{ "id": "car", "title": "Права на машину", "ok": false, "hint": "Купить в мэрии" }],
                "buttons": [{ "do": "hire", "title": "Устроиться", "on": false, "why": "Нужно: права", "confirm": "" }], "open": open })
        };
        employer(&window(true, false, Value::Null));
        assert_eq!(crate::places::rp_keys(), "open=employer\nopen_seq=1\nopen_id=builder_ocean\n");
        let t = sections(None);
        assert!(t.contains("[rp_employer]\nid=builder_ocean\nplace=Стройка\njob=builder\ntitle=Строитель\nboss=Прораб\nabout=Берёте материалы.\npay=$45 за место\nhour_max=6000\nlevel=1\nbonus_pct=0\nvehicle=\nhired=0\nother_title=\non_shift=0\nearned=\ndeliveries=\ncarried=\npending=\n"), "{t}");
        assert!(t.contains("[rp_employer_need]\nid=car\ntitle=Права на машину\nok=0\nhint=Купить в мэрии\n"), "{t}");
        assert!(t.contains("[rp_employer_button]\ndo=hire\ntitle=Устроиться\non=0\nwhy=Нужно: права\nconfirm=\n"), "{t}");
        // After a button: the same page, not opened again.
        employer(&window(false, true, json!({ "earned": 45, "deliveries": 1, "carried": 0, "pending": 0 })));
        assert_eq!(crate::places::rp_keys(), "open=employer\nopen_seq=1\nopen_id=builder_ocean\n");
        let t = sections(None);
        assert!(t.contains("hired=1\nother_title=\non_shift=1\nearned=45\n") && t.matches("[rp_employer]").count() == 1, "{t}");
        employed(&json!({ "job": "builder", "title": "Строитель", "place": "builder_ocean", "since": 1 }));
        assert!(rp_keys().ends_with("job_hired=builder\njob_hired_title=Строитель\n"));
        employed(&json!({ "job": null }));
        assert!(rp_keys().ends_with("job_hired=\njob_hired_title=\n"));
        // A base's key as the server gives it to a mod with the window.
        let u = crate::places::use_of(&json!({ "action": "employer", "job": "builder", "label": "Строитель: поговорить о работе — зажмите E" }), "").unwrap();
        assert_eq!((u.action, u.menu, crate::places::as_now_in(&u, Some("builder")).action), ("employer", false, "employer"));
        let r = |c: &str, f: &[(&str, &str)]| request(c, &|k| f.iter().find(|x| x.0 == k).map_or(String::new(), |x| x.1.to_string()));
        for (what, op) in [("hire", "job_hire"), ("start", "job_start"), ("unload", "job_start")] {
            assert_eq!(r("rp_employer_do", &[("do", what), ("job", "bus")]), Some(Ok((op, json!({ "job": "bus" })))));
        }
        for (what, op) in [("quit", "job_quit"), ("stop", "job_stop"), ("vehicle", "job_vehicle")] {
            assert_eq!(r("rp_employer_do", &[("do", what)]), Some(Ok((op, json!({})))));
        }
        for car in ["rent", "own"] {
            assert_eq!(r("rp_employer_do", &[("do", car), ("job", "taxi")]), Some(Ok(("taxi_duty", json!({ "on": true, "car": car })))));
        }
        job_vehicle(&json!({ "job": "taxi", "model": "stanierg2", "preset": 0x56C5_5834u32, "park": true, "plate": "TAXI001", "pos": [1.0, 2.0, 3.0], "trailer": null, "again": false }));
        let Some(CarAsk::Make(cab)) = take_car() else { panic!("no cab") };
        assert_eq!((cab.model.as_str(), cab.preset, cab.park), ("stanierg2", Some(0x56C5_5834), true));
        assert_eq!(r("rp_employer_do", &[("do", "dance"), ("job", "bus")]), Some(Err("bad_kind".into())));
        assert_eq!(r("rp_job_quit", &[]), Some(Ok(("job_quit", json!({})))));
        assert_eq!(r("rp_job_skip", &[]), Some(Ok(("job_skip", json!({})))));
        // A wreck is told once.
        assert_eq!(take_out(), None);
        wrecked();
        assert_eq!(take_out(), Some(("job_vehicle", json!({ "lost": true }))));
        assert_eq!(take_out(), None);
        reset();
        crate::places::reset();
    }
}
