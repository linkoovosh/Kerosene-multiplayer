//! LinkoArts: the RP server's civil jobs, deeper (server-core rp-civil-jobs: `jobs.rs`, `work.rs`,
//! `taxi.rs`), the contract «РП-работы-глубже-договор-15.12.md».
//!
//! * `job_vehicle {job, model, name, plate, pos, trailer, again}`: the shift's work vehicle, put at
//!   `pos` by the fiber (`game::jobcar_act`); `job_vehicle {job, gone: true}`: taken away, once the
//!   player is out of it.
//! * `vehicle_repair {id, pos}`: the vehicle nearest `pos` (within [`REPAIR_REACH`]), else the one
//!   the player sits in, repaired by the fiber.
//! * `mech_calls`, `mech`, `job_orders`, `work`: `status.ini`'s `[rp_mech_call]`, `[rp_mech]`,
//!   `[rp_job_order]`, `[rp_job_contract]`, `[rp_job_route]`, `[rp_work]` and `[rp_work_kind]`.
//! * F10's orders ([`request`]): `rp_work`, `rp_job_orders`, `rp_job_take`, `rp_job_vehicle`,
//!   `rp_mech_call`, `rp_mech_accept`, `rp_mech_cancel`, `rp_job_rate`.
//! * What a job's point plays while its key is held ([`scenario_of`]).
//!
//! No natives here.

use std::sync::Mutex;

use serde_json::{Value, json};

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
}

/// What the fiber is asked to do with the work vehicle.
#[derive(Debug, Clone, PartialEq)]
pub enum CarAsk {
    Make(Car),
    Gone,
}

/// A repair asked for: the call's id and where.
pub type Repair = (String, Option<([f32; 2], Option<f32>)>);

type Row = Vec<(String, String)>;

#[derive(Default)]
struct State {
    /// The last ask not yet taken by the fiber (a `gone` replaces a car not yet made).
    car: Option<CarAsk>,
    repairs: Vec<Repair>,
    /// `mech_calls.list`: each call and its place.
    mech_calls: Vec<(Row, Option<[f32; 2]>)>,
    /// The last `mech`, and how many came.
    mech: Option<Row>,
    mech_seq: u64,
    /// `job_orders` and `work`: (section, row).
    orders: Vec<(&'static str, Row)>,
    work: Vec<(&'static str, Row)>,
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
            })
        })
    };
    if let Some(ask) = ask {
        state(|s| s.car = Some(ask));
    }
}

/// The fiber: the work vehicle's next ask, once.
pub fn take_car() -> Option<CarAsk> {
    state(|s| s.car.take())
}

/// `vehicle_repair {id, pos}`.
pub fn vehicle_repair(payload: &Value) {
    let r = (scalar(payload.get("id")), crate::places::at_of(payload.get("pos")));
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
    state(|s| format!("mech_seq={}\n", s.mech_seq))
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
        for (name, r) in s.work.iter().chain(&s.orders) {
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
            Some(CarAsk::Make(Car { job: "trucker".into(), model: "hauler".into(), name: "Hauler".into(), plate: "WORK123".into(), at: [10.0, 20.0], z: None, trailer: Some("trailers2".into()), again: false }))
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
        assert_eq!(take_repair(), Some(("9".to_string(), Some(([5.0, 6.0], Some(7.0))))));
        assert_eq!(take_repair(), Some(("10".to_string(), None)));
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
        assert_eq!(rp_keys(), "mech_seq=1\n");
        // The mechanic's shift over: the calls go, the last `mech` stays.
        shift(None);
        let t = sections(None);
        assert!(!t.contains("[rp_mech_call]") && t.contains("[rp_mech]"), "{t}");
        reset();
    }
}
