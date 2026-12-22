//! LinkoArts: the RP server's side of the mod (RP-0, `LinkoArts-Online-план.md`, «Этап 3»).
//! Only on a server whose `welcome.mode` is `"rp"`; elsewhere nothing here does anything.
//!
//! * 0.1 Over other players' heads: the RP name and passport number the server gives
//!   (`char_tags {tags: [{uid, name, passport}]}`) instead of the nickname.
//! * 1.3 Knockout: health at 0 is not death. The game's own death is caught at once (the
//!   player is raised where they fell, `RESURRECT_PED`, checked in game 14.12) and laid down
//!   (frozen, unhurt, hands empty) until the server says otherwise; the server is told
//!   `downed {}`. `life {state, left_s, can_hospital}` keeps it; `life {state: "alive"}` or
//!   `effect {kind: "revive"}` raises them; `teleport {p, hospital: true}` takes them to a
//!   hospital, healed. Others see them lying (`dn` in the state packet).
//! * 0.4 Admin jail: `jail {p, r, left_s}` keeps the player within `r` of `p`; out of it, back.
//! * The character, the money, its log, an offer, the players near (`char`, `characters`,
//!   `money_log`, `offer`) for the build's windows, and their orders (`rp_*` of `command.ini`,
//!   [`order`]) to the server with `rid` = the order's id; the server's `ok`/`error` for it is
//!   `answer=<id>:<cmd>:ok|error:<code>`.
//! * `status.ini`: `[rp]`, `[rp_log]`, `[rp_near]`, `[rp_offer]` (the plan, «(14.12)
//!   welcome-ingame: РП-0, окна билда»).
//! * The businesses (`crate::rpbiz`): their keys and sections, their orders, a supply's haul as a
//!   shift (`job: "supply"`).
//!
//! No natives here: the state the net thread and the game's fiber share.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde_json::Value;

/// The knockout's own clock when the server gives none.
pub const DOWN_DEFAULT: Duration = Duration::from_secs(180);

#[derive(Debug, Clone, PartialEq)]
pub struct Jail {
    pub p: [f32; 3],
    pub r: f32,
    pub until: Instant,
    /// Where a player let out goes (the pack's exit point), when given.
    pub exit: Option<[f32; 3]>,
    /// The police's (`jail.walk`): kept by the walls; the server moves them, not the mod.
    pub walk: bool,
}

/// The admin jail when the server names no place: Leonida State Prison, the yard inside the
/// walls (L527; the owner's choice, 14.12). The ground is found there.
pub const PRISON_YARD: [f32; 3] = [-5066.0, 1780.0, 29.2];

/// This player's RP character, as the server last said.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Char {
    pub first_name: String,
    pub last_name: String,
    pub born: String,
    pub sex: String,
    pub passport: String,
    pub cash: Option<i64>,
    pub bank: Option<i64>,
    pub transfer_left: Option<i64>,
    /// `char.licenses` (car, air, weapon) and `char.fines_due` (server-core `papers.rs`).
    pub licenses: Option<Vec<String>>,
    pub fines_due: Option<i64>,
}

#[derive(Debug, Clone, PartialEq)]
struct LogLine {
    at: u64,
    acct: String,
    delta: i64,
    after: i64,
    reason: String,
    other: String,
    other_name: String,
}

#[derive(Debug, Clone, PartialEq)]
struct Offer {
    id: String,
    kind: String,
    from: String,
    from_uid: String,
    amount: i64,
    until: Option<Instant>,
}

/// A revive under way (`reviving {uid, by, by_name, name, seconds}`): this player raising
/// another, or being raised.
#[derive(Debug, Clone, PartialEq)]
struct Reviving {
    uid: String,
    by: String,
    by_name: String,
    name: String,
    until: Instant,
}

/// How many money log lines are kept.
const LOG_MOST: usize = 20;
/// How near another player is listed in `[rp_near]`, metres.
pub const NEAR: f32 = 10.0;
/// An order the server has not answered in this long: `timeout`.
const ANSWER_WAIT: Duration = Duration::from_secs(15);
/// Orders the server answers only when the other player does: a cash offer stands 30 s there
/// (`expired` after it); waited on longer here, so «не подтвердил» is what is told, not `timeout`.
const OFFER_WAIT: Duration = Duration::from_secs(40);

fn wait_of(cmd: &str) -> Duration {
    if cmd == "rp_give_cash" { OFFER_WAIT } else { ANSWER_WAIT }
}
/// The orders the build may send.
const ORDERS: [&str; 15] = [
    "rp_license_buy",
    "rp_fine_pay",
    "rp_job_start",
    "rp_job_stop",
    "rp_show_passport",
    "rp_char_create",
    "rp_give_cash",
    "rp_transfer",
    "rp_deposit",
    "rp_withdraw",
    "rp_offer_answer",
    "rp_medic",
    "rp_hospital",
    "rp_revive",
    "rp_refresh",
];
/// How often `money_log` is asked for: the server reads it once in 3 s a player
/// (`READ_EVERY_MS`), a sooner one is refused (`rate_limited`).
const LOG_EVERY: Duration = Duration::from_millis(3500);
/// How long after a knockout ends a `char` still tells what it cost.
const CHARGE_WAIT: Duration = Duration::from_secs(10);

#[derive(Default)]
struct State {
    rp: bool,
    /// LinkoArts .30: refusals to show as the game's notification (the fiber takes them).
    said: std::collections::VecDeque<String>,
    /// The character (`None`: none chosen yet) and whether the account has none at all.
    me: Option<Char>,
    need_char: bool,
    /// LinkoArts: the look of the build's RP windows, as the server says (`[ui] style`: `stencil`, `state`).
    ui_style: String,
    medic_called: bool,
    medic_price: Option<i64>,
    hospital_price: Option<i64>,
    /// The last way out of a knockout: its number (grows), how, what it cost.
    life_end: Option<(u64, String, i64)>,
    life_ends: u64,
    /// The money (cash + bank) when this player went down, and while a `char` after the end may
    /// still say what the knockout cost.
    money_at_down: Option<i64>,
    charge_until: Option<Instant>,
    reviving: Option<Reviving>,
    jail_kind: String,
    jail_reason: String,
    /// `jail.status` of the police's: `prisoner`, `escaped`, or none; the term left of one on the run.
    prisoner: String,
    run_left_s: u64,
    /// The last order answered, and the server's words for it.
    answer: String,
    answer_text: String,
    /// Orders sent, waiting for the server: rid, the order, since, the op it went as.
    waiting: Vec<(String, String, Instant, &'static str)>,
    log: VecDeque<LogLine>,
    /// The money log to be asked for again (the money changed, the build asked), and when it last
    /// was: no sooner than [`LOG_EVERY`] after.
    log_want: bool,
    log_sent: Option<Instant>,
    near: Vec<(String, String, f32)>,
    offer: Option<Offer>,
    /// Ops for the net thread to send.
    outbox: VecDeque<(&'static str, Value)>,
    /// uid -> the text over their head.
    tags: HashMap<String, String>,
    /// Who serves a sentence (false) or is on the run from one (true), as the server lets this player see.
    prisoners: HashMap<String, bool>,
    /// This player is down, until (the server's clock), and may go to a hospital.
    down_until: Option<Instant>,
    can_hospital: bool,
    /// `downed {}` to send.
    tell_downed: bool,
    /// Raise the player (revive).
    raise: bool,
    /// To a hospital at this place.
    hospital: Option<[f32; 3]>,
    jail: Option<Jail>,
    /// Other players lying down, by uid.
    peers_down: HashSet<String>,
    /// A job's shift (server-core `jobs.rs`): what the server said last.
    job: Option<JobNow>,
    /// The last shift's end: what it earned and its deliveries (`job {active: false, …}`).
    job_ended: Option<(String, Option<i64>, Option<i64>)>,
    /// The last passport shown to this player, and its number (grows with each).
    passport: Option<(Value, Instant)>,
    passport_seq: u64,
    /// `welcome.rp.jobs` [(id, title)] and `welcome.rp.licenses` [(kind, title, price)].
    job_kinds: Vec<(String, String)>,
    license_kinds: Vec<(String, String, i64)>,
    /// `fines {list, due}`: the fines unpaid (id, amount, reason, by, at, due_s), and whether they
    /// were asked for with this character.
    fines: Vec<(i64, i64, String, String, i64, Option<i64>)>,
    fines_asked: bool,
    /// Whether the city's lists a Home item waits for (`homes`, the faction's) were asked for with
    /// this character: the server sends them only when asked.
    city_asked: bool,
}

/// A shift under way: `job {job, title, active, point: {name, pos, radius}, pay, earned, deliveries,
/// hour_left}`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct JobNow {
    pub job: String,
    pub title: String,
    pub point: String,
    pub at: [f32; 2],
    pub radius: f32,
    pub pay: i64,
    pub earned: i64,
    pub deliveries: i64,
    pub hour_left: Option<i64>,
    /// The point's height when the server gives one, and the key that delivers there
    /// (`job.point.action`, `crate::places`); `None`: arriving is enough.
    pub z: Option<f32>,
    pub use_: Option<crate::places::Use>,
    /// server-core's `step` (`go`, `hold`) and `hint`, when it says them.
    pub step: String,
    pub hint: String,
    /// LinkoArts (rp-civil-jobs): the point's `label`, said on its sign when no key is held there
    /// (an `auto` point, counted by standing in it; `at: "wait"`, a mechanic waiting for a call).
    pub label: String,
    /// `[rp]`'s keys of the level, the order, the route and the vehicle ([`JOB_KEYS`]), and when an
    /// order with a time limit is up.
    pub keys: Vec<(&'static str, String)>,
    pub urgent_until: Option<Instant>,
}

/// `[rp]`'s keys from the last `job` (rp-civil-jobs), in the order written; `job_urgent_left_s`
/// follows them.
const JOB_KEYS: [&str; 18] = [
    "job_level",
    "job_xp",
    "job_next_xp",
    "job_bonus_pct",
    "job_rating",
    "job_order",
    "job_order_title",
    "job_fragile",
    "job_crashes",
    "job_limit_kmh",
    "job_carried",
    "job_batch",
    "job_pending",
    "job_route_title",
    "job_route_stop",
    "job_route_stops",
    "job_vehicle",
    "job_vehicle_name",
];

/// A number that grows with each change of the job's point, a reset too (the fiber's mark on the
/// map follows it).
static JOB_REV: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

fn job_moved() {
    JOB_REV.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
}


static STATE: Mutex<Option<State>> = Mutex::new(None);

fn state<T>(f: impl FnOnce(&mut State) -> T) -> T {
    let mut guard = STATE.lock().unwrap_or_else(|e| e.into_inner());
    f(guard.get_or_insert_with(State::default))
}

fn pos(v: Option<&Value>) -> Option<[f32; 3]> {
    let a = v?.as_array()?;
    let p = [a.first()?.as_f64()? as f32, a.get(1)?.as_f64()? as f32, a.get(2).and_then(Value::as_f64).unwrap_or(0.0) as f32];
    p.iter().all(|x| x.is_finite()).then_some(p)
}

/// The server's greeting: an RP server or not. Anything else (no greeting, another mode) turns
/// all of this off and forgets it.
pub fn welcome(payload: Option<&Value>) {
    let rp = payload.and_then(|w| w.get("mode")).and_then(Value::as_str) == Some("rp");
    let prices = payload.and_then(|w| w.get("rp")).cloned();
    // The places (`crate::places`): the server's list, or none off an RP server.
    let places = if rp { prices.as_ref().and_then(|p| p.get("places")) } else { None };
    crate::places::set_list(places);
    // Who stands at them (`crate::npcs`).
    crate::npcs::set_list(places);
    crate::rppanel::welcome(if rp { prices.as_ref() } else { None });
    crate::depts::welcome(if rp { prices.as_ref() } else { None });
    crate::rpbiz::welcome();
    crate::police::welcome(if rp { prices.as_ref() } else { None });
    // The start: slots, the editor, the backstories, the guide, the shacks (`crate::rpstart`).
    crate::rpstart::welcome(if rp { prices.as_ref() } else { None });
    // What the others look like (`crate::peer_looks`).
    crate::peer_looks::welcome(if rp { prices.as_ref() } else { None });
    // The parts the server turned off (`[parts]`, `welcome.rp.parts_off`: only when some are).
    let off: Vec<String> = prices
        .as_ref()
        .filter(|_| rp)
        .and_then(|p| p.get("parts_off"))
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect())
        .unwrap_or_default();
    if let Ok(mut o) = PARTS_OFF.lock() {
        *o = off;
    }
    state(|s| {
        if !rp {
            *s = State::default();
        }
        s.rp = rp;
        if let Some(p) = &prices {
            s.ui_style = text_of(p, "ui_style");
            for (key, slot) in [("revive_fee", &mut s.medic_price), ("hospital_fee", &mut s.hospital_price)] {
                if let Some(v) = p.get(key).and_then(Value::as_i64) {
                    *slot = Some(v);
                }
            }
            crate::rpcity::welcome(p);
            // The jobs and licences there are (F10's «Работа» and «Документы»).
            let list = |k: &str| p.get(k).and_then(Value::as_array).cloned().unwrap_or_default();
            s.job_kinds = list("jobs").iter().map(|j| (text_of(j, "id"), text_of(j, "title"))).filter(|j| !j.0.is_empty()).collect();
            s.license_kinds = list("licenses")
                .iter()
                .map(|l| (text_of(l, "kind"), text_of(l, "title"), l.get("price").and_then(Value::as_i64).unwrap_or(0)))
                .filter(|l| !l.0.is_empty())
                .collect();
        }
    });
}

pub fn is_rp() -> bool {
    state(|s| s.rp)
}

/// The parts of the RP the server turned off (`welcome.rp.parts_off`: `garage`, `halls`, …).
static PARTS_OFF: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

/// The tests: the parts off as a server would say them.
#[cfg(test)]
pub fn set_parts_off(off: &[&str]) {
    if let Ok(mut o) = PARTS_OFF.lock() {
        *o = off.iter().map(|s| s.to_string()).collect();
    }
}

/// Whether the part `name` of the RP is on (on unless the server said it is off).
pub fn part_on(name: &str) -> bool {
    PARTS_OFF.lock().map(|o| !o.iter().any(|x| x == name)).unwrap_or(true)
}

/// `char_tags {tags: [{uid, name, passport, prisoner?}]}`: the whole lobby's. `prisoner`: "inside" or
/// "escaped", sent only to those who may see it.
pub fn tags(payload: &Value) {
    let mut tags = HashMap::new();
    let mut prisoners = HashMap::new();
    for t in payload.get("tags").and_then(Value::as_array).into_iter().flatten() {
        let uid = t.get("uid").and_then(Value::as_str).unwrap_or_default();
        let name: String = t.get("name").and_then(Value::as_str).unwrap_or_default().chars().filter(|c| !c.is_control()).take(40).collect();
        let passport: String = t.get("passport").map(|p| p.as_str().map(str::to_string).unwrap_or_else(|| p.to_string())).unwrap_or_default().chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-').take(16).collect();
        if uid.is_empty() || name.trim().is_empty() {
            continue;
        }
        let text = if passport.is_empty() { name.trim().to_string() } else { format!("{} · №{passport}", name.trim()) };
        tags.insert(uid.to_string(), text);
        match t.get("prisoner").and_then(Value::as_str) {
            Some("inside") => prisoners.insert(uid.to_string(), false),
            Some("escaped") => prisoners.insert(uid.to_string(), true),
            _ => None,
        };
    }
    state(|s| {
        if s.rp {
            s.tags = tags;
            s.prisoners = prisoners;
        }
    });
}

/// Whether `uid` serves a sentence (`Some(false)`) or escaped (`Some(true)`), when this player may see it.
pub fn prisoner_of(uid: &str) -> Option<bool> {
    state(|s| s.rp.then(|| s.prisoners.get(uid).copied()).flatten())
}

/// The text over `uid`'s head on an RP server, when the server named them.
pub fn tag_of(uid: &str) -> Option<String> {
    state(|s| s.rp.then(|| s.tags.get(uid).cloned()).flatten())
}

/// `life {state, left_s, can_hospital}` (also a `char`'s `life`, `life_left_s`).
pub fn life(state_word: &str, left_s: Option<u64>, can_hospital: bool, now: Instant) {
    state(|s| {
        if !s.rp {
            return;
        }
        match state_word {
            "downed" | "down" => {
                s.down_until = Some(now + left_s.map_or(DOWN_DEFAULT, Duration::from_secs));
                s.can_hospital = can_hospital;
                note_money(s);
            }
            "alive" => {
                if s.down_until.take().is_some() {
                    s.raise = true;
                }
                s.can_hospital = false;
                s.medic_called = false;
            }
            _ => {}
        }
    });
}

/// `effect {kind: "revive"}`.
pub fn revive() {
    state(|s| {
        if s.rp && s.down_until.take().is_some() {
            s.raise = true;
        }
    });
}

/// `teleport {p, hospital: true}`: to a hospital, healed. `false` when it is not one.
pub fn hospital(payload: &Value) -> bool {
    if payload.get("hospital").and_then(Value::as_bool) != Some(true) {
        return false;
    }
    let Some(p) = pos(payload.get("p")) else { return false };
    state(|s| {
        s.down_until = None;
        s.can_hospital = false;
        s.hospital = Some(p);
    });
    true
}

/// `jail {p, r, left_s}`; `jail {}` or `left_s` 0: free.
pub fn jail(payload: &Value, now: Instant) {
    let left = payload.get("left_s").and_then(Value::as_u64).unwrap_or(0);
    let at = pos(payload.get("p")).or(Some(PRISON_YARD));
    let exit = pos(payload.get("exit")).or_else(|| pos(payload.get("exit_p")));
    let r = payload.get("r").and_then(Value::as_f64).unwrap_or(15.0).clamp(3.0, 500.0) as f32;
    let (kind, mut reason) = (text_of(payload, "kind"), text_of(payload, "reason"));
    let walk = payload.get("walk").and_then(Value::as_bool) == Some(true);
    let status = text_of(payload, "status");
    let prisoner = if matches!(status.as_str(), "prisoner" | "escaped") { status } else { String::new() };
    if prisoner == "prisoner" {
        // Under the interface's own clock of the term.
        reason = format!("Заключённый · {}", reason.trim_start_matches("КПЗ: "));
    }
    state(|s| {
        s.jail = match at {
            Some(p) if s.rp && left > 0 => Some(Jail { p, r, until: now + Duration::from_secs(left), exit, walk }),
            _ => None,
        };
        s.jail_kind = if kind.is_empty() { "admin".into() } else { kind };
        s.jail_reason = reason;
        s.prisoner = if s.rp { prisoner } else { String::new() };
        s.run_left_s = payload.get("term_left_s").and_then(Value::as_u64).unwrap_or(0);
    });
}

/// The fiber: this player's health reached 0 on an RP server. `true`: it is a knockout (the
/// fiber raises and lays them down), `false`: not an RP server, the game's own death goes on.
pub fn fell(now: Instant) -> bool {
    state(|s| {
        if !s.rp {
            return false;
        }
        if s.down_until.is_none() {
            s.down_until = Some(now + DOWN_DEFAULT);
            s.can_hospital = false;
            s.tell_downed = true;
            note_money(s);
        }
        true
    })
}

/// Whether this player's character is chosen (a lobby may be joined).
pub fn has_char() -> bool {
    state(|s| s.me.is_some())
}

/// Whether an order of the build's waits for the server's answer.
pub fn waiting_any() -> bool {
    state(|s| !s.waiting.is_empty())
}

/// Whether the account has no character: the build's window makes one.
pub fn needs_char() -> bool {
    state(|s| s.need_char && s.me.is_none())
}

/// The character's sex as the server said it (`m`, `f`; empty before one is taken up): the emote
/// wheel's moves the game has for it (`crate::emotes`).
pub fn my_sex() -> String {
    state(|s| s.me.as_ref().map(|m| m.sex.clone()).unwrap_or_default())
}

pub fn is_down() -> bool {
    state(|s| s.down_until.is_some())
}

/// The net thread: whether to send `downed {}` now.
pub fn take_downed() -> bool {
    state(|s| std::mem::take(&mut s.tell_downed))
}

/// The fiber: raise the player now (once).
/// The convoy (world-sync's contract): `escort {by: {uid, name} | null}` — this player follows a
/// policeman; `seat {in: {uid, name} | null, seat}` — this player sits in that policeman's car.
static CONVOY: Mutex<(Option<(String, String)>, Option<(String, i32)>)> = Mutex::new((None, None));

fn who_of(v: Option<&Value>) -> Option<(String, String)> {
    let v = v?;
    let uid = text_of(v, "uid");
    (!uid.is_empty()).then(|| (uid, text_of(v, "name")))
}

/// Who leads this player away, in the chat: a medic's stretcher is no arrest.
fn led_line(payload: &Value, name: &str) -> (&'static str, String) {
    if payload.get("stretcher").and_then(Value::as_bool) == Some(true) {
        ("Скорая", format!("{name} везёт вас на носилках"))
    } else {
        ("Полиция", format!("{name} ведёт вас за собой"))
    }
}

pub fn escort(payload: &Value) {
    let by = who_of(payload.get("by"));
    if let Some((_, name)) = &by {
        let (from, text) = led_line(payload, name);
        crate::chat::local("warn", from, &text);
    }
    CONVOY.lock().unwrap_or_else(|e| e.into_inner()).0 = by;
}

pub fn seat(payload: &Value) {
    let by = who_of(payload.get("in")).map(|(uid, _)| (uid, payload.get("seat").and_then(Value::as_i64).unwrap_or(1).clamp(0, 6) as i32));
    CONVOY.lock().unwrap_or_else(|e| e.into_inner()).1 = by;
}

/// The fiber: whom this player follows, and whose car (and seat) they sit in.
pub fn convoy() -> (Option<String>, Option<(String, i32)>) {
    if !is_rp() {
        return (None, None);
    }
    let c = CONVOY.lock().unwrap_or_else(|e| e.into_inner());
    (c.0.as_ref().map(|(u, _)| u.clone()), c.1.clone())
}

/// Lying and taken along: `1` behind a medic (or a policeman), `2` in their car, `0` neither. No
/// lock of [`STATE`]: the status is written under it.
fn carried() -> u8 {
    let c = CONVOY.lock().unwrap_or_else(|e| e.into_inner());
    if c.1.is_some() { 2 } else { u8::from(c.0.is_some()) }
}

/// Seated by the police: the cuffs leave this player in the car.
pub fn seated() -> bool {
    convoy().1.is_some()
}

/// server-core's `heal {}` (a hospital's care): the fiber restores the health.
static HEAL: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The fiber: this player's stars changed; the server is told (`wanted {stars}`, world-sync's
/// contract: the police's search circle is the server's).
pub fn stars_changed(n: i32) {
    state(|s| {
        if s.rp && s.me.is_some() {
            s.outbox.retain(|(op, _)| *op != "wanted");
            s.outbox.push_back(("wanted", serde_json::json!({ "stars": n.clamp(0, 6) })));
        }
    });
}

pub fn heal_now() {
    HEAL.store(true, std::sync::atomic::Ordering::Relaxed);
}

pub fn take_heal() -> bool {
    HEAL.swap(false, std::sync::atomic::Ordering::Relaxed)
}

/// Raised, not stood up yet: what heals waits, or standing up would take it back
/// (`REVIVED_SHARE`; an admin's «поднят и вылечен» left 60 % of the health).
pub fn raise_waits() -> bool {
    state(|s| s.raise)
}

pub fn take_raise() -> bool {
    state(|s| std::mem::take(&mut s.raise))
}

/// The fiber: to a hospital now (once).
pub fn take_hospital() -> Option<[f32; 3]> {
    state(|s| s.hospital.take())
}

/// The fiber: the jail the player is held in now.
pub fn jail_now(now: Instant) -> Option<Jail> {
    state(|s| {
        if s.jail.as_ref().is_some_and(|j| now >= j.until) {
            s.jail = None;
        }
        s.jail.clone()
    })
}

/// A state packet from another player: lying down or not.
pub fn peer_down(uid: &str, down: bool) {
    state(|s| {
        if down && s.rp {
            s.peers_down.insert(uid.to_string());
        } else {
            s.peers_down.remove(uid);
        }
    });
}

pub fn is_peer_down(uid: &str) -> bool {
    state(|s| s.peers_down.contains(uid))
}

/// `status.ini`'s `[rp]`, `[rp_log]`, `[rp_near]`, `[rp_offer]`: nothing off an RP server.
pub fn status_text(now: Instant) -> String {
    state(|s| {
        if !s.rp {
            return String::new();
        }
        expire(s, now);
        let left = |t: Option<Instant>| t.map_or(0, |t| t.saturating_duration_since(now).as_secs());
        let num = |v: Option<i64>| v.map_or(String::new(), |v| v.to_string());
        let me = s.me.clone().unwrap_or_default();
        let jail = s.jail.as_ref().map(|j| j.until);
        let mut t = String::from("[rp]\nmode=rp\n");
        // LinkoArts: the profession's uniform worn (`crate::uniform`).
        for (k, v) in crate::uniform::status_keys().into_iter().chain(crate::nitro::status_keys())
            .chain(crate::police::status_keys())
            .chain(crate::cuffs::status_keys())
            .chain(crate::crime::status_keys())
        {
            t.push_str(&format!("{k}={}\n", line(&v)));
        }
        t.push_str(&format!("need_char={}\n", u8::from(s.need_char && s.me.is_none() && crate::entry::entered())));
        // The start (`crate::rpstart`): two characters and no choice in time, the first is taken.
        if let Some(id) = crate::rpstart::due(now).filter(|_| s.me.is_none()) {
            s.outbox.push_back(("character_select", serde_json::json!({ "id": id })));
        }
        for (k, v) in crate::rpstart::status_keys(now) {
            t.push_str(&format!("{k}={}\n", line(&v)));
        }
        for (k, v) in [("first_name", &me.first_name), ("last_name", &me.last_name), ("born", &me.born), ("sex", &me.sex), ("passport", &me.passport)] {
            t.push_str(&format!("{k}={}\n", line(v)));
        }
        t.push_str(&format!("cash={}\nbank={}\ntransfer_left={}\n", num(me.cash), num(me.bank), num(me.transfer_left)));
        t.push_str(&format!("ui_style={}\n", line(&s.ui_style)));
        // Papers (server-core `papers.rs`) and the shift (`jobs.rs`), F10's «Документы» and «Работа».
        t.push_str(&format!("licenses={}\nfines_due={}\n", me.licenses.as_ref().map_or(String::new(), |l| l.join(",")), num(me.fines_due)));
        if !s.job_kinds.is_empty() || s.job.is_some() || s.job_ended.is_some() {
            let (job, title, active, point, pay, earned, deliveries, hour_left) = match (&s.job, &s.job_ended) {
                (Some(j), _) => (j.job.clone(), j.title.clone(), 1, j.point.clone(), j.pay.to_string(), j.earned.to_string(), j.deliveries.to_string(), num(j.hour_left)),
                (None, Some((job, earned, deliveries))) => (job.clone(), String::new(), 0, String::new(), String::new(), num(*earned), num(*deliveries), String::new()),
                (None, None) => (String::new(), String::new(), 0, String::new(), String::new(), String::new(), String::new(), String::new()),
            };
            let title = if title.is_empty() { s.job_kinds.iter().find(|k| k.0 == job).map(|k| k.1.clone()).unwrap_or_default() } else { title };
            let (x, y) = s.job.as_ref().map_or((String::new(), String::new()), |j| (format!("{:.1}", j.at[0]), format!("{:.1}", j.at[1])));
            t.push_str(&format!(
                "job={}\njob_title={}\njob_active={active}\njob_point={}\njob_x={x}\njob_y={y}\njob_pay={pay}\njob_earned={earned}\njob_deliveries={deliveries}\njob_hour_left={hour_left}\n",
                line(&job),
                line(&title),
                line(&point)
            ));
        }
        // The level, the order, the route and the vehicle (rp-civil-jobs), empty without a shift.
        if !s.job_kinds.is_empty() || s.job.is_some() || s.job_ended.is_some() {
            for k in JOB_KEYS {
                let v = s.job.as_ref().and_then(|j| j.keys.iter().find(|(n, _)| *n == k)).map_or(String::new(), |(_, v)| v.clone());
                t.push_str(&format!("{k}={v}\n"));
            }
            let left = s.job.as_ref().and_then(|j| j.urgent_until).map_or(String::new(), |u| u.saturating_duration_since(now).as_secs().to_string());
            t.push_str(&format!("job_urgent_left_s={left}\n"));
        }
        // What the shift asks now (`crate::places`, F10 0.48.26's hint).
        let job_place = s.job.as_ref().map(place_of);
        t.push_str(&crate::places::job_keys(job_place.as_ref(), s.job.as_ref().map(|j| (j.step.as_str(), j.hint.as_str()))));
        t.push_str(&crate::places::rp_keys());
        // The shift as `shift_job` says it, read here: this lock is held.
        let shift = s.job.as_ref().map(|j| j.job.as_str()).filter(|j| !j.is_empty());
        t.push_str(&crate::places::here_keys(shift));
        t.push_str(&crate::fire::rp_keys());
        t.push_str(&crate::rppanel::rp_keys());
        t.push_str(&crate::rpems::rp_keys(now));
        // The city's (`crate::rpcity`): the faction and the duty, cuffs, the home, the taxi.
        t.push_str(&crate::rpcity::rp_keys());
        // The businesses' (`crate::rpbiz`): where this player works, a robbery, the inventory.
        t.push_str(&crate::rpbiz::rp_keys(now));
        t.push_str(&crate::jobs::rp_keys());
        // LinkoArts: this player's rank line and board (`crate::rpranks`).
        t.push_str(&crate::rpranks::rp_keys());
        // LinkoArts: the street's traffic as the server said it (`crate::traffic`).
        t.push_str(&crate::traffic::rp_keys());

        t.push_str(&format!(
            "life={}\nlife_left_s={}\ncan_hospital={}\nmedic_called={}\nmedic_price={}\nhospital_price={}\n",
            if s.down_until.is_some() { "downed" } else { "alive" },
            left(s.down_until),
            u8::from(s.can_hospital),
            u8::from(s.medic_called),
            num(s.medic_price),
            num(s.hospital_price),
        ));
        // For larp's window: carried off, it is a strip (one sees the road).
        if s.down_until.is_some() {
            t.push_str(&format!("life_carried={}\n", carried()));
        }
        t.push_str(&format!("life_end={}\n", s.life_end.as_ref().map_or(String::new(), |(n, how, paid)| format!("{n}:{how}:{paid}"))));
        t.push_str(&format!(
            "jail_left_s={}\njail_kind={}\njail_reason={}\n",
            left(jail),
            if jail.is_some() { line(&s.jail_kind) } else { String::new() },
            if jail.is_some() { line(&s.jail_reason) } else { String::new() },
        ));
        // `prisoner`: `prisoner`, `escaped` or empty; on the run the term stands still.
        let run = s.prisoner == "escaped";
        let term = if run { s.run_left_s } else if s.prisoner.is_empty() { 0 } else { left(jail) };
        t.push_str(&format!("prisoner={}\nprisoner_left_s={term}\n", s.prisoner));
        t.push_str(&format!("answer={}\nanswer_text={}\n", line(&s.answer), line(&s.answer_text)));
        for l in &s.log {
            t.push_str(&format!(
                "[rp_log]\nat={}\nacct={}\ndelta={}\nafter={}\nreason={}\nother={}\nother_name={}\n",
                l.at,
                line(&l.acct),
                l.delta,
                l.after,
                line(&l.reason),
                line(&l.other),
                line(&l.other_name)
            ));
        }
        t.push_str(&crate::rpcity::sections());
        t.push_str(&crate::places::sections(job_place));
        t.push_str(&crate::rppanel::sections(crate::places::me()));
        t.push_str(&crate::rpbiz::sections(crate::places::me(), now));
        t.push_str(&crate::jobs::sections(crate::places::me()));
        for (id, title) in &s.job_kinds {
            t.push_str(&format!("[rp_job_kind]\nid={}\ntitle={}\n", line(id), line(title)));
        }
        for (kind, title, price) in &s.license_kinds {
            t.push_str(&format!("[rp_license]\nkind={}\ntitle={}\nprice={price}\n", line(kind), line(title)));
        }
        for (id, amount, reason, by, at, due_s) in &s.fines {
            t.push_str(&format!("[rp_fine]\nid={id}\namount={amount}\nreason={}\nby={}\nat={at}\ndue_s={}\n", line(reason), line(by), num(*due_s)));
        }
        if let Some((p, _)) = &s.passport {
            t.push_str(&format!("[rp_passport_shown]\nseq={}\n", s.passport_seq));
            for k in ["from", "name", "first_name", "last_name", "passport", "born", "age", "sex"] {
                t.push_str(&format!("{k}={}\n", text_of(p, k)));
            }
        }
        for (uid, name, d) in &s.near {
            // `down`: lying knocked out (their state packets): Home's «Помочь лежащему».
            t.push_str(&format!("[rp_near]\nuid={}\nname={}\ndist={d:.1}\ndown={}\n", line(uid), line(name), u8::from(s.peers_down.contains(uid))));
        }
        if s.offer.as_ref().is_some_and(|o| o.until.is_some_and(|u| now >= u)) {
            s.offer = None;
        }
        if let Some(o) = &s.offer {
            t.push_str(&format!(
                "[rp_offer]\nid={}\nkind={}\nfrom={}\nfrom_uid={}\namount={}\nleft_s={}\n",
                line(&o.id),
                line(&o.kind),
                line(&o.from),
                line(&o.from_uid),
                o.amount,
                o.until.map_or(String::new(), |u| u.saturating_duration_since(now).as_secs().to_string())
            ));
        }
        if s.reviving.as_ref().is_some_and(|r| now >= r.until + Duration::from_secs(5)) {
            s.reviving = None;
        }
        if let Some(r) = &s.reviving {
            t.push_str(&format!(
                "[rp_reviving]\nuid={}\nby={}\nby_name={}\nname={}\nleft_s={}\n",
                line(&r.uid),
                line(&r.by),
                line(&r.by_name),
                line(&r.name),
                r.until.saturating_duration_since(now).as_secs()
            ));
        }
        t.push_str(&crate::rpstart::status_sections());
        t
    })
}

/// A value on one line of the INI: no line breaks, no control characters.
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

/// Orders the server left unanswered too long: `timeout`.
fn expire(s: &mut State, now: Instant) {
    if let Some(at) = s.waiting.iter().position(|(_, cmd, since, _)| now >= *since + wait_of(cmd)) {
        let (rid, cmd, _, _) = s.waiting.remove(at);
        s.answer = format!("{rid}:{cmd}:error:timeout");
        s.answer_text.clear();
    }
}

/// After signing in on an RP server: the account's characters asked for.
/// LinkoArts: in again with the character this game already has (a dial after a drop: the
/// server sends no `char`, and its greeting emptied Home's «Недвижимость» and «Гараж»): their
/// lists asked for again (`crate::rppanel::first_asks`, once a greeting).
pub fn character_kept() {
    state(|s| {
        if s.rp && s.me.is_some() {
            for ask in crate::rppanel::first_asks() {
                // One still waiting from a dial that failed before it was sent is enough.
                if !s.outbox.iter().any(|(op, _)| *op == ask.0) {
                    s.outbox.push_back(ask);
                }
            }
        }
    });
}

pub fn signed_in() {
    state(|s| {
        if s.rp {
            s.outbox.push_back(("character_list", serde_json::json!({})));
        }
    });
}

/// `characters {list: [{id, …}], slots}`: none — one must be made (`need_char`); else the first
/// is played (RP-0 has one a player).
pub fn characters(payload: &Value) {
    let none = payload.get("list").and_then(Value::as_array).is_none_or(|l| l.is_empty());
    state(|s| {
        if !s.rp {
            return;
        }
        // The only one is played; of two the player chooses (`crate::rpstart`: `slot_need`).
        let pick = crate::rpstart::characters(payload, s.me.is_some());
        if none {
            s.need_char = true;
            s.me = None;
        } else {
            s.need_char = false;
            if let Some(id) = pick.filter(|_| s.me.is_none()) {
                s.outbox.push_back(("character_select", serde_json::json!({ "id": id })));
            }
        }
    });
}

/// `char {first_name, last_name, born, sex, passport, cash, bank, transfer_left, …}` (`name`
/// split when the parts are not given): this player's character now. Its `life`, `jail` and
/// `cash` in the game are the net thread's (`net::rp_char`).
pub fn character(c: &Value) {
    crate::rpstart::character(c);
    if c.is_null() {
        state(|s| {
            s.me = None;
            s.need_char = true;
        });
        return;
    }
    let mut me = Char {
        first_name: text_of(c, "first_name"),
        last_name: text_of(c, "last_name"),
        born: text_of(c, "born"),
        sex: text_of(c, "sex"),
        passport: text_of(c, "passport"),
        cash: c.get("cash").and_then(Value::as_i64),
        bank: c.get("bank").and_then(Value::as_i64),
        transfer_left: c.get("transfer_left").and_then(Value::as_i64),
        licenses: c.get("licenses").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).map(line).collect()),
        fines_due: c.get("fines_due").and_then(Value::as_i64),
    };
    if me.first_name.is_empty() {
        let name = text_of(c, "name");
        let mut parts = name.splitn(2, ' ');
        me.first_name = parts.next().unwrap_or_default().to_string();
        me.last_name = parts.next().unwrap_or_default().trim().to_string();
    }
    let log = c.get("log").cloned();
    // LinkoArts: the city (taxi, homes, the phone: server-core 383d94c) is there; asked before
    // this module's own lock, which the city's is never taken under the other way round.
    let city = crate::rpcity::there();
    let in_faction = c.get("faction").and_then(Value::as_str).is_some_and(|f| !f.trim().is_empty());
    state(|s| {
        if !s.rp {
            return;
        }
        // The first character, or its money changed (any operation: this player's, another's
        // gift, a charge): the log is asked for again, `[rp_log]` written from it whole.
        let money = |c: &Char| (c.cash, c.bank);
        let before = s.me.as_ref().map(money);
        // A `char` with only some fields (the money changed) keeps the rest.
        if let Some(old) = &s.me {
            for (new, old) in [(&mut me.first_name, &old.first_name), (&mut me.last_name, &old.last_name), (&mut me.born, &old.born), (&mut me.sex, &old.sex), (&mut me.passport, &old.passport)] {
                if new.is_empty() {
                    *new = old.clone();
                }
            }
            me.cash = me.cash.or(old.cash);
            me.bank = me.bank.or(old.bank);
            me.transfer_left = me.transfer_left.or(old.transfer_left);
            me.licenses = me.licenses.or(old.licenses.clone());
            me.fines_due = me.fines_due.or(old.fines_due);
        }
        // Fines owed and no list yet: asked for once with this character.
        if me.fines_due.is_some_and(|d| d > 0) && !s.fines_asked {
            s.fines_asked = true;
            s.outbox.push_back(("fines", serde_json::json!({})));
        }
        // Home's «Жильё» shows once `homes_days_max` is known and «Фракция» once the faction's
        // list is: the server sends `homes` and `faction` only when asked, so they are asked for
        // once with this character (F10 asks again when its page opens).
        if city && !s.city_asked {
            s.city_asked = true;
            s.outbox.push_back(("homes", serde_json::json!({})));
            if in_faction {
                s.outbox.push_back(("faction", serde_json::json!({})));
            }
        }
        // The businesses' part (`business`): the job, the shift, one's own.
        crate::rpbiz::character(c);
        // Home's «Недвижимость» and «Гараж» (`crate::rppanel`): their lists, once.
        if s.rp {
            s.outbox.extend(crate::rppanel::first_asks());
            // The businesses and the inventory (`crate::rpbiz`), on a server that has them.
            s.outbox.extend(crate::rpbiz::first_asks());
        }
        if before.is_none_or(|b| b != money(&me)) {
            s.log_want = true;
        }
        s.me = Some(me);
        s.need_char = false;
        // The knockout just ended: what it cost, from the money now.
        if s.charge_until.is_some_and(|u| Instant::now() < u)
            && let (Some(was), Some(now_total), Some(end)) = (s.money_at_down, total(s), s.life_end.as_mut())
        {
            end.2 = (was - now_total).max(0);
        }
    });
    if is_rp() {
        crate::rpcity::char_fields(c);
    }
    if let Some(log) = log {
        money_log(&serde_json::json!({ "list": log }));
    }
}

/// `money_log {list: [{at, acct, delta, after, reason, other}]}`: the last [`LOG_MOST`], oldest first.
pub fn money_log(payload: &Value) {
    let mut lines: Vec<LogLine> = payload
        .get("list")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|l| LogLine {
            at: l.get("at").and_then(Value::as_u64).unwrap_or(0),
            acct: text_of(l, "acct"),
            delta: l.get("delta").and_then(Value::as_i64).unwrap_or(0),
            after: l.get("after").and_then(Value::as_i64).unwrap_or(0),
            reason: text_of(l, "reason"),
            other: text_of(l, "other"),
            other_name: text_of(l, "other_name"),
        })
        .collect();
    // The server's list is newest first: turned over, so lines of the same second (a deposit's
    // two) stay in the order they were made.
    lines.reverse();
    lines.sort_by_key(|l| l.at);
    let skip = lines.len().saturating_sub(LOG_MOST);
    state(|s| {
        if s.rp {
            s.log = lines.into_iter().skip(skip).collect();
            // The build's «обновить» (`rp_refresh`) is answered by the list itself: the server's
            // carries no rid.
            list_came(s, "money_log");
        }
    });
}

/// A list an order of the build's waits for came: the order is answered `ok`.
fn list_came(s: &mut State, op: &str) {
    if let Some(at) = s.waiting.iter().position(|(_, _, _, o)| *o == op) {
        let (rid, cmd, _, _) = s.waiting.remove(at);
        s.answer = format!("{rid}:{cmd}:ok");
        s.answer_text.clear();
    }
}

/// A list of the businesses (`crate::rpbiz`: `biz`, `biz_manage`, …) came: the build's order that
/// asked for it is answered by it (the server's carries no rid; a refusal does, and answers too).
pub fn listed(op: &str) {
    state(|s| {
        if s.rp {
            list_came(s, op);
        }
    });
}

/// `offer {id, kind, from, amount}`: someone offers this player something; `offer_closed {id}`
/// (or an `offer` with no id): no longer.
pub fn offer(payload: &Value, open: bool, now: Instant) {
    let id = text_of(payload, "id");
    // `from`: `{uid, name, passport}` (server-core 14.12), or a name.
    let from = payload.get("from").cloned().unwrap_or(Value::Null);
    let (from_name, from_uid) = if from.is_object() { (text_of(&from, "name"), text_of(&from, "uid")) } else { (text_of(payload, "from"), String::new()) };
    let until = payload.get("expires_s").and_then(Value::as_u64).map(|s| now + Duration::from_secs(s));
    state(|s| {
        if !s.rp {
            return;
        }
        if open && !id.is_empty() {
            s.offer = Some(Offer {
                id,
                kind: text_of(payload, "kind"),
                from: from_name,
                from_uid,
                amount: payload.get("amount").and_then(Value::as_i64).unwrap_or(0),
                until,
            });
        } else if s.offer.as_ref().is_some_and(|o| id.is_empty() || o.id == id) {
            s.offer = None;
        }
    });
}

/// The players near this one: (uid, their RP name or nickname, metres), nearest first.
pub fn set_near(mut near: Vec<(String, String, f32)>) {
    near.retain(|(_, _, d)| d.is_finite() && *d <= NEAR);
    near.sort_by(|a, b| a.2.total_cmp(&b.2));
    near.truncate(8);
    state(|s| {
        s.near = if s.rp {
            near.into_iter().map(|(uid, name, d)| {
                let name = s.tags.get(&uid).map(|t| t.split(" · ").next().unwrap_or_default().to_string()).unwrap_or(name);
                (uid, name, d)
            }).collect()
        } else {
            Vec::new()
        };
    });
}

/// The extra fields of `life` (`medic_called`, prices, how the last knockout ended).
fn life_extra(s: &mut State, p: &Value) {
    if let Some(v) = p.get("medic_called").and_then(Value::as_bool) {
        s.medic_called = v;
    }
    // `revive_fee` / `hospital_fee` (server-core; also in `welcome.rp`).
    if let Some(v) = p.get("revive_fee").or_else(|| p.get("medic_price")).and_then(Value::as_i64) {
        s.medic_price = Some(v);
    }
    if let Some(v) = p.get("hospital_fee").or_else(|| p.get("hospital_price")).and_then(Value::as_i64) {
        s.hospital_price = Some(v);
    }
    if let Some(how) = p.get("end").and_then(Value::as_str) {
        s.life_ends += 1;
        // What it cost: `charged` when the server says, else what the money went down by
        // since the knockout (the `char` that follows).
        let charged = p.get("charged").and_then(Value::as_i64);
        let cost = charged.unwrap_or_else(|| s.money_at_down.zip(total(s)).map_or(0, |(was, now)| (was - now).max(0)));
        s.life_end = Some((s.life_ends, line(how), cost));
        s.charge_until = if charged.is_none() && s.money_at_down.is_some() { Some(Instant::now() + CHARGE_WAIT) } else { None };
        if s.charge_until.is_none() {
            s.money_at_down = None;
        }
    }
}

fn total(s: &State) -> Option<i64> {
    let me = s.me.as_ref()?;
    Some(me.cash.unwrap_or(0) + me.bank.unwrap_or(0))
}

/// Down: the money now, to tell later what the knockout cost.
fn note_money(s: &mut State) {
    if s.money_at_down.is_none() {
        s.money_at_down = total(s);
    }
}

/// `life {…}`'s fields beyond the state (the net thread calls [`life`] for that).
pub fn life_payload(p: &Value) {
    state(|s| {
        if s.rp {
            life_extra(s, p);
            if s.down_until.is_none() {
                s.medic_called = false;
            }
        }
    });
}

/// A `command.ini` order of the build's (`rp_*`), with the order's other fields: checked here,
/// sent with `rid` = `id`. `Err`: refused at once (`command=<id>:error:<code>`).
pub fn order(cmd: &str, fields: &[(String, String)], id: &str, now: Instant) -> Result<(), String> {
    let get = |k: &str| fields.iter().find(|(n, _)| n == k).map(|(_, v)| v.trim().to_string()).unwrap_or_default();
    let amount = || get("amount").parse::<i64>().ok().filter(|a| (1..=100_000_000).contains(a)).ok_or_else(|| "bad_amount".to_string());
    // The city's (`crate::rpcity`): checked there, sent and answered here.
    if !ORDERS.contains(&cmd) && !cmd.starts_with("rp_") {
        return Err("unknown command".into());
    }
    // A mark on the map (`crate::places`), F10 0.48.26, and the place stood in done from the
    // build's «Взаимодействие»: answered at once (the place's own op, if any, goes as the key's).
    if cmd == "rp_mark" || cmd == "rp_place_use" {
        let r = if !is_rp() {
            Err("not_rp".into())
        } else if cmd == "rp_mark" {
            crate::places::mark(&get("what"), &get("id"))
        } else {
            crate::places::use_here(&get("id"))
        };
        state(|s| {
            s.answer = match &r {
                Ok(()) => format!("{id}:{cmd}:ok"),
                Err(code) => format!("{id}:{cmd}:error:{code}"),
            };
            s.answer_text.clear();
        });
        return r;
    }
    state(|s| {
        if !s.rp {
            return Err("not_rp".to_string());
        }
        expire(s, now);
        // «Обновить»: one at a time to the server, paced (`LOG_EVERY`); a second while one is
        // waiting takes its place, the newest is the one answered.
        if cmd == "rp_refresh" {
            s.log_want = true;
            s.waiting.retain(|(_, c, _, _)| c != cmd);
            s.waiting.push((id.to_string(), cmd.to_string(), now, "money_log"));
            return Ok(());
        }
        // A list of the businesses asked for again takes the first one's place (below).
        if !crate::rpbiz::is_list_order(cmd) && s.waiting.iter().any(|(_, c, _, _)| c == cmd) {
            return Err("busy".to_string());
        }
        let me = s.me.clone();
        let (op, mut payload) = if let Some(r) = crate::rpstart::order(cmd, &get, me.is_some()) {
            match r? {
                crate::rpstart::Order::Send(op, p) => (op, p),
                crate::rpstart::Order::Local => {
                    s.answer = format!("{id}:{cmd}:ok");
                    s.answer_text.clear();
                    return Ok(());
                }
            }
        } else { match cmd {
            "rp_license_buy" => {
                let kind = get("kind").to_ascii_lowercase();
                if !s.license_kinds.iter().any(|k| k.0 == kind) && !["car", "air", "weapon"].contains(&kind.as_str()) {
                    return Err("bad_kind".into());
                }
                if me.as_ref().and_then(|m| m.licenses.as_ref()).is_some_and(|l| l.contains(&kind)) {
                    return Err("have_license".into());
                }
                ("license_buy", serde_json::json!({ "kind": kind }))
            }
            "rp_fine_pay" => {
                let Ok(id) = get("id").parse::<i64>() else { return Err("no_fine".into()) };
                if !s.fines.is_empty() && !s.fines.iter().any(|f| f.0 == id) {
                    return Err("no_fine".into());
                }
                ("fine_pay", serde_json::json!({ "id": id }))
            }
            "rp_job_start" => {
                if s.down_until.is_some() {
                    return Err("downed".into());
                }
                let job = Some(get("job")).filter(|j| !j.is_empty()).unwrap_or_else(|| "courier".to_string());
                ("job_start", serde_json::json!({ "job": job }))
            }
            "rp_job_stop" => ("job_stop", serde_json::json!({})),
            "rp_show_passport" => {
                // To `uid`, or the one named (`name`), or the nearest.
                let (uid, name) = (get("uid"), get("name").to_lowercase());
                let to = if !uid.is_empty() {
                    s.near.iter().find(|(u, _, _)| *u == uid)
                } else if !name.is_empty() {
                    s.near.iter().find(|(_, n, _)| n.to_lowercase().contains(&name))
                } else {
                    s.near.first()
                };
                let Some((uid, _, _)) = to else { return Err("too_far".into()) };
                ("show_passport", serde_json::json!({ "uid": uid }))
            }
            "rp_char_create" => {
                if me.is_some() {
                    return Err("has_char".into());
                }
                let (first, last) = (get("first_name"), get("last_name"));
                if !good_name(&first) || !good_name(&last) {
                    return Err("bad_name".into());
                }
                let born = get("born");
                if !good_born(&born) {
                    return Err("bad_born".into());
                }
                let sex = get("sex").to_ascii_lowercase();
                if sex != "m" && sex != "f" {
                    return Err("bad_sex".into());
                }
                ("character_create", serde_json::json!({ "first_name": first, "last_name": last, "born": born, "sex": sex }))
            }
            "rp_give_cash" => {
                // `to`, else the nearest player (the chat's `/give <amount>`).
                let to = Some(get("to")).filter(|t| !t.is_empty()).or_else(|| s.near.first().map(|n| n.0.clone())).unwrap_or_default();
                let amount = amount()?;
                if to.is_empty() || to.len() > 64 {
                    return Err("too_far".into());
                }
                if me.as_ref().and_then(|m| m.cash).is_some_and(|c| amount > c) {
                    return Err("not_enough".into());
                }
                ("give_cash", serde_json::json!({ "to": to, "amount": amount }))
            }
            "rp_transfer" => {
                let (to, amount) = (get("to_passport"), amount()?);
                if to.is_empty() || to.len() > 16 || !to.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
                    return Err("no_passport".into());
                }
                if me.as_ref().is_some_and(|m| m.passport == to) {
                    return Err("self".into());
                }
                if me.as_ref().and_then(|m| m.bank).is_some_and(|b| amount > b) {
                    return Err("not_enough".into());
                }
                ("transfer", serde_json::json!({ "to_passport": to, "amount": amount }))
            }
            "rp_deposit" | "rp_withdraw" => {
                let amount = amount()?;
                let have = if cmd == "rp_deposit" { me.as_ref().and_then(|m| m.cash) } else { me.as_ref().and_then(|m| m.bank) };
                if have.is_some_and(|h| amount > h) {
                    return Err("not_enough".into());
                }
                (if cmd == "rp_deposit" { "deposit" } else { "withdraw" }, serde_json::json!({ "amount": amount }))
            }
            "rp_revive" => {
                let uid = get("uid");
                if uid.is_empty() || uid.len() > 64 {
                    return Err("too_far".into());
                }
                if s.down_until.is_some() {
                    return Err("not_alive".into());
                }
                ("revive", serde_json::json!({ "uid": uid }))
            }
            "rp_offer_answer" => {
                let offer = get("offer");
                if s.offer.as_ref().is_none_or(|o| o.id != offer) {
                    return Err("offer_gone".into());
                }
                let yes = matches!(get("yes").as_str(), "1" | "yes" | "true" | "on");
                let id: Value = offer.parse::<u64>().map(Value::from).unwrap_or(Value::from(offer.clone()));
                s.offer = None;
                ("offer_answer", serde_json::json!({ "id": id, "yes": yes }))
            }
            "rp_medic" => {
                if s.down_until.is_none() {
                    return Err("not_downed".into());
                }
                ("medic_call", serde_json::json!({}))
            }
            "rp_hospital" => {
                if s.down_until.is_none() {
                    return Err("not_downed".into());
                }
                if !s.can_hospital {
                    return Err("too_soon".into());
                }
                ("hospital", serde_json::json!({}))
            }
            other => match crate::rpcity::request(other, &get, &s.near, &s.tags) {
                Some(r) => r?,
                // The police's, the criminal world's, the businesses', the civil jobs' (`crate::police`,
                // `crate::crime`, `crate::rpbiz`, `crate::jobs`), then F10's orders sent through as they
                // are (`crate::rppanel`).
                None => match crate::police::request(other, fields) {
                    Some(r) => r,
                    None => match crate::crime::request(other, fields, &s.near, &s.tags) {
                        Some(r) => r?,
                        None => match crate::rpbiz::request(other, fields) {
                            Some(r) => r?,
                            None => match crate::jobs::request(other, &get) {
                                Some(r) => r?,
                                None => match crate::rppanel::request(other, fields) {
                                    Some(r) => r,
                                    None => return Err("unknown command".into()),
                                },
                            },
                        },
                    },
                },
            },
        } };
        payload["rid"] = Value::from(id);
        // Where the car stands, put away (`crate::garage`): its place.
        if op == "vehicle_store" {
            crate::garage::store_where(&mut payload);
        }
        s.outbox.push_back((op, payload));
        // A list of the businesses is answered by the list itself too, but may be refused
        // (`not_owner`, `too_far`): waited for, the last one asked.
        if crate::rpbiz::is_list_order(cmd) {
            s.waiting.retain(|(_, c, _, _)| c != cmd);
            s.waiting.push((id.to_string(), cmd.to_string(), now, op));
            return Ok(());
        }
        // A list asked for (homes, contacts, the faction) is answered by the list itself, no `ok`.
        if matches!(op, "homes" | "contacts" | "faction") || crate::rppanel::is_list(op) || crate::jobs::is_list(op) || crate::rpstart::is_list(op) {
            s.answer = format!("{id}:{cmd}:ok");
            s.answer_text.clear();
            return Ok(());
        }
        s.waiting.push((id.to_string(), cmd.to_string(), now, op));
        Ok(())
    })
}

/// The server's rule (server-core, 14.12): 2–16 letters of one alphabet, at most one hyphen and
/// only between letters.
fn good_name(n: &str) -> bool {
    let letters = n.chars().filter(|c| *c != '-').count();
    let cyrillic = |c: char| ('\u{0400}'..='\u{04FF}').contains(&c);
    let all_cyr = n.chars().filter(|c| *c != '-').all(cyrillic);
    let all_lat = n.chars().filter(|c| *c != '-').all(|c| c.is_ascii_alphabetic());
    let hyphens = n.matches('-').count();
    (2..=16).contains(&letters) && (all_cyr || all_lat) && hyphens <= 1 && !n.starts_with('-') && !n.ends_with('-')
}

fn good_born(b: &str) -> bool {
    let parts: Vec<&str> = b.split('-').collect();
    let [y, m, d] = parts.as_slice() else { return false };
    let (Ok(y), Ok(m), Ok(d)) = (y.parse::<u32>(), m.parse::<u32>(), d.parse::<u32>()) else { return false };
    y.to_string().len() == 4 && (1900..=2100).contains(&y) && (1..=12).contains(&m) && (1..=31).contains(&d)
}

/// The net thread: the next op to send.
pub fn take_outgoing() -> Option<(&'static str, Value)> {
    take_outgoing_at(Instant::now())
}

/// [`take_outgoing`] at `now`: the orders first, then the money log when it is wanted and the
/// server will read it.
fn take_outgoing_at(now: Instant) -> Option<(&'static str, Value)> {
    state(|s| {
        if let Some(next) = s.outbox.pop_front() {
            return Some(next);
        }
        // A place's key held to its end (`crate::places`).
        if s.rp
            && let Some(next) = crate::places::take_used()
        {
            return Some(next);
        }
        // A garage's car's look (`crate::garage`).
        if s.rp
            && let Some(next) = crate::garage::take_out()
        {
            return Some(next);
        }
        // The work vehicle a wreck (`crate::jobs`).
        if s.rp
            && let Some(next) = crate::jobs::take_out()
        {
            return Some(next);
        }
        // Water on a fire, a fire seen (`crate::fire`).
        if s.rp
            && let Some(next) = crate::fire::take_out()
        {
            return Some(next);
        }
        if s.rp && s.log_want && s.me.is_some() && s.log_sent.is_none_or(|t| now >= t + LOG_EVERY) {
            s.log_want = false;
            s.log_sent = Some(now);
            return Some(("money_log", serde_json::json!({})));
        }
        None
    })
}

/// The server's `ok {op, rid, …}` or `error {op, rid, code, message}`: `true` when it answers an
/// order of the build's (then `answer=` says it).
pub fn answered(payload: &Value, error: Option<&str>) -> bool {
    let rid = text_of(payload, "rid");
    let op = text_of(payload, "op");
    if rid.is_empty() && op.is_empty() {
        return false;
    }
    // A car out of one's garage (server-core's `ok {op: "vehicle_spawn", model, plate, name}`): put
    // beside the player as a bought car is (`crate::perks`'s spawn).
    if error.is_none()
        && op == "vehicle_spawn"
        && let Some(model) = payload.get("model").and_then(Value::as_str)
    {
        // Its nitro, if the server fitted one (`crate::nitro`): the car made next carries it.
        crate::nitro::spawned(payload);
        // Its look and its place (`crate::garage`): the car made for this grant gets them.
        crate::garage::spawned(&format!("garage-{rid}"), payload);
        // An aircraft (server-core: `item: "spawn_air"`, `air: true`) is made as a bought one is.
        let air = payload.get("air").and_then(Value::as_bool) == Some(true) || text_of(payload, "item") == "spawn_air";
        let item = if air { "spawn_air" } else { "spawn_car" };
        // A service's car or boat (the fleet): in its version, a preset by its hash or its number.
        let hash = |k: &str| payload.get(k).and_then(Value::as_u64).and_then(|v| u32::try_from(v).ok());
        // A police department's car (`dept_car`, the departments'): its preset is the
        // department's livery (`null`: an unmarked one, left as the model is); remembered as the
        // service's, taken away when the server takes it back (`crate::depts`).
        let dept_car = payload.get("dept_car").filter(|d| d.is_object());
        let dept_preset = dept_car.and_then(|d| d.get("preset")).and_then(Value::as_u64).and_then(|v| u32::try_from(v).ok());
        if dept_car.is_some() {
            crate::depts::service_grant(&format!("garage-{rid}"));
        }
        crate::perks::set_dress(&format!("garage-{rid}"), crate::perks::Dress { preset: hash("preset").or(dept_preset), n: hash("preset_n") });
        crate::perks::granted(&serde_json::json!({ "item": item, "arg": model, "grant": format!("garage-{rid}") }));
    }
    // Put away (`crate::garage`): the car leaves the world, its parked copy is shown.
    if error.is_none() && op == "vehicle_store" {
        crate::garage::stored(payload);
    }
    // A refusal `too_far` with the place to go (server-core's places): its waypoint.
    if error == Some("too_far")
        && let Some(place) = payload.get("place")
    {
        crate::places::mark_at(place);
    }
    // The fiber's own water and fires seen (`crate::fire`): not waited for, a refusal not said.
    if rid.starts_with("fire-") {
        crate::fire::answered(payload, error);
        return true;
    }
    // The medics' one key (`crate::rpems`): not waited for; a refusal is said.
    if rid.starts_with(crate::rpems::RID) {
        if let Some(code) = error {
            refused("Помощь", code, &text_of(payload, "message"));
        }
        return true;
    }
    // The cuffs' key (`crate::cuffs`): not waited for; a refusal is said.
    if let Some(text) = crate::cuffs::answered(payload, error) {
        refused("Наручники", error.unwrap_or_default(), &text);
    }
    if rid.starts_with(crate::cuffs::RID) {
        return true;
    }
    // A place's key (`crate::places`): not waited for; a refusal is said (Home's notice and the
    // game's own, [`take_said`]). A property bought, sold or found to be one's own already: the
    // list asked again, so its place offers the owner's page.
    if rid.starts_with("chat-place-") {
        if let Some(code) = error {
            let text = text_of(payload, "message");
            refused("Место", code, &text);
        }
        if matches!(op.as_str(), "property_buy" | "property_sell") && (error.is_none() || error == Some("owned")) {
            state(|s| s.outbox.push_back(("properties", serde_json::json!({}))));
        }
        return true;
    }
    state(|s| {
        // By `rid`; an answer without one (`offer_answer`'s, 14.12) by its op.
        // The money log asked for too soon (`rate_limited`): asked again [`LOG_EVERY`] after the
        // refused one, the build's refresh still waiting for it.
        if op == "money_log" && rid.is_empty() && error == Some("rate_limited") {
            s.log_want = true;
            return true;
        }
        let at = if rid.is_empty() { s.waiting.iter().position(|(_, _, _, o)| *o == op) } else { s.waiting.iter().position(|(r, _, _, _)| *r == rid) };
        let Some(at) = at else { return false };
        let (rid, cmd, _, _) = s.waiting.remove(at);
        s.answer = match error {
            None => format!("{rid}:{cmd}:ok"),
            Some(code) => format!("{rid}:{cmd}:error:{}", line(code)),
        };
        s.answer_text = text_of(payload, "message");
        crate::rpcity::answered(&cmd, error.is_none());
        crate::rpbiz::answered(&cmd, payload, error.is_none());
        // Any order's refusal is said: Home's notice and the game's own (the owner's test, 16.12:
        // «the server refused duty: no_license», and the menu waited for ever); `answer=` too.
        if let Some(code) = error {
            let title = if rid.starts_with("chat") { "Команда" } else { "Отказ" };
            said_refusal(s, title, code, &s.answer_text.clone());
        }
        if error.is_none() && cmd == "rp_medic" {
            s.medic_called = true;
        }
        // Money moved: its lines read again (a `char` with the new sums asks too; this, when the
        // server sends none).
        if error.is_none() && matches!(cmd.as_str(), "rp_give_cash" | "rp_transfer" | "rp_deposit" | "rp_withdraw" | "rp_offer_answer" | "rp_revive" | "rp_hospital" | "rp_license_buy" | "rp_fine_pay" | "rp_rent" | "rp_taxi_end" | "rp_job_rate" | "rp_job_vehicle") {
            s.log_want = true;
        }
        true
    })
}

/// The fiber: an op to the server, not waited for.
pub fn send_soon(op: &'static str, payload: Value) {
    state(|s| {
        if s.rp && s.outbox.len() < 64 {
            s.outbox.push_back((op, payload));
        }
    });
}

/// A refusal said: Home's notice (`crate::chat::local`) and the game's own (the fiber takes it,
/// [`take_said`]): the server's text, else its code.
fn refused(title: &str, code: &str, text: &str) {
    state(|s| said_refusal(s, title, code, text));
}

fn said_refusal(s: &mut State, title: &str, code: &str, text: &str) {
    let why = if text.trim().is_empty() { code.to_string() } else { text.trim().to_string() };
    crate::chat::local("warn", title, &why);
    if s.said.len() < 8 {
        s.said.push_back(format!("{title}: {why}"));
    }
}

/// The fiber: the next refusal to show as the game's notification.
pub fn take_said() -> Option<String> {
    state(|s| s.said.pop_front())
}

/// `reviving {uid, by, by_name, name, seconds}`: a revive under way (this player raising `uid`, or
/// being raised by `by`); `reviving_stopped {}`: it stopped short.
pub fn reviving(payload: Option<&Value>, now: Instant) {
    let r = payload.map(|p| Reviving {
        uid: text_of(p, "uid"),
        by: text_of(p, "by"),
        by_name: text_of(p, "by_name"),
        name: text_of(p, "name"),
        until: now + Duration::from_secs(p.get("seconds").and_then(Value::as_u64).unwrap_or(10).min(120)),
    });
    state(|s| {
        if s.rp {
            s.reviving = r;
        }
    });
}

/// The session is over.
pub fn reset() {
    state(|s| *s = State::default());
    crate::entry::reset();
    crate::rpcity::reset();
    crate::places::reset();
    crate::npcs::reset();
    crate::indoors::reset();
    crate::fire::reset();
    crate::rppanel::reset();
    crate::police::reset();
    crate::cuffs::reset();
    crate::lawpass::reset();
    crate::rpems::reset();
    crate::crime::reset();
    crate::rpbiz::reset();
    crate::jobs::reset();
    crate::depts::reset();
    *CONVOY.lock().unwrap_or_else(|e| e.into_inner()) = (None, None);
    job_moved();
}

/// The server's `job`: a shift under way and its point, or none (`active: false`, with what the
/// shift earned).
pub fn job(payload: &Value) {
    let active = payload.get("active").and_then(Value::as_bool) == Some(true);
    let point = payload.get("point");
    // A supply hauled to a business (`crate::rpbiz`): an ordinary shift with `job: "supply"`, its
    // point's key sends `supply_deliver` (the point's `action`).
    let supply = active && payload.get("job").and_then(Value::as_str) == Some("supply");
    crate::rpbiz::haul(supply.then(|| text_of(payload, "order")));
    let now = active.then(|| {
        let at = pos(point.and_then(|p| p.get("pos"))).map_or([0.0; 2], |p| [p[0], p[1]]);
        let z = crate::places::at_of(point.and_then(|p| p.get("pos"))).and_then(|(_, z)| z);
        let num = |k: &str| payload.get(k).and_then(Value::as_i64);
        // No key at a mechanic's waiting place (`at: "wait"`), nor at an `auto` point (`action: null`).
        let waiting = point.is_some_and(|p| text_of(p, "at") == "wait");
        let (keys, urgent_until) = job_keys_of(payload);
        // The key at the point: its `action`; a supply's point that names none is delivered as a
        // shift's is (`job_deliver`, which the server takes for `supply_deliver` during a haul).
        let use_ = point.filter(|_| !waiting).and_then(|p| {
            crate::places::use_of(p, "доставить заказ").or_else(|| {
                if !supply || !p.is_object() {
                    return None;
                }
                let mut p = p.clone();
                p["action"] = Value::from("job_deliver");
                crate::places::use_of(&p, "доставить заказ")
            })
        });
        JobNow {
            step: text_of(payload, "step"),
            hint: text_of(payload, "hint"),
            z,
            use_,
            label: point.map_or(String::new(), |p| text_of(p, "label")),
            keys,
            urgent_until,
            job: text_of(payload, "job"),
            title: text_of(payload, "title"),
            point: point.map_or(String::new(), |p| text_of(p, "name")),
            at,
            radius: point.and_then(|p| p.get("radius")).and_then(Value::as_f64).unwrap_or(10.0) as f32,
            pay: num("pay").unwrap_or(0),
            earned: num("earned").unwrap_or(0),
            deliveries: num("deliveries").unwrap_or(0),
            hour_left: num("hour_left"),
        }
    });
    state(|s| {
        if !s.rp {
            return;
        }
        let moved = s.job.as_ref().map(|j| (j.at, j.point.clone())) != now.as_ref().map(|j| (j.at, j.point.clone()));
        if moved {
            job_moved();
        }
        if now.is_none() {
            let num = |k: &str| payload.get(k).and_then(Value::as_i64);
            let was = s.job.as_ref().map(|j| j.job.clone()).unwrap_or_default();
            s.job_ended = Some((was, num("earned"), num("deliveries")));
        } else {
            s.job_ended = None;
        }
        s.job = now;
    });
    // A mechanic's calls go with the mechanic's shift (`crate::jobs`).
    crate::jobs::shift(payload.get("job").and_then(Value::as_str).filter(|_| active));
}

/// `job`'s level, order, route and vehicle as `[rp]`'s keys ([`JOB_KEYS`]), and when an order with
/// a time limit (`order.left_s`) is up.
fn job_keys_of(payload: &Value) -> (Vec<(&'static str, String)>, Option<Instant>) {
    let v = crate::jobs::scalar;
    let part = |k: &str| payload.get(k).cloned().unwrap_or(Value::Null);
    let (order, route, vehicle) = (part("order"), part("route"), part("vehicle"));
    let keys = vec![
        ("job_level", v(payload.get("level"))),
        ("job_xp", v(payload.get("xp"))),
        ("job_next_xp", v(payload.get("next_xp"))),
        ("job_bonus_pct", v(payload.get("bonus_pct"))),
        ("job_rating", v(payload.get("rating"))),
        ("job_order", v(order.get("kind"))),
        ("job_order_title", v(order.get("title"))),
        ("job_fragile", v(order.get("fragile"))),
        ("job_crashes", v(order.get("crashes"))),
        ("job_limit_kmh", v(order.get("limit_kmh"))),
        ("job_carried", v(payload.get("carried"))),
        ("job_batch", v(payload.get("batch"))),
        ("job_pending", v(payload.get("pending"))),
        ("job_route_title", v(route.get("title"))),
        ("job_route_stop", v(route.get("stop"))),
        ("job_route_stops", v(route.get("stops"))),
        ("job_vehicle", v(vehicle.get("model"))),
        ("job_vehicle_name", v(vehicle.get("name"))),
    ];
    let until = order.get("left_s").and_then(Value::as_u64).map(|s| Instant::now() + Duration::from_secs(s.min(86_400)));
    (keys, until)
}

/// `fines {list: [{id, amount, reason, by, at, due_s}], due}`: the fines unpaid.
pub fn fines(payload: &Value) {
    let list = payload.get("list").and_then(Value::as_array).cloned().unwrap_or_default();
    let fines: Vec<_> = list
        .iter()
        .filter_map(|f| {
            let num = |k: &str| f.get(k).and_then(Value::as_i64);
            Some((num("id")?, num("amount").unwrap_or(0), text_of(f, "reason"), text_of(f, "by"), num("at").unwrap_or(0), num("due_s")))
        })
        .collect();
    let due = payload.get("due").and_then(Value::as_i64);
    state(|s| {
        if !s.rp {
            return;
        }
        s.fines = fines;
        s.fines_asked = true;
        if let (Some(me), Some(due)) = (s.me.as_mut(), due) {
            me.fines_due = Some(due);
        }
    });
}

/// The fiber: the shift's point (on the map), with the number that changes when it does.
/// The shift's point as a place (`crate::places`): its ring, its sign and its key.
fn place_of(j: &JobNow) -> crate::places::Place {
    let pay = if j.pay > 0 { format!(" — ${}", j.pay) } else { String::new() };
    // A point without a key says what is done there (rp-civil-jobs' `label`: «Остановитесь на остановке»).
    let what = if j.use_.is_some() {
        "доставка по клавише"
    } else if !j.label.is_empty() {
        j.label.as_str()
    } else {
        "доставка"
    };
    crate::places::Place {
        id: "job".into(),
        kind: if j.job.is_empty() { "job".into() } else { j.job.clone() },
        name: j.point.clone(),
        sign: format!("{}: {what}{pay}", if j.title.is_empty() { "Работа" } else { j.title.as_str() }),
        at: j.at,
        z: j.z,
        radius: j.radius,
        reach: None,
        kind_title: j.title.clone(),
        btype: String::new(),
        use_: j.use_.clone(),
    }
}

/// The job of the shift under way (`None`: none, or not on an RP server).
pub fn shift_job() -> Option<String> {
    state(|s| if s.rp { s.job.as_ref().map(|j| j.job.clone()).filter(|j| !j.is_empty()) } else { None })
}

/// The shift's point as a place, while a shift is under way.
pub fn job_place() -> Option<crate::places::Place> {
    state(|s| if s.rp { s.job.as_ref().map(place_of) } else { None })
}

pub fn job_point() -> (u64, Option<([f32; 2], String)>) {
    state(|s| (JOB_REV.load(std::sync::atomic::Ordering::Relaxed), s.job.as_ref().map(|j| (j.at, j.point.clone()))))
}

/// The fiber: everything on the map now (kind, place, name): the job's point and the city's marks.
pub fn marks(now: Instant) -> Vec<(&'static str, [f32; 2], String)> {
    if !is_rp() {
        return Vec::new();
    }
    let mut out: Vec<_> = job_point().1.into_iter().map(|(at, name)| ("job", at, name)).collect();
    out.extend(crate::rpcity::marks(now));
    // A robbery's alarm (`crate::rpbiz`).
    out.extend(crate::rpbiz::marks(now));
    out.extend(crate::places::map_marks());
    // A panel's marks (`crate::rppanel`) that are places; its areas are the fiber's own.
    out.extend(crate::rppanel::marks().into_iter().filter(|m| m.radius.is_none()).map(|m| (crate::places::mark_kind(&m.kind), m.at, m.name)));
    out
}

/// This player's RP name (the city's taxi says which side of a ride they are).
pub fn my_name() -> String {
    state(|s| s.me.as_ref().map_or(String::new(), |m| format!("{} {}", m.first_name, m.last_name).trim().to_string()))
}

/// `passport {from, name, first_name, last_name, passport, born, age, sex}`: another player showed
/// theirs; said in the chat and kept for the build's window.
pub fn passport(payload: &Value, now: Instant) {
    let shown = state(|s| {
        if !s.rp {
            return false;
        }
        s.passport = Some((payload.clone(), now));
        s.passport_seq += 1;
        true
    });
    if shown {
        let name = Some(text_of(payload, "name")).filter(|n| !n.is_empty()).unwrap_or_else(|| format!("{} {}", text_of(payload, "first_name"), text_of(payload, "last_name")));
        let age = payload.get("age").and_then(Value::as_i64).map_or(String::new(), |a| format!(", {a} лет"));
        let born = if text_of(payload, "sex") == "f" { "родилась" } else { "родился" };
        let text = format!("{name}{age}, {born} {}, паспорт № {}", text_of(payload, "born"), text_of(payload, "passport"));
        crate::chat::local("info", "Паспорт", &text);
    }
}

#[cfg(test)]
pub(crate) static TEST_LOCK: Mutex<()> = Mutex::new(());

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn nothing_of_it_off_an_rp_server() {
        // perks::check reads the knockout and the jail: its tests and these never overlap.
        let _perks = crate::perks::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _one = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let now = Instant::now();
        welcome(Some(&json!({ "server": "S" })));
        tags(&json!({ "tags": [{ "uid": "u1", "name": "Ann Lee", "passport": "123-456" }] }));
        assert_eq!(tag_of("u1"), None);
        assert!(!fell(now), "the game's own death goes on");
        assert_eq!(status_text(now), "");
        jail(&json!({ "p": [1, 2, 3], "r": 10, "left_s": 60 }), now);
        assert_eq!(jail_now(now), None);
        reset();
    }

    #[test]
    fn a_knockout_a_revive_a_hospital_and_the_jail() {
        // perks::check reads the knockout and the jail: its tests and these never overlap.
        let _perks = crate::perks::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _one = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let now = Instant::now();
        welcome(Some(&json!({ "server": "S", "mode": "rp" })));
        assert!(is_rp());
        tags(&json!({ "tags": [{ "uid": "u1", "name": "Ann", "prisoner": "inside" }, { "uid": "u2", "name": "Bob", "prisoner": "escaped" }, { "uid": "u3", "name": "C", "prisoner": "x" }] }));
        assert_eq!((prisoner_of("u1"), prisoner_of("u2"), prisoner_of("u3")), (Some(false), Some(true), None));
        tags(&json!({ "tags": [{ "uid": "u1", "name": "Ann Lee", "passport": "123-456" }, { "uid": "u2", "name": "Bob" }, { "uid": "", "name": "x" }] }));
        assert_eq!(prisoner_of("u1"), None, "let out");
        assert_eq!(tag_of("u1").as_deref(), Some("Ann Lee · №123-456"));
        assert_eq!(tag_of("u2").as_deref(), Some("Bob"));
        assert_eq!(tag_of("u3"), None);
        // Down: the server is told once.
        assert!(fell(now) && is_down());
        assert!(take_downed() && !take_downed());
        assert!(fell(now), "still down: not told again");
        assert!(!take_downed());
        life("downed", Some(120), true, now);
        assert!(status_text(now).contains("life=downed\nlife_left_s=120\ncan_hospital=1\n"));
        assert_eq!(crate::perks::check("x", "").unwrap_err(), "downed");
        // Revived.
        life("alive", None, false, now);
        assert!(raise_waits(), "a heal sent with it waits");
        assert!(!is_down() && take_raise() && !take_raise());
        assert!(!raise_waits());
        // A hospital.
        assert!(fell(now));
        assert!(!hospital(&json!({ "p": [1, 2, 3] })), "a teleport that is not a hospital");
        assert!(hospital(&json!({ "p": [10.0, 20.0, null], "hospital": true })));
        assert!(!is_down());
        assert_eq!(take_hospital(), Some([10.0, 20.0, 0.0]));
        // The jail, until its time is up.
        jail(&json!({ "p": [1, 2, 3], "r": 10, "left_s": 60 }), now);
        assert_eq!(jail_now(now).map(|j| (j.p, j.r)), Some(([1.0, 2.0, 3.0], 10.0)));
        assert!(status_text(now).contains("jail_left_s=60\njail_kind=admin\n"));
        assert_eq!(crate::perks::check("x", "").unwrap_err(), "jailed");
        assert_eq!(jail_now(now + Duration::from_secs(61)), None);
        jail(&json!({}), now);
        assert_eq!(jail_now(now), None);
        // No place from the server: the prison yard; the pack's exit point kept.
        jail(&json!({ "left_s": 60, "exit": [1, 2, 3] }), now);
        assert_eq!(jail_now(now).map(|j| (j.p, j.exit)), Some((PRISON_YARD, Some([1.0, 2.0, 3.0]))));
        jail(&json!({ "left_s": 0 }), now);
        // The police's prisoner: walks, has the status; on the run no jail, the term stands.
        jail(&json!({ "p": [1, 2, 3], "left_s": 60, "walk": true, "status": "prisoner", "kind": "police", "reason": "КПЗ: Кража" }), now);
        assert!(jail_now(now).unwrap().walk);
        let t = status_text(now);
        assert!(t.contains("prisoner=prisoner\nprisoner_left_s=60\n") && t.contains("jail_reason=Заключённый · Кража\n"), "{t}");
        jail(&json!({ "active": false, "status": "escaped", "term_left_s": 45 }), now);
        assert!(jail_now(now).is_none());
        let t = status_text(now + Duration::from_secs(30));
        assert!(t.contains("prisoner=escaped\nprisoner_left_s=45\n") && t.contains("jail_left_s=0\n"), "{t}");
        jail(&json!({ "active": false }), now);
        assert!(status_text(now).contains("prisoner=\nprisoner_left_s=0\n"));
        assert_eq!(jail_now(now), None);
        // Others lying down.
        peer_down("u2", true);
        assert!(is_peer_down("u2"));
        peer_down("u2", false);
        assert!(!is_peer_down("u2"));
        reset();
    }

    #[test]
    fn the_citys_lists_are_asked_for_once_with_the_character() {
        let _one = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let now = Instant::now();
        let drain = || std::iter::from_fn(|| take_outgoing_at(now)).filter(|(op, _)| *op != "money_log").collect::<Vec<_>>();
        // A server with the city (server-core 383d94c): `homes` asked for, and `faction` for a
        // member, once; then the answers fill what Home's «Жильё» and «Фракция» wait for.
        reset();
        welcome(Some(&json!({ "mode": "rp", "rp": { "taxi": { "base": 50 } } })));
        character(&json!({ "first_name": "Иван", "last_name": "Петров", "passport": "123456", "cash": 10, "faction": "police" }));
        assert_eq!(drain(), vec![("homes", json!({})), ("faction", json!({}))]);
        character(&json!({ "cash": 20 }));
        assert!(drain().is_empty(), "once with the character");
        crate::rpcity::homes(&json!({ "list": [{ "id": "m1", "name": "Мотель", "pos": [1.0, 2.0, 3.0], "price_day": 100 }], "mine": null, "days_max": 7 }));
        let st = status_text(now);
        assert!(st.contains("homes_days_max=7\n") && st.contains("faction=police\n"), "{st}");
        // A civilian: only the homes.
        reset();
        welcome(Some(&json!({ "mode": "rp", "rp": { "taxi": { "base": 50 } } })));
        character(&json!({ "first_name": "Иван", "last_name": "Петров", "passport": "123456", "faction": null }));
        assert_eq!(drain(), vec![("homes", json!({}))]);
        // A server without the city is asked nothing new.
        reset();
        welcome(Some(&json!({ "mode": "rp", "rp": {} })));
        character(&json!({ "first_name": "Иван", "last_name": "Петров", "passport": "123456" }));
        assert!(drain().is_empty());
        reset();
    }

    #[test]
    fn a_cash_offer_is_waited_on_past_the_servers_thirty_seconds_and_a_shift_s_start_ends_it() {
        let _one = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let now = Instant::now();
        reset();
        welcome(Some(&json!({ "mode": "rp", "rp": {} })));
        character(&json!({ "first_name": "Иван", "last_name": "Петров", "passport": "123456", "cash": 1200 }));
        set_near(vec![("u2".into(), "Анна".into(), 2.0)]);
        assert_eq!(order("rp_give_cash", &f(&[("to", "u2"), ("amount", "100")]), "g1", now), Ok(()));
        take_outgoing();
        // The other player has 30 s to say yes: no «сервер не ответил» before the server's `expired`.
        assert!(!status_text(now + Duration::from_secs(31)).contains("g1:rp_give_cash:error:timeout"));
        assert!(status_text(now + Duration::from_secs(41)).contains("answer=g1:rp_give_cash:error:timeout\n"));

        // A shift's start, while that shift is under way, is its end (the place said «взять смену» on).
        let start = crate::places::use_of(&json!({ "action": "job_start", "job": "courier", "label": "Курьер: взять смену — зажмите E" }), "").unwrap();
        assert_eq!(crate::places::as_now(&start).action, "job_start", "no shift");
        job(&json!({ "job": "courier", "title": "Курьер", "active": true, "point": { "name": "Пристань", "pos": [1.0, 2.0, null] } }));
        let now_use = crate::places::as_now(&start);
        assert_eq!((now_use.action, now_use.prompt.as_str(), now_use.args.clone()), ("job_stop", "Закончить смену", json!({})));
        let trucker = crate::places::use_of(&json!({ "action": "job_start", "job": "trucker", "prompt": "Дальнобойщик" }), "").unwrap();
        assert_eq!(crate::places::as_now(&trucker).action, "job_start", "another job's start stays");
        reset();
    }

    /// The status written while the player stands at a shift's place with that shift under way:
    /// `status_text` holds this module's lock and the place's words ask for the shift (the game hung
    /// on 19.12 at `courier_key_lento`, the lock taken twice). Run on a thread of its own so that a
    /// lock taken twice fails here rather than hanging the tests.
    #[test]
    fn the_status_at_a_shifts_place_during_the_shift_is_written_without_taking_the_lock_twice() {
        let _one = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        reset();
        welcome(Some(&json!({ "mode": "rp", "rp": {} })));
        character(&json!({ "first_name": "Иван", "last_name": "Петров", "passport": "123456" }));
        job(&json!({ "job": "courier", "title": "Курьер", "active": true, "point": { "name": "Пристань", "pos": [1.0, 2.0, null] } }));
        let place = crate::places::Place {
            id: "courier_key_lento".into(),
            kind: "courier".into(),
            name: "Курьер · Ки-Ленто".into(),
            sign: String::new(),
            at: [0.0, 0.0],
            z: None,
            radius: 2.0,
            kind_title: String::new(),
            btype: String::new(),
            use_: crate::places::use_of(&json!({ "action": "job_start", "job": "courier", "label": "Курьер: взять смену — зажмите E" }), ""),
            reach: None,
        };
        crate::places::set_here(Some(&place));
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(status_text(Instant::now()));
        });
        let t = rx.recv_timeout(Duration::from_secs(10)).expect("status_text took the RP lock twice");
        assert!(t.contains("here_id=courier_key_lento\n") && t.contains("here_what=Закончить смену\n"), "{t}");
        crate::places::set_here(None);
        reset();
    }

    #[test]
    fn the_shifts_point_is_a_place_with_its_key_and_a_mark_on_request() {
        let _one = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let now = Instant::now();
        reset();
        welcome(Some(&json!({ "mode": "rp", "rp": { "places": [{ "id": "er", "kind": "hospital", "name": "Больница", "pos": [10.0, 0.0, 5.0] }] } })));
        character(&json!({ "first_name": "Иван", "last_name": "Петров", "passport": "123456" }));
        job(&json!({ "job": "courier", "title": "Курьер", "active": true, "pay": 170,
            "point": { "name": "Пристань", "pos": [-132.5, 153.5, null], "radius": 10, "action": "job_deliver" } }));
        let p = job_place().unwrap();
        assert_eq!((p.kind.as_str(), p.sign.as_str()), ("courier", "Курьер: доставка по клавише — $170"));
        assert_eq!(p.use_.as_ref().map(|u| (u.action, u.prompt.as_str())), Some(("job_deliver", "доставить заказ")));
        let st = status_text(now);
        assert!(st.contains("job_step=go\njob_key=E\n") || st.contains("job_step=go\njob_key=E\njob_dist_m="), "{st}");
        assert!(st.contains("[rp_place]\nid=er\nkind=hospital\n") && st.contains("[rp_place]\nid=job\nkind=courier\n"), "{st}");
        // F10's mark: a place there is, or `no_place`, answered at once.
        assert_eq!(order("rp_mark", &f(&[("what", "place"), ("id", "er")]), "m1", now), Ok(()));
        assert_eq!(crate::places::take_mark().map(|m| m.2), Some("Больница".to_string()));
        assert_eq!(order("rp_mark", &f(&[("what", "place"), ("id", "nope")]), "m2", now), Err("no_place".into()));
        assert!(status_text(now).contains("answer=m2:rp_mark:error:no_place\n"));
        // The map shows the server's place beside the shift's point.
        assert!(marks(now).iter().any(|m| m.0 == "hospital" && m.2 == "Больница"));
        reset();
    }

    fn f(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
        pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    #[test]
    fn a_shift_its_point_a_passport_shown_and_the_chats_commands() {
        let _perks = crate::perks::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _one = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _chat = crate::chat::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let now = Instant::now();
        let drain = || std::iter::from_fn(|| take_outgoing_at(now)).filter(|(op, _)| *op != "money_log").collect::<Vec<_>>();
        reset();
        crate::chat::clear();
        welcome(Some(&json!({ "mode": "rp", "rp": {
            "jobs": [{ "id": "courier", "title": "Курьер" }],
            "licenses": [{ "kind": "car", "title": "водительские права", "price": 400 }, { "kind": "air", "title": "лицензия пилота", "price": 4000 }]
        } })));
        character(&json!({ "first_name": "Иван", "last_name": "Петров", "passport": "123456", "cash": 1000, "bank": 5000, "licenses": ["car"], "fines_due": 250 }));
        assert_eq!(drain(), vec![("fines", json!({}))], "fines owed: the list asked for, once");
        character(&json!({ "cash": 1000 }));
        assert!(drain().is_empty());
        fines(&json!({ "list": [{ "id": 7, "amount": 250, "reason": "Парковка", "by": "Админ", "at": 1797300000, "due_s": 259200 }], "due": 250 }));
        let st = status_text(now);
        assert!(st.contains("licenses=car\nfines_due=250\njob=\njob_title=\njob_active=0\n"), "{st}");
        assert!(st.contains("[rp_job_kind]\nid=courier\ntitle=Курьер\n"), "{st}");
        assert!(st.contains("[rp_license]\nkind=car\ntitle=водительские права\nprice=400\n[rp_license]\nkind=air\ntitle=лицензия пилота\nprice=4000\n"), "{st}");
        assert!(st.contains("[rp_fine]\nid=7\namount=250\nreason=Парковка\nby=Админ\nat=1797300000\ndue_s=259200\n"), "{st}");
        // Papers: a licence bought, a fine paid; checked first.
        assert_eq!(order("rp_license_buy", &f(&[("kind", "car")]), "l0", now), Err("have_license".into()));
        assert_eq!(order("rp_license_buy", &f(&[("kind", "boat")]), "l0", now), Err("bad_kind".into()));
        assert_eq!(order("rp_license_buy", &f(&[("kind", "air")]), "l1", now), Ok(()));
        assert_eq!(drain(), vec![("license_buy", json!({ "kind": "air", "rid": "l1" }))]);
        assert!(answered(&json!({ "op": "license_buy", "rid": "l1", "kind": "air" }), None));
        assert_eq!(order("rp_fine_pay", &f(&[("id", "8")]), "f0", now), Err("no_fine".into()));
        assert_eq!(order("rp_fine_pay", &f(&[("id", "7")]), "f1", now), Ok(()));
        assert_eq!(drain(), vec![("fine_pay", json!({ "id": 7, "rid": "f1" }))]);
        assert!(answered(&json!({ "op": "fine_pay", "rid": "f1", "code": "not_enough" }), Some("not_enough")));
        assert!(status_text(now).contains("answer=f1:rp_fine_pay:error:not_enough"));
        let _ = drain();

        // A shift: its point on the map and in [rp]; a new point moves the mark; the end clears it.
        let (rev0, none) = job_point();
        assert!(none.is_none());
        assert_eq!(order("rp_job_start", &[], "j1", now), Ok(()));
        assert_eq!(drain(), vec![("job_start", json!({ "job": "courier", "rid": "j1" }))]);
        job(&json!({ "job": "courier", "title": "Курьер", "active": true,
            "point": { "name": "Пристань Вайс-Сити", "pos": [-132.5, 153.5, null], "radius": 10.0 },
            "pay": 170, "earned": 0, "deliveries": 0, "hour_left": 5000 }));
        let (rev1, point) = job_point();
        assert!(rev1 > rev0);
        assert_eq!(point, Some(([-132.5, 153.5], "Пристань Вайс-Сити".to_string())));
        let st = status_text(now);
        assert!(st.contains("job=courier\njob_title=Курьер\njob_active=1\njob_point=Пристань Вайс-Сити\njob_x=-132.5\njob_y=153.5\njob_pay=170\njob_earned=0\njob_deliveries=0\njob_hour_left=5000\n"), "{st}");
        job(&json!({ "job": "courier", "active": true, "point": { "name": "Пристань Вайс-Сити", "pos": [-132.5, 153.5, null] }, "pay": 170, "earned": 170, "deliveries": 1 }));
        assert_eq!(job_point().0, rev1, "the same point: the mark stays");
        job(&json!({ "job": "courier", "active": true, "point": { "name": "Колесо обозрения", "pos": [23.7, 128.0, null] }, "pay": 90, "earned": 170, "deliveries": 1 }));
        assert!(job_point().0 > rev1, "the next point");
        assert_eq!(order("rp_job_stop", &[], "j2", now), Ok(()));
        assert_eq!(drain(), vec![("job_stop", json!({ "rid": "j2" }))]);
        job(&json!({ "active": false, "earned": 260, "deliveries": 2 }));
        assert_eq!(job_point().1, None);
        assert!(status_text(now).contains("job=courier\njob_title=Курьер\njob_active=0\njob_point=\njob_x=\njob_y=\njob_pay=\njob_earned=260\njob_deliveries=2\n"), "the last shift's end");

        // The passport: to the nearest, to one by name, to none near.
        assert_eq!(order("rp_show_passport", &[], "p0", now), Err("too_far".into()));
        set_near(vec![("u2".into(), "Анна".into(), 2.0), ("u3".into(), "Борис".into(), 5.0)]);
        assert_eq!(order("rp_show_passport", &[], "p1", now), Ok(()));
        assert_eq!(drain(), vec![("show_passport", json!({ "uid": "u2", "rid": "p1" }))]);
        assert!(answered(&json!({ "op": "show_passport", "rid": "p1" }), None));
        assert_eq!(order("rp_show_passport", &f(&[("name", "бор")]), "p2", now), Ok(()));
        assert_eq!(drain(), vec![("show_passport", json!({ "uid": "u3", "rid": "p2" }))]);
        assert!(answered(&json!({ "op": "show_passport", "rid": "p2" }), None));
        // One shown to this player.
        passport(&json!({ "from": "u2", "name": "Анна Смирнова", "passport": "654321", "born": "1995-03-02", "age": 31, "sex": "f" }), now);
        let st = status_text(now);
        assert!(st.contains("[rp_passport_shown]\nseq=1\nfrom=u2\nname=Анна Смирнова\n") && st.contains("passport=654321\nborn=1995-03-02\nage=31\nsex=f\n"), "{st}");
        assert!(crate::chat::status_text(true).contains("Анна Смирнова, 31 лет, родилась 1995-03-02, паспорт № 654321"));
        passport(&json!({ "from": "u3", "name": "Борис Козлов", "passport": "111222", "sex": "m" }), now);
        assert!(status_text(now).contains("[rp_passport_shown]\nseq=2\nfrom=u3\n"), "a new one: its number grows");

        // The chat's commands.
        assert_eq!(crate::chat::send("near", "/s Стой!"), Ok(()));
        assert_eq!(crate::chat::send("near", "/b это не в роли"), Ok(()));
        assert_eq!(crate::chat::outgoing(), vec![json!({ "ch": "shout", "text": "Стой!" }), json!({ "ch": "ooc", "text": "это не в роли" })]);
        assert_eq!(crate::chat::send("near", "/pay 777888 250"), Ok(()));
        assert_eq!(crate::chat::send("near", "/give 100"), Ok(()));
        let sent = drain();
        assert_eq!(sent[0].0, "transfer");
        assert_eq!((sent[0].1["to_passport"].clone(), sent[0].1["amount"].clone()), (json!("777888"), json!(250)));
        assert_eq!((sent[1].0, sent[1].1["to"].clone(), sent[1].1["amount"].clone()), ("give_cash", json!("u2"), json!(100)), "to the nearest");
        assert_eq!(crate::chat::send("near", "/pay 777888"), Err("usage".into()));
        assert_eq!(crate::chat::send("near", "/give 5"), Err("busy".into()), "one at a time");
        assert!(answered(&json!({ "op": "give_cash", "rid": sent[1].1["rid"].clone() }), None));
        assert_eq!(crate::chat::send("near", "/give 99999"), Err("not_enough".into()));
        assert_eq!(crate::chat::send("near", "/fly"), Err("unknown_command".into()));
        assert_eq!(crate::chat::send("near", "/help"), Ok(()));
        // The server refused a command typed in the chat: said there.
        let rid = sent[0].1["rid"].as_str().unwrap().to_string();
        assert!(answered(&json!({ "op": "transfer", "rid": rid, "message": "Нет такого паспорта." }), Some("no_passport")));
        let chat = crate::chat::status_text(true);
        assert!(chat.contains("Нет такого паспорта.") && chat.contains("/pay <паспорт> <сумма>") && chat.contains("Не хватает денег."), "{chat}");
        // The city's commands: cuffs and a fine to the nearest, an SMS, the services.
        let _ = drain();
        assert_eq!(crate::chat::send("near", "/cuff"), Ok(()));
        assert_eq!(crate::chat::send("near", "/fine 300 Парковка у пожарного гидранта"), Ok(()));
        assert_eq!(crate::chat::send("near", "/sms 777888 Где ты?"), Ok(()));
        assert_eq!(crate::chat::send("near", "/911 Стреляют у пристани"), Ok(()));
        assert_eq!(crate::chat::send("near", "/fine 300"), Err("usage".into()));
        tags(&json!({ "tags": [{ "uid": "u3", "name": "Борис", "passport": "974115" }] }));
        let ops: Vec<(&str, Value)> = drain().into_iter().map(|(op, mut v)| {
            v.as_object_mut().map(|o| o.remove("rid"));
            (op, v)
        }).collect();
        assert_eq!(ops, vec![
            ("cuff", json!({ "uid": "u2" })),
            ("police_fine", json!({ "uid": "u2", "amount": 300, "reason": "Парковка у пожарного гидранта" })),
            ("sms", json!({ "to": "777888", "text": "Где ты?" })),
            ("call", json!({ "service": "police", "text": "Стреляют у пристани" })),
        ]);
        // The police's fine by passport (F10 0.48.24 has none: the chat's), once the first is answered.
        assert_eq!(crate::chat::send("near", "/fine 974115 50 Шум ночью"), Err("busy".into()), "the first fine still waits");
        assert!(answered(&json!({ "op": "police_fine" }), None));
        assert_eq!(crate::chat::send("near", "/fine 974115 50 Шум ночью"), Ok(()));
        let fine = drain().pop().unwrap();
        assert_eq!((fine.0, fine.1["uid"].clone(), fine.1["amount"].clone(), fine.1["reason"].clone()), ("police_fine", json!("u3"), json!(50), json!("Шум ночью")));
        // The city's keys in [rp], its marks with the job's.
        crate::rpcity::char_fields(&json!({ "home": { "id": "h", "name": "Дом", "pos": [1.0, 2.0, null] } }));
        assert!(status_text(now).contains("cuffed=0\ncuffed_by=\nhome_id=h\nhome_name=Дом\n"));
        assert!(marks(now).contains(&("home", [1.0, 2.0], "Дом".to_string())));
        // Off an RP server a `/` is only text.
        reset();
        assert!(marks(now).is_empty());
        crate::chat::clear();
        assert_eq!(crate::chat::send("near", "/me машет"), Ok(()));
        assert_eq!(crate::chat::outgoing(), vec![json!({ "ch": "near", "text": "/me машет" })]);
    }

    #[test]
    fn a_business_its_sign_its_orders_and_a_supplys_haul() {
        let _one = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _chat = crate::chat::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let now = Instant::now();
        let drain = || std::iter::from_fn(|| take_outgoing_at(now)).filter(|(op, _)| *op != "money_log").collect::<Vec<_>>();
        reset();
        welcome(Some(&json!({ "mode": "rp", "rp": { "places": [{ "id": "shop_ocean", "kind": "business", "btype": "shop", "name": "Магазин 24/7",
            "pos": [10.0, 0.0, 5.0], "radius": 10, "label": "Магазин 24/7 — зажмите E", "action": "biz", "menu": true, "price": 250000 }] } })));
        character(&json!({ "first_name": "Иван", "last_name": "Петров", "passport": "123456", "cash": 1000 }));
        // A server with businesses: the list and the inventory asked for once, `business=1`, on the map.
        assert_eq!(drain(), vec![("biz_list", json!({})), ("inventory", json!({}))]);
        assert!(status_text(now).contains("business=1\n"));
        // A 24/7 shop by its own look (the server's `btype`, 21.12).
        assert!(marks(now).iter().any(|m| m.0 == "store" && m.2 == "Магазин 24/7"));
        // E held at its sign: the page opens, the card is asked for (a refusal is said in the chat).
        let shop = crate::places::all().into_iter().find(|p| p.id == "shop_ocean").unwrap();
        assert_eq!(shop.use_.as_ref().map(|u| (u.action, u.menu)), Some(("biz", true)));
        crate::places::used(shop.use_.as_ref().unwrap(), &shop.id);
        assert_eq!(drain(), vec![("biz", json!({ "id": "shop_ocean", "rid": "chat-place-1" }))]);
        assert!(status_text(now).contains("open=biz\nopen_seq=1\nopen_id=shop_ocean\n"));
        assert!(answered(&json!({ "op": "biz", "rid": "chat-place-1", "code": "closed", "message": "Закрыто." }), Some("closed")));
        assert!(crate::rpbiz::received("biz", &json!({ "id": "shop_ocean", "name": "Магазин 24/7", "goods": [{ "good": "medkit", "title": "Аптечка", "price": 400 }] }), now));
        listed("biz");
        assert!(status_text(now).contains("[rp_biz_card]\nid=shop_ocean\nname=Магазин 24/7\n"));

        // F10's order: the op without `rp_`, the same keys, the numbers as numbers; answered as any.
        let buy = f(&[("id", "shop_ocean"), ("good", "medkit"), ("qty", "2")]);
        assert_eq!(order("rp_goods_buy", &buy, "b1", now), Ok(()));
        assert_eq!(drain(), vec![("goods_buy", json!({ "id": "shop_ocean", "good": "medkit", "qty": 2, "rid": "b1" }))]);
        assert_eq!(order("rp_goods_buy", &buy, "b2", now), Err("busy".into()), "one at a time");
        assert!(answered(&json!({ "op": "goods_buy", "rid": "b1", "code": "no_room", "message": "Инвентарь полон." }), Some("no_room")));
        assert!(status_text(now).contains("answer=b1:rp_goods_buy:error:no_room\nanswer_text=Инвентарь полон.\n"));
        assert_eq!(order("rp_biz_price", &f(&[("id", "shop_ocean"), ("good", "water")]), "b3", now), Err("bad_price".into()), "refused at once");
        assert!(drain().is_empty());
        // A list is answered by the list itself; asked again, the last one waits; refused, it says why.
        assert_eq!(order("rp_biz_manage", &f(&[("id", "shop_ocean")]), "m1", now), Ok(()));
        assert_eq!(order("rp_biz_manage", &f(&[("id", "shop_ocean")]), "m2", now), Ok(()), "not busy");
        assert_eq!(drain().len(), 2);
        assert!(crate::rpbiz::received("biz_manage", &json!({ "id": "shop_ocean", "role": "owner", "till": 1800 }), now));
        listed("biz_manage");
        let st = status_text(now);
        assert!(st.contains("answer=m2:rp_biz_manage:ok\n") && st.contains("[rp_biz_manage]\nid=shop_ocean\n"), "{st}");
        assert_eq!(order("rp_biz_manage", &f(&[("id", "bar_1")]), "m3", now), Ok(()));
        assert_eq!(drain(), vec![("biz_manage", json!({ "id": "bar_1", "rid": "m3" }))]);
        assert!(answered(&json!({ "op": "biz_manage", "rid": "m3", "code": "not_owner" }), Some("not_owner")));
        assert!(status_text(now).contains("answer=m3:rp_biz_manage:error:not_owner\n"));
        // The shift: `on` a boolean, `biz_shift=1` once the server says so.
        assert_eq!(order("rp_biz_shift", &f(&[("on", "1")]), "s1", now), Ok(()));
        assert_eq!(drain(), vec![("biz_shift", json!({ "on": true, "rid": "s1" }))]);
        assert!(status_text(now).contains("biz_shift=0\n"));
        assert!(answered(&json!({ "op": "biz_shift", "rid": "s1" }), None));
        assert!(status_text(now).contains("biz_shift=1\n"));
        // The server ended the shift and says so with the character.
        character(&json!({ "business": { "owned": ["shop_ocean"], "job": null, "shift": null } }));
        assert!(status_text(now).contains("biz_owned=shop_ocean\n") && status_text(now).contains("biz_shift=0\n"));
        // F10's mark on a business: by the places, else by the list.
        assert_eq!(order("rp_mark", &f(&[("what", "biz"), ("id", "shop_ocean")]), "k1", now), Ok(()));
        assert_eq!(crate::places::take_mark(), Some(([10.0, 0.0], Some(5.0), "Магазин 24/7".to_string())));
        assert!(crate::rpbiz::received("biz_list", &json!({ "list": [{ "id": "bar_1", "name": "Бар", "btype": "bar", "pos": [30.0, 40.0, null] }], "max": 2, "job": null }), now));
        assert_eq!(order("rp_mark", &f(&[("what", "biz"), ("id", "bar_1")]), "k2", now), Ok(()));
        assert_eq!(crate::places::take_mark(), Some(([30.0, 40.0], None, "Бар".to_string())));
        assert_eq!(order("rp_mark", &f(&[("what", "biz"), ("id", "nope")]), "k3", now), Err("no_place".into()));

        // A supply hauled: an ordinary shift, its point's key sends the point's own op.
        let haul = |point: Value| json!({ "job": "supply", "title": "Поставка", "active": true, "order": 12, "pay": 380, "here": false, "step": "go", "hint": "Везите товар.", "point": point });
        job(&haul(json!({ "id": "shop_ocean", "name": "Магазин 24/7", "pos": [10.0, 0.0, null], "radius": 10, "label": "Сдать поставку — зажмите E",
            "action": "supply_deliver", "key": "E", "hold_ms": 1000 })));
        let p = job_place().unwrap();
        assert_eq!((p.kind.as_str(), crate::places::map_kind(&p.kind), p.sign.as_str()), ("supply", "job", "Поставка: доставка по клавише — $380"));
        let st = status_text(now);
        assert!(st.contains("job=supply\njob_title=Поставка\njob_active=1\njob_point=Магазин 24/7\n") && st.contains("supply_mine=12\n"), "{st}");
        crate::places::used(p.use_.as_ref().unwrap(), &p.id);
        assert_eq!(drain(), vec![("supply_deliver", json!({ "rid": "chat-place-2" }))], "the mod's own id of the point is not the server's");
        // A haul's point that names no op: delivered as a shift's is.
        job(&haul(json!({ "name": "Магазин 24/7", "pos": [10.0, 0.0, null], "radius": 10 })));
        assert_eq!(job_place().unwrap().use_.map(|u| u.action), Some("job_deliver"));
        job(&json!({ "active": false, "earned": 380, "deliveries": 1 }));
        assert!(status_text(now).contains("supply_mine=\n"));
        reset();
    }

    #[test]
    fn the_money_log_is_read_again_after_every_operation_whole() {
        let _perks = crate::perks::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _one = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let t0 = Instant::now();
        let at = |s: u64| t0 + Duration::from_millis(s);
        reset();
        welcome(Some(&json!({ "mode": "rp" })));
        // The character: its log asked for once.
        character(&json!({ "first_name": "Иван", "last_name": "Петров", "passport": "123456", "cash": 1000, "bank": 0 }));
        assert_eq!(take_outgoing_at(at(0)).map(|(op, _)| op), Some("money_log"));
        assert_eq!(take_outgoing_at(at(10)), None);
        let first = json!({ "list": [{ "at": 100, "acct": "cash", "delta": 1000, "after": 1000, "reason": "from_account" }] });
        money_log(&first);
        // Home opened: «обновить»; the server answers its money_log with no rid.
        assert_eq!(order("rp_refresh", &[], "1", at(500)), Ok(()));
        assert_eq!(take_outgoing_at(at(600)), None, "not sooner than the server reads it");
        assert_eq!(take_outgoing_at(at(3500)).map(|(op, _)| op), Some("money_log"));
        money_log(&first);
        assert!(status_text(at(3600)).contains("answer=1:rp_refresh:ok
"), "the list itself answers it");
        // «Положить на счёт» $300, then «обновить» at once (the owner's test): not `busy`.
        assert_eq!(order("rp_deposit", &f(&[("amount", "300")]), "2", at(4000)), Ok(()));
        assert_eq!(take_outgoing_at(at(4000)).map(|(op, _)| op), Some("deposit"));
        assert_eq!(order("rp_refresh", &[], "3", at(4100)), Ok(()));
        assert_eq!(order("rp_refresh", &[], "4", at(4200)), Ok(()), "a second takes the first's place");
        assert!(answered(&json!({ "op": "deposit", "rid": "2" }), None));
        character(&json!({ "cash": 700, "bank": 300 }));
        // Asked again too soon after all (another's clock): `rate_limited`, asked once more later.
        assert_eq!(take_outgoing_at(at(7000)).map(|(op, _)| op), Some("money_log"));
        assert!(answered(&json!({ "op": "money_log", "code": "rate_limited" }), Some("rate_limited")));
        assert!(!status_text(at(7100)).contains("rp_refresh:error"), "still waiting, not refused");
        assert_eq!(take_outgoing_at(at(7100)), None);
        assert_eq!(take_outgoing_at(at(10_500)).map(|(op, _)| op), Some("money_log"));
        // The server's list, newest first: the deposit's two lines of one second, in order.
        money_log(&json!({ "list": [
            { "at": 200, "acct": "bank", "delta": 300, "after": 300, "reason": "deposit" },
            { "at": 200, "acct": "cash", "delta": -300, "after": 700, "reason": "deposit" },
            { "at": 100, "acct": "cash", "delta": 1000, "after": 1000, "reason": "from_account" },
        ] }));
        let t = status_text(at(7200));
        assert_eq!(t.matches("[rp_log]").count(), 3, "{t}");
        let order_of = |needle: &str| t.find(needle).unwrap();
        assert!(order_of("delta=1000") < order_of("acct=cash\ndelta=-300") && order_of("acct=cash\ndelta=-300") < order_of("acct=bank\ndelta=300"), "{t}");
        assert!(t.contains("answer=4:rp_refresh:ok\n"), "{t}");
        // Money from someone else (a `char` with new sums only): the log read again too.
        character(&json!({ "cash": 800 }));
        assert_eq!(take_outgoing_at(at(14_000)).map(|(op, _)| op), Some("money_log"));
        // A `char` with nothing changed asks for nothing (the server sends one with each log).
        character(&json!({ "cash": 800 }));
        assert_eq!(take_outgoing_at(at(30_000)), None);
        reset();
    }

    #[test]
    fn the_servers_look_of_the_windows_reaches_the_build() {
        let _perks = crate::perks::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _one = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let now = Instant::now();
        reset();
        welcome(Some(&json!({ "mode": "rp", "rp": { "ui_style": "state" } })));
        assert!(status_text(now).contains("\nui_style=state\n"));
        // A server that says none: the line is empty, and the build draws its default.
        welcome(Some(&json!({ "mode": "rp", "rp": {} })));
        assert!(status_text(now).contains("\nui_style=\n"));
        reset();
    }

    #[test]
    fn the_windows_orders_the_character_the_money_and_the_answers() {
        let _perks = crate::perks::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _one = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let now = Instant::now();
        reset();
        assert_eq!(order("rp_refresh", &[], "1", now), Err("not_rp".into()));
        welcome(Some(&json!({ "mode": "rp" })));
        // Signed in: the characters asked for; none: one to make.
        signed_in();
        assert_eq!(take_outgoing().map(|(op, _)| op), Some("character_list"));
        characters(&json!({ "list": [], "slots": 1 }));
        assert!(status_text(now).contains("need_char=1\n"));
        let make = |born: &str, sex: &str| order("rp_char_create", &f(&[("first_name", "Иван"), ("last_name", "Петров"), ("born", born), ("sex", sex)]), "10", now);
        assert_eq!(make("1990-13-01", "m"), Err("bad_born".into()));
        assert_eq!(make("1990-05-12", "x"), Err("bad_sex".into()));
        assert_eq!(order("rp_char_create", &f(&[("first_name", "И"), ("last_name", "Петров"), ("born", "1990-05-12"), ("sex", "m")]), "10", now), Err("bad_name".into()));
        assert!(good_name("Петров-Водкин") && good_name("Anna") && !good_name("Anнa") && !good_name("О'Нил") && !good_name("-Ан") && !good_name("А-Б-В") && !good_name("Абвгдеёжзийклмнопр"));
        assert_eq!(make("1990-05-12", "m"), Ok(()));
        let (op, p) = take_outgoing().unwrap();
        assert_eq!((op, p["rid"].as_str(), p["first_name"].as_str(), p["sex"].as_str()), ("character_create", Some("10"), Some("Иван"), Some("m")));
        assert_eq!(make("1990-05-12", "m"), Err("busy".into()), "one at a time");
        // Done: the server's ok and the character.
        assert!(answered(&json!({ "op": "character_create", "rid": "10" }), None));
        assert!(!answered(&json!({ "op": "buy", "rid": "77" }), None), "not one of these");
        character(&json!({ "first_name": "Иван", "last_name": "Петров", "born": "1990-05-12", "sex": "m", "passport": "123456", "cash": 1200, "bank": 45000 }));
        let t = status_text(now);
        assert!(t.contains("need_char=0\nfirst_name=Иван\nlast_name=Петров\nborn=1990-05-12\nsex=m\npassport=123456\ncash=1200\nbank=45000\ntransfer_left=\n"), "{t}");
        assert!(t.contains("answer=10:rp_char_create:ok\n"));
        assert_eq!(make("1990-05-12", "m"), Err("has_char".into()));
        // Only the money changed: the rest kept.
        character(&json!({ "cash": 900 }));
        assert!(status_text(now).contains("passport=123456\ncash=900\nbank=45000\n"));
        // Money orders.
        assert_eq!(order("rp_transfer", &f(&[("to_passport", "654321"), ("amount", "0")]), "11", now), Err("bad_amount".into()));
        assert_eq!(order("rp_transfer", &f(&[("to_passport", "654321"), ("amount", "50000")]), "11", now), Err("not_enough".into()));
        assert_eq!(order("rp_transfer", &f(&[("to_passport", "123456"), ("amount", "5")]), "11", now), Err("self".into()));
        assert_eq!(order("rp_give_cash", &f(&[("to", "u2"), ("amount", "901")]), "12", now), Err("not_enough".into()));
        assert_eq!(order("rp_transfer", &f(&[("to_passport", "654321"), ("amount", "500")]), "11", now), Ok(()));
        assert_eq!(take_outgoing().map(|(op, p)| (op, p["amount"].as_i64())), Some(("transfer", Some(500))));
        assert!(answered(&json!({ "op": "transfer", "rid": "11", "code": "daily_limit", "message": "Лимит на сегодня" }), Some("daily_limit")));
        let t = status_text(now);
        assert!(t.contains("answer=11:rp_transfer:error:daily_limit\nanswer_text=Лимит на сегодня\n"), "{t}");
        // Unanswered: a timeout.
        assert_eq!(order("rp_refresh", &[], "13", now), Ok(()));
        assert_eq!(take_outgoing().map(|(op, _)| op), Some("money_log"));
        assert!(status_text(now + Duration::from_secs(16)).contains("answer=13:rp_refresh:error:timeout\n"));
        // The log: the last twenty, oldest first.
        let list: Vec<Value> = (0..25).map(|i| json!({ "at": 1000 + i, "acct": "bank", "delta": -1, "after": i, "reason": "transfer", "other": "654321", "other_name": "Анна Смирнова" })).collect();
        money_log(&json!({ "list": list }));
        let t = status_text(now);
        assert_eq!(t.matches("[rp_log]").count(), 20);
        assert!(t.contains("[rp_log]\nat=1005\nacct=bank\ndelta=-1\nafter=5\nreason=transfer\nother=654321\nother_name=Анна Смирнова\n"));
        // An offer, answered.
        offer(&json!({ "id": 9, "kind": "cash", "from": { "uid": "u2", "name": "Анна Смирнова", "passport": "654321" }, "amount": 500, "expires_s": 30 }), true, now);
        assert!(status_text(now).contains("[rp_offer]\nid=9\nkind=cash\nfrom=Анна Смирнова\nfrom_uid=u2\namount=500\nleft_s=30\n"));
        assert_eq!(order("rp_offer_answer", &f(&[("offer", "8"), ("yes", "1")]), "14", now), Err("offer_gone".into()));
        assert_eq!(order("rp_offer_answer", &f(&[("offer", "9"), ("yes", "1")]), "14", now), Ok(()));
        assert_eq!(take_outgoing().map(|(op, p)| (op, p["id"].as_u64(), p["yes"].as_bool())), Some(("offer_answer", Some(9), Some(true))));
        assert!(answered(&json!({ "op": "offer_answer" }), None), "no rid: by its op");
        assert!(status_text(now).contains("answer=14:rp_offer_answer:ok\n"));
        assert!(!status_text(now).contains("[rp_offer]"));
        // Knockout orders.
        assert_eq!(order("rp_medic", &[], "15", now), Err("not_downed".into()));
        assert!(fell(now));
        life("downed", Some(100), false, now);
        life_payload(&json!({ "state": "downed", "revive_fee": 300, "hospital_fee": 600 }));
        assert_eq!(order("rp_hospital", &[], "16", now), Err("too_soon".into()));
        assert_eq!(order("rp_medic", &[], "15", now), Ok(()));
        assert!(answered(&json!({ "op": "medic_call", "rid": "15" }), None));
        assert!(status_text(now).contains("life=downed\nlife_left_s=100\ncan_hospital=0\nmedic_called=1\nmedic_price=300\nhospital_price=600\nlife_carried=0\nlife_end=\n"));
        escort(&json!({ "by": { "uid": "m", "name": "Анна Смирнова" } }));
        assert!(status_text(now).contains("\nlife_carried=1\n"));
        assert_eq!(led_line(&json!({ "stretcher": true }), "Анна").0, "Скорая");
        assert_eq!(led_line(&json!({}), "Анна").0, "Полиция");
        seat(&json!({ "in": { "uid": "m", "name": "Анна Смирнова" }, "seat": 2 }));
        assert!(status_text(now).contains("\nlife_carried=2\n"));
        seat(&json!({ "in": null }));
        escort(&json!({ "by": null }));
        assert!(status_text(now).contains("\nlife_carried=0\n"));
        life_payload(&json!({ "state": "alive", "end": "revive" }));
        life("alive", None, false, now);
        character(&json!({ "cash": 600 }));
        assert!(status_text(now).contains("life=alive\nlife_left_s=0\ncan_hospital=0\nmedic_called=0\nmedic_price=300\nhospital_price=600\nlife_end=1:revive:300\n"));
        // The players near: RP names, nearest first, none beyond NEAR.
        tags(&json!({ "tags": [{ "uid": "u2", "name": "Анна Смирнова", "passport": "654321" }] }));
        set_near(vec![("u3".into(), "Bob".into(), 30.0), ("u4".into(), "Cid".into(), 4.0), ("u2".into(), "ann".into(), 2.1)]);
        peer_down("u2", true);
        assert!(status_text(now).contains("[rp_near]\nuid=u2\nname=Анна Смирнова\ndist=2.1\ndown=1\n[rp_near]\nuid=u4\nname=Cid\ndist=4.0\ndown=0\n"));
        assert!(!status_text(now).contains("Bob"));
        reset();
    }

    #[test]
    fn a_civil_jobs_shift_its_keys_its_points_and_f10s_orders() {
        let _perks = crate::perks::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _one = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let now = Instant::now();
        let drain = || std::iter::from_fn(|| take_outgoing_at(now)).filter(|(op, _)| *op != "money_log").collect::<Vec<_>>();
        reset();
        welcome(Some(&json!({ "mode": "rp", "rp": { "jobs": [{ "id": "bus", "title": "Водитель автобуса" }] } })));
        character(&json!({ "first_name": "Иван", "last_name": "Петров", "passport": "123456", "cash": 1000, "bank": 0 }));
        drain();
        // rp-civil-jobs' bus (the contract's own example): an `auto` stop, no key; the new keys.
        job(&json!({ "job": "bus", "title": "Водитель автобуса", "active": true,
            "point": { "id": "bus_0", "name": "Остановка «Метро VCIA», Салтон", "pos": [10.0, 20.0, null], "radius": 20,
                "label": "Остановитесь на остановке", "action": null, "key": "E", "hold_ms": 3000, "foot": false, "auto": true, "anim": "", "at": "point" },
            "here": false, "step": "go", "hint": "Следующая остановка: «Метро VCIA», метка на карте.",
            "pay": 63, "earned": 0, "deliveries": 0, "hour_left": 6000,
            "level": 1, "bonus_pct": 0, "total": 0, "xp": 0, "next_xp": 250, "rating": null,
            "order": { "kind": "passengers", "title": "Пассажиры", "mult_pct": 100, "fragile": false, "crashes": 0, "breaks": 3,
                "urgent": false, "left_s": null, "limit_kmh": null, "over_s": 0, "contract": null, "trailer": null, "xp": 3 },
            "carried": 0, "batch": null, "pending": 0, "route": { "id": "city", "title": "№ 1 «Вайс-Сити»", "stop": 1, "stops": 9 },
            "catch": [], "vehicle": { "model": "bus2", "name": "Городской автобус" } }));
        let p = job_place().unwrap();
        assert!(p.use_.is_none(), "an auto point offers no key");
        assert_eq!(p.sign, "Водитель автобуса: Остановитесь на остановке — $63");
        let st = status_text(now);
        assert!(st.contains("job=bus\njob_title=Водитель автобуса\njob_active=1\n"), "{st}");
        assert!(
            st.contains("job_level=1\njob_xp=0\njob_next_xp=250\njob_bonus_pct=0\njob_rating=\njob_order=passengers\njob_order_title=Пассажиры\njob_fragile=0\njob_crashes=0\njob_limit_kmh=\njob_carried=0\njob_batch=\njob_pending=0\njob_route_title=№ 1 «Вайс-Сити»\njob_route_stop=1\njob_route_stops=9\njob_vehicle=bus2\njob_vehicle_name=Городской автобус\njob_urgent_left_s=\n"),
            "{st}"
        );
        assert!(st.contains("job_step=go\njob_key=\n"), "{st}");
        // An electrician's repair: on foot, 12 s, its scenario; an urgent order's time.
        job(&json!({ "job": "electrician", "title": "Электрик", "active": true,
            "point": { "id": "el_3", "name": "Щитовая", "pos": [30.0, 40.0, 5.0], "radius": 6, "label": "Ремонт — зажмите E",
                "action": "job_deliver", "key": "E", "hold_ms": 12000, "foot": true, "auto": false, "anim": "repair", "at": "point" },
            "pay": 300, "level": 2, "xp": 300, "next_xp": 500, "bonus_pct": 10, "rating": 4.5,
            "order": { "kind": "urgent", "title": "Срочный", "fragile": false, "crashes": 0, "urgent": true, "left_s": 300, "limit_kmh": null } }));
        let u = job_place().unwrap().use_.unwrap();
        assert_eq!((u.action, u.hold_ms, u.foot, u.anim.as_str()), ("job_deliver", 12000, true, "repair"));
        let st = status_text(now);
        assert!(st.contains("job_level=2\njob_xp=300\njob_next_xp=500\njob_bonus_pct=10\njob_rating=4.5\njob_order=urgent\njob_order_title=Срочный\n"), "{st}");
        assert!(st.contains("job_urgent_left_s=300\n") || st.contains("job_urgent_left_s=299\n"), "{st}");
        assert!(status_text(now + Duration::from_secs(400)).contains("job_urgent_left_s=0\n"));
        // A mechanic waiting for a call: a sign, no key, even with an action.
        job(&json!({ "job": "mechanic", "title": "Механик", "active": true,
            "point": { "id": "mech_1", "name": "Автосервис", "pos": [1.0, 2.0, null], "label": "Ждите вызова", "action": "job_deliver", "at": "wait" } }));
        assert!(job_place().unwrap().use_.is_none());
        crate::jobs::mech_calls(&json!({ "list": [{ "id": 4, "kind": "tow", "pos": [1.0, 2.0, null] }] }));
        assert!(status_text(now).contains("[rp_mech_call]\nid=4\nkind=tow\n"));
        job(&json!({ "active": false, "earned": 0 }));
        assert!(!status_text(now).contains("[rp_mech_call]"), "the calls go with the shift");
        let st = status_text(now);
        assert!(st.contains("job_level=\njob_xp=\n") && st.contains("job_vehicle=\njob_vehicle_name=\njob_urgent_left_s=\n"), "{st}");
        // F10's orders: lists answered at once, the rest by the server.
        assert_eq!(order("rp_work", &[], "w1", now), Ok(()));
        assert!(status_text(now).contains("answer=w1:rp_work:ok\n"));
        assert_eq!(order("rp_job_take", &f(&[("contract", "17")]), "t1", now), Ok(()));
        assert_eq!(order("rp_job_rate", &f(&[("job", "taxi"), ("id", "5"), ("stars", "9")]), "r0", now), Err("bad_stars".into()));
        assert_eq!(order("rp_job_rate", &f(&[("job", "taxi"), ("id", "5"), ("stars", "5"), ("tip", "20")]), "r1", now), Ok(()));
        assert_eq!(order("rp_taxi_call", &f(&[("tariff", "vip")]), "c2", now), Err("bad_tariff".into()));
        assert_eq!(order("rp_taxi_call", &f(&[("tariff", "Comfort")]), "c1", now), Ok(()));
        assert_eq!(
            drain(),
            vec![
                ("work", json!({ "rid": "w1" })),
                ("job_take", json!({ "contract": 17, "rid": "t1" })),
                ("job_rate", json!({ "job": "taxi", "id": 5, "stars": 5, "tip": 20, "rid": "r1" })),
                ("taxi_call", json!({ "tariff": "comfort", "rid": "c1" })),
            ]
        );
        assert!(answered(&json!({ "op": "job_rate", "rid": "r1" }), None));
        assert!(status_text(now).contains("answer=r1:rp_job_rate:ok\n"));
        assert!(answered(&json!({ "op": "job_take", "rid": "t1" }), Some("no_contract")));
        assert!(status_text(now).contains("answer=t1:rp_job_take:error:no_contract\n"));
        reset();
    }

    #[test]
    fn a_refusal_is_said_on_the_screen_and_a_property_owned_asks_the_list_again() {
        let _one = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        reset();
        let now = Instant::now();
        welcome(Some(&json!({ "mode": "rp" })));
        while take_said().is_some() {}
        // A place's key refused (the owner's test, 16.12: duty without the licence).
        assert!(answered(&json!({ "op": "duty", "rid": "chat-place-3", "message": "Нужна лицензия полицейского." }), Some("no_license")));
        assert_eq!(take_said().as_deref(), Some("Место: Нужна лицензия полицейского."));
        // A property already one's own: its list asked again.
        while take_outgoing_at(now).is_some() {}
        assert!(answered(&json!({ "op": "property_buy", "rid": "chat-place-4" }), Some("owned")));
        assert_eq!(take_said().as_deref(), Some("Место: owned"));
        assert_eq!(take_outgoing_at(now).map(|o| o.0), Some("properties"));
        // An F10 order refused: said too, and in `answer=`.
        assert_eq!(order("rp_job_take", &[("kind".into(), "bus".into())], "t2", now), Ok(()));
        assert!(answered(&json!({ "op": "job_take", "rid": "t2", "message": "Сначала права." }), Some("no_license")));
        assert_eq!(take_said().as_deref(), Some("Отказ: Сначала права."));
        assert!(status_text(now).contains("answer=t2:rp_job_take:error:no_license\n"));
        reset();
    }
}
