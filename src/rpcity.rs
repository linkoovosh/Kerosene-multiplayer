//! LinkoArts: an RP server's city (server-core `claude/rp-quick` 383d94c): the taxi (`taxi.rs`),
//! the police and EMS (`factions.rs`: duty, cuffs, fines), rented homes (`homes.rs`) and the phone
//! (`phone.rs`: contacts, SMS, calls to the services on duty).
//!
//! * In: `char`'s `faction`, `rank`, `rank_title`, `on_duty`, `home`; `taxi`, `taxi_calls`, `cuffed`,
//!   `faction`, `homes`, `contacts`, `sms`, `dispatch`.
//! * Out: the build's `rp_*` orders ([`request`]), sent and answered as `crate::rp`'s are.
//! * `status.ini`: keys in `[rp]` ([`rp_keys`]) and sections of their own ([`sections`]).
//! * The map (the fiber, `rp_act`): a taxi's pick-up for its driver, the calls of the last
//!   [`DISPATCH_SHOWN`], the home ([`marks`]).
//!
//! No natives here.

use std::collections::VecDeque;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

/// How long a call to the services stays marked on the map.
pub const DISPATCH_SHOWN: Duration = Duration::from_secs(600);
/// How many calls and SMS `status.ini` keeps.
const DISPATCH_MOST: usize = 20;
const SMS_MOST: usize = 20;
/// The services a call goes to.
pub const SERVICES: [&str; 5] = ["police", "ems", "fire", "ranger", "taxi"];

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Taxi {
    pub state: String,
    pub id: String,
    /// `driver` or `passenger`: which this player is.
    pub role: String,
    /// The other one's name.
    pub other: String,
    pub at: Option<[f32; 2]>,
    pub fare: Option<i64>,
    pub message: String,
    /// LinkoArts (rp-civil-jobs): the tariff (`economy`, `comfort`, `business`) and its title; a ride
    /// for the city (`npc`: its passenger is no player), where to (`place`, `to`), and whether the
    /// ride may be rated now (`rate`).
    pub tariff: String,
    pub tariff_title: String,
    pub npc: bool,
    pub to: String,
    pub to_at: Option<[f32; 2]>,
    pub rate: bool,
}

/// A call for a driver on duty (`taxi_calls.list`).
#[derive(Debug, Clone, PartialEq, Default)]
struct TaxiCall {
    id: String,
    name: String,
    at: Option<[f32; 2]>,
    dist: Option<i64>,
    age: Option<i64>,
    /// rp-civil-jobs: the tariff, and a ride for the city (`npc`) with where to and its fare.
    tariff: String,
    tariff_title: String,
    npc: bool,
    to: String,
    fare: Option<i64>,
}

#[derive(Debug, Clone, PartialEq)]
struct Dispatch {
    seq: u64,
    service: String,
    name: String,
    passport: String,
    at: Option<[f32; 2]>,
    text: String,
    when: u64,
    seen: Instant,
    /// What it is about (`fire`, `crash`, `water`, `park`), when the server says.
    kind: String,
    /// The server keeps the call (`call`: its number) and marks it itself (`rp_panel`'s `calls`).
    kept: bool,
}

#[derive(Debug, Clone, PartialEq)]
struct Sms {
    seq: u64,
    id: String,
    passport: String,
    name: String,
    text: String,
    when: u64,
}

#[derive(Default)]
struct State {
    faction: String,
    rank: Option<i64>,
    rank_title: String,
    on_duty: bool,
    /// The rented home: id, name, place, paid until (unix s).
    home: Option<(String, String, Option<[f32; 2]>, Option<i64>)>,
    cuffed: Option<String>,
    taxi: Option<Taxi>,
    taxi_calls: Vec<TaxiCall>,
    dispatches: VecDeque<Dispatch>,
    dispatch_seq: u64,
    sms: VecDeque<Sms>,
    sms_seq: u64,
    homes: Vec<(String, String, Option<[f32; 2]>, Option<i64>)>,
    homes_days_max: Option<i64>,
    contacts: Vec<(String, String, String)>,
    faction_title: String,
    /// The faction online: uid, name, passport, rank, on duty.
    faction_online: Vec<(String, String, String, Option<i64>, bool)>,
    /// The server has the taxi and the phone (`welcome.rp.taxi`, server-core 383d94c on).
    taxi_there: bool,
    /// This player drives a taxi (asked for, and confirmed by the server's `ok`).
    taxi_duty: bool,
    taxi_duty_asked: Option<bool>,
    /// `taxi_shift`: the car on duty (`rent`, `own`), the rent of a cab, whose cab it is.
    taxi_car: String,
    taxi_rent: Option<i64>,
    taxi_company: String,
    /// The unit on duty (`char.unit`: the fire service's `engine`, `rescue`, the rangers' `park`, `trail`).
    unit: String,
    unit_title: String,
    /// `welcome.rp.season` (`summer` / `winter`): the rangers' winter cars.
    season: String,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);

fn state<T>(f: impl FnOnce(&mut State) -> T) -> T {
    let mut guard = STATE.lock().unwrap_or_else(|e| e.into_inner());
    f(guard.get_or_insert_with(State::default))
}

fn line(v: &str) -> String {
    v.chars().filter(|c| !c.is_control()).take(200).collect()
}

fn text_of(v: &Value, k: &str) -> String {
    match v.get(k) {
        Some(Value::String(t)) => line(t),
        Some(Value::Number(n)) => n.to_string(),
        _ => String::new(),
    }
}

fn place(v: Option<&Value>) -> Option<[f32; 2]> {
    let a = v?.as_array()?;
    let p = [a.first()?.as_f64()? as f32, a.get(1)?.as_f64()? as f32];
    p.iter().all(|x| x.is_finite()).then_some(p)
}

fn num(v: Option<i64>) -> String {
    v.map_or(String::new(), |n| n.to_string())
}

fn xy(p: Option<[f32; 2]>) -> (String, String) {
    p.map_or((String::new(), String::new()), |p| (format!("{:.1}", p[0]), format!("{:.1}", p[1])))
}

/// Out of the RP server: nothing of its city stays.
pub fn reset() {
    state(|s| *s = State::default());
}

/// `welcome.rp`: whether the server has the city's taxi (and with it the phone).
pub fn welcome(rp: &Value) {
    state(|s| {
        s.taxi_there = rp.get("taxi").is_some_and(Value::is_object);
        s.season = text_of(rp, "season");
    });
}

/// Whether the server has the city (its `welcome.rp` said so, or a `taxi` came).
pub fn there() -> bool {
    state(|s| s.taxi_there)
}

/// An order of the city answered (`crate::rp::answered`): a taxi's duty asked for is so now.
pub fn answered(cmd: &str, ok: bool) {
    if cmd == "rp_taxi_duty" {
        state(|s| {
            if let Some(on) = s.taxi_duty_asked.take()
                && ok
            {
                s.taxi_duty = on;
            }
        });
    }
}

fn unix_now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

/// `char`'s part: the faction, the rank, the duty, the home (each only when the `char` has it).
pub fn char_fields(c: &Value) {
    state(|s| {
        if let Some(f) = c.get("faction") {
            s.faction = f.as_str().map(line).unwrap_or_default();
        }
        if let Some(r) = c.get("rank") {
            s.rank = r.as_i64();
        }
        if c.get("rank_title").is_some() {
            s.rank_title = text_of(c, "rank_title");
        }
        if let Some(d) = c.get("on_duty").and_then(Value::as_bool) {
            s.on_duty = d;
        }
        if c.get("unit").is_some() {
            s.unit = text_of(c, "unit");
            s.unit_title = text_of(c, "unit_title");
        }
        if let Some(h) = c.get("home") {
            s.home = h.is_object().then(|| (text_of(h, "id"), text_of(h, "name"), place(h.get("pos")), h.get("until").and_then(Value::as_i64)));
        }
    });
}

/// `cuffed {active, by: {uid, name}}`.
pub fn cuffed(payload: &Value) {
    let on = payload.get("active").and_then(Value::as_bool) == Some(true);
    let by = payload.get("by").map_or(String::new(), |b| text_of(b, "name"));
    state(|s| s.cuffed = on.then_some(by));
}

/// On duty in a service whose cars carry a light bar (`crate::police`): the police, the medics,
/// the firemen. The server passes the lights on only from those it knows to be.
pub fn service_on_duty() -> bool {
    state(|s| s.on_duty && matches!(s.faction.as_str(), "police" | "ems" | "fire"))
}

/// This player's service (its id, empty without one) and whether they are on duty.
pub fn service() -> (String, bool) {
    state(|s| (s.faction.clone(), s.on_duty))
}

/// Whether this player is in handcuffs now (the fiber holds them).
pub fn is_cuffed() -> bool {
    state(|s| s.cuffed.is_some())
}

/// The taxi ride this player is in now (`crate::game`'s city passenger), if any.
pub fn taxi_ride() -> Option<Taxi> {
    state(|s| s.taxi.clone())
}

/// `taxi {state, id, passenger: {uid, name}, driver: {uid, name} | null, pos, fare?, message?,
/// tariff?, tariff_title?, npc?, to?, place?, rate?}`; `me`: this player's RP name (which side of it
/// they are). A ride for the city (`npc`) is always this player's to drive; its `riding` and `done`
/// carry neither side, nor the tariff: the ride's earlier ones say them.
pub fn taxi(payload: &Value, me: &str) {
    let name = |k: &str| payload.get(k).map_or(String::new(), |p| text_of(p, "name"));
    let (passenger, driver) = (name("passenger"), name("driver"));
    let npc = payload.get("npc").and_then(Value::as_bool) == Some(true);
    let role = if npc {
        "driver"
    } else if !me.is_empty() && passenger == me || driver.is_empty() {
        "passenger"
    } else {
        "driver"
    };
    let other = if role == "passenger" { driver } else { passenger };
    // `to`: the place's position (a ride for the city), or its name.
    let to = payload.get("to");
    let mut t = Taxi {
        state: text_of(payload, "state"),
        id: text_of(payload, "id"),
        role: role.to_string(),
        other,
        at: place(payload.get("pos")),
        fare: payload.get("fare").and_then(Value::as_i64),
        message: text_of(payload, "message"),
        tariff: text_of(payload, "tariff"),
        tariff_title: text_of(payload, "tariff_title"),
        npc,
        // `riding`'s `place` names its `to` (an `accepted`'s names the pick-up).
        to: match to {
            Some(Value::String(t)) => line(t),
            Some(Value::Array(_)) => text_of(payload, "place"),
            _ => String::new(),
        },
        to_at: place(to),
        rate: payload.get("rate").and_then(Value::as_bool) == Some(true),
    };
    state(|s| {
        s.taxi_there = true;
        // The same ride: what this message leaves out is kept.
        if let Some(was) = s.taxi.as_ref().filter(|w| w.id == t.id && !t.id.is_empty()) {
            for (new, old) in [(&mut t.other, &was.other), (&mut t.tariff, &was.tariff), (&mut t.tariff_title, &was.tariff_title), (&mut t.to, &was.to)] {
                if new.is_empty() {
                    *new = old.clone();
                }
            }
            t.at = t.at.or(was.at);
            t.to_at = t.to_at.or(was.to_at);
        }
        s.taxi = Some(t);
    });
}

/// `taxi_calls {list: [{id, name, pos, dist_m, age_s, tariff, tariff_title, npc, to?, fare?}]}` (a
/// driver on duty).
pub fn taxi_calls(payload: &Value) {
    let list = payload.get("list").and_then(Value::as_array).cloned().unwrap_or_default();
    let calls = list
        .iter()
        .map(|c| TaxiCall {
            id: text_of(c, "id"),
            name: text_of(c, "name"),
            at: place(c.get("pos")),
            dist: c.get("dist_m").and_then(Value::as_f64).map(|d| d.round() as i64),
            age: c.get("age_s").and_then(Value::as_i64),
            tariff: text_of(c, "tariff"),
            tariff_title: text_of(c, "tariff_title"),
            npc: c.get("npc").and_then(Value::as_bool) == Some(true),
            to: text_of(c, "to"),
            fare: c.get("fare").and_then(Value::as_i64),
        })
        .collect();
    state(|s| {
        // Only a driver on duty is sent them.
        s.taxi_duty = true;
        s.taxi_calls = calls;
    });
}

/// `taxi_shift {on, car: "rent"|"own", rent, company}`: the duty as the server has it, however it
/// began or ended (the employer's window ends it too).
pub fn taxi_shift(payload: &Value) {
    state(|s| {
        s.taxi_duty = payload.get("on").and_then(Value::as_bool) == Some(true);
        s.taxi_car = text_of(payload, "car");
        s.taxi_rent = payload.get("rent").and_then(Value::as_i64);
        s.taxi_company = text_of(payload, "company");
        if !s.taxi_duty {
            s.taxi_calls.clear();
        }
    });
}

/// `faction {id, title, rank, rank_title, on_duty, online: [{uid, name, rank, on_duty}]}`.
pub fn faction(payload: &Value) {
    let online = payload.get("online").and_then(Value::as_array).cloned().unwrap_or_default();
    state(|s| {
        s.faction = payload.get("id").and_then(Value::as_str).map(line).unwrap_or_default();
        s.faction_title = text_of(payload, "title");
        s.rank = payload.get("rank").and_then(Value::as_i64).or(s.rank);
        if payload.get("rank_title").is_some() {
            s.rank_title = text_of(payload, "rank_title");
        }
        if let Some(d) = payload.get("on_duty").and_then(Value::as_bool) {
            s.on_duty = d;
        }
        s.faction_online = online
            .iter()
            .map(|m| (text_of(m, "uid"), text_of(m, "name"), text_of(m, "passport"), m.get("rank").and_then(Value::as_i64), m.get("on_duty").and_then(Value::as_bool) == Some(true)))
            .collect();
    });
}

/// `homes {list: [{id, name, pos, price_day}], mine, days_max}`.
pub fn homes(payload: &Value) {
    let list = payload.get("list").and_then(Value::as_array).cloned().unwrap_or_default();
    state(|s| {
        s.homes = list.iter().map(|h| (text_of(h, "id"), text_of(h, "name"), place(h.get("pos")), h.get("price_day").and_then(Value::as_i64))).collect();
        s.homes_days_max = payload.get("days_max").and_then(Value::as_i64);
        if let Some(m) = payload.get("mine") {
            // `until`, else `left_s` from now.
            let until = m.get("until").and_then(Value::as_i64).or_else(|| m.get("left_s").and_then(Value::as_i64).map(|l| unix_now() + l));
            s.home = m.is_object().then(|| (text_of(m, "id"), text_of(m, "name"), place(m.get("pos")), until));
        }
    });
}

/// `contacts {list: [{passport, name, note}]}`.
pub fn contacts(payload: &Value) {
    let list = payload.get("list").and_then(Value::as_array).cloned().unwrap_or_default();
    state(|s| s.contacts = list.iter().map(|c| (text_of(c, "passport"), text_of(c, "name"), text_of(c, "note"))).collect());
}

/// `sms {id, from: {passport, name}, text, at}`: kept, and said in the chat.
pub fn sms(payload: &Value) {
    let from = payload.get("from").cloned().unwrap_or(Value::Null);
    let m = Sms { seq: 0, id: text_of(payload, "id"), passport: text_of(&from, "passport"), name: text_of(&from, "name"), text: text_of(payload, "text"), when: payload.get("at").and_then(Value::as_u64).unwrap_or(0) };
    let said = format!("{} ({}): {}", m.name, m.passport, m.text);
    state(|s| {
        if s.sms.iter().any(|x| x.id == m.id && !m.id.is_empty()) {
            return;
        }
        s.sms_seq += 1;
        s.sms.push_back(Sms { seq: s.sms_seq, ..m });
        while s.sms.len() > SMS_MOST {
            s.sms.pop_front();
        }
    });
    crate::chat::local("info", "SMS", &said);
}

/// `dispatch {service, from: {uid, name, passport}, pos, text, at}`: a call for this player's
/// service: kept, marked on the map for a while, said in the chat.
pub fn dispatch(payload: &Value, now: Instant) {
    let from = payload.get("from").cloned().unwrap_or(Value::Null);
    let service = text_of(payload, "service");
    let d = Dispatch {
        seq: 0,
        service: service.clone(),
        name: text_of(&from, "name"),
        passport: text_of(&from, "passport"),
        at: place(payload.get("pos")),
        text: text_of(payload, "text"),
        when: payload.get("at").and_then(Value::as_u64).unwrap_or(0),
        seen: now,
        kind: text_of(payload, "kind"),
        kept: payload.get("call").is_some_and(|c| !c.is_null()),
    };
    let title = call_title(&service, &d.kind);
    let name = if d.name.is_empty() { "Диспетчер" } else { d.name.as_str() };
    let said = format!("{}: {}", name, if d.text.is_empty() { "без слов" } else { &d.text });
    state(|s| {
        s.dispatch_seq += 1;
        s.dispatches.push_back(Dispatch { seq: s.dispatch_seq, ..d });
        while s.dispatches.len() > DISPATCH_MOST {
            s.dispatches.pop_front();
        }
    });
    crate::chat::local("warn", title, &said);
}

/// A call's name by its service and what it is about (`kind`, the fire service's and the park's).
pub fn call_title(service: &str, kind: &str) -> &'static str {
    match (service, kind) {
        (_, "fire") => "Пожар",
        (_, "crash") => "ДТП",
        (_, "water") => "Спасение на воде",
        (_, "park") | ("ranger", _) => "Вызов рейнджеров",
        ("police", _) => "Вызов полиции",
        ("ems", _) => "Вызов медиков",
        ("fire", _) => "Вызов пожарных",
        ("taxi", _) => "Вызов такси",
        ("mechanic", _) => "Вызов механика",
        ("lawyer", _) => "Вызов адвоката",
        ("news", _) => "Вызов СМИ",
        _ => "Вызов",
    }
}

/// The id of the home rented, if one is.
pub fn home_id() -> Option<String> {
    state(|s| s.home.as_ref().map(|h| h.0.clone()))
}

/// The homes as places (`crate::places`): the one rented, then those to rent with their price.
pub fn home_places() -> Vec<crate::places::Place> {
    state(|s| {
        let place = |id: &str, name: &str, at: [f32; 2], sign: String| crate::places::Place {
            id: id.to_string(),
            kind: "home".into(),
            name: name.to_string(),
            sign,
            at,
            z: None,
            radius: 3.0,
            reach: None,
            kind_title: String::new(),
            btype: String::new(),
            use_: None,
        };
        let mut out = Vec::new();
        if let Some((id, name, Some(at), _)) = &s.home {
            out.push(place(id, name, *at, "Ваше жильё".into()));
        }
        for (id, name, at, price) in &s.homes {
            if let Some(at) = at
                && !out.iter().any(|p| p.id == *id)
            {
                let sign = price.map_or("Аренда: Home › Жильё".to_string(), |p| format!("${p}/сутки — аренда: Home › Жильё"));
                out.push(place(id, name, *at, sign));
            }
        }
        out
    })
}

/// What goes on the map now: (kind, place, name). Kinds: `taxi` (the pick-up, for its driver, until
/// the ride begins), `police` / `ems` / `taxi_call` (a call of the last [`DISPATCH_SHOWN`]), `home`.
pub fn marks(now: Instant) -> Vec<(&'static str, [f32; 2], String)> {
    state(|s| {
        let mut out = Vec::new();
        if let Some(t) = &s.taxi
            && t.role == "driver"
            && t.state == "accepted"
            && let Some(at) = t.at
        {
            out.push(("taxi", at, format!("Пассажир {}", t.other)));
        }
        // A call the server keeps is marked by its own list (`rp_panel`'s `calls`) until it is closed.
        for d in s.dispatches.iter().filter(|d| !d.kept && now < d.seen + DISPATCH_SHOWN) {
            if let Some(at) = d.at {
                let kind = match d.service.as_str() {
                    "police" => "police",
                    "ems" => "ems",
                    "fire" => "fire",
                    "ranger" => "ranger",
                    _ => "taxi_call",
                };
                out.push((kind, at, d.name.clone()));
            }
        }
        if let Some((_, name, Some(at), _)) = &s.home {
            out.push(("home", *at, name.clone()));
        }
        out
    })
}

/// `[rp]`'s keys: the faction and the duty, cuffs, the home, the taxi.
pub fn rp_keys() -> String {
    state(|s| {
        let mut t = format!("taxi={}\ntaxi_duty={}\nphone={}\n", u8::from(s.taxi_there), u8::from(s.taxi_duty), u8::from(s.taxi_there));
        t.push_str(&format!(
            "faction={}\nfaction_title={}\nrank={}\nrank_title={}\non_duty={}\ncuffed={}\ncuffed_by={}\n",
            s.faction,
            line(&s.faction_title),
            num(s.rank),
            line(&s.rank_title),
            u8::from(s.on_duty),
            u8::from(s.cuffed.is_some()),
            line(s.cuffed.as_deref().unwrap_or_default())
        ));
        let (hid, hname, hp, huntil) = s.home.clone().unwrap_or_default();
        let (hx, hy) = xy(hp);
        let left = huntil.map(|u| (u - unix_now()).max(0));
        t.push_str(&format!(
            "home_id={}\nhome_name={}\nhome_x={hx}\nhome_y={hy}\nhome_until={}\nhome_left_s={}\nhomes_days_max={}\n",
            line(&hid),
            line(&hname),
            num(huntil),
            num(left),
            num(s.homes_days_max)
        ));
        let taxi = s.taxi.clone().unwrap_or_default();
        let (tx, ty) = xy(taxi.at);
        t.push_str(&format!(
            "taxi_state={}\ntaxi_id={}\ntaxi_role={}\ntaxi_other={}\ntaxi_x={tx}\ntaxi_y={ty}\ntaxi_fare={}\ntaxi_message={}\n",
            line(&taxi.state),
            line(&taxi.id),
            taxi.role,
            line(&taxi.other),
            num(taxi.fare),
            line(&taxi.message)
        ));
        // rp-civil-jobs: the tariff, a ride for the city and where to, the rating open.
        let (to_x, to_y) = xy(taxi.to_at);
        t.push_str(&format!(
            "taxi_tariff={}\ntaxi_tariff_title={}\ntaxi_npc={}\ntaxi_to={}\ntaxi_to_x={to_x}\ntaxi_to_y={to_y}\ntaxi_rate={}\n",
            line(&taxi.tariff),
            line(&taxi.tariff_title),
            u8::from(taxi.npc),
            line(&taxi.to),
            u8::from(taxi.rate)
        ));
        t.push_str(&format!("taxi_car={}\ntaxi_rent={}\ntaxi_company={}\n", line(&s.taxi_car), num(s.taxi_rent), line(&s.taxi_company)));
        t.push_str(&format!("sms_seq={}\ndispatch_seq={}\n", s.sms_seq, s.dispatch_seq));
        t.push_str(&format!("unit={}\nunit_title={}\nseason={}\n", line(&s.unit), line(&s.unit_title), line(&s.season)));
        t
    })
}

/// The sections: `[rp_taxi_call]`, `[rp_dispatch]`, `[rp_sms]`, `[rp_home]`, `[rp_contact]`,
/// `[rp_member]` (F10 0.48.24's contract).
pub fn sections() -> String {
    state(|s| {
        let mut t = String::new();
        for c in &s.taxi_calls {
            let (x, y) = xy(c.at);
            t.push_str(&format!("[rp_taxi_call]\nid={}\nname={}\nx={x}\ny={y}\ndist_m={}\nage_s={}\n", line(&c.id), line(&c.name), num(c.dist), num(c.age)));
            t.push_str(&format!(
                "tariff={}\ntariff_title={}\nnpc={}\nto={}\nfare={}\n",
                line(&c.tariff),
                line(&c.tariff_title),
                u8::from(c.npc),
                line(&c.to),
                num(c.fare)
            ));
        }
        for d in &s.dispatches {
            let (x, y) = xy(d.at);
            t.push_str(&format!(
                "[rp_dispatch]\nseq={}\nservice={}\nname={}\npassport={}\nx={x}\ny={y}\ntext={}\nat={}\nkind={}\ntitle={}\n",
                d.seq,
                line(&d.service),
                line(&d.name),
                line(&d.passport),
                line(&d.text),
                d.when,
                line(&d.kind),
                call_title(&d.service, &d.kind)
            ));
        }
        for m in &s.sms {
            t.push_str(&format!("[rp_sms]\nseq={}\nid={}\nfrom={}\nname={}\ntext={}\nat={}\n", m.seq, line(&m.id), line(&m.passport), line(&m.name), line(&m.text), m.when));
        }
        for (id, name, p, price) in &s.homes {
            let (x, y) = xy(*p);
            t.push_str(&format!("[rp_home]\nid={}\nname={}\nx={x}\ny={y}\nprice_day={}\n", line(id), line(name), num(*price)));
        }
        for (passport, name, note) in &s.contacts {
            t.push_str(&format!("[rp_contact]\npassport={}\nname={}\nnote={}\n", line(passport), line(name), line(note)));
        }
        for (uid, name, passport, rank, duty) in &s.faction_online {
            t.push_str(&format!("[rp_member]\nuid={}\nname={}\npassport={}\nrank={}\non_duty={}\n", line(uid), line(name), line(passport), num(*rank), u8::from(*duty)));
        }
        t
    })
}

/// The build's orders of the city, as server ops: `None` when `cmd` is none of them; `Err`: refused
/// at once. `get` reads the order's fields; `near` is the players near, nearest first (uid, name).
pub fn request(
    cmd: &str,
    get: &dyn Fn(&str) -> String,
    near: &[(String, String, f32)],
    tags: &std::collections::HashMap<String, String>,
) -> Option<Result<(&'static str, Value), String>> {
    let on = || matches!(get("on").as_str(), "1" | "yes" | "true" | "on");
    // A player: `uid`, else by passport (the names over heads carry it), else the one named
    // (`name`), else the nearest.
    let who = || -> Result<String, String> {
        let (uid, name, passport) = (get("uid"), get("name").to_lowercase(), get("passport"));
        let found = if !uid.is_empty() {
            return Ok(uid);
        } else if !passport.is_empty() {
            let mark = format!("№{passport}");
            return tags.iter().find(|(_, t)| t.ends_with(&mark)).map(|(u, _)| u.clone()).ok_or_else(|| "no_player".to_string());
        } else if !name.is_empty() {
            near.iter().find(|(_, n, _)| n.to_lowercase().contains(&name))
        } else {
            near.first()
        };
        found.map(|(u, _, _)| u.clone()).ok_or_else(|| "too_far".to_string())
    };
    let int = |k: &str| get(k).parse::<i64>().ok();
    let r = match cmd {
        "rp_duty" => Ok(("duty", json!({ "on": on() }))),
        "rp_faction" => Ok(("faction", json!({}))),
        "rp_faction_invite" => who().map(|uid| ("faction_invite", json!({ "uid": uid }))),
        "rp_faction_rank" => match int("rank") {
            Some(rank) if (1..=5).contains(&rank) => Ok(("faction_rank", json!({ "passport": get("passport"), "rank": rank }))),
            _ => Err("bad_rank".into()),
        },
        "rp_faction_kick" => Ok(("faction_kick", json!({ "passport": get("passport") }))),
        "rp_cuff" => who().map(|uid| ("cuff", json!({ "uid": uid }))),
        // The convoy (world-sync's contract): lead a cuffed one, put them in one's car, take them out.
        "rp_escort" => who().map(|uid| ("escort", json!({ "uid": uid, "on": on() }))),
        "rp_seat" => who().map(|uid| ("seat", json!({ "uid": uid }))),
        "rp_unseat" => who().map(|uid| ("unseat", json!({ "uid": uid }))),
        // `/uncuff имя причина` (`line`): whom and why in one.
        "rp_uncuff" => {
            let line = get("line");
            let found = if line.is_empty() { who().map(|u| (u, get("reason"))) } else {
                let (uid, why) = crate::cuffs::who_and_why(&line, near);
                uid.map(|u| (u, why)).ok_or_else(|| "too_far".to_string())
            };
            found.map(|(uid, why)| ("uncuff", if why.is_empty() { json!({ "uid": uid }) } else { json!({ "uid": uid, "reason": why }) }))
        }
        "rp_police_fine" => match int("amount").filter(|a| *a > 0) {
            None => Err("bad_amount".into()),
            Some(amount) => {
                let reason = get("reason");
                if reason.is_empty() {
                    Err("no_reason".into())
                } else {
                    who().map(|uid| ("police_fine", json!({ "uid": uid, "amount": amount, "reason": reason })))
                }
            }
        },
        "rp_sms" => {
            let (to, text) = (get("to"), get("text"));
            if to.is_empty() || !to.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
                Err("no_passport".into())
            } else if text.trim().is_empty() {
                Err("empty".into())
            } else {
                Ok(("sms", json!({ "to": to, "text": text })))
            }
        }
        "rp_call" => {
            let service = get("service").to_lowercase();
            // The merged server takes the services' own (`police`, `ems`, `fire`, `ranger`, `taxi`,
            // `mechanic`) and any faction's (`lawyer`, `news`, `calls.rs`): it says `bad_service`
            // itself; here only a name that cannot be one is refused.
            if !service.is_empty() && service.len() <= 24 && service.bytes().all(|b| b.is_ascii_lowercase() || b == b'_') {
                // What it is about, for the fire service (`fire`, `crash`, `water`); the server
                // sends it to those who answer such calls.
                let kind = get("kind").to_lowercase();
                let mut call = json!({ "service": service, "text": get("text") });
                if !kind.is_empty() && kind.len() <= 16 && kind.bytes().all(|b| b.is_ascii_lowercase()) {
                    call["kind"] = json!(kind);
                }
                Ok(("call", call))
            } else {
                Err("bad_service".into())
            }
        }
        "rp_taxi_duty" => {
            let want = on();
            state(|s| s.taxi_duty_asked = Some(want));
            // Which car, when it is said; else the server asks (its window).
            match get("car").to_ascii_lowercase().as_str() {
                car @ ("rent" | "own") if want => Ok(("taxi_duty", json!({ "on": true, "car": car }))),
                _ => Ok(("taxi_duty", json!({ "on": want }))),
            }
        }
        // rp-civil-jobs: `tariff=economy|comfort|business`; none: the server's own (economy).
        "rp_taxi_call" => match get("tariff").to_ascii_lowercase().as_str() {
            "" => Ok(("taxi_call", json!({}))),
            t @ ("economy" | "comfort" | "business") => Ok(("taxi_call", json!({ "tariff": t }))),
            _ => Err("bad_tariff".into()),
        },
        "rp_taxi_accept" => match int("id") {
            Some(id) => Ok(("taxi_accept", json!({ "id": id }))),
            None => Err("no_call".into()),
        },
        "rp_taxi_end" => Ok(("taxi_end", json!({}))),
        "rp_taxi_cancel" => Ok(("taxi_cancel", json!({}))),
        "rp_homes" => Ok(("homes", json!({}))),
        "rp_rent" => match int("days").filter(|d| *d > 0) {
            Some(days) if !get("id").is_empty() => Ok(("rent", json!({ "id": get("id"), "days": days }))),
            _ => Err("bad_days".into()),
        },
        "rp_rent_end" => Ok(("rent_end", json!({}))),
        "rp_contacts" => Ok(("contacts", json!({}))),
        "rp_contact_add" => {
            let mut v = json!({ "passport": get("passport") });
            if !get("note").is_empty() {
                v["note"] = json!(get("note"));
            }
            Ok(("contact_add", v))
        }
        "rp_contact_remove" => Ok(("contact_remove", json!({ "passport": get("passport") }))),
        _ => return None,
    };
    Some(r)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn get<'a>(pairs: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> String + 'a {
        move |k: &str| pairs.iter().find(|(n, _)| *n == k).map(|(_, v)| v.to_string()).unwrap_or_default()
    }

    #[test]
    fn the_citys_orders_become_the_servers_ops() {
        let near = vec![("u2".to_string(), "Анна".to_string(), 2.0), ("u3".to_string(), "Борис".to_string(), 4.0)];
        let tags: std::collections::HashMap<String, String> = [("u3".to_string(), "Борис · №974115".to_string())].into();
        let r = |cmd: &str, pairs: &[(&str, &str)]| request(cmd, &get(pairs), &near, &tags);
        assert_eq!(r("rp_cuff", &[]), Some(Ok(("cuff", json!({ "uid": "u2" })))), "the nearest");
        assert_eq!(r("rp_uncuff", &[("name", "бор")]), Some(Ok(("uncuff", json!({ "uid": "u3" })))));
        assert_eq!(request("rp_cuff", &get(&[]), &[], &tags), Some(Err("too_far".into())));
        assert_eq!(r("rp_police_fine", &[("passport", "974115"), ("amount", "50"), ("reason", "Шум")]), Some(Ok(("police_fine", json!({ "uid": "u3", "amount": 50, "reason": "Шум" })))), "by passport");
        assert_eq!(r("rp_cuff", &[("passport", "000000")]), Some(Err("no_player".into())));
        assert_eq!(r("rp_police_fine", &[("amount", "300"), ("reason", "Парковка")]), Some(Ok(("police_fine", json!({ "uid": "u2", "amount": 300, "reason": "Парковка" })))));
        assert_eq!(r("rp_police_fine", &[("amount", "300")]), Some(Err("no_reason".into())));
        assert_eq!(r("rp_sms", &[("to", "123456"), ("text", "Привет")]), Some(Ok(("sms", json!({ "to": "123456", "text": "Привет" })))));
        assert_eq!(r("rp_sms", &[("to", "12 34"), ("text", "x")]), Some(Err("no_passport".into())));
        assert_eq!(r("rp_call", &[("service", "EMS"), ("text", "Ранен")]), Some(Ok(("call", json!({ "service": "ems", "text": "Ранен" })))));
        assert_eq!(r("rp_call", &[("service", "fire"), ("kind", "Crash"), ("text", "Две машины")]), Some(Ok(("call", json!({ "service": "fire", "kind": "crash", "text": "Две машины" })))));
        assert_eq!(r("rp_call", &[("service", "ranger")]), Some(Ok(("call", json!({ "service": "ranger", "text": "" })))));
        // Any faction's is the server's to take or refuse (`calls.rs`); a name that cannot be one is refused here.
        assert_eq!(r("rp_call", &[("service", "lawyer"), ("text", "Нужна защита")]), Some(Ok(("call", json!({ "service": "lawyer", "text": "Нужна защита" })))));
        assert_eq!(r("rp_call", &[("service", "Mechanic")]), Some(Ok(("call", json!({ "service": "mechanic", "text": "" })))));
        assert_eq!(r("rp_call", &[("service", "")]), Some(Err("bad_service".into())));
        assert_eq!(r("rp_call", &[("service", "полиция")]), Some(Err("bad_service".into())));
        assert_eq!(r("rp_duty", &[("on", "1")]), Some(Ok(("duty", json!({ "on": true })))));
        assert_eq!(r("rp_taxi_accept", &[("id", "4")]), Some(Ok(("taxi_accept", json!({ "id": 4 })))));
        assert_eq!(r("rp_rent", &[("id", "break_inn"), ("days", "3")]), Some(Ok(("rent", json!({ "id": "break_inn", "days": 3 })))));
        assert_eq!(r("rp_rent", &[("id", "break_inn"), ("days", "0")]), Some(Err("bad_days".into())));
        assert_eq!(r("rp_fly", &[]), None);
    }

    #[test]
    fn the_city_goes_to_status_ini_and_the_map() {
        let _rp = crate::rp::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _chat = crate::chat::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        reset();
        let now = Instant::now();
        char_fields(&json!({ "faction": "police", "rank": 2, "rank_title": "Офицер", "on_duty": true, "home": { "id": "break_inn", "name": "Мотель «Брейк Инн»", "pos": [10.0, 20.0, null], "until": 1797400000 } }));
        let k = rp_keys();
        assert!(k.starts_with("taxi=0\ntaxi_duty=0\nphone=0\nfaction=police\nfaction_title=\nrank=2\nrank_title=Офицер\non_duty=1\ncuffed=0\ncuffed_by=\nhome_id=break_inn\nhome_name=Мотель «Брейк Инн»\nhome_x=10.0\nhome_y=20.0\nhome_until=1797400000\nhome_left_s="), "{k}");
        welcome(&json!({ "taxi": { "base": 30 } }));
        assert!(rp_keys().starts_with("taxi=1\ntaxi_duty=0\nphone=1\n"));
        // A driver on duty: asked, then confirmed.
        let _ = request("rp_taxi_duty", &get(&[("on", "1")]), &[], &Default::default());
        assert!(rp_keys().contains("taxi_duty=0"), "not before the server says");
        answered("rp_taxi_duty", true);
        assert!(rp_keys().contains("taxi_duty=1"));
        // The taxi: the driver's pick-up marked until the ride begins.
        taxi(&json!({ "state": "accepted", "id": 4, "passenger": { "uid": "u2", "name": "Анна Смирнова" }, "driver": { "uid": "u1", "name": "Иван Петров" }, "pos": [5.0, 6.0, 7.0] }), "Иван Петров");
        assert!(rp_keys().contains("taxi_state=accepted\ntaxi_id=4\ntaxi_role=driver\ntaxi_other=Анна Смирнова\ntaxi_x=5.0\ntaxi_y=6.0\n"));
        assert_eq!(marks(now), vec![("taxi", [5.0, 6.0], "Пассажир Анна Смирнова".to_string()), ("home", [10.0, 20.0], "Мотель «Брейк Инн»".to_string())]);
        taxi(&json!({ "state": "riding", "id": 4, "passenger": { "name": "Анна Смирнова" }, "driver": { "name": "Иван Петров" }, "pos": [5.0, 6.0, 7.0] }), "Иван Петров");
        assert_eq!(marks(now).len(), 1, "riding: the pick-up is gone");
        taxi(&json!({ "state": "waiting", "id": 5, "passenger": { "name": "Иван Петров" }, "driver": null, "pos": [1.0, 2.0, 0.0] }), "Иван Петров");
        assert!(rp_keys().contains("taxi_role=passenger"));
        // A call to the police: marked a while, in the chat and [rp_dispatch].
        dispatch(&json!({ "service": "police", "from": { "uid": "u9", "name": "Пётр Иванов", "passport": "999000" }, "pos": [30.0, 40.0, 0.0], "text": "Грабят!", "at": 1797300000 }), now);
        assert!(marks(now).iter().any(|m| m.0 == "police" && m.1 == [30.0, 40.0]));
        assert!(!marks(now + DISPATCH_SHOWN).iter().any(|m| m.0 == "police"), "a while only");
        assert!(sections().contains("[rp_dispatch]\nseq=1\nservice=police\nname=Пётр Иванов\npassport=999000\nx=30.0\ny=40.0\ntext=Грабят!\nat=1797300000\n"));
        assert!(crate::chat::status_text(true).contains("Пётр Иванов: Грабят!"));
        // An SMS: once even if sent again (the next sign-in's inbox).
        let m = json!({ "id": 11, "from": { "passport": "999000", "name": "Пётр Иванов" }, "text": "Встретимся?", "at": 1797300100 });
        sms(&m);
        sms(&m);
        assert_eq!(sections().matches("[rp_sms]").count(), 1);
        assert!(sections().contains("[rp_sms]\nseq=1\nid=11\nfrom=999000\nname=Пётр Иванов\ntext=Встретимся?\nat=1797300100\n"));
        assert!(rp_keys().contains("sms_seq=1\ndispatch_seq=1\n"));
        // Cuffs.
        cuffed(&json!({ "active": true, "by": { "uid": "u1", "name": "Офицер Иванов" } }));
        assert!(is_cuffed() && rp_keys().contains("cuffed=1\ncuffed_by=Офицер Иванов\n"));
        cuffed(&json!({ "active": false }));
        assert!(!is_cuffed());
        // Lists.
        homes(&json!({ "list": [{ "id": "break_inn", "name": "Брейк Инн", "pos": [1.0, 2.0, null], "price_day": 150 }], "mine": null, "days_max": 14 }));
        contacts(&json!({ "list": [{ "passport": "999000", "name": "Пётр Иванов", "note": "сосед" }] }));
        faction(&json!({ "id": "police", "title": "Полиция", "rank": 2, "rank_title": "Офицер", "on_duty": false, "online": [{ "uid": "u1", "name": "Иван Петров", "passport": "123456", "rank": 2, "on_duty": false }] }));
        let st = sections();
        assert!(st.contains("[rp_home]\nid=break_inn\nname=Брейк Инн\nx=1.0\ny=2.0\nprice_day=150\n"), "{st}");
        assert!(st.contains("[rp_contact]\npassport=999000\nname=Пётр Иванов\nnote=сосед\n"));
        assert!(st.contains("[rp_member]\nuid=u1\nname=Иван Петров\npassport=123456\nrank=2\non_duty=0\n"));
        let k = rp_keys();
        assert!(k.contains("faction_title=Полиция") && k.contains("on_duty=0") && k.contains("home_id=\n") && k.contains("homes_days_max=14"), "{k}");
        reset();
    }

    #[test]
    fn the_fire_services_and_the_rangers_calls_and_units() {
        let _rp = crate::rp::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _chat = crate::chat::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        reset();
        let now = Instant::now();
        welcome(&json!({ "taxi": { "base": 30 }, "season": "winter" }));
        char_fields(&json!({ "faction": "fire", "rank": 2, "rank_title": "Пожарный", "on_duty": true, "unit": "rescue", "unit_title": "Спасатели" }));
        assert!(rp_keys().contains("unit=rescue\nunit_title=Спасатели\nseason=winter\n"), "{}", rp_keys());
        // A `char` without the unit (an older server's, or a part of it) leaves it as it is.
        char_fields(&json!({ "rank": 3 }));
        assert!(rp_keys().contains("unit=rescue\n"));
        char_fields(&json!({ "unit": null, "unit_title": null }));
        assert!(rp_keys().contains("unit=\nunit_title=\n"));
        // A fire the dispatcher tells of: kept by the server (`call`), so marked by its list, not here.
        dispatch(&json!({ "service": "fire", "kind": "fire", "call": 4, "from": { "uid": null, "name": "Диспетчер", "passport": null }, "pos": [30.0, 40.0, 0.0], "text": "Горит: АЗС", "at": 1797300000 }), now);
        assert!(marks(now).is_empty());
        assert!(sections().contains("[rp_dispatch]\nseq=1\nservice=fire\nname=Диспетчер\npassport=\nx=30.0\ny=40.0\ntext=Горит: АЗС\nat=1797300000\nkind=fire\ntitle=Пожар\n"), "{}", sections());
        // One an older server does not keep is marked here, as the police's are.
        dispatch(&json!({ "service": "ranger", "from": { "name": "Анна Смирнова" }, "pos": [1.0, 2.0, 0.0], "text": "Заблудилась" }), now);
        assert_eq!(marks(now), vec![("ranger", [1.0, 2.0], "Анна Смирнова".to_string())]);
        assert_eq!([("fire", "crash"), ("fire", "water"), ("fire", ""), ("ranger", ""), ("police", "park"), ("ems", ""), ("navy", "")].map(|(s, k)| call_title(s, k)), ["ДТП", "Спасение на воде", "Вызов пожарных", "Вызов рейнджеров", "Вызов рейнджеров", "Вызов медиков", "Вызов"]);
        reset();
    }

    #[test]
    fn a_taxis_tariff_and_a_ride_for_the_city() {
        let _rp = crate::rp::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        reset();
        // rp-civil-jobs: a player's call and the city's offer, with their tariffs.
        taxi_calls(&json!({ "list": [
            { "uid": "u2", "name": "Анна Смирнова", "id": 4, "pos": [5.0, 6.0, 7.0], "dist_m": 120.4, "age_s": 10, "tariff": "business", "tariff_title": "Бизнес", "npc": false },
            { "id": 9, "uid": "", "name": "Пассажир у «Пристани»", "pos": [1.0, 2.0, null], "dist_m": 300, "age_s": 0, "tariff": "economy", "tariff_title": "Эконом", "npc": true, "to": "Колесо обозрения", "fare": 240 }
        ] }));
        let st = sections();
        assert!(st.contains("[rp_taxi_call]\nid=4\nname=Анна Смирнова\nx=5.0\ny=6.0\ndist_m=120\nage_s=10\ntariff=business\ntariff_title=Бизнес\nnpc=0\nto=\nfare=\n"), "{st}");
        assert!(st.contains("[rp_taxi_call]\nid=9\nname=Пассажир у «Пристани»\nx=1.0\ny=2.0\ndist_m=300\nage_s=0\ntariff=economy\ntariff_title=Эконом\nnpc=1\nto=Колесо обозрения\nfare=240\n"), "{st}");
        // The city's ride: this player drives it; `riding` and `done` keep what they leave out.
        taxi(&json!({ "state": "accepted", "id": 9, "npc": true, "tariff": "economy", "tariff_title": "Эконом", "passenger": { "name": "Пассажир" },
            "driver": { "uid": "u1", "name": "Иван Петров" }, "pos": [1.0, 2.0, null], "place": "Пристань" }), "Иван Петров");
        assert!(rp_keys().contains("taxi_state=accepted\ntaxi_id=9\ntaxi_role=driver\ntaxi_other=Пассажир\n"));
        taxi(&json!({ "state": "riding", "id": 9, "npc": true, "to": [30.0, 40.0, null], "place": "Колесо обозрения" }), "Иван Петров");
        let k = rp_keys();
        assert!(k.contains("taxi_state=riding\ntaxi_id=9\ntaxi_role=driver\ntaxi_other=Пассажир\ntaxi_x=1.0\ntaxi_y=2.0\n"), "{k}");
        assert!(k.contains("taxi_tariff=economy\ntaxi_tariff_title=Эконом\ntaxi_npc=1\ntaxi_to=Колесо обозрения\ntaxi_to_x=30.0\ntaxi_to_y=40.0\ntaxi_rate=0\n"), "{k}");
        taxi(&json!({ "state": "done", "id": 9, "npc": true, "fare": 260 }), "Иван Петров");
        assert!(rp_keys().contains("taxi_fare=260\n") && rp_keys().contains("taxi_tariff=economy\n"));
        // A player's ride over: the passenger may rate it.
        taxi(&json!({ "state": "done", "id": 4, "passenger": { "name": "Иван Петров" }, "driver": { "name": "Анна Смирнова" }, "pos": [5.0, 6.0, 7.0],
            "tariff": "comfort", "tariff_title": "Комфорт", "tariff_pct": 150, "fare": 500, "rate": true }), "Иван Петров");
        let k = rp_keys();
        assert!(k.contains("taxi_role=passenger\ntaxi_other=Анна Смирнова\n") && k.contains("taxi_npc=0\ntaxi_to=\ntaxi_to_x=\ntaxi_to_y=\ntaxi_rate=1\n"), "{k}");
        let r = |pairs: &[(&str, &str)]| request("rp_taxi_call", &get(pairs), &[], &Default::default());
        assert_eq!(r(&[]), Some(Ok(("taxi_call", json!({})))), "an older F10's: as before");
        assert_eq!(r(&[("tariff", "business")]), Some(Ok(("taxi_call", json!({ "tariff": "business" })))));
        assert_eq!(r(&[("tariff", "x")]), Some(Err("bad_tariff".into())));
        reset();
    }
}
