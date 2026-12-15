//! LinkoArts: an RP server's businesses (the server's `business.rs`, the contract
//! «РП-бизнесы-договор-15.12.md»): shops, fuel stations, workshops, car dealers, bars, gun shops,
//! taxi and logistics firms. A player buys one from the city, stocks it, prices it, hires, pays its
//! tax; a customer holds E at its sign.
//!
//! * In: `biz_list`, `biz` (one business's card), `biz_manage` (its owner's page), `biz_log`,
//!   `inventory`, `supply_orders` (a trucker's), `biz_rob`, `biz_alarm`, `item_effect`
//!   ([`received`]); `char`'s `business` ([`character`]): the job, the shift, one's own.
//! * Out: F10's `rp_*` orders ([`request`]) as the server's ops, the name without `rp_`, the keys
//!   as they are: `price`, `qty`, `amount`, `wage`, `vehicle` as numbers, `open`, `on`, `express`
//!   as booleans. Sent and answered as `crate::rp`'s are; a list asked for is answered by the list.
//! * `status.ini`: keys in `[rp]` ([`rp_keys`]) and sections of their own ([`sections`]):
//!   `[rp_biz]`, `[rp_biz_card]`, `[rp_biz_good]`, `[rp_biz_manage]`, `[rp_biz_upgrade]`,
//!   `[rp_biz_stock]`, `[rp_biz_staff]`, `[rp_biz_order]`, `[rp_biz_log]`, `[rp_item]`,
//!   `[rp_supply]`.
//! * The map (the fiber, `rp_act`): a robbery's alarm for [`ALARM_SHOWN`] ([`marks`]).
//! * The game (the fiber, `biz_act`): what a thing bought or used does ([`take_effect`]).
//!
//! No natives here.

use std::collections::VecDeque;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

/// How long a robbery's alarm stays marked on the map.
pub const ALARM_SHOWN: Duration = Duration::from_secs(300);
/// The most rows of a list kept, of the journal from `biz_manage` and from `biz_log`.
const MOST_ROWS: usize = 100;
const LOG_SHORT: usize = 30;
const LOG_LONG: usize = 100;
const MOST_ALARMS: usize = 8;
const MOST_EFFECTS: usize = 16;
/// The most ammunition one purchase gives.
const AMMO_MOST: i64 = 9999;

/// One section's keys and values, in the order they are written.
type Row = Vec<(&'static str, String)>;

/// What a thing bought or used does in the game (`item_effect`), for the fiber.
#[derive(Debug, Clone, PartialEq)]
pub enum Effect {
    /// Health added, up to the whole.
    Heal(i32),
    /// Armour of this much (never less than is worn).
    Armor(i32),
    /// The car the player sits in (or their own beside them) whole again.
    Repair,
    /// A weapon given with its ammunition.
    Weapon { hash: u32, ammo: i32 },
    /// Ammunition for the weapon in hand.
    Ammo(i32),
}

/// A car's nitro as the server fitted it (`item_effect.nitro`, the same field as `vehicles`' and
/// `ok vehicle_spawn`'s): read as `crate::nitro` of the nitro branch reads it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Nitro {
    pub charges: u32,
    pub boost: f32,
    pub recharge_s: u32,
}

impl Nitro {
    pub fn parse(v: Option<&Value>) -> Option<Nitro> {
        let v = v?;
        let charges = v.get("charges").and_then(Value::as_u64).filter(|n| *n >= 1)?.min(10) as u32;
        let boost = v.get("boost").and_then(Value::as_f64).unwrap_or(1.0).clamp(0.2, 3.0) as f32;
        let recharge_s = v.get("recharge_s").and_then(Value::as_u64).unwrap_or(60).clamp(5, 3600) as u32;
        Some(Nitro { charges, boost, recharge_s })
    }
}

/// The business of the last `biz`: its card and its goods.
struct Card {
    id: String,
    row: Row,
    /// When it may be robbed again (`rob_ready_s`, counted down here).
    ready: Option<Instant>,
    goods: Vec<Row>,
}

/// The business of the last `biz_manage`.
struct Manage {
    id: String,
    row: Row,
    upgrades: Vec<Row>,
    stock: Vec<Row>,
    staff: Vec<Row>,
    orders: Vec<Row>,
}

struct Alarm {
    id: String,
    name: String,
    at: [f32; 2],
    seen: Instant,
}

#[derive(Default)]
struct State {
    /// `biz_list` came: the server has businesses even with none among its places.
    listed: bool,
    /// Whether `biz_list` and `inventory` were asked for with this character.
    asked: bool,
    list: Vec<(Row, Option<[f32; 2]>)>,
    max: Option<i64>,
    /// This character's own businesses, their ids (`char.business.owned`, `biz_list.mine`).
    owned: Vec<String>,
    /// Where this player works: id, name, role, wage.
    job: Option<(String, String, String, String)>,
    /// On a shift at a business (the server's `char` says; before it, the `ok` of the shift
    /// asked for).
    shift: bool,
    shift_asked: Option<bool>,
    card: Option<Card>,
    manage: Option<Manage>,
    log: Vec<Row>,
    items: Vec<Row>,
    inventory_max: Option<i64>,
    supply: Vec<Row>,
    /// The supply order this player hauls.
    supply_mine: String,
    /// A robbery under way: the business, and when its time is up.
    rob: Option<(String, Instant)>,
    alarms: VecDeque<Alarm>,
    effects: VecDeque<Effect>,
    /// The last nitro fitted: the garage's car and what it has.
    nitro: Option<(String, Nitro)>,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);

fn state<T>(f: impl FnOnce(&mut State) -> T) -> T {
    let mut guard = STATE.lock().unwrap_or_else(|e| e.into_inner());
    f(guard.get_or_insert_with(State::default))
}

/// A value on one line of the INI.
fn line(v: &str) -> String {
    v.replace(['\r', '\n'], " ").chars().filter(|c| !c.is_control()).take(200).collect::<String>().trim().to_string()
}

/// A value as status.ini writes it: text, a number, `1`/`0` for a boolean, nothing for null or
/// none; of `{name, …}` (an owner given whole) the name.
fn val(v: &Value, k: &str) -> String {
    match v.get(k) {
        Some(Value::String(s)) => line(s),
        Some(Value::Number(n)) => n.to_string(),
        Some(Value::Bool(b)) => u8::from(*b).to_string(),
        Some(o @ Value::Object(_)) => o.get("name").and_then(Value::as_str).map(line).unwrap_or_default(),
        _ => String::new(),
    }
}

fn row(v: &Value, keys: &[&'static str]) -> Row {
    keys.iter().map(|k| (*k, val(v, k))).collect()
}

fn rows(v: Option<&Value>, keys: &[&'static str], most: usize) -> Vec<Row> {
    v.and_then(Value::as_array).into_iter().flatten().take(most).map(|r| row(r, keys)).collect()
}

fn at_of(v: Option<&Value>) -> Option<[f32; 2]> {
    crate::places::at_of(v).map(|(at, _)| at)
}

fn left(until: Instant, now: Instant) -> u64 {
    until.saturating_duration_since(now).as_secs()
}

/// Businesses' ids (`owned`, `mine`): none with a comma, they are written as one line.
fn ids(v: Option<&Value>) -> Option<Vec<String>> {
    Some(v?.as_array()?.iter().filter_map(Value::as_str).map(|id| line(id).replace(',', "")).filter(|id| !id.is_empty()).take(MOST_ROWS).collect())
}

fn job_of(j: &Value) -> (String, String, String, String) {
    (val(j, "id"), val(j, "name"), val(j, "role"), val(j, "wage"))
}

fn yes(v: &str) -> bool {
    matches!(v, "1" | "yes" | "true" | "on")
}

/// A new greeting, or none: nothing of the last server's businesses stays.
pub fn welcome() {
    reset();
}

pub fn reset() {
    state(|s| *s = State::default());
}

/// With the character, once, on a server whose places have a business: the list (where this
/// player works is in it) and the inventory; the server sends them only when asked.
pub fn first_asks() -> Vec<(&'static str, Value)> {
    let there = crate::places::has_kind("business");
    state(|s| {
        if s.asked || !there {
            return Vec::new();
        }
        s.asked = true;
        vec![("biz_list", json!({})), ("inventory", json!({}))]
    })
}

/// `char`'s `business {owned: [id…], job: {id, name, role, wage} | null, shift: id | null}`, in
/// every `char` of a server with businesses: sent again when the character is hired, fired, quits,
/// is paid another wage, starts a shift, or the server ends one (80 m walked away, no money for the
/// wage, the business sold). What it says of the job and the shift is so, whatever an `ok` or a
/// list said before. A `char` without it (an older server) changes nothing.
pub fn character(c: &Value) {
    let Some(b) = c.get("business").filter(|b| b.is_object()) else { return };
    let owned = ids(b.get("owned"));
    let job = b.get("job").filter(|j| j.is_object()).map(job_of);
    let shift = b.get("shift").and_then(Value::as_str).is_some_and(|id| !id.trim().is_empty());
    state(|s| {
        if let Some(owned) = owned {
            s.owned = owned;
        }
        s.job = job;
        s.shift = shift;
    });
}

/// One of the server's messages about the businesses; `false`: `op` is none of them.
pub fn received(op: &str, payload: &Value, now: Instant) -> bool {
    match op {
        "biz_list" => biz_list(payload),
        "biz" => biz(payload, now),
        "biz_manage" => biz_manage(payload),
        "biz_log" => biz_log(payload),
        "inventory" => inventory(payload),
        "supply_orders" => supply_orders(payload),
        "biz_rob" => biz_rob(payload, now),
        "biz_alarm" => biz_alarm(payload, now),
        "item_effect" => item_effect(payload),
        _ => return false,
    }
    true
}

/// The lists a build's order asks for, answered by the list itself (no `ok`), or refused.
pub fn is_list(op: &str) -> bool {
    matches!(op, "biz_list" | "biz" | "biz_manage" | "biz_log" | "inventory" | "supply_orders")
}

/// Whether `cmd` is an order of the build's that asks for one of those lists (`rp_biz_manage`).
pub fn is_list_order(cmd: &str) -> bool {
    ORDERS.contains(&cmd) && cmd.strip_prefix("rp_").is_some_and(is_list)
}

/// `biz_list {list: [{id, name, btype, type_title, area, pos, price, tax_day, owned, owner, open,
/// mine}], mine, max, job: {id, name, role, wage} | null}`.
fn biz_list(payload: &Value) {
    const KEYS: [&str; 11] = ["id", "name", "btype", "type_title", "area", "price", "tax_day", "owned", "owner", "open", "mine"];
    let list: Vec<_> =
        payload.get("list").and_then(Value::as_array).into_iter().flatten().take(MOST_ROWS).map(|b| (row(b, &KEYS), at_of(b.get("pos")))).collect();
    let job = payload.get("job").filter(|j| j.is_object());
    let owned = ids(payload.get("mine"));
    state(|s| {
        s.listed = true;
        s.list = list;
        s.max = payload.get("max").and_then(Value::as_i64);
        if let Some(owned) = owned {
            s.owned = owned;
        }
        if payload.get("job").is_some() {
            s.job = job.map(job_of);
        }
        // The shift, when the server says it with the job (`on_shift`); with no job and no
        // business of one's own there is none.
        let mine = !s.owned.is_empty() || s.list.iter().any(|(r, _)| r.iter().any(|(k, v)| *k == "mine" && !v.is_empty()));
        match job.and_then(|j| j.get("on_shift")).and_then(Value::as_bool) {
            Some(on) => s.shift = on,
            None if s.job.is_none() && !mine => s.shift = false,
            None => {}
        }
    });
}

/// `biz {id, name, btype, type_title, area, pos, price, owned, owner, mine, open, staffed, goods:
/// [{good, title, price, base, stock, city, effect, needs}], rob_ready_s}`.
fn biz(payload: &Value, now: Instant) {
    const KEYS: [&str; 10] = ["id", "name", "btype", "type_title", "owner", "owned", "open", "staffed", "price", "mine"];
    const GOODS: [&str; 8] = ["good", "title", "price", "base", "stock", "city", "effect", "needs"];
    let id = val(payload, "id");
    if id.is_empty() {
        return;
    }
    let card = Card {
        id,
        row: row(payload, &KEYS),
        ready: payload.get("rob_ready_s").and_then(Value::as_u64).map(|s| now + Duration::from_secs(s.min(86_400))),
        goods: rows(payload.get("goods"), &GOODS, MOST_ROWS),
    };
    state(|s| {
        s.listed = true;
        s.card = Some(card);
    });
}

/// `biz_manage {id, name, btype, role, open, price, sell_price, till, account, loan, loan_max,
/// loan_day_bp, tax_day, tax_due, tax_left_s, security, storage, cap, staffed, upgrades, goods,
/// staff, wages: {manager, worker}, orders, stats: {day, week}, log}`.
fn biz_manage(payload: &Value) {
    const KEYS: [&str; 18] = [
        "id", "name", "btype", "role", "open", "price", "sell_price", "till", "account", "loan", "loan_max", "tax_day", "tax_due", "tax_left_s",
        "security", "storage", "cap", "staffed",
    ];
    let id = val(payload, "id");
    if id.is_empty() {
        return;
    }
    let mut main = row(payload, &KEYS);
    let none = Value::Null;
    let wages = payload.get("wages").unwrap_or(&none);
    main.push(("wage_manager", val(wages, "manager")));
    main.push(("wage_worker", val(wages, "worker")));
    let stats = payload.get("stats").unwrap_or(&none);
    for (span, keys) in [("day", ["day_sales", "day_revenue", "day_spent"]), ("week", ["week_sales", "week_revenue", "week_spent"])] {
        let of = stats.get(span).unwrap_or(&none);
        for (key, from) in keys.into_iter().zip(["sales", "revenue", "spent"]) {
            main.push((key, val(of, from)));
        }
    }
    // An order's lines as one ready line: «Вода ×50, Обед ×20».
    let orders = payload
        .get("orders")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .take(MOST_ROWS)
        .map(|o| {
            let text: Vec<String> = o
                .get("lines")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .map(|l| {
                    let title = Some(val(l, "title")).filter(|t| !t.is_empty()).unwrap_or_else(|| val(l, "good"));
                    format!("{title} ×{}", val(l, "qty"))
                })
                .collect();
            vec![("id", val(o, "id")), ("state", val(o, "state")), ("text", line(&text.join(", "))), ("cost", val(o, "cost")), ("fee", val(o, "fee")), ("age_s", val(o, "age_s")), ("by", val(o, "by"))]
        })
        .collect();
    let manage = Manage {
        id,
        row: main,
        upgrades: rows(payload.get("upgrades"), &["what", "title", "level", "max", "cost"], MOST_ROWS),
        stock: rows(payload.get("goods"), &["good", "title", "cost", "base", "min", "max", "price", "stock", "incoming"], MOST_ROWS),
        staff: rows(payload.get("staff"), &["passport", "name", "role", "wage", "on_shift", "online"], MOST_ROWS),
        orders,
    };
    let log = payload.get("log").map(|l| log_rows(Some(l), LOG_SHORT));
    state(|s| {
        s.listed = true;
        if let Some(log) = log {
            s.log = log;
        } else if s.manage.as_ref().is_some_and(|m| m.id != manage.id) {
            s.log.clear();
        }
        s.manage = Some(manage);
    });
}

fn log_rows(list: Option<&Value>, most: usize) -> Vec<Row> {
    rows(list, &["at", "kind", "who", "text", "amount"], most)
}

/// `biz_log {id, list: [{at, kind, who, text, amount}]}`: the journal's last hundred lines.
fn biz_log(payload: &Value) {
    let log = log_rows(payload.get("list"), LOG_LONG);
    state(|s| s.log = log);
}

/// `inventory {list: [{item, title, n, effect, amount}], max}`.
fn inventory(payload: &Value) {
    let items = rows(payload.get("list"), &["item", "title", "n", "effect", "amount"], MOST_ROWS);
    state(|s| {
        s.items = items;
        s.inventory_max = payload.get("max").and_then(Value::as_i64);
    });
}

/// `supply_orders {list: [{id, biz, name, btype, pos, units, fee, dist_m, age_s}], mine}`.
fn supply_orders(payload: &Value) {
    let list = rows(payload.get("list"), &["id", "biz", "name", "btype", "units", "fee", "dist_m", "age_s"], MOST_ROWS);
    state(|s| {
        s.supply = list;
        if payload.get("mine").is_some() {
            s.supply_mine = val(payload, "mine");
        }
    });
}

/// The server's `job`: a supply's haul under way (`job: "supply"`, its `order`), or none.
pub fn haul(order: Option<String>) {
    state(|s| s.supply_mine = order.unwrap_or_default());
}

/// `biz_rob {state: start|tick|done|failed, id, name, left_s, got, why}`, to the robber.
fn biz_rob(payload: &Value, now: Instant) {
    let (id, name) = (val(payload, "id"), val(payload, "name"));
    let left_s = payload.get("left_s").and_then(Value::as_u64).unwrap_or(0).min(3600);
    let word = val(payload, "state");
    state(|s| match word.as_str() {
        "start" | "tick" => s.rob = Some((id, now + Duration::from_secs(left_s))),
        _ => s.rob = None,
    });
    let place = if name.is_empty() { String::new() } else { format!(" ({name})") };
    match word.as_str() {
        "start" => crate::chat::local("warn", "Ограбление", &format!("Не уходите из круга {left_s} с{place}.")),
        "done" => crate::chat::local("info", "Ограбление", &format!("Добыча: ${}{place}.", val(payload, "got"))),
        "failed" => {
            let why = val(payload, "why");
            crate::chat::local("warn", "Ограбление", &if why.is_empty() { format!("Сорвалось{place}.") } else { format!("Сорвалось: {why}{place}.") });
        }
        _ => {}
    }
}

/// `biz_alarm {id, name, btype, pos}`, to the police on duty, the owner and the shift: marked on
/// the map for [`ALARM_SHOWN`], said as a notice.
fn biz_alarm(payload: &Value, now: Instant) {
    let (id, name) = (val(payload, "id"), val(payload, "name"));
    if let Some(at) = at_of(payload.get("pos")) {
        state(|s| {
            s.alarms.retain(|a| a.id != id);
            s.alarms.push_back(Alarm { id, name: name.clone(), at, seen: now });
            while s.alarms.len() > MOST_ALARMS {
                s.alarms.pop_front();
            }
        });
    }
    crate::chat::local("warn", "Тревога", &format!("Ограбление: {}. Метка на карте.", if name.is_empty() { "бизнес" } else { &name }));
}

/// A weapon's hash: a number (as the server gives it), or its text (`0x…`, decimal).
fn hash_of(v: Option<&Value>) -> Option<u32> {
    let h = match v? {
        Value::Number(n) => match (n.as_u64(), n.as_i64()) {
            (Some(u), _) => u32::try_from(u).ok()?,
            (None, Some(i)) => i32::try_from(i).ok()? as u32,
            _ => return None,
        },
        Value::String(s) => {
            let s = s.trim();
            match s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
                Some(hex) => u32::from_str_radix(hex, 16).ok()?,
                None => s.parse::<u32>().ok()?,
            }
        }
        _ => return None,
    };
    (h != 0).then_some(h)
}

/// `item_effect {item, effect, amount, weapon?, ammo?, vehicle?, nitro?}`: what the fiber does
/// (`heal`, `armor`, `repair`, `weapon`, `ammo`); `refuel` and `drunk` are only said (the mod has
/// no fuel and no drunkenness); `nitro` goes on the car's nitro (`crate::nitro`, kept in
/// [`nitro`] too), `nitro_fill` fills its tank.
fn item_effect(payload: &Value) {
    let amount = payload.get("amount").and_then(Value::as_i64).unwrap_or(0);
    let effect = match val(payload, "effect").as_str() {
        "heal" if amount > 0 => Some(Effect::Heal(amount.min(10_000) as i32)),
        "armor" if amount > 0 => Some(Effect::Armor(amount.min(i64::from(crate::progress::ARMOR_MOST)) as i32)),
        "repair" => Some(Effect::Repair),
        "weapon" => hash_of(payload.get("weapon")).map(|hash| {
            let ammo = payload.get("ammo").and_then(Value::as_i64).unwrap_or(amount);
            Effect::Weapon { hash, ammo: ammo.clamp(0, AMMO_MOST) as i32 }
        }),
        "ammo" if amount > 0 => Some(Effect::Ammo(amount.min(AMMO_MOST) as i32)),
        "refuel" => {
            crate::chat::local("info", "Заправка", "Бак полон.");
            None
        }
        "drunk" => {
            crate::chat::local("info", "Бар", "Вы выпили.");
            None
        }
        "nitro" => {
            if let Some(n) = Nitro::parse(payload.get("nitro")) {
                state(|s| s.nitro = Some((val(payload, "vehicle"), n)));
                // On the car out at once (`crate::nitro`), not only from its next `vehicle_spawn`.
                if let Some(spec) = crate::nitro::Spec::parse(payload.get("nitro")) {
                    crate::nitro::fitted(&val(payload, "vehicle"), spec);
                    let text = format!(
                        "Нитро {} уровня установлено: баллон на {} с, полный за {} с. За рулём держите клавишу нитро (Левый Shift).",
                        spec.level,
                        spec.capacity() as u32,
                        spec.recharge_s
                    );
                    crate::chat::local("info", "Нитро", &text);
                }
            }
            None
        }
        // A workshop's fill (the contract «нитро-система», §3): the tank full and cool.
        "nitro_fill" => {
            if crate::nitro::filled(&val(payload, "vehicle")) {
                crate::chat::local("info", "Нитро", "Баллон нитро заправлен.");
            } else {
                crate::chat::local("warn", "Нитро", "На этой машине нет нитро: сначала поставьте его в мастерской.");
            }
            None
        }
        _ => None,
    };
    if let Some(e) = effect {
        state(|s| {
            if s.effects.len() < MOST_EFFECTS {
                s.effects.push_back(e);
            }
        });
    }
}

/// The fiber: the next effect to do in the game.
pub fn take_effect() -> Option<Effect> {
    state(|s| s.effects.pop_front())
}

/// The last nitro the server fitted by `item_effect`: the garage's car (its id) and what it has.
/// For the car's nitro (`crate::nitro` of the nitro branch): this branch has none of its own.
pub fn nitro() -> Option<(String, Nitro)> {
    state(|s| s.nitro.clone())
}

/// E held at a business's sign (`crate::places`): its card is asked for; another's goes.
pub fn opened(id: &str) {
    state(|s| {
        if s.card.as_ref().is_some_and(|c| c.id != id) {
            s.card = None;
        }
    });
}

/// An order of the businesses answered (`crate::rp::answered`): the shift asked for is so now, a
/// job quit is none, a supply taken is this player's.
pub fn answered(cmd: &str, payload: &Value, ok: bool) {
    state(|s| match cmd {
        "rp_biz_shift" => {
            if let Some(on) = s.shift_asked.take()
                && ok
            {
                s.shift = payload.get("on").and_then(Value::as_bool).unwrap_or(on);
            }
        }
        "rp_biz_quit" if ok => {
            s.job = None;
            s.shift = false;
        }
        "rp_supply_take" if ok => s.supply_mine = val(payload, "order"),
        "rp_supply_deliver" | "rp_supply_drop" if ok => s.supply_mine.clear(),
        _ => {}
    });
}

/// A business of the list (`rp_mark what=biz` when the places have none of this id): its
/// position and name.
pub fn find(id: &str) -> Option<([f32; 2], String)> {
    state(|s| {
        s.list.iter().find_map(|(r, at)| {
            let at = (*at)?;
            let get = |k: &str| r.iter().find(|(n, _)| *n == k).map_or(String::new(), |(_, v)| v.clone());
            (get("id") == id).then(|| (at, get("name")))
        })
    })
}

/// What goes on the map now: the alarms of the last [`ALARM_SHOWN`].
pub fn marks(now: Instant) -> Vec<(&'static str, [f32; 2], String)> {
    state(|s| s.alarms.iter().filter(|a| now < a.seen + ALARM_SHOWN).map(|a| ("police", a.at, format!("Тревога: {}", a.name))).collect())
}

/// `[rp]`'s keys: `business`, one's own businesses, where this player works and the shift, a
/// robbery under way, the inventory's size, the supply hauled.
pub fn rp_keys(now: Instant) -> String {
    let places = crate::places::has_kind("business");
    state(|s| {
        if !places && !s.listed {
            return "business=0\n".to_string();
        }
        // A robbery the server never ended: gone a while after its time.
        if s.rob.as_ref().is_some_and(|(_, until)| now >= *until + Duration::from_secs(10)) {
            s.rob = None;
        }
        let num = |v: Option<i64>| v.map_or(String::new(), |n| n.to_string());
        let (id, name, role, wage) = s.job.clone().unwrap_or_default();
        let (rob, rob_left) = s.rob.as_ref().map_or((String::new(), String::new()), |(id, until)| (id.clone(), left(*until, now).to_string()));
        format!(
            "business=1\nbiz_max={}\nbiz_owned={}\nbiz_job={id}\nbiz_job_name={name}\nbiz_job_role={role}\nbiz_job_wage={wage}\nbiz_shift={}\nbiz_rob={rob}\nbiz_rob_left_s={rob_left}\ninventory_max={}\nsupply_mine={}\n",
            num(s.max),
            s.owned.join(","),
            u8::from(s.shift),
            num(s.inventory_max),
            s.supply_mine
        )
    })
}

fn push(t: &mut String, name: &str, row: &Row) {
    t.push_str(&format!("[{name}]\n"));
    for (k, v) in row {
        t.push_str(&format!("{k}={v}\n"));
    }
}

/// The sections, with `dist_m` from `me` for the list's businesses.
pub fn sections(me: Option<[f32; 3]>, now: Instant) -> String {
    state(|s| {
        let mut t = String::new();
        for (r, at) in &s.list {
            push(&mut t, "rp_biz", r);
            let d = at.zip(me).map(|(at, me)| ((at[0] - me[0]).powi(2) + (at[1] - me[1]).powi(2)).sqrt());
            t.push_str(&format!("dist_m={}\n", d.map_or(String::new(), |d| format!("{d:.0}"))));
        }
        if let Some(c) = &s.card {
            push(&mut t, "rp_biz_card", &c.row);
            t.push_str(&format!("rob_ready_s={}\n", c.ready.map_or(String::new(), |r| left(r, now).to_string())));
            for g in &c.goods {
                push(&mut t, "rp_biz_good", g);
            }
        }
        if let Some(m) = &s.manage {
            push(&mut t, "rp_biz_manage", &m.row);
            for (name, list) in [("rp_biz_upgrade", &m.upgrades), ("rp_biz_stock", &m.stock), ("rp_biz_staff", &m.staff), ("rp_biz_order", &m.orders)] {
                for r in list {
                    push(&mut t, name, r);
                }
            }
        }
        for (name, list) in [("rp_biz_log", &s.log), ("rp_item", &s.items), ("rp_supply", &s.supply)] {
            for r in list {
                push(&mut t, name, r);
            }
        }
        t
    })
}

/// F10's orders of the businesses (the contract's section 6): `rp_<op>` → `<op>`.
pub const ORDERS: [&str; 29] = [
    "rp_biz_list",
    "rp_biz",
    "rp_biz_buy",
    "rp_biz_sell",
    "rp_biz_manage",
    "rp_biz_price",
    "rp_biz_open",
    "rp_biz_order",
    "rp_biz_collect",
    "rp_biz_deposit",
    "rp_biz_withdraw",
    "rp_biz_loan",
    "rp_biz_repay",
    "rp_biz_upgrade",
    "rp_biz_hire",
    "rp_biz_fire",
    "rp_biz_wage",
    "rp_biz_quit",
    "rp_biz_shift",
    "rp_biz_log",
    "rp_goods_buy",
    "rp_vehicle_tune",
    "rp_inventory",
    "rp_item_use",
    "rp_supply_orders",
    "rp_supply_take",
    "rp_supply_deliver",
    "rp_supply_drop",
    "rp_biz_rob",
];

/// Keys that are numbers to the server (each with the least it may be), and those that are booleans.
const NUMBERS: [(&str, i64); 5] = [("price", 0), ("qty", 1), ("amount", 1), ("wage", 0), ("vehicle", 1)];
const BOOLS: [&str; 3] = ["open", "on", "express"];
/// The orders whose `id` is a number (a supply order's, a garage's car); a business's is its
/// place's id, text.
const NUMBER_IDS: [&str; 2] = ["rp_supply_take", "rp_vehicle_tune"];

/// The keys an order may not go without, each with the refusal said at once.
fn needed(cmd: &str) -> &'static [(&'static str, &'static str)] {
    match cmd {
        "rp_biz_price" => &[("good", "bad_good"), ("price", "bad_price")],
        "rp_biz_open" => &[("open", "bad_open")],
        "rp_biz_order" => &[("good", "bad_good"), ("qty", "bad_qty")],
        "rp_biz_deposit" | "rp_biz_withdraw" | "rp_biz_loan" | "rp_biz_repay" => &[("amount", "bad_amount")],
        "rp_biz_upgrade" => &[("what", "bad_what")],
        "rp_biz_hire" => &[("passport", "no_passport"), ("role", "bad_role")],
        "rp_biz_fire" => &[("passport", "no_passport")],
        "rp_biz_wage" => &[("role", "bad_role"), ("wage", "bad_wage")],
        "rp_biz_shift" => &[("on", "bad_on")],
        "rp_goods_buy" => &[("good", "bad_good")],
        "rp_vehicle_tune" => &[("id", "no_vehicle"), ("item", "no_item")],
        "rp_item_use" => &[("item", "no_item")],
        "rp_supply_take" => &[("id", "no_order")],
        _ => &[],
    }
}

/// An order of the businesses as the server's op: `None` when `cmd` is none of them; `Err`:
/// refused at once. A key left empty is not sent (the server takes the business at whose sign the
/// player stands, the whole till, one piece).
pub fn request(cmd: &str, fields: &[(String, String)]) -> Option<Result<(&'static str, Value), String>> {
    let op = ORDERS.iter().find(|c| **c == cmd)?.strip_prefix("rp_")?;
    let mut payload = json!({});
    for (k, v) in fields {
        let (k, v) = (k.as_str(), v.trim());
        let named = !k.is_empty() && k.len() <= 40 && k.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_');
        if !named || k == "rid" || v.is_empty() {
            continue;
        }
        let least = NUMBERS.iter().find(|(n, _)| *n == k).map(|(_, least)| *least).or((k == "id" && NUMBER_IDS.contains(&cmd)).then_some(0));
        payload[k] = if BOOLS.contains(&k) {
            json!(yes(v))
        } else if let Some(least) = least {
            match v.parse::<i64>() {
                Ok(n) if (least..=1_000_000_000).contains(&n) => json!(n),
                _ => return Some(Err(format!("bad_{k}"))),
            }
        } else {
            json!(line(v))
        };
    }
    if let Some((_, code)) = needed(cmd).iter().find(|(k, _)| payload.get(*k).is_none()) {
        return Some(Err(code.to_string()));
    }
    if cmd == "rp_biz_shift" {
        let on = payload.get("on").and_then(Value::as_bool);
        state(|s| s.shift_asked = on);
    }
    Some(Ok((op, payload)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn f(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
        pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    #[test]
    fn f10s_orders_become_the_servers_ops_with_numbers_and_booleans() {
        let _rp = crate::rp::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        reset();
        let r = |cmd: &str, pairs: &[(&str, &str)]| request(cmd, &f(pairs));
        assert_eq!(r("rp_biz_list", &[]), Some(Ok(("biz_list", json!({})))));
        assert_eq!(r("rp_biz", &[("id", "shop_ocean")]), Some(Ok(("biz", json!({ "id": "shop_ocean" })))));
        assert_eq!(r("rp_biz_buy", &[("id", "")]), Some(Ok(("biz_buy", json!({})))), "no id: the one at whose sign the player stands");
        assert_eq!(r("rp_biz_price", &[("id", "shop_ocean"), ("good", "water"), ("price", "45")]), Some(Ok(("biz_price", json!({ "id": "shop_ocean", "good": "water", "price": 45 })))));
        assert_eq!(r("rp_biz_price", &[("id", "shop_ocean"), ("good", "water"), ("price", "дорого")]), Some(Err("bad_price".into())));
        assert_eq!(r("rp_biz_price", &[("id", "shop_ocean"), ("price", "45")]), Some(Err("bad_good".into())));
        assert_eq!(r("rp_biz_open", &[("id", "shop_ocean"), ("open", "0")]), Some(Ok(("biz_open", json!({ "id": "shop_ocean", "open": false })))));
        assert_eq!(r("rp_biz_open", &[("id", "shop_ocean")]), Some(Err("bad_open".into())), "never closed by a key left out");
        assert_eq!(
            r("rp_biz_order", &[("id", "shop_ocean"), ("good", "water"), ("qty", "50"), ("express", "1")]),
            Some(Ok(("biz_order", json!({ "id": "shop_ocean", "good": "water", "qty": 50, "express": true }))))
        );
        assert_eq!(r("rp_biz_order", &[("id", "shop_ocean"), ("good", "water"), ("qty", "0")]), Some(Err("bad_qty".into())));
        assert_eq!(r("rp_biz_collect", &[("id", "shop_ocean")]), Some(Ok(("biz_collect", json!({ "id": "shop_ocean" })))), "the whole till");
        assert_eq!(r("rp_biz_collect", &[("id", "shop_ocean"), ("amount", "700")]), Some(Ok(("biz_collect", json!({ "id": "shop_ocean", "amount": 700 })))));
        for (cmd, op) in [("rp_biz_deposit", "biz_deposit"), ("rp_biz_withdraw", "biz_withdraw"), ("rp_biz_loan", "biz_loan"), ("rp_biz_repay", "biz_repay")] {
            assert_eq!(r(cmd, &[("id", "bar_1"), ("amount", "5000")]), Some(Ok((op, json!({ "id": "bar_1", "amount": 5000 })))));
            assert_eq!(r(cmd, &[("id", "bar_1")]), Some(Err("bad_amount".into())));
        }
        assert_eq!(r("rp_biz_upgrade", &[("id", "bar_1"), ("what", "security")]), Some(Ok(("biz_upgrade", json!({ "id": "bar_1", "what": "security" })))));
        assert_eq!(r("rp_biz_hire", &[("id", "bar_1"), ("passport", "654321"), ("role", "worker")]), Some(Ok(("biz_hire", json!({ "id": "bar_1", "passport": "654321", "role": "worker" })))));
        assert_eq!(r("rp_biz_fire", &[("id", "bar_1")]), Some(Err("no_passport".into())));
        assert_eq!(r("rp_biz_wage", &[("id", "bar_1"), ("role", "manager"), ("wage", "450")]), Some(Ok(("biz_wage", json!({ "id": "bar_1", "role": "manager", "wage": 450 })))));
        assert_eq!(r("rp_biz_quit", &[]), Some(Ok(("biz_quit", json!({})))));
        assert_eq!(r("rp_biz_shift", &[("on", "1")]), Some(Ok(("biz_shift", json!({ "on": true })))));
        assert_eq!(r("rp_goods_buy", &[("id", "shop_ocean"), ("good", "medkit"), ("qty", "2"), ("vehicle", "")]), Some(Ok(("goods_buy", json!({ "id": "shop_ocean", "good": "medkit", "qty": 2 })))));
        assert_eq!(r("rp_goods_buy", &[("good", "nitro1"), ("vehicle", "7")]), Some(Ok(("goods_buy", json!({ "good": "nitro1", "vehicle": 7 })))));
        // A garage's car and a supply order are numbers; a business is its place's id.
        assert_eq!(r("rp_vehicle_tune", &[("id", "7"), ("item", "nitro2")]), Some(Ok(("vehicle_tune", json!({ "id": 7, "item": "nitro2" })))));
        assert_eq!(r("rp_vehicle_tune", &[("item", "nitro2")]), Some(Err("no_vehicle".into())));
        assert_eq!(r("rp_supply_take", &[("id", "12")]), Some(Ok(("supply_take", json!({ "id": 12 })))));
        assert_eq!(r("rp_supply_take", &[("id", "x")]), Some(Err("bad_id".into())));
        assert_eq!(r("rp_item_use", &[("item", "medkit"), ("rid", "x")]), Some(Ok(("item_use", json!({ "item": "medkit" })))));
        assert_eq!(r("rp_item_use", &[]), Some(Err("no_item".into())));
        assert_eq!(r("rp_biz_rob", &[("id", "gun_1")]), Some(Ok(("biz_rob", json!({ "id": "gun_1" })))));
        for (cmd, op) in [("rp_inventory", "inventory"), ("rp_supply_orders", "supply_orders"), ("rp_supply_deliver", "supply_deliver"), ("rp_supply_drop", "supply_drop"), ("rp_biz_sell", "biz_sell"), ("rp_biz_manage", "biz_manage"), ("rp_biz_log", "biz_log")] {
            assert_eq!(r(cmd, &[]), Some(Ok((op, json!({})))));
        }
        assert_eq!(r("rp_biz_burn", &[]), None);
        assert!(ORDERS.iter().all(|c| r(c, &[("id", "1"), ("good", "g"), ("price", "1"), ("open", "1"), ("qty", "1"), ("amount", "1"), ("what", "w"), ("passport", "1"), ("role", "r"), ("wage", "1"), ("on", "1"), ("item", "i")]).is_some_and(|r| r.is_ok())));
        assert!(is_list("biz_manage") && is_list("inventory") && !is_list("biz_buy") && !is_list("biz_rob"));
        reset();
    }

    #[test]
    fn the_list_the_card_and_the_owners_page_go_to_status_ini() {
        let _rp = crate::rp::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _chat = crate::chat::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        reset();
        crate::places::reset();
        let now = Instant::now();
        assert_eq!(rp_keys(now), "business=0\n");
        assert!(first_asks().is_empty(), "a server without businesses is asked nothing");
        // The places have a business: `business=1`, the list and the inventory asked for once.
        crate::places::set_list(Some(&json!([{ "id": "shop_ocean", "kind": "business", "btype": "shop", "name": "Магазин 24/7", "pos": [3.0, 4.0, null],
            "radius": 10, "label": "Магазин 24/7 — зажмите E", "action": "biz", "menu": true, "price": 250000 }])));
        assert!(rp_keys(now).starts_with("business=1\n"));
        assert_eq!(first_asks(), vec![("biz_list", json!({})), ("inventory", json!({}))]);
        assert!(first_asks().is_empty());
        assert!(received("biz_list", &json!({ "list": [
            { "id": "shop_ocean", "name": "Магазин 24/7", "btype": "shop", "type_title": "Магазин", "area": "Оушен-Бич", "pos": [3.0, 4.0, null],
              "price": 250000, "tax_day": 750, "owned": true, "owner": "Анна Смирнова", "open": true, "mine": null },
            { "id": "bar_1", "name": "Бар «Малибу»", "btype": "bar", "type_title": "Бар", "area": "Вайс-Пойнт", "pos": [30.0, 40.0, 5.0],
              "price": 400000, "tax_day": 1200, "owned": false, "owner": null, "open": true, "mine": "worker" }
        ], "mine": [], "max": 2, "job": { "id": "bar_1", "name": "Бар «Малибу»", "role": "worker", "wage": 300 } }), now));
        let t = sections(Some([0.0, 0.0, 0.0]), now);
        assert!(t.starts_with("[rp_biz]\nid=shop_ocean\nname=Магазин 24/7\nbtype=shop\ntype_title=Магазин\narea=Оушен-Бич\nprice=250000\ntax_day=750\nowned=1\nowner=Анна Смирнова\nopen=1\nmine=\ndist_m=5\n"), "{t}");
        assert!(t.contains("[rp_biz]\nid=bar_1\nname=Бар «Малибу»\nbtype=bar\ntype_title=Бар\narea=Вайс-Пойнт\nprice=400000\ntax_day=1200\nowned=0\nowner=\nopen=1\nmine=worker\ndist_m=50\n"), "{t}");
        assert_eq!(
            rp_keys(now),
            "business=1\nbiz_max=2\nbiz_owned=\nbiz_job=bar_1\nbiz_job_name=Бар «Малибу»\nbiz_job_role=worker\nbiz_job_wage=300\nbiz_shift=0\nbiz_rob=\nbiz_rob_left_s=\ninventory_max=\nsupply_mine=\n"
        );
        assert_eq!(find("bar_1"), Some(([30.0, 40.0], "Бар «Малибу»".to_string())));
        // The shift: asked, then confirmed; a job quit ends it.
        let _ = request("rp_biz_shift", &f(&[("on", "1")]));
        assert!(rp_keys(now).contains("biz_shift=0\n"), "not before the server says");
        answered("rp_biz_shift", &json!({ "op": "biz_shift" }), true);
        assert!(rp_keys(now).contains("biz_shift=1\n"));
        answered("rp_biz_quit", &json!({}), true);
        assert!(rp_keys(now).contains("biz_job=\nbiz_job_name=\nbiz_job_role=\nbiz_job_wage=\nbiz_shift=0\n"));

        // One business's card: its goods; the robbery's wait counted down.
        assert!(received("biz", &json!({ "id": "shop_ocean", "name": "Магазин 24/7", "btype": "shop", "type_title": "Магазин", "area": "Оушен-Бич",
            "pos": [3.0, 4.0, null], "price": 250000, "owned": true, "owner": "Анна Смирнова", "mine": null, "open": true, "staffed": false,
            "goods": [
                { "good": "water", "title": "Вода", "price": 45, "base": 40, "stock": 12, "city": false, "effect": "item", "needs": null },
                { "good": "medkit", "title": "Аптечка", "price": 600, "base": 400, "stock": null, "city": true, "effect": "item", "needs": null },
                { "good": "nitro1", "title": "Нитро I", "price": 8000, "base": 8000, "stock": 3, "city": false, "effect": "nitro", "needs": "vehicle" }
            ], "rob_ready_s": 120 }), now));
        let t = sections(None, now + Duration::from_secs(20));
        assert!(t.contains("[rp_biz_card]\nid=shop_ocean\nname=Магазин 24/7\nbtype=shop\ntype_title=Магазин\nowner=Анна Смирнова\nowned=1\nopen=1\nstaffed=0\nprice=250000\nmine=\nrob_ready_s=100\n"), "{t}");
        assert!(t.contains("[rp_biz_good]\ngood=water\ntitle=Вода\nprice=45\nbase=40\nstock=12\ncity=0\neffect=item\nneeds=\n"), "{t}");
        assert!(t.contains("[rp_biz_good]\ngood=medkit\ntitle=Аптечка\nprice=600\nbase=400\nstock=\ncity=1\neffect=item\nneeds=\n"), "the city's: no stock");
        assert!(t.contains("[rp_biz_good]\ngood=nitro1\ntitle=Нитро I\nprice=8000\nbase=8000\nstock=3\ncity=0\neffect=nitro\nneeds=vehicle\n"), "{t}");
        // E at another business: the old card is not shown as its.
        opened("shop_ocean");
        assert!(sections(None, now).contains("[rp_biz_card]"));
        opened("bar_1");
        assert!(!sections(None, now).contains("[rp_biz_card]") && !sections(None, now).contains("[rp_biz_good]"));

        // The owner's page.
        assert!(received("biz_manage", &json!({ "id": "shop_ocean", "name": "Магазин 24/7", "btype": "shop", "role": "owner", "open": true, "price": 250000,
            "sell_price": 150000, "till": 1800, "account": 42000, "loan": 0, "loan_max": 75000, "loan_day_bp": 200, "tax_day": 750, "tax_due": 0,
            "tax_left_s": 80000, "security": 1, "storage": 0, "cap": 100, "staffed": true,
            "upgrades": [{ "what": "security", "title": "Охрана", "level": 1, "max": 2, "cost": 40000 }, { "what": "storage", "title": "Склад", "level": 0, "max": 2, "cost": 20000 }],
            "goods": [{ "good": "water", "title": "Вода", "cost": 20, "base": 40, "min": 28, "max": 60, "price": 45, "stock": 12, "incoming": 50 }],
            "staff": [{ "passport": "654321", "name": "Борис Козлов", "role": "worker", "wage": 300, "on_shift": true, "online": true }],
            "wages": { "manager": 450, "worker": 300 },
            "orders": [{ "id": 12, "state": "open", "lines": [{ "good": "water", "title": "Вода", "qty": 50 }, { "good": "lunch", "title": "Обед", "qty": 20 }], "cost": 1500, "fee": 380, "age_s": 95, "by": "Анна Смирнова" }],
            "stats": { "day": { "sales": 14, "revenue": 2300, "spent": 1880 }, "week": { "sales": 90, "revenue": 15100, "spent": 9000 } },
            "log": [{ "at": 1797300000, "kind": "sale", "who": "Пётр Иванов", "text": "Вода ×2", "amount": 90 }] }), now));
        let t = sections(None, now);
        assert!(
            t.contains(
                "[rp_biz_manage]\nid=shop_ocean\nname=Магазин 24/7\nbtype=shop\nrole=owner\nopen=1\nprice=250000\nsell_price=150000\ntill=1800\naccount=42000\nloan=0\nloan_max=75000\n\
                 tax_day=750\ntax_due=0\ntax_left_s=80000\nsecurity=1\nstorage=0\ncap=100\nstaffed=1\nwage_manager=450\nwage_worker=300\n\
                 day_sales=14\nday_revenue=2300\nday_spent=1880\nweek_sales=90\nweek_revenue=15100\nweek_spent=9000\n"
            ),
            "{t}"
        );
        assert!(t.contains("[rp_biz_upgrade]\nwhat=security\ntitle=Охрана\nlevel=1\nmax=2\ncost=40000\n[rp_biz_upgrade]\nwhat=storage\ntitle=Склад\nlevel=0\nmax=2\ncost=20000\n"), "{t}");
        assert!(t.contains("[rp_biz_stock]\ngood=water\ntitle=Вода\ncost=20\nbase=40\nmin=28\nmax=60\nprice=45\nstock=12\nincoming=50\n"), "{t}");
        assert!(t.contains("[rp_biz_staff]\npassport=654321\nname=Борис Козлов\nrole=worker\nwage=300\non_shift=1\nonline=1\n"), "{t}");
        assert!(t.contains("[rp_biz_order]\nid=12\nstate=open\ntext=Вода ×50, Обед ×20\ncost=1500\nfee=380\nage_s=95\nby=Анна Смирнова\n"), "{t}");
        assert!(t.contains("[rp_biz_log]\nat=1797300000\nkind=sale\nwho=Пётр Иванов\ntext=Вода ×2\namount=90\n"), "{t}");
        // The journal: thirty lines of the page's, a hundred once asked for.
        let lines: Vec<Value> = (0..120).map(|i| json!({ "at": 1000 + i, "kind": "sale", "who": "x", "text": "y", "amount": i })).collect();
        assert!(received("biz_manage", &json!({ "id": "shop_ocean", "log": lines }), now));
        assert_eq!(sections(None, now).matches("[rp_biz_log]").count(), 30);
        assert!(received("biz_log", &json!({ "id": "shop_ocean", "list": lines }), now));
        assert_eq!(sections(None, now).matches("[rp_biz_log]").count(), 100);
        assert!(!received("biz_fire", &json!({}), now), "an order's name is no message");
        reset();
        crate::places::reset();
    }

    #[test]
    fn the_chars_business_says_the_job_the_shift_and_ones_own() {
        let _rp = crate::rp::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        reset();
        crate::places::reset();
        let now = Instant::now();
        assert!(received("biz_list", &json!({ "list": [], "mine": ["shop_crosstown"], "max": 2, "job": null }), now));
        assert!(rp_keys(now).contains("biz_owned=shop_crosstown\n"), "the list's own");
        // A shift on by the server's `ok`; then the server ends it (80 m walked away): `char`.
        let _ = request("rp_biz_shift", &f(&[("on", "1")]));
        answered("rp_biz_shift", &json!({ "op": "biz_shift" }), true);
        assert!(rp_keys(now).contains("biz_shift=1\n"));
        character(&json!({ "cash": 100 }));
        assert!(rp_keys(now).contains("biz_owned=shop_crosstown\n") && rp_keys(now).contains("biz_shift=1\n"), "an older server's `char` changes nothing");
        character(&json!({ "business": { "owned": ["shop_crosstown", "bar_rosas"], "job": null, "shift": null } }));
        assert!(rp_keys(now).contains("biz_owned=shop_crosstown,bar_rosas\nbiz_job=\nbiz_job_name=\nbiz_job_role=\nbiz_job_wage=\nbiz_shift=0\n"), "{}", rp_keys(now));
        // Hired, and on a shift there: the four keys of the job.
        character(&json!({ "business": { "owned": [], "job": { "id": "bar_rosas", "name": "Rosa's Cocktail Bar", "role": "worker", "wage": 150 }, "shift": "bar_rosas" } }));
        assert!(rp_keys(now).contains("biz_owned=\nbiz_job=bar_rosas\nbiz_job_name=Rosa's Cocktail Bar\nbiz_job_role=worker\nbiz_job_wage=150\nbiz_shift=1\n"), "{}", rp_keys(now));
        // A list that came before the news is no word against `char`'s after it.
        assert!(received("biz_list", &json!({ "list": [], "mine": [], "max": 2, "job": null }), now));
        character(&json!({ "business": { "owned": [], "job": { "id": "bar_rosas", "name": "Rosa's Cocktail Bar", "role": "manager", "wage": 450 }, "shift": null } }));
        assert!(rp_keys(now).contains("biz_job=bar_rosas\nbiz_job_name=Rosa's Cocktail Bar\nbiz_job_role=manager\nbiz_job_wage=450\nbiz_shift=0\n"));
        // Fired.
        character(&json!({ "business": { "owned": [], "job": null, "shift": null } }));
        assert!(rp_keys(now).contains("biz_job=\nbiz_job_name=\nbiz_job_role=\nbiz_job_wage=\nbiz_shift=0\n"));
        reset();
    }

    #[test]
    fn the_inventory_the_supplies_a_robbery_and_its_alarm() {
        let _rp = crate::rp::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _chat = crate::chat::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        reset();
        crate::places::reset();
        crate::chat::clear();
        let now = Instant::now();
        assert!(received("biz_list", &json!({ "list": [], "mine": [], "max": 2, "job": null }), now));
        assert!(received("inventory", &json!({ "list": [{ "item": "medkit", "title": "Аптечка", "n": 2, "effect": "heal", "amount": 50 }, { "item": "beer", "title": "Пиво", "n": 1, "effect": "drunk", "amount": 60 }], "max": 20 }), now));
        assert!(received("supply_orders", &json!({ "list": [{ "id": 12, "biz": "shop_ocean", "name": "Магазин 24/7", "btype": "shop", "pos": [3.0, 4.0, null], "units": 70, "fee": 380, "dist_m": 2900, "age_s": 95 }], "mine": null }), now));
        let t = sections(None, now);
        assert!(t.contains("[rp_item]\nitem=medkit\ntitle=Аптечка\nn=2\neffect=heal\namount=50\n[rp_item]\nitem=beer\ntitle=Пиво\nn=1\neffect=drunk\namount=60\n"), "{t}");
        assert!(t.contains("[rp_supply]\nid=12\nbiz=shop_ocean\nname=Магазин 24/7\nbtype=shop\nunits=70\nfee=380\ndist_m=2900\nage_s=95\n"), "{t}");
        assert!(rp_keys(now).contains("inventory_max=20\nsupply_mine=\n"));
        // A supply taken, hauled (the `job`), delivered.
        answered("rp_supply_take", &json!({ "op": "supply_take", "order": 12, "fee": 380 }), true);
        assert!(rp_keys(now).ends_with("supply_mine=12\n"));
        answered("rp_supply_deliver", &json!({ "paid": 380 }), true);
        assert!(rp_keys(now).ends_with("supply_mine=\n"));
        haul(Some("13".into()));
        assert!(rp_keys(now).ends_with("supply_mine=13\n"));
        assert!(received("supply_orders", &json!({ "list": [], "mine": 14 }), now));
        assert!(rp_keys(now).ends_with("supply_mine=14\n"));
        haul(None);
        assert!(rp_keys(now).ends_with("supply_mine=\n"));

        // A robbery: its seconds counted down between the server's ticks, then its end said.
        assert!(received("biz_rob", &json!({ "state": "start", "id": "gun_1", "name": "Оружейный", "left_s": 60 }), now));
        assert!(rp_keys(now + Duration::from_secs(15)).contains("biz_rob=gun_1\nbiz_rob_left_s=45\n"));
        assert!(received("biz_rob", &json!({ "state": "tick", "id": "gun_1", "name": "Оружейный", "left_s": 30 }), now + Duration::from_secs(30)));
        assert!(rp_keys(now + Duration::from_secs(40)).contains("biz_rob=gun_1\nbiz_rob_left_s=20\n"));
        assert!(received("biz_rob", &json!({ "state": "done", "id": "gun_1", "name": "Оружейный", "got": 1750 }), now));
        assert!(rp_keys(now).contains("biz_rob=\nbiz_rob_left_s=\n"));
        assert!(received("biz_rob", &json!({ "state": "start", "id": "gun_1", "left_s": 60 }), now));
        assert!(received("biz_rob", &json!({ "state": "failed", "id": "gun_1", "why": "Вы вышли из круга" }), now));
        assert!(rp_keys(now).contains("biz_rob=\n"));
        assert!(received("biz_rob", &json!({ "state": "start", "id": "gun_1", "left_s": 60 }), now));
        assert!(rp_keys(now + Duration::from_secs(75)).contains("biz_rob=\n"), "never ended by the server: gone after its time");
        let chat = crate::chat::status_text(true);
        assert!(chat.contains("Не уходите из круга 60 с (Оружейный).") && chat.contains("Добыча: $1750 (Оружейный).") && chat.contains("Сорвалось: Вы вышли из круга."), "{chat}");

        // The alarm: marked a while, said; the same business again is one mark.
        assert!(received("biz_alarm", &json!({ "id": "gun_1", "name": "Оружейный", "btype": "gunshop", "pos": [30.0, 40.0, 5.0] }), now));
        assert!(received("biz_alarm", &json!({ "id": "gun_1", "name": "Оружейный", "btype": "gunshop", "pos": [30.0, 40.0, 5.0] }), now + Duration::from_secs(60)));
        assert_eq!(marks(now + Duration::from_secs(61)), vec![("police", [30.0, 40.0], "Тревога: Оружейный".to_string())]);
        assert!(marks(now + Duration::from_secs(60) + ALARM_SHOWN).is_empty(), "a while only");
        assert!(crate::chat::status_text(true).contains("Ограбление: Оружейный. Метка на карте."));
        reset();
    }

    #[test]
    fn an_items_effect_is_the_fibers_or_only_said() {
        let _rp = crate::rp::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _chat = crate::chat::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _nitro = crate::nitro::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        crate::nitro::set_mode(crate::nitro::Mode::Rp);
        crate::nitro::reset();
        reset();
        crate::chat::clear();
        let now = Instant::now();
        let got = |v: Value| {
            assert!(received("item_effect", &v, now));
            take_effect()
        };
        assert_eq!(got(json!({ "item": "medkit", "effect": "heal", "amount": 50 })), Some(Effect::Heal(50)));
        assert_eq!(got(json!({ "item": "vest", "effect": "armor", "amount": 500 })), Some(Effect::Armor(crate::progress::ARMOR_MOST)));
        assert_eq!(got(json!({ "item": "repair", "effect": "repair", "amount": 0 })), Some(Effect::Repair));
        assert_eq!(got(json!({ "item": "pistol", "effect": "weapon", "amount": 1, "weapon": 0x7D03_1916u32, "ammo": 60 })), Some(Effect::Weapon { hash: 0x7D03_1916, ammo: 60 }));
        assert_eq!(got(json!({ "item": "pistol", "effect": "weapon", "weapon": -1_000_000, "ammo": 12 })), Some(Effect::Weapon { hash: (-1_000_000i32) as u32, ammo: 12 }), "a signed hash");
        assert_eq!(got(json!({ "item": "pistol", "effect": "weapon", "weapon": "0x7D031916" })), Some(Effect::Weapon { hash: 0x7D03_1916, ammo: 0 }));
        assert_eq!(got(json!({ "item": "pistol", "effect": "weapon", "weapon": 0 })), None, "no weapon is none given");
        assert_eq!(got(json!({ "item": "ammo", "effect": "ammo", "amount": 30 })), Some(Effect::Ammo(30)));
        assert_eq!(got(json!({ "item": "medkit", "effect": "heal", "amount": 0 })), None);
        assert_eq!(got(json!({ "item": "water", "effect": "item", "amount": 1 })), None, "it lies in the inventory");
        // No fuel and no drunkenness in the mod: said, nothing done.
        assert_eq!(got(json!({ "item": "fuel", "effect": "refuel", "amount": 100 })), None);
        assert_eq!(got(json!({ "item": "beer", "effect": "drunk", "amount": 60 })), None);
        // A car's nitro: kept as the nitro branch reads the same field.
        assert_eq!(nitro(), None);
        assert_eq!(got(json!({ "item": "nitro2", "effect": "nitro", "amount": 1, "vehicle": 7, "nitro": { "charges": 3, "boost": 1.15, "recharge_s": 60 } })), None);
        assert_eq!(nitro(), Some(("7".to_string(), Nitro { charges: 3, boost: 1.15, recharge_s: 60 })));
        assert_eq!(Nitro::parse(Some(&json!({ "charges": 0 }))), None);
        assert_eq!(Nitro::parse(Some(&json!({ "charges": 50, "boost": 9.0, "recharge_s": 1 }))), Some(Nitro { charges: 10, boost: 3.0, recharge_s: 5 }));
        let chat = crate::chat::status_text(true);
        assert!(chat.contains("Бак полон.") && chat.contains("Вы выпили.") && chat.contains("Нитро 2 уровня установлено: баллон на 6 с, полный за 60 с."), "{chat}");
        // A workshop's fill: the car out with nitro is filled; none out, said so.
        assert_eq!(got(json!({ "item": "nitro_fill", "effect": "nitro_fill", "amount": 100, "vehicle": 7 })), None);
        assert!(crate::chat::status_text(true).contains("На этой машине нет нитро"));
        crate::nitro::spawned(&json!({ "id": 7, "nitro": { "level": 2, "charges": 3, "boost": 1.15, "recharge_s": 60 } }));
        crate::nitro::attach(70);
        assert_eq!(got(json!({ "item": "nitro_fill", "effect": "nitro_fill", "amount": 100, "vehicle": 7 })), None);
        assert!(crate::chat::status_text(true).contains("Баллон нитро заправлен."));
        crate::nitro::set_mode(crate::nitro::Mode::Off);
        reset();
    }
}
