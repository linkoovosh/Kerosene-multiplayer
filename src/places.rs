//! LinkoArts: the RP server's places in the world (the owner, 15.12: «в самой игре отмечать места,
//! что куда доставлять и что где нужно сделать и какую клавишу зажать … летающие таблички»).
//!
//! A place is where something is done: a job's point, a home, a hospital, a shop.  Each is drawn
//! by the fiber (`game::places_act`): a mark on the map, a ring on the ground of its radius, a
//! sign over it (its name and what is done there) seen from [`SIGN_RANGE`] metres, and, for one
//! with something to do, the key to hold in the corner while the player is in the ring.  Held to
//! the end, the place's own op goes to the server, which checks the distance itself.
//!
//! Where they come from (world-sync's contract, «РП-места-таблички-клавиши-мод-договор-15.12.md»):
//! * `welcome.rp.places` and `places {list}` (the whole list again): `{id, kind, name, pos: [x, y,
//!   z|null], radius, sign, action, args, key, hold_ms, prompt}`;
//! * the shift's point (`job.point`, `crate::rp`), with the same `action`, `key`, `hold_ms`,
//!   `prompt` when its delivery is made by a key (`job_deliver`);
//! * the homes to rent (`homes`, `crate::rpcity`) and the one rented;
//! * the businesses (`kind: "business"`, `action: "biz"`, `menu: true`; `crate::rpbiz`): E held at
//!   one opens its page in Home / F10 (`[rp] open=biz`, `open_id`) and asks the server for its card.

use serde_json::{Value, json};
use std::sync::Mutex;

/// How far round the player the places are looked at each time, metres (`game::places_act` draws the
/// near ones; the shift's point is routed to on the map from anywhere).
pub const SIGN_RANGE: f32 = 150.0;
/// The most places kept from the server.
/// (The merged server's welcome has 404, 15.12, and one player's list adds the criminal world's
/// own, a raid's door, the fires and the calls' places: room for twice that; more is dropped and
/// said once in the log, [`take_note`].)
const MOST: usize = 800;
/// The most distinct ops a server's places may name (each kept for the life of the game).
const MOST_OPS: usize = 64;
/// The longest a key is held, ms.
const HOLD_MOST: u64 = 16_000;

/// What is done at a place: the op sent when its key is held long enough.
#[derive(Clone, Debug, PartialEq)]
pub struct Use {
    pub action: &'static str,
    pub args: Value,
    /// The key's virtual-key code and its name as the prompt shows it.
    pub vk: u8,
    pub key: String,
    pub hold_ms: u32,
    pub prompt: String,
    /// A page of Home / F10 opened rather than an op sent (server-core's `menu`: `bank`,
    /// `licenses`, `car_shop`; a business's `biz`, whose card is asked for with it).
    pub menu: bool,
    /// LinkoArts: a job's point done on foot only (`point.foot`), and what is played while the key
    /// is held (`point.anim`, `crate::jobs::scenario_of`).
    pub foot: bool,
    pub anim: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Place {
    pub id: String,
    pub kind: String,
    pub name: String,
    /// What is done here, the sign's second line.
    pub sign: String,
    pub at: [f32; 2],
    /// The height the server gave; `None`: the fiber finds the ground.
    pub z: Option<f32>,
    pub radius: f32,
    /// How near the key works when the server says so (`reach`: a fire is put out from its edge,
    /// not from its middle); `None`: the fiber's own few metres.
    pub reach: Option<f32>,
    pub kind_title: String,
    pub use_: Option<Use>,
    /// A business's type (`btype`: fuel, bar, shop, workshop, gunshop, taxi, logistics): its icon.
    pub btype: String,
}

#[derive(Default)]
struct State {
    /// The server's own list.
    server: Vec<Place>,
    /// A line for the log (places dropped over [`MOST`]), taken by the fiber; how many were
    /// dropped last, so a list as long again is not said again.
    note: Option<String>,
    dropped: usize,
    /// Where this player stands (the fiber says), for the distances in `status.ini`.
    me: Option<[f32; 3]>,
    /// A mark asked for by F10 (`rp_mark`), for the fiber to put on the map.
    mark: Option<([f32; 2], Option<f32>, String)>,
    /// A key held to its end, for the net thread to send: (op, payload).
    used: Vec<(&'static str, Value)>,
    used_seq: u64,
    /// A page for Home / F10 to open (`[rp] open`), the place it was opened at, and how many were
    /// asked for.
    open: String,
    open_id: String,
    open_seq: u64,
    /// LinkoArts: the place the player stands in (the fiber says), for the build's «Взаимодействие»
    /// with objects (`[rp] here_*`, `rp_place_use`).
    here: Option<Place>,
    /// Where an NPC stands for a place, by the place's id (`game::npc_act` says): its feet.
    npcs: std::collections::HashMap<String, [f32; 3]>,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);
/// The player's own key for the places whose key is E (`use_key`): its code and name.
static USE_KEY: Mutex<Option<(u8, String)>> = Mutex::new(None);

/// The player's key for the places (`use_key`), in the lists read already too.
pub fn set_use_key(name: &str) {
    let code = crate::config::key_code(name);
    let key = u8::try_from(code).ok().filter(|c| *c != 0 && *c != b'E').map(|c| (c, name.trim().to_uppercase()));
    let was = std::mem::replace(&mut *USE_KEY.lock().unwrap_or_else(|e| e.into_inner()), key.clone());
    if was == key {
        return;
    }
    let old = was.map_or(b'E', |k| k.0);
    let (vk, name) = key.unwrap_or((b'E', "E".into()));
    state(|s| {
        for u in s.server.iter_mut().filter_map(|p| p.use_.as_mut()).filter(|u| u.vk == old) {
            (u.vk, u.key) = (vk, name.clone());
        }
    });
}

static OPS: Mutex<Vec<&'static str>> = Mutex::new(Vec::new());

/// LinkoArts, research only: `place_use` asked (`Multi\command.ini`), the place the player stands
/// in used as a held key would use it, once (the fiber takes it).
static PRESS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Research only: whether test orders are obeyed (`LINKOARTS_TEST_ORDERS=1` in the game's
/// environment, never set for players).
pub fn test_orders() -> bool {
    std::env::var("LINKOARTS_TEST_ORDERS").is_ok_and(|v| v == "1")
}

/// Research only: the place the player stands in is to be used once, as its key held would.
pub fn press() {
    PRESS.store(true, std::sync::atomic::Ordering::Relaxed);
}

/// The fiber: whether `place_use` was asked (taken: once).
pub fn take_press() -> bool {
    PRESS.swap(false, std::sync::atomic::Ordering::Relaxed)
}

/// LinkoArts, research only: `drive_to` asked (`x=`, `y=`): the player put in the shift's work
/// vehicle and the game's own driving takes it there (a real route the server sees, no keyboard).
static DRIVE: Mutex<Option<[f32; 2]>> = Mutex::new(None);

/// Research only: drive the work vehicle to `(x, y)`.
pub fn drive_to(x: f32, y: f32) {
    *DRIVE.lock().unwrap_or_else(|e| e.into_inner()) = Some([x, y]);
}

/// The fiber: where `drive_to` asked to go (taken: once).
pub fn take_drive() -> Option<[f32; 2]> {
    DRIVE.lock().unwrap_or_else(|e| e.into_inner()).take()
}

fn state<T>(f: impl FnOnce(&mut State) -> T) -> T {
    let mut guard = STATE.lock().unwrap_or_else(|e| e.into_inner());
    f(guard.get_or_insert_with(State::default))
}

/// One line of text for status.ini.
fn line(v: &str) -> String {
    v.replace(['\r', '\n'], " ").trim().to_string()
}

fn text_of(v: &Value, k: &str, most: usize) -> String {
    line(v.get(k).and_then(Value::as_str).unwrap_or_default()).chars().take(most).collect()
}

/// An op a server names, kept once: `[a-z0-9_]`, 1–32 characters.
fn op_of(name: &str) -> Option<&'static str> {
    if name.is_empty() || name.len() > 32 || !name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_') {
        return None;
    }
    let mut ops = OPS.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(op) = ops.iter().find(|o| **o == name) {
        return Some(op);
    }
    if ops.len() >= MOST_OPS {
        return None;
    }
    let op: &'static str = Box::leak(name.to_string().into_boxed_str());
    ops.push(op);
    Some(op)
}

/// A key's name to its virtual-key code: a letter, a digit or F1–F12 (`E` when none is given).
pub fn vk_of(key: &str) -> Option<u8> {
    let k = key.trim().to_ascii_uppercase();
    let k = if k.is_empty() { "E".to_string() } else { k };
    let b = k.as_bytes();
    match b {
        [c] if c.is_ascii_uppercase() || c.is_ascii_digit() => Some(*c),
        [b'F', rest @ ..] => std::str::from_utf8(rest).ok()?.parse::<u8>().ok().filter(|n| (1..=12).contains(n)).map(|n| 0x6F + n),
        _ => None,
    }
}

/// `action`, `args`, `key`, `hold_ms`, `prompt` of a place (or a job's point); `None` without an action.
pub fn use_of(v: &Value, fallback_prompt: &str) -> Option<Use> {
    let action = op_of(v.get("action").and_then(Value::as_str)?)?;
    let key = Some(text_of(v, "key", 4).to_ascii_uppercase()).filter(|k| !k.is_empty()).unwrap_or_else(|| "E".into());
    let vk = vk_of(&key)?;
    let own = USE_KEY.lock().unwrap_or_else(|e| e.into_inner()).clone();
    let (vk, key) = if vk == b'E' { own.unwrap_or((vk, key)) } else { (vk, key) };
    let mut args = v.get("args").filter(|a| a.is_object()).cloned().unwrap_or_else(|| json!({}));
    // server-core's job places carry the job beside the action (`job_start {job}`).
    if let Some(job) = v.get("job").and_then(Value::as_str)
        && args.get("job").is_none()
    {
        args["job"] = json!(job);
    }
    // Up to 16 s (a civil job's repair, rp-civil-jobs).
    let hold_ms = v.get("hold_ms").and_then(Value::as_u64).unwrap_or(1000).min(HOLD_MOST) as u32;
    // `prompt`, else server-core's `label` («Сдать заказ — зажмите E»), else the sign.
    let prompt = [text_of(v, "prompt", 80), text_of(v, "label", 80)].into_iter().find(|p| !p.is_empty()).unwrap_or_else(|| fallback_prompt.to_string());
    let mut menu = v.get("menu").and_then(Value::as_bool) == Some(true);
    // LinkoArts: a home one goes into (`crate::indoors`): its key sends the way in.
    let mut action = action;
    if v.get("enter").and_then(Value::as_bool) == Some(true)
        && let Some(enter) = v.get("enter_action").and_then(Value::as_str).and_then(op_of)
    {
        (action, menu, args) = (enter, false, json!({}));
    }
    let foot = v.get("foot").and_then(Value::as_bool) == Some(true);
    let anim = text_of(v, "anim", 16).to_ascii_lowercase();
    Some(Use { action, args, vk, key, hold_ms, prompt, menu, foot, anim })
}

/// `[x, y, z|null]`.
pub fn at_of(v: Option<&Value>) -> Option<([f32; 2], Option<f32>)> {
    let a = v?.as_array()?;
    let (x, y) = (a.first()?.as_f64()? as f32, a.get(1)?.as_f64()? as f32);
    let z = a.get(2).and_then(Value::as_f64).map(|z| z as f32).filter(|z| z.is_finite());
    (x.is_finite() && y.is_finite()).then_some(([x, y], z))
}

fn parse(v: &Value) -> Option<Place> {
    let id = text_of(v, "id", 64);
    let (at, z) = at_of(v.get("pos"))?;
    // server-core's delivery points (`step: "deliver"`): only the shift's own is shown, from `job`.
    if id.is_empty() || v.get("step").and_then(Value::as_str) == Some("deliver") {
        return None;
    }
    // `sign`, else server-core's `label`.
    let sign = [text_of(v, "sign", 120), text_of(v, "label", 120)].into_iter().find(|s| !s.is_empty()).unwrap_or_default();
    Some(Place {
        kind: Some(text_of(v, "kind", 24).to_ascii_lowercase()).filter(|k| !k.is_empty()).unwrap_or_else(|| "place".into()),
        name: text_of(v, "name", 80),
        radius: v.get("radius").and_then(Value::as_f64).map_or(3.0, |r| r as f32).clamp(0.5, 50.0),
        reach: v.get("reach").and_then(Value::as_f64).map(|r| (r as f32).clamp(0.5, 60.0)),
        kind_title: text_of(v, "kind_title", 40),
        btype: text_of(v, "btype", 24).to_ascii_lowercase(),
        use_: use_of(v, &sign),
        sign,
        at,
        z,
        id,
    })
}

/// `welcome.rp.places` or `places {list}`: the server's whole list, again.
pub fn set_list(list: Option<&Value>) {
    let mut places: Vec<Place> = list.and_then(Value::as_array).map_or(Vec::new(), |l| l.iter().filter_map(parse).collect());
    let dropped = places.len().saturating_sub(MOST);
    places.truncate(MOST);
    own_names(&mut places);
    state(|s| {
        if dropped > 0 && dropped != s.dropped {
            s.note = Some(format!("places: the server's list has {} places, {dropped} over the {MOST} kept: dropped", MOST + dropped));
        }
        s.dropped = dropped;
        s.server = places;
    });
}

/// Every place by a name of its own (22.12: fifteen «Тест: полиция», three «Гид штата Леонида»): one
/// without a name takes its kind's ([`title_of`]); a name several share gets the landmark nearest to
/// each after ` · `, and a number where that is still the same. A station's cars keep their models'
/// names (they are not on the map).
fn own_names(places: &mut [Place]) {
    const LANDMARKS: [&str; 9] = ["police", "hospital", "spawn", "station", "home", "ranger_station", "fire_station", "courthouse", "bank"];
    let fixed = |p: &Place| p.kind == "fleet";
    for p in places.iter_mut().filter(|p| p.name.is_empty()) {
        p.name = title_of(business_kind(&p.kind, &p.btype).unwrap_or_else(|| mark_kind(&p.kind))).to_string();
    }
    let count = |places: &[Place]| {
        let mut n = std::collections::HashMap::<String, usize>::new();
        for p in places.iter().filter(|p| !fixed(p)) {
            *n.entry(p.name.clone()).or_default() += 1;
        }
        n
    };
    let shared = count(places);
    let marks: Vec<([f32; 2], String)> =
        places.iter().filter(|p| LANDMARKS.contains(&p.kind.as_str()) && shared.get(&p.name) == Some(&1)).map(|p| (p.at, p.name.clone())).collect();
    for p in places.iter_mut().filter(|p| !fixed(p) && shared.get(&p.name).is_some_and(|n| *n > 1)) {
        let far = |at: [f32; 2]| (at[0] - p.at[0]).hypot(at[1] - p.at[1]);
        if let Some((_, by)) = marks.iter().filter(|(at, _)| far(*at) <= 1500.0).min_by(|a, b| far(a.0).total_cmp(&far(b.0))) {
            p.name = format!("{} · {by}", p.name);
        }
    }
    let shared = count(places);
    let mut seen = std::collections::HashMap::<String, usize>::new();
    for p in places.iter_mut().filter(|p| !fixed(p) && shared.get(&p.name).is_some_and(|n| *n > 1)) {
        let n = seen.entry(p.name.clone()).or_default();
        *n += 1;
        p.name = format!("{} №{n}", p.name);
    }
}

/// A kind of place in Russian (a place without a name of its own, on the map and in the world).
pub fn title_of(kind: &str) -> &'static str {
    match kind {
        "courier" => "Курьерская служба",
        "trucker" => "Грузоперевозки",
        "supply" => "Поставки",
        "bus" => "Автобусный парк",
        "garbage" => "Вывоз мусора",
        "builder" => "Стройка",
        "electrician" => "Электросети",
        "fisher" => "Рыбалка",
        "lumberjack" => "Лесозаготовка",
        "farmer" => "Ферма",
        "pilot" => "Аэродром",
        "collector" => "Инкассация",
        "mechanic" => "Автосервис",
        "job" => "Работа",
        "taxi" | "taxi_call" => "Такси",
        "police" => "Полиция",
        "police_parking" => "Служебная парковка",
        "police_dock" => "Служебный причал",
        "jail" => "Тюрьма",
        "ems" | "hospital" => "Больница",
        "fire" | "fire_station" => "Пожарная часть",
        "marina" => "Спасательный причал",
        "ranger" | "ranger_station" | "park" => "Рейнджеры",
        "hotel" => "Отель",
        "home" | "rent" => "Жильё",
        "property" => "Недвижимость",
        "garage" => "Гараж",
        "dealer" => "Автосалон",
        "bank" => "Банк",
        "atm" => "Банкомат",
        "shop" | "business" => "Магазин",
        "license" => "Лицензии",
        "exam" => "Тест",
        "lawyer" => "Адвокат",
        "court" => "Коллегия адвокатов",
        "courthouse" => "Суд",
        "apply" => "Приём заявлений",
        "spawn" => "Прибытие",
        "call" => "Вызов",
        "guide" => "Гид",
        "shack" => "Трейлер",
        "pawn" => "Ломбард",
        "crime" | "crime_money" | "heist" => "Криминал",
        "event" => "Событие",
        "barber" => "Парикмахерская",
        "store" => "Магазин 24/7",
        "gunshop" => "Оружейный магазин",
        "bar" => "Бар",
        "club" => "Клуб",
        "gym" => "Спортзал",
        "food" => "Еда",
        "fuel" => "Заправка",
        "clothes" => "Магазин одежды",
        "station" => "Вокзал",
        "studio" => "Студия",
        "news" => "СМИ",
        _ => "Место",
    }
}

/// A place's name as its sign in the world shows it: without the landmark [`own_names`] added.
pub fn short_name(name: &str) -> &str {
    name.split(" · ").next().unwrap_or(name).trim()
}

/// The fiber (`game::npc_act`): an NPC stands for the place `id` with its feet at `at`; `None`: gone.
/// The glow goes under it and the sign over its head; the key works at the place as before.
pub fn set_npc(id: &str, at: Option<[f32; 3]>) {
    state(|s| match at.filter(|p| p.iter().all(|v| v.is_finite())) {
        Some(at) => drop(s.npcs.insert(id.to_string(), at)),
        None => drop(s.npcs.remove(id)),
    });
}

/// Where the NPC of the place `id` stands, if there is one.
pub fn npc_of(id: &str) -> Option<[f32; 3]> {
    state(|s| s.npcs.get(id).copied())
}

/// What a place is to this player now.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Standing {
    /// The shift's point, the job under way, one's own service.
    Mine,
    Open,
    /// Another job's start during a shift, a service one is not in, its cars when off duty.
    Shut,
}

/// Which service a place belongs to (the server's faction ids); a hospital treats anyone.
fn service_of(p: &Place) -> Option<&'static str> {
    Some(match p.kind.as_str() {
        "police" | "police_parking" | "police_dock" => "police",
        "fire_station" | "marina" => "fire",
        "ranger_station" => "ranger",
        "court" => "lawyer",
        "news" => "news",
        "fleet" if p.id.contains("ranger") => "ranger",
        "fleet" => "fire",
        _ => return None,
    })
}

/// `shift`: the job under way; `faction` and `on_duty`: this player's service.
pub fn standing(p: &Place, shift: Option<&str>, faction: &str, on_duty: bool) -> Standing {
    if p.id == "job" {
        return Standing::Mine;
    }
    if let Some(on) = shift {
        let start = p.use_.as_ref().filter(|u| u.action == "job_start");
        let its = start.and_then(|u| u.args.get("job")).and_then(Value::as_str).unwrap_or(&p.kind);
        if its == on {
            return Standing::Mine;
        }
        if start.is_some() {
            return Standing::Shut;
        }
    }
    match service_of(p) {
        // Its cars and boats are given on duty only.
        Some(s) if s == faction && (on_duty || !matches!(p.kind.as_str(), "fleet" | "police_parking" | "police_dock")) => Standing::Mine,
        Some(_) => Standing::Shut,
        None => Standing::Open,
    }
}

/// Why nothing can be done at a place that is [`Standing::Shut`], said there instead of the key;
/// `None` where the server is to answer itself.
pub fn why_not(p: &Place, standing: Standing, faction: &str) -> Option<&'static str> {
    if standing != Standing::Shut {
        return None;
    }
    match p.use_.as_ref()?.action {
        "job_start" => Some("Сначала закончите смену"),
        "duty" | "dept_car_take" | "fleet_take" => match service_of(p)? {
            s if s == faction => Some("Сначала заступите на службу"),
            "police" => Some("Только для полиции"),
            "fire" => Some("Только для пожарных"),
            "ranger" => Some("Только для рейнджеров"),
            _ => None,
        },
        _ => None,
    }
}

/// The words under a place's name on its sign: what is done there, without the key («Курьер: взять
/// смену»); nothing when they only say the name again.
pub fn sign_line(p: &Place, shift: Option<&str>) -> String {
    let text = match p.use_.as_ref().map(|u| as_now_in(u, shift)) {
        Some(u) => u.prompt,
        None => p.sign.clone(),
    };
    let base = short_name(&p.name);
    let mut w = without_key(&text);
    for sep in [":", " —", " -"] {
        if let Some(rest) = w.strip_prefix(&format!("{base}{sep}")) {
            w = rest.trim().to_string();
        }
    }
    if w.to_lowercase() == base.to_lowercase() || w == p.name {
        return String::new();
    }
    capital(&w)
}

/// Words without the half that names the key («… — зажмите E», «Удерживайте E — …»).
fn without_key(text: &str) -> String {
    let edge = |c: char| c.is_whitespace() || "—-,:.".contains(c);
    let low = text.to_lowercase();
    // (The same length in bytes, lowered or not: Russian letters.)
    let Some(at) = ["зажмите", "удерживайте"].iter().filter_map(|k| low.find(k)).min().filter(|at| text.is_char_boundary(*at)) else {
        return text.trim().to_string();
    };
    let (before, after) = text.split_at(at);
    let pick = if before.trim_matches(edge).is_empty() { after.split_once(['—', '-', ',']).map_or("", |(_, r)| r) } else { before };
    pick.trim_matches(edge).to_string()
}

fn capital(w: &str) -> String {
    let mut c = w.chars();
    c.next().map_or(String::new(), |f| f.to_uppercase().chain(c).collect())
}

/// The places within `range` metres of `me`, and the shift's point however far: what the fiber
/// draws (only these are copied, not the whole city several times a second).
pub fn near(me: [f32; 3], range: f32) -> Vec<Place> {
    if !crate::rp::is_rp() {
        return Vec::new();
    }
    let job = crate::rp::job_place();
    let homes = crate::rpcity::home_places().into_iter().filter(|p| flat(p.at, me) <= range).collect();
    let server = state(|s| s.server.iter().filter(|p| flat(p.at, me) <= range).cloned().collect());
    let mut out = joined(server, job, homes);
    for p in &mut out {
        mine(p);
    }
    out
}

/// A line for the log, once (the fiber writes it).
pub fn take_note() -> Option<String> {
    state(|s| s.note.take())
}

pub fn reset() {
    state(|s| *s = State::default());
}

/// Every place there is now: the server's, then the shift's point and the homes (a server's own
/// place of the same id wins).
pub fn all() -> Vec<Place> {
    if !crate::rp::is_rp() {
        return Vec::new();
    }
    let job = crate::rp::job_place();
    let homes = crate::rpcity::home_places();
    let server = state(|s| s.server.clone());
    let mut out = joined(server, job, homes);
    for p in &mut out {
        mine(p);
    }
    out
}

/// LinkoArts .30 (the owner's test, 16.12: «Дом: $220 000 — зажмите E», then «Это уже ваше»): a
/// property for sale that is this player's own (`crate::rppanel::owned`) offers the owner's page
/// instead: E opens «Недвижимость» at it (`open=property`, `open_id`).
fn mine(p: &mut Place) {
    let Some(u) = p.use_.as_mut().filter(|u| u.action == "property_buy") else { return };
    if !crate::rppanel::owned(&p.id) {
        return;
    }
    u.action = "property";
    u.menu = true;
    u.args = json!({});
    u.prompt = "ваш дом: налог, продажа, гараж".into();
    p.sign = "Ваше".into();
}

fn joined(server: Vec<Place>, job: Option<Place>, homes: Vec<Place>) -> Vec<Place> {
    let mut out = server;
    for p in job.into_iter().chain(homes) {
        if !out.iter().any(|o| o.id == p.id) {
            out.push(p);
        }
    }
    out
}

/// A place's kind as the map draws it (`game::rp_act`'s styles and icons).
pub fn map_kind(kind: &str) -> &'static str {
    match kind {
        "job" | "courier" | "trucker" | "supply" | "bus" | "garbage" | "builder" | "electrician" | "fisher" | "lumberjack" | "farmer"
        | "pilot" | "collector" | "mechanic" => "job",
        "taxi" => "taxi",
        "police" | "search" | "suspect" | "zone" | "police_parking" | "police_dock" => "police",
        "jail" => "jail",
        "lawyer" => "taxi_call",
        // The city's life (server-core rp-city-life): ATMs, the news office, events.
        "atm" => "bank",
        "event" | "event_finish" => "job",
        "ems" | "hospital" => "ems",
        // `marina`: the fire service's rescue pier (the police's docks are `police_dock`, the departments').
        "fire" | "fire_station" | "marina" => "fire",
        "ranger_station" | "park" => "ranger",
        // A service's call (the fire service's place, the tablet's mark, rp-city-life's `work_calls`).
        "call" | "call_mine" | "crash" | "rescue" => "call",
        "beat" => "job",
        "fleet" => "garage",
        "home" => "rent",
        "property" => "property",
        "garage" | "dealer" => "garage",
        "bank" => "bank",
        "shop" | "license" | "exam" | "business" => "shop",
        "apply" | "court" | "courthouse" | "spawn" => "place",
        // LinkoArts RP's look: the criminal world's places apart (the server's crime kinds), each
        // with the icon of what goes on there.
        "gang" | "gang_base" | "mafia" | "turf" | "war" | "incident" => "crime",
        "market" | "drop" | "van" => "crime_money",
        "heist" => "heist",
        // The start (RP start's server): the guide at each arrival, the slums' trailers and abandoned
        // houses, the pawn shops that sell their locks, a hotel's rooms by the week.
        "guide" => "guide",
        "shack" | "trailer" => "shack",
        "pawn" => "pawn",
        "hotel" => "rent",
        _ => "place",
    }
}

/// LinkoArts: a place's kind as its map mark shows it (the owner, 20.12: every place by its own
/// icon, not «Цель»): the kinds that have a look of their own on the map (`game::rp_act`'s
/// `mark_style`: each job by its work, the hospital, the hotel, the fire station, …) kept as they
/// are; every other kind by [`map_kind`].
/// A business's map look by its type (the server's `btype`, places-audit 21.12): a filling station,
/// a bar, a 24/7 shop, a workshop, a gun shop, a taxi firm, a logistics firm. `None`: not a business,
/// or a type with no look of its own (the business's own).
pub fn business_kind(kind: &str, btype: &str) -> Option<&'static str> {
    if kind != "business" {
        return None;
    }
    Some(match btype {
        "fuel" => "fuel",
        "bar" => "bar",
        "shop" => "store",
        "workshop" => "mechanic",
        "gunshop" => "gunshop",
        "taxi" => "taxi",
        "logistics" => "trucker",
        "dealer" => "dealer",
        _ => return None,
    })
}

pub fn mark_kind(kind: &str) -> &'static str {
    const OWN: [&str; 44] = [
        "courier", "trucker", "supply", "bus", "garbage", "builder", "electrician", "fisher", "lumberjack", "farmer", "pilot",
        "collector", "mechanic", "event", "hospital", "hotel", "atm", "dealer", "license", "exam", "business", "fire_station",
        "marina", "police_parking", "police_dock", "ranger_station", "park", "lawyer", "court", "apply",
        // 21.12, the owner's sheet: the city's own places by their icons (server-rp-places' kinds).
        "barber", "bar", "club", "gym", "food", "fuel", "clothes", "station", "studio", "news", "store", "gunshop",
        "courthouse", "spawn",
    ];
    // (Businesses by type: `business_kind`.)
    OWN.into_iter().find(|k| *k == kind).unwrap_or_else(|| map_kind(kind))
}

/// The marks of one's own job or service stand out on the map: the same icon in the objective's
/// colour (`game::rp_act`'s `mark_style`).
const MY_MARKS: [(&str, &str); 20] = [
    ("courier", "my_courier"), ("trucker", "my_trucker"), ("supply", "my_supply"), ("bus", "my_bus"), ("garbage", "my_garbage"),
    ("builder", "my_builder"), ("electrician", "my_electrician"), ("fisher", "my_fisher"), ("lumberjack", "my_lumberjack"),
    ("farmer", "my_farmer"), ("pilot", "my_pilot"), ("collector", "my_collector"), ("mechanic", "my_mechanic"),
    ("police", "my_police"), ("police_parking", "my_police_parking"), ("police_dock", "my_police_dock"),
    ("fire_station", "my_fire_station"), ("ranger_station", "my_ranger_station"), ("court", "my_court"), ("news", "my_news"),
];

fn my_mark(kind: &'static str) -> &'static str {
    MY_MARKS.iter().find(|(k, _)| *k == kind).map_or(kind, |(_, m)| m)
}

/// The places the map shows besides the shift's point and the home rented (marked by `crate::rp` and
/// `crate::rpcity` themselves): the server's, and the homes to rent.
pub fn map_marks() -> Vec<(&'static str, [f32; 2], String)> {
    if !crate::rp::is_rp() {
        return Vec::new();
    }
    let homes = crate::rpcity::home_places();
    let mine = crate::rpcity::home_id();
    let shift = crate::rp::shift_job();
    let (faction, on_duty) = crate::rpcity::service();
    let server = state(|s| s.server.clone());
    joined(server, None, homes)
        .into_iter()
        .filter(|p| mine.as_deref() != Some(p.id.as_str()))
        // Flats and houses for sale: signs and rings only (F10's `rp_mark` marks one), not a map full.
        .filter(|p| p.kind != "property")
        // A service's cars and boats stand by its station, which is marked; a fire and a 911 call
        // are marked by the fiber's own (`game::fire_act`, the dispatch's mark).
        .filter(|p| !matches!(p.kind.as_str(), "fleet" | "fire" | "call"))
        .map(|p| {
            let kind = business_kind(&p.kind, &p.btype).unwrap_or_else(|| mark_kind(&p.kind));
            let own = standing(&p, shift.as_deref(), &faction, on_duty) == Standing::Mine;
            (if own { my_mark(kind) } else { kind }, p.at, p.name)
        })
        .collect::<Vec<_>>()
        .pipe_nearest_atms(me())
}

/// How many of the city's ATMs are on the map at once: the nearest (places-audit, 21.12: the
/// game's every cash machine becomes a place, tens to hundreds of them); each one's ring, sign and
/// key work as before.
pub const ATMS_ON_MAP: usize = 3;

trait NearestAtms {
    fn pipe_nearest_atms(self, me: Option<[f32; 3]>) -> Self;
}

impl NearestAtms for Vec<(&'static str, [f32; 2], String)> {
    fn pipe_nearest_atms(self, me: Option<[f32; 3]>) -> Self {
        nearest_atms(self, me, ATMS_ON_MAP)
    }
}

/// Only the `n` ATMs nearest to `me` stay (all others' order kept); with no player yet, the first `n`.
pub fn nearest_atms(marks: Vec<(&'static str, [f32; 2], String)>, me: Option<[f32; 3]>, n: usize) -> Vec<(&'static str, [f32; 2], String)> {
    let d = |at: [f32; 2]| me.map_or(0.0, |m| (at[0] - m[0]).powi(2) + (at[1] - m[1]).powi(2));
    let mut atms: Vec<(usize, f32)> = marks.iter().enumerate().filter(|(_, m)| m.0 == "atm").map(|(i, m)| (i, d(m.1))).collect();
    atms.sort_by(|a, b| a.1.total_cmp(&b.1).then(a.0.cmp(&b.0)));
    let keep: Vec<usize> = atms.into_iter().take(n).map(|(i, _)| i).collect();
    marks.into_iter().enumerate().filter(|(i, m)| m.0 != "atm" || keep.contains(i)).map(|(_, m)| m).collect()
}

/// Whether the server's places have one of this kind (`business`: the server has businesses,
/// `crate::rpbiz`).
pub fn has_kind(kind: &str) -> bool {
    state(|s| s.server.iter().any(|p| p.kind == kind))
}

/// Where this player stood last (the fiber says).
pub fn me() -> Option<[f32; 3]> {
    state(|s| s.me)
}

/// The fiber: where this player stands.
pub fn set_me(p: [f32; 3]) {
    state(|s| s.me = Some(p));
}

fn flat(a: [f32; 2], b: [f32; 3]) -> f32 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)).sqrt()
}

/// `[rp_place]` sections (F10 0.48.26: `id`, `kind`, `name`, `dist_m`; world-sync's `sign`,
/// `kind_title`, `key`), nearest first. Called under `crate::rp`'s lock: given the shift's point.
pub fn sections(job: Option<Place>) -> String {
    let homes = crate::rpcity::home_places();
    let (server, me) = state(|s| (s.server.clone(), s.me));
    let mut list: Vec<(Option<f32>, Place)> = joined(server, job, homes).into_iter().map(|p| (me.map(|m| flat(p.at, m)), p)).collect();
    list.sort_by(|a, b| a.0.unwrap_or(f32::MAX).total_cmp(&b.0.unwrap_or(f32::MAX)));
    let mut t = String::new();
    for (d, p) in list {
        t.push_str(&format!(
            "[rp_place]\nid={}\nkind={}\nname={}\nsign={}\nkind_title={}\nkey={}\ndist_m={}\n",
            p.id,
            p.kind,
            p.name,
            p.sign,
            p.kind_title,
            p.use_.as_ref().map_or("", |u| u.key.as_str()),
            d.map_or(String::new(), |d| format!("{:.0}", d))
        ));
    }
    t
}

/// What the shift asks of the player now (F10 0.48.26: `job_step`, `job_key`, `job_dist_m`,
/// `job_hint`): `go` to the point, `hold` the key in it, `wait` in it for the server's pay.
/// The server's own `step` and `hint` (server-core's `job`) win over what is worked out here.
pub fn job_keys(job: Option<&Place>, server: Option<(&str, &str)>) -> String {
    let me = state(|s| s.me);
    let Some(p) = job else { return "job_step=\njob_key=\njob_dist_m=\njob_hint=\n".into() };
    let d = me.map(|m| flat(p.at, m));
    let inside = d.is_some_and(|d| d <= p.radius);
    let key = p.use_.as_ref().map_or(String::new(), |u| u.key.clone());
    let (step, hint) = match (server, &p.use_, inside) {
        (Some((step, hint)), _, _) if !step.is_empty() => (step, hint.to_string()),
        (_, _, false) => ("go", format!("Едьте к метке: {}", p.name)),
        (_, Some(u), true) => ("hold", prompt_line(u, &p.name)),
        (_, None, true) => ("wait", "Вы на месте, ждите оплату".to_string()),
    };
    format!("job_step={step}\njob_key={key}\njob_dist_m={}\njob_hint={}\n", d.map_or(String::new(), |d| format!("{:.0}", d)), line(&hint))
}

/// F10's `rp_mark` (`what=place`, `id`): the place marked as the game's waypoint (the game draws
/// the route). `no_place` when there is no such place.
pub fn mark(what: &str, id: &str) -> Result<(), String> {
    if !matches!(what, "" | "place" | "property" | "vehicle" | "biz") {
        return Err("no_place".into());
    }
    // A flat, a house or a garage of the server's lists (`crate::rppanel`), else a place.
    if let Some((at, name)) = crate::rppanel::find(id).filter(|_| !matches!(what, "place" | "biz")) {
        state(|s| s.mark = Some((at, None, name)));
        return Ok(());
    }
    let found = match all().into_iter().find(|p| p.id == id) {
        Some(p) => (p.at, p.z, p.name),
        // A business (`what=biz`) is a place; one the places lack, by the list's position.
        None => crate::rpbiz::find(id).filter(|_| what == "biz").map(|(at, name)| (at, None, name)).ok_or_else(|| "no_place".to_string())?,
    };
    state(|s| s.mark = Some(found));
    Ok(())
}

/// The fiber: a mark F10 asked for, once.
pub fn take_mark() -> Option<([f32; 2], Option<f32>, String)> {
    state(|s| s.mark.take())
}

/// The words the corner shows: the place's own when they already say the key («Сдать заказ —
/// зажмите E»), else «Зажмите E — …».
/// The key's plate at a place: the key, then the same words as the panel's item ([`what_of`] of
/// `name`, the place's): «Зажмите E — Взять смену», not «Курьер: взять смену» (the run of 19.12).
pub fn prompt_line(u: &Use, name: &str) -> String {
    format!("Зажмите {} — {}", u.key, what_of(u, name))
}

/// `[rp]`'s `open` (a page Home / F10 opens: `bank`, `licenses`, `car_shop`, `biz`), `open_seq`,
/// and `open_id`: the place it was opened at (a business: whose card `[rp_biz_card]` is to be).
/// [`here_keys`], `here_*`: the place the player stands in with something to do there (its id, its kind as the
/// map has it, its name, what is done there, the key).
pub fn rp_keys() -> String {
    state(|s| format!("open={}\nopen_seq={}\nopen_id={}\n", s.open, s.open_seq, s.open_id))
}

/// The place's use as it is now: a shift's start, while that shift is under way, ends it
/// (the server answers `on_job` to a second start; the place said «взять смену» on, 19.12).
/// Takes `crate::rp`'s lock: not to be called under it (use [`as_now_in`] there).
pub fn as_now(u: &Use) -> Use {
    if u.action != "job_start" {
        return u.clone();
    }
    as_now_in(u, crate::rp::shift_job().as_deref())
}

/// [`as_now`] with the shift under way (`shift`: its job) given, for a caller that holds
/// `crate::rp`'s lock (`rp::status_text`: taking it again there hung the game, 19.12).
pub fn as_now_in(u: &Use, shift: Option<&str>) -> Use {
    let mut now = u.clone();
    if u.action != "job_start" {
        return now;
    }
    let Some(on) = shift else { return now };
    let its = u.args.get("job").and_then(Value::as_str).unwrap_or("");
    if its.is_empty() || its == on {
        now.action = "job_stop";
        now.args = json!({});
        now.prompt = "Закончить смену".into();
        now.menu = false;
        now.anim.clear();
    }
    now
}

/// What is done at a place, as a line of the build's «Взаимодействие» (its key is the row's digit):
/// the prompt without «зажмите E» and without the place's own name before it; a bank's page with
/// no words of its own is «Деньги и счёт».
pub fn what_of(u: &Use, name: &str) -> String {
    let mut w = without_key(&u.prompt);
    // (Without the landmark `own_names` gave it.)
    let name = short_name(name);
    if !name.is_empty() {
        for sep in [":", " —", " -"] {
            if let Some(rest) = w.strip_prefix(&format!("{name}{sep}")) {
                w = rest.trim_matches(|c: char| c.is_whitespace() || "—-".contains(c)).to_string();
            }
        }
        // «Курьер: взять смену» at «Курьер · Ки-Ленто»: the name's head before a colon (F10's run of
        // 19.12, the release's courier places).
        if let Some((head, rest)) = w.split_once(':')
            && !head.trim().is_empty()
            && !rest.trim().is_empty()
            && name.to_lowercase().starts_with(&head.trim().to_lowercase())
        {
            w = rest.trim().to_string();
        }
    }
    // The words only the place's name or its head («Банкомат» of «Банкомат · Вайс-Сити Бич»,
    // F10's run of 19.12): no words of their own.
    let (wl, nl) = (w.to_lowercase(), name.to_lowercase());
    if w.is_empty() || wl == nl || (!nl.is_empty() && nl.starts_with(&wl)) {
        w = match u.action {
            "bank" => "Деньги и счёт".into(),
            "licenses" => "Лицензии".into(),
            "car_shop" => "Автосалон".into(),
            "biz" => "Бизнес".into(),
            _ => if w.is_empty() { name.to_string() } else { w },
        };
    }
    capital(&w)
}

/// `[rp]`'s `here_*` (see [`rp_keys`]), with the shift under way (`shift`: its job). Called by
/// `rp::status_text` under `crate::rp`'s lock, so it takes nothing of `crate::rp`.
pub fn here_keys(shift: Option<&str>) -> String {
    let here = state(|s| s.here.clone());
    {
        let mut t = String::new();
        let now = here.as_ref().and_then(|p| p.use_.as_ref().map(|u| (p, as_now_in(u, shift))));
        let what = now.as_ref().map_or(String::new(), |(p, u)| what_of(u, &p.name));
        let (id, kind, name, what, key) = match &now {
            Some((p, u)) => (p.id.as_str(), map_kind(&p.kind), p.name.as_str(), what.as_str(), u.key.as_str()),
            None => ("", "", "", "", ""),
        };
        for (k, v) in [("here_id", id), ("here_kind", kind), ("here_name", name), ("here_what", what), ("here_key", key)] {
            t.push_str(&format!("{k}={}\n", line(v)));
        }
        t
    }
}

/// The fiber: the place the player stands in now (`None`: none).
pub fn set_here(p: Option<&Place>) {
    state(|s| {
        if s.here.as_ref().map(|h| &h.id) != p.map(|p| &p.id) {
            s.here = p.cloned();
        }
    });
}

/// `rp_place_use {id}` (the build's «Взаимодействие»): the place the player stands in done as if
/// its key were held to the end; the server checks the distance as it does for the key.
pub fn use_here(id: &str) -> Result<(), String> {
    let here = state(|s| s.here.clone());
    let Some(p) = here.filter(|p| p.id == id) else { return Err("too_far".into()) };
    let Some(u) = p.use_.as_ref() else { return Err("nothing_here".into()) };
    used(&as_now(u), &p.id);
    Ok(())
}

/// A refusal `too_far` with the place to go to (server-core): marked as the waypoint.
pub fn mark_at(v: &Value) {
    if let Some((at, z)) = at_of(v.get("pos")) {
        let name = text_of(v, "name", 80);
        state(|s| s.mark = Some((at, z, name)));
    }
}

/// A page Home / F10 opens without a place (`police`: the tablet's key, `crate::police`).
pub fn open_page(page: &str) {
    state(|s| {
        s.open = page.to_string();
        s.open_seq += 1;
    });
}

/// The same page at a place or a thing of its (`open_id`): a house one has the key to.
pub fn open_at(page: &str, id: &str) {
    state(|s| s.open_id = id.to_string());
    open_page(page);
}

/// The fiber: a place's key was held to its end; its op goes to the server (or its page opens).
pub fn used(u: &Use, id: &str) {
    if u.menu {
        // A business's page (`crate::rpbiz`) shows its card: asked for with the page.
        let biz = u.action == "biz";
        if biz {
            crate::rpbiz::opened(id);
        }
        state(|s| {
            s.open = u.action.to_string();
            s.open_id = id.to_string();
            s.open_seq += 1;
            if biz {
                s.used_seq += 1;
                s.used.push(("biz", json!({ "id": id, "rid": format!("chat-place-{}", s.used_seq) })));
            }
        });
        return;
    }
    // The courthouse: its cases are asked for below, and the page that shows them opens.
    if u.action == "court" {
        open_at("court", id);
    }
    let mut payload = u.args.clone();
    if !payload.is_object() {
        payload = json!({});
    }
    // The shift's point is this mod's own place (`crate::rp`): its id is none of the server's.
    if id != "job" {
        payload["id"] = json!(id);
    }
    state(|s| {
        s.used_seq += 1;
        payload["rid"] = json!(format!("chat-place-{}", s.used_seq));
        s.used.push((u.action, payload));
    });
}

/// The net thread: the next place's op to send.
pub fn take_used() -> Option<(&'static str, Value)> {
    state(|s| (!s.used.is_empty()).then(|| s.used.remove(0)))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Every kind of place the server has (a57120a) or may send.
    pub(crate) const SERVER_KINDS: [&str; 52] = [
        "apply", "atm", "bank", "builder", "bus", "collector", "courier", "court", "courthouse", "dealer", "electrician", "exam",
        "farmer", "fire_station", "fisher", "garbage", "guide", "home", "hospital", "license", "lumberjack", "marina", "mechanic",
        "news", "pawn", "pilot", "police", "police_dock", "police_parking", "property", "ranger_station", "shack", "spawn", "taxi",
        "trucker", "supply", "event", "jail", "hotel", "bar", "fuel", "store", "gunshop", "food", "clothes", "barber", "club", "gym",
        "station", "studio", "gang", "heist",
    ];

    /// The server's own list (a57120a `places_json`, without the delivery points).
    pub(crate) fn server_list() -> Vec<Place> {
        let mut l: Vec<Place> = serde_json::from_str::<Value>(include_str!("places_server.json")).unwrap().as_array().unwrap().iter().filter_map(parse).collect();
        own_names(&mut l);
        l
    }

    /// 22.12, the owner: a key at every NPC. Whoever may stand at a place (all of them but the
    /// arrival's and the marinas' marks, server-core `npcs.rs`) there is something to do and words
    /// for it, without the key's own.
    #[test]
    fn whoever_stands_at_a_place_there_is_a_key_and_words_for_it() {
        for p in server_list().iter().filter(|p| !matches!(p.kind.as_str(), "spawn" | "marina")) {
            let Some(u) = &p.use_ else { panic!("{}: nothing to do there", p.id) };
            let what = what_of(u, &p.name);
            let low = what.to_lowercase();
            assert!(!what.is_empty() && !u.key.is_empty() && !low.contains("зажмите") && !low.contains("удерживайте"), "{}: {what:?}", p.id);
        }
        let guide = server_list().into_iter().find(|p| p.kind == "guide").unwrap();
        assert_eq!(what_of(guide.use_.as_ref().unwrap(), &guide.name), "Поговорить");
    }

    #[test]
    fn a_place_not_for_this_player_says_why() {
        let l = server_list();
        let of = |kind: &str, action: &str| l.iter().find(|p| p.kind == kind && p.use_.as_ref().is_some_and(|u| u.action == action)).unwrap();
        let why = |p: &Place, shift: Option<&str>, faction: &str, on_duty: bool| why_not(p, standing(p, shift, faction, on_duty), faction);
        let (duty, car, courier) = (of("police", "duty"), of("police_parking", "dept_car_take"), of("courier", "job_start"));
        assert_eq!(why(duty, None, "", false), Some("Только для полиции"));
        assert_eq!(why(duty, None, "police", false), None);
        assert_eq!(why(car, None, "police", false), Some("Сначала заступите на службу"));
        assert_eq!(why(car, None, "police", true), None);
        assert_eq!(why(courier, Some("bus"), "", false), Some("Сначала закончите смену"));
        assert_eq!((why(courier, None, "", false), why(courier, Some("courier"), "", false)), (None, None));
    }

    #[test]
    fn every_place_of_the_server_has_a_russian_kind_and_a_name_of_its_own() {
        let l = server_list();
        assert_eq!(l.len(), 331);
        let mut seen = std::collections::HashSet::new();
        for p in l.iter().filter(|p| p.kind != "fleet") {
            assert!(!p.name.trim().is_empty() && !p.name.contains("Цель"), "{}", p.id);
            assert!(seen.insert(p.name.clone()), "{} twice", p.name);
        }
        let of = |id: &str| l.iter().find(|p| p.id == id).unwrap();
        assert_eq!(of("exam_police_pd_belville").name, "Тест: полиция · Полиция Белвилла");
        assert_eq!(sign_line(of("exam_police_pd_belville"), None), "$500");
        assert_eq!((short_name(&of("guide_visa").name), sign_line(of("guide_visa"), None).as_str()), ("Гид штата Леонида", "Поговорить"));
        assert_eq!(sign_line(of("atm_crosstown"), None), "Банкомат");
        assert_eq!(sign_line(of("courier_rockridge"), None), "Курьер: взять смену");
        assert_eq!(sign_line(of("courier_rockridge"), Some("courier")), "Закончить смену");
        assert_eq!(sign_line(of("pawn_gellhorn"), None), "Купить замок: $150");
        assert_eq!(prompt_line(of("pawn_gellhorn").use_.as_ref().unwrap(), &of("pawn_gellhorn").name), "Зажмите E — Купить замок: $150");
        // Without a name of its own: its kind's.
        let mut bare = vec![parse(&json!({ "id": "x", "kind": "marina", "pos": [0, 0] })).unwrap()];
        own_names(&mut bare);
        assert_eq!(bare[0].name, "Спасательный причал");
    }

    #[test]
    fn ones_own_stands_out_and_what_is_of_no_use_is_dim() {
        let l = server_list();
        let of = |kind: &str| l.iter().find(|p| p.kind == kind).unwrap();
        let s = |kind: &str, shift: Option<&str>, faction: &str, duty: bool| standing(of(kind), shift, faction, duty);
        // Nobody yet: every job open to take, the services' own shut, the city's open.
        assert_eq!([s("courier", None, "", false), s("bank", None, "", false), s("guide", None, "", false), s("hospital", None, "", false)], [Standing::Open; 4]);
        assert_eq!([s("police", None, "", false), s("fire_station", None, "", false), s("fleet", None, "", false)], [Standing::Shut; 3]);
        // On a courier's shift.
        assert_eq!((s("courier", Some("courier"), "", false), s("bus", Some("courier"), "", false), s("atm", Some("courier"), "", false)), (Standing::Mine, Standing::Shut, Standing::Open));
        // A policeman: the stations; the cars only on duty.
        assert_eq!((s("police", None, "police", false), s("police_parking", None, "police", false), s("police_parking", None, "police", true)), (Standing::Mine, Standing::Shut, Standing::Mine));
        assert_eq!(s("fire_station", None, "police", true), Standing::Shut);
        // An exam and an application are for anyone.
        assert_eq!((s("exam", None, "", false), s("apply", None, "", false)), (Standing::Open, Standing::Open));
        for (k, m) in MY_MARKS {
            assert_eq!(m.strip_prefix("my_"), Some(k));
        }
    }

    /// places-audit (21.12): the game's every ATM becomes a place; only the 3 nearest are marked.
    #[test]
    fn only_the_nearest_atms_are_on_the_map() {
        let m = |k: &'static str, x: f32| (k, [x, 0.0], String::new());
        let all = vec![m("atm", 500.0), m("bank", 1000.0), m("atm", 10.0), m("atm", 300.0), m("atm", 20.0), m("hospital", 5.0)];
        let got = nearest_atms(all, Some([0.0, 0.0, 0.0]), 3);
        let xs: Vec<f32> = got.iter().map(|g| g.1[0]).collect();
        assert_eq!(xs, vec![1000.0, 10.0, 300.0, 20.0, 5.0], "the bank and the hospital stay; the far ATM goes");
    }

    #[test]
    fn the_criminal_worlds_places_are_a_kind_of_their_own_on_the_map() {
        assert_eq!(map_kind("turf"), "crime");
        assert_eq!(map_kind("gang_base"), "crime");
        assert_eq!(map_kind("market"), "crime_money");
        assert_eq!(map_kind("heist"), "heist");
        assert_eq!((map_kind("guide"), map_kind("shack"), map_kind("pawn"), map_kind("hotel")), ("guide", "shack", "pawn", "rent"));
        assert_eq!(map_kind("atm"), "bank");
        assert_eq!(map_kind("courier"), "job");
    }

    #[test]
    fn what_is_done_at_a_place_is_said_without_its_key_and_its_name() {
        let w = |v: Value, name: &str| what_of(&use_of(&v, name).unwrap(), name);
        assert_eq!(w(json!({ "action": "bank", "menu": true, "label": "Банкомат — зажмите E" }), "Банкомат"), "Деньги и счёт");
        assert_eq!(w(json!({ "action": "bank", "menu": true, "label": "Банк — зажмите E" }), "Банк"), "Деньги и счёт");
        assert_eq!(w(json!({ "action": "job_start", "label": "Курьер: взять смену — зажмите E" }), "Курьер"), "Взять смену");
        assert_eq!(w(json!({ "action": "job_deliver", "label": "Зажмите E — сдать заказ" }), "Пристань"), "Сдать заказ");
        assert_eq!(w(json!({ "action": "job_deliver", "label": "Сдать поставку — зажмите E" }), "Магазин 24/7"), "Сдать поставку");
        assert_eq!(w(json!({ "action": "bank", "menu": true, "prompt": "Деньги и счёт" }), "Банкомат"), "Деньги и счёт");
        assert_eq!(w(json!({ "action": "biz", "menu": true, "label": "Магазин 24/7 — зажмите E" }), "Магазин 24/7"), "Бизнес");
        assert_eq!(w(json!({ "action": "repair", "prompt": "начать ремонт" }), "Щитовая"), "Начать ремонт");
    }

    #[test]
    fn the_place_stood_in_is_told_to_the_build_and_done_from_it() {
        let _one = crate::rp::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let atm = Place {
            id: "atm_3".into(),
            kind: "atm".into(),
            name: "Банкомат".into(),
            sign: String::new(),
            at: [0.0, 0.0],
            z: None,
            radius: 2.0,
            kind_title: String::new(),
            btype: String::new(),
            use_: use_of(&json!({ "action": "bank", "menu": true, "prompt": "Деньги и счёт" }), ""),
            reach: None,
        };
        assert_eq!(what_of(&use_of(&json!({ "action": "bank", "menu": true, "label": "Банкомат — зажмите E" }), "").unwrap(), "Банкомат · Вайс-Сити Бич"), "Деньги и счёт");
        let courier = use_of(&json!({ "action": "job_start", "job": "courier", "label": "Курьер: взять смену — зажмите E" }), "").unwrap();
        assert_eq!(what_of(&courier, "Курьер · Ки-Ленто"), "Взять смену");
        assert_eq!(what_of(&courier, "Склад"), "Курьер: взять смену", "a head that is not the place's name stays");
        set_here(None);
        assert_eq!(here_keys(None), "here_id=\nhere_kind=\nhere_name=\nhere_what=\nhere_key=\n");
        assert_eq!(use_here("atm_3"), Err("too_far".into()), "not stood in");
        set_here(Some(&atm));
        assert_eq!(here_keys(None), "here_id=atm_3\nhere_kind=bank\nhere_name=Банкомат\nhere_what=Деньги и счёт\nhere_key=E\n");
        let seq = state(|s| s.open_seq);
        assert_eq!(use_here("atm_3"), Ok(()));
        // A menu place opens its page, as its key would.
        assert_eq!(state(|s| (s.open.clone(), s.open_id.clone(), s.open_seq)), ("bank".into(), "atm_3".into(), seq + 1));
        assert_eq!(use_here("atm_9"), Err("too_far".into()), "another place");
        set_here(None);
    }

    /// 22.12: E at the courthouse asked for the cases and opened nothing.
    #[test]
    fn the_courthouses_key_asks_for_the_cases_and_opens_their_page() {
        let _one = crate::rp::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        reset();
        used(&use_of(&json!({ "action": "court", "label": "Суд: заседания — зажмите E" }), "").unwrap(), "courthouse_ocean");
        assert_eq!(rp_keys(), "open=court\nopen_seq=1\nopen_id=courthouse_ocean\n");
        let asked = state(|s| s.used.clone());
        assert_eq!((asked.len(), asked[0].0), (1, "court"), "and the op goes to the server as before");
        reset();
    }

    #[test]
    fn ones_own_property_offers_the_owners_page() {
        let _one = crate::rp::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        crate::rppanel::reset();
        let house = || Place {
            id: "house_d".into(),
            kind: "property".into(),
            name: "Дом на Пич-Палм, 2".into(),
            sign: "$220 000".into(),
            at: [0.0, 0.0],
            z: None,
            radius: 3.0,
            kind_title: String::new(),
            btype: String::new(),
            use_: use_of(&json!({ "action": "property_buy", "prompt": "купить" }), ""),
            reach: None,
        };
        let mut p = house();
        mine(&mut p);
        assert_eq!(p, house(), "not one's own: for sale as it was");
        crate::rppanel::properties(&json!({ "list": [], "mine": [{ "id": "house_d", "name": "Дом", "kind": "house" }] }));
        mine(&mut p);
        let u = p.use_.as_ref().unwrap();
        assert_eq!((u.action, u.menu, p.sign.as_str()), ("property", true, "Ваше"));
        used(u, &p.id);
        assert!(rp_keys().starts_with("open=property\n") && rp_keys().contains("open_id=house_d\n"));
        crate::rppanel::reset();
        reset();
    }

    #[test]
    fn a_home_one_goes_into_sends_the_way_in_and_is_not_the_owners_page() {
        let _one = crate::rp::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        crate::rppanel::reset();
        reset();
        let v = json!({
            "id": "house_d", "kind": "property", "name": "Дом", "pos": [1.0, 2.0, 3.0], "radius": 6.0, "action": "property_buy", "menu": false,
            "label": "Ваша недвижимость: войти — зажмите E", "enter": true, "enter_action": "property_enter", "owned": true,
        });
        let mut p = parse(&v).unwrap();
        crate::rppanel::properties(&json!({ "list": [], "mine": [{ "id": "house_d", "name": "Дом", "kind": "house" }] }));
        mine(&mut p);
        let u = p.use_.as_ref().unwrap();
        assert_eq!((u.action, u.menu, u.prompt.as_str()), ("property_enter", false, "Ваша недвижимость: войти — зажмите E"));
        used(u, &p.id);
        let sent = take_used().unwrap();
        assert_eq!((sent.0, sent.1["id"].as_str()), ("property_enter", Some("house_d")));
        // Without `enter` (inside, or a home with rooms of its own): the page as before.
        let mut plain = v.clone();
        plain.as_object_mut().unwrap().remove("enter");
        let mut p = parse(&plain).unwrap();
        mine(&mut p);
        assert_eq!(p.use_.as_ref().unwrap().action, "property");
        crate::rppanel::reset();
        reset();
    }

    #[test]
    fn a_servers_places_are_read_and_their_keys_known() {
        // The RP state's lock: `crate::rp` and `crate::rpcity` share what is read here.
        let _one = crate::rp::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        assert_eq!(vk_of("e"), Some(b'E'));
        assert_eq!(vk_of(""), Some(b'E'));
        assert_eq!(vk_of("F5"), Some(0x74));
        assert_eq!(vk_of("F13"), None);
        assert_eq!(vk_of("Ctrl"), None);
        reset();
        set_list(Some(&json!([
            { "id": "courier_hq", "kind": "Courier", "name": "Курьерская служба", "pos": [1.0, 2.0, null], "radius": 3,
              "sign": "Курьер: возьмите заказ", "action": "job_start", "args": { "job": "courier" }, "key": "e", "hold_ms": 800, "prompt": "начать смену" },
            { "id": "hospital", "kind": "hospital", "name": "Больница", "pos": [5.0, 6.0, 7.0], "action": "Bad Op!" },
            { "id": "", "pos": [0.0, 0.0] },
            { "id": "courier_7", "kind": "courier", "step": "deliver", "pos": [9.0, 9.0], "action": "job_deliver" },
            { "id": "nowhere" }
        ])));
        let list = state(|s| s.server.clone());
        assert_eq!(list.len(), 2);
        let hq = &list[0];
        assert_eq!((hq.kind.as_str(), hq.z, hq.radius), ("courier", None, 3.0));
        let u = hq.use_.as_ref().unwrap();
        assert_eq!((u.action, u.vk, u.key.as_str(), u.hold_ms, u.prompt.as_str()), ("job_start", b'E', "E", 800, "начать смену"));
        assert_eq!(list[1].z, Some(7.0));
        assert!(list[1].use_.is_none(), "an op that is no op is no use");
        // Held to the end: the op with the place's args, its id and a rid the chat answers.
        used(u, "courier_hq");
        assert_eq!(take_used(), Some(("job_start", json!({ "job": "courier", "id": "courier_hq", "rid": "chat-place-1" }))));
        assert_eq!(take_used(), None);
        // Nearest first, with the distance once the fiber says where the player is.
        set_me([1.0, 5.0, 0.0]);
        let t = sections(None);
        assert!(t.starts_with("[rp_place]\nid=courier_hq\nkind=courier\nname=Курьерская служба\nsign=Курьер: возьмите заказ\nkind_title=\nkey=E\ndist_m=3\n"), "{t}");
        reset();
    }

    #[test]
    fn the_shifts_step_follows_where_the_player_is() {
        // The RP state's lock: `crate::rp` and `crate::rpcity` share what is read here.
        let _one = crate::rp::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        reset();
        assert_eq!(job_keys(None, None), "job_step=\njob_key=\njob_dist_m=\njob_hint=\n");
        let u = use_of(&json!({ "action": "job_deliver", "prompt": "доставить заказ" }), "");
        let mut p = Place { id: "job".into(), kind: "courier".into(), name: "Пристань".into(), sign: String::new(), at: [0.0, 0.0], z: None, radius: 10.0, reach: None, kind_title: String::new(), use_: u, btype: String::new() };
        set_me([100.0, 0.0, 0.0]);
        assert_eq!(job_keys(Some(&p), None), "job_step=go\njob_key=E\njob_dist_m=100\njob_hint=Едьте к метке: Пристань\n");
        set_me([3.0, 4.0, 0.0]);
        assert_eq!(job_keys(Some(&p), None), "job_step=hold\njob_key=E\njob_dist_m=5\njob_hint=Зажмите E — Доставить заказ\n");
        p.use_ = None;
        assert_eq!(job_keys(Some(&p), None), "job_step=wait\njob_key=\njob_dist_m=5\njob_hint=Вы на месте, ждите оплату\n");
        // The server's step and hint win.
        assert_eq!(job_keys(Some(&p), Some(("hold", "Зажмите E, чтобы сдать заказ."))), "job_step=hold\njob_key=\njob_dist_m=5\njob_hint=Зажмите E, чтобы сдать заказ.\n");
        reset();
    }

    #[test]
    fn server_cores_places_their_label_job_and_menu() {
        let _one = crate::rp::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        reset();
        set_list(Some(&json!([
            { "id": "courier_ocean", "kind": "courier", "step": "start", "job": "courier", "name": "Почта", "pos": [1.0, 2.0, null],
              "radius": 6, "label": "Взять смену — зажмите E", "action": "job_start", "key": "E", "hold_ms": 1000 },
            { "id": "bank_ocean", "kind": "bank", "name": "Банк", "pos": [3.0, 4.0, null], "radius": 5, "label": "Банк — зажмите E",
              "action": "bank", "key": "E", "hold_ms": 1000, "menu": true }
        ])));
        let list = state(|s| s.server.clone());
        let u = list[0].use_.clone().unwrap();
        assert_eq!((list[0].sign.as_str(), prompt_line(&u, &list[0].name).as_str()), ("Взять смену — зажмите E", "Зажмите E — Взять смену"));
        used(&u, "courier_ocean");
        assert_eq!(take_used().map(|(op, p)| (op, p["job"].clone(), p["id"].clone())), Some(("job_start", json!("courier"), json!("courier_ocean"))));
        // A menu: the page opens, nothing is sent.
        used(list[1].use_.as_ref().unwrap(), "bank_ocean");
        assert_eq!(take_used(), None);
        assert_eq!(rp_keys(), "open=bank\nopen_seq=1\nopen_id=bank_ocean\n");
        // rp-civil-jobs: up to 16 s, on foot, with its scenario; no action, no key.
        let u = use_of(&json!({ "action": "job_deliver", "hold_ms": 60000, "foot": true, "anim": "Fish" }), "").unwrap();
        assert_eq!((u.hold_ms, u.foot, u.anim.as_str()), (16_000, true, "fish"));
        assert_eq!(use_of(&json!({ "action": null, "label": "Остановитесь на остановке" }), ""), None);
        assert_eq!(map_kind("electrician"), "job");
        // A refusal `too_far` with the place: its waypoint.
        mark_at(&json!({ "id": "courier_ocean", "name": "Почта", "pos": [1.0, 2.0, null] }));
        assert_eq!(take_mark(), Some(([1.0, 2.0], None, "Почта".to_string())));
        reset();
    }

    #[test]
    fn a_fire_is_put_out_from_its_edge_and_a_service_has_its_colours() {
        let _one = crate::rp::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        reset();
        set_list(Some(&json!([
            { "id": "fire_3", "kind": "fire", "name": "АЗС Xero, Салтон", "pos": [10.0, 20.0, null], "radius": 12, "reach": 15,
              "sign": "Пожар: 60 %", "action": "fire_douse", "args": { "id": "fire_3" }, "hold_ms": 2000, "prompt": "тушить" },
            { "id": "fire_salton", "kind": "fire_station", "name": "Пожарная часть", "pos": [1.0, 2.0, null], "radius": 20, "action": "duty" },
            { "id": "fleet_fire_salton_engine", "kind": "fleet", "name": "Пожарная машина", "pos": [1.0, -10.0, null], "radius": 4, "action": "fleet_take", "args": { "kind": "engine" } },
            { "id": "call_7", "kind": "call", "name": "ДТП", "pos": [50.0, 60.0, null], "radius": 12, "reach": 900, "action": "call_close" }
        ])));
        let list = state(|s| s.server.clone());
        assert_eq!(list.iter().map(|p| p.reach).collect::<Vec<_>>(), [Some(15.0), None, None, Some(60.0)]);
        assert_eq!(list[0].use_.as_ref().map(|u| (u.action, u.args.clone(), u.hold_ms)), Some(("fire_douse", json!({ "id": "fire_3" }), 2000)));
        assert_eq!(["fire", "fire_station", "marina", "ranger_station", "fleet", "call", "crash", "rescue", "park", "beat"].map(map_kind), ["fire", "fire", "fire", "ranger", "garage", "call", "call", "call", "ranger", "job"]);
        // More than the old two hundred: the city's places, then the fires and the calls after them.
        let many: Vec<Value> = (0..450).map(|i| json!({ "id": format!("p{i}"), "pos": [i as f32, 0.0, null] })).collect();
        set_list(Some(&Value::Array(many)));
        assert_eq!((state(|s| s.server.len()), take_note()), (450, None), "the merged server's 404 and more: all kept");
        // Over the most: the rest dropped, and said once.
        let many: Vec<Value> = (0..MOST + 5).map(|i| json!({ "id": format!("p{i}"), "pos": [i as f32, 0.0, null] })).collect();
        set_list(Some(&Value::Array(many.clone())));
        assert_eq!(state(|s| s.server.len()), MOST);
        assert!(take_note().is_some_and(|n| n.contains("5 over")));
        set_list(Some(&Value::Array(many)));
        assert_eq!(take_note(), None, "the same again: not said again");
        reset();
    }
}
