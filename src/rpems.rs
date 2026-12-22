//! LinkoArts: EMS deeper on the RP server (server `ems.rs`, «РП-EMS-глубже-договор-15.12.md»): the
//! injuries the server keeps, shown here, and the hurts this player takes, told to it.
//!
//! * In: `injury {blood, bleeding, limp, arm, blur, cardiac, title, wounds, bed}` — what the game
//!   fiber shows ([`effects`]: a limp, a shaking aim, a blurred view); `hospital_bed {name, pos}`;
//!   `ems_treating {item, title, seconds}` — a medic at work on this player or by it.
//! * Out: `hurt {cause, part, pct}` when health is lost ([`hurt`], several hits within
//!   [`MERGE`] one message), and the cause of the last hurt with `downed` ([`downed_payload`]).
//! * The one key (22.12): `aid_hint {to, name, text, act, key, hold_ms, left_s}` says what this player
//!   can do for the one hurt beside it («Осмотреть», «Поднять (10 с)»), or, lying itself, what is
//!   wrong and who comes; the key held sends `aid {uid?}` ([`press`]) and the server does that thing.
//! * F10 reads the server's parts `health` and `ems` (`crate::rppanel`); the EMS's orders go
//!   through as they are (`rp_ems_*`).
//!
//! No natives here.

use std::collections::VecDeque;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

/// Hits this close together are one `hurt`.
pub const MERGE: Duration = Duration::from_millis(250);
/// The cause of the last hurt is the knockout's for this long.
const CAUSE_KEPT: Duration = Duration::from_secs(10);
/// F10's EMS orders sent through as they are (`crate::rppanel::request`): `rp_<op>` → `<op>`.
pub const THROUGH: [&str; 22] = [
    "rp_aid",
    "rp_first_aid",
    "rp_ems_ready",
    "rp_ems_exam",
    "rp_ems_treat",
    "rp_ems_cancel",
    "rp_ems_restock",
    "rp_ems_carry",
    "rp_ems_load",
    "rp_ems_unload",
    "rp_ems_admit",
    "rp_ems_surgery",
    "rp_ems_discharge",
    "rp_ems_leave",
    "rp_ems_status",
    "rp_ems_call_take",
    "rp_ems_call_close",
    "rp_ems_call_priority",
    "rp_ems_call_assign",
    "rp_ems_reports",
    "rp_ems_report",
    "rp_ems_panel",
];
/// Their keys that are numbers to the server.
pub const NUMBERS: [&str; 2] = ["priority", "wound"];
/// The most `hurt` messages waiting.
const MOST_OUT: usize = 8;

/// What the fiber shows.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Effects {
    pub blood: i64,
    pub bleeding: u8,
    /// 0 none, 1 limping, 2 a broken leg.
    pub limp: u8,
    pub arm: bool,
    /// 0 clear, 1 blurred, 2 badly.
    pub blur: u8,
    pub cardiac: bool,
    pub title: String,
}

/// What the server says can be done now, or (lying) what is going on.
#[derive(Debug, Clone, PartialEq)]
pub struct Hint {
    /// The one hurt: a uid; empty: this player itself.
    pub to: String,
    pub text: String,
    /// Something to press the key for.
    pub act: bool,
    pub key: String,
    pub vk: u8,
    pub hold_ms: u32,
    /// Seconds in the text (`{left}`), counted here.
    until: Option<Instant>,
}

/// The longest hold of the key the server may ask for, ms.
const HOLD_MOST: u64 = 5_000;
/// After a press nothing is sent again for this long.
const AGAIN_AFTER: Duration = Duration::from_secs(1);

/// Someone at work on someone (`ems_treating`).
#[derive(Debug, Clone)]
struct Treating {
    item: String,
    title: String,
    /// This player does it; else it is done to them.
    mine: bool,
    /// The other one: the patient, or who treats.
    name: String,
    until: Instant,
    all: Duration,
}

#[derive(Default)]
struct State {
    hint: Option<Hint>,
    pressed: Option<Instant>,
    presses: u32,
    effects: Effects,
    bed: Option<(String, [f32; 3])>,
    treating: Option<Treating>,
    /// A hurt being gathered: cause, part, percent, since.
    pending: Option<(String, String, f32, Instant)>,
    last: Option<(String, String, Instant)>,
    outbox: VecDeque<(&'static str, Value)>,
    /// Lines for the corner of the screen.
    lines: VecDeque<String>,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);

fn state<T>(f: impl FnOnce(&mut State) -> T) -> T {
    let mut guard = STATE.lock().unwrap_or_else(|e| e.into_inner());
    f(guard.get_or_insert_with(State::default))
}

fn int(p: &Value, k: &str) -> i64 {
    p.get(k).and_then(Value::as_i64).unwrap_or(0)
}

/// `injury`, `hospital_bed`, `ems_treating` from the server.
pub fn incoming(op: &str, p: &Value, now: Instant) {
    state(|s| match op {
        "injury" => {
            let e = Effects {
                blood: p.get("blood").and_then(Value::as_i64).unwrap_or(100),
                bleeding: int(p, "bleeding").clamp(0, 3) as u8,
                limp: int(p, "limp").clamp(0, 2) as u8,
                arm: p.get("arm").and_then(Value::as_bool).unwrap_or(false),
                blur: int(p, "blur").clamp(0, 2) as u8,
                cardiac: p.get("cardiac").and_then(Value::as_bool).unwrap_or(false),
                title: p.get("title").and_then(Value::as_str).unwrap_or_default().chars().take(120).collect(),
            };
            if e.bleeding > s.effects.bleeding && e.bleeding >= 2 {
                s.lines.push_back(format!("Сильное кровотечение: {}", e.title));
            }
            if e.limp == 2 && s.effects.limp < 2 {
                s.lines.push_back("Перелом ноги: вы не можете бежать.".into());
            }
            s.effects = e;
        }
        "hospital_bed" => {
            let name = p.get("name").and_then(Value::as_str).map(str::to_string);
            let pos = p.get("pos").and_then(Value::as_array).map(|a| {
                let f = |i: usize| a.get(i).and_then(Value::as_f64).unwrap_or(0.0) as f32;
                [f(0), f(1), f(2)]
            });
            s.bed = name.zip(pos);
        }
        "ems_treating" => match p.get("item").and_then(Value::as_str) {
            Some(item) => {
                let title = p.get("title").and_then(Value::as_str).unwrap_or("Процедура").to_string();
                let secs = p.get("seconds").and_then(Value::as_u64).unwrap_or(0).min(120);
                let all = Duration::from_secs(secs);
                s.treating = Some(Treating {
                    item: item.chars().take(20).collect(),
                    title,
                    mine: p.get("mine").and_then(Value::as_bool).unwrap_or(false),
                    name: p.get("name").and_then(Value::as_str).unwrap_or_default().replace(['\r', '\n'], " ").chars().take(60).collect(),
                    until: now + all,
                    all,
                });
            }
            None => s.treating = None,
        },
        "aid_hint" => {
            s.hint = p.get("to").and_then(Value::as_str).map(|to| {
                let text_of = |k: &str, most: usize| -> String { p.get(k).and_then(Value::as_str).unwrap_or_default().replace(['\r', '\n'], " ").chars().take(most).collect() };
                let key = Some(text_of("key", 4).to_ascii_uppercase()).filter(|k| !k.is_empty()).unwrap_or_else(|| "Y".into());
                let vk = crate::places::vk_of(&key).unwrap_or(b'Y');
                let (name, text) = (text_of("name", 60), text_of("text", 240));
                Hint {
                    to: if to == "self" { String::new() } else { to.chars().take(64).collect() },
                    // «Вера Раненая: осмотреть»; a line that names the player already stays as it is.
                    text: if name.is_empty() || text.contains(&name) { text } else { format!("{name}: {}", lower_first(&text)) },
                    act: p.get("act").and_then(Value::as_bool).unwrap_or(false),
                    vk,
                    key,
                    hold_ms: p.get("hold_ms").and_then(Value::as_u64).unwrap_or(700).min(HOLD_MOST) as u32,
                    until: p.get("left_s").and_then(Value::as_u64).map(|n| now + Duration::from_secs(n.min(86_400))),
                }
            });
        }
        _ => {}
    });
}

fn lower_first(t: &str) -> String {
    let mut c = t.chars();
    c.next().map_or(String::new(), |f| f.to_lowercase().chain(c).collect())
}

/// «2 мин 05 с», «40 с».
fn clock(s: u64) -> String {
    if s >= 60 { format!("{} мин {:02} с", s / 60, s % 60) } else { format!("{s} с") }
}

/// The hint now, its seconds counted. While a medic (or this player) is at work: that, with how far
/// along it is.
pub fn hint(now: Instant) -> Option<Hint> {
    state(|s| {
        let mut h = s.hint.clone()?;
        let left = h.until.map_or(0, |u| u.saturating_duration_since(now).as_secs());
        h.text = h.text.replace("{left}", &clock(left));
        h.act &= s.pressed.is_none_or(|t| now >= t + AGAIN_AFTER);
        Some(h)
    })
}

/// The key: `aid_key` of settings.ini when it names one, else the server's; its code and its name on
/// the plate.
pub fn key_of(setting: &str, hint: Option<&Hint>) -> (u32, String) {
    match crate::config::key_code(setting) {
        0 => hint.map_or((u32::from(b'Y'), "Y".into()), |h| (u32::from(h.vk), h.key.clone())),
        code => (code, setting.trim().to_uppercase()),
    }
}

/// The work under way: what (and to whom, by whom), its seconds left, how far along (0 to 1), whether
/// it is this player's own (then the key stops it).
pub fn work(now: Instant) -> Option<(String, u64, f32, bool)> {
    state(|s| {
        let t = s.treating.as_ref().filter(|t| now < t.until)?;
        let left = t.until.duration_since(now);
        let line = if t.name.is_empty() { t.title.clone() } else { format!("{}: {}", t.title, t.name) };
        Some((line, left.as_secs() + 1, 1.0 - left.as_secs_f32() / t.all.as_secs_f32().max(0.1), t.mine))
    })
}

/// The key held over one's own work: it stops.
pub fn stop(now: Instant) {
    state(|s| {
        if !s.treating.as_ref().is_some_and(|t| t.mine && now < t.until) || s.pressed.is_some_and(|t| now < t + AGAIN_AFTER) {
            return;
        }
        s.presses += 1;
        s.pressed = Some(now);
        s.outbox.push_back(("ems_cancel", json!({ "rid": format!("{RID}{}", s.presses) })));
    });
}

/// The key held to its end: the server does the thing it told of.
pub fn press(now: Instant) {
    state(|s| {
        let Some(h) = s.hint.as_ref().filter(|h| h.act && s.pressed.is_none_or(|t| now >= t + AGAIN_AFTER)) else { return };
        let mut payload = if h.to.is_empty() { json!({}) } else { json!({ "uid": h.to }) };
        s.presses += 1;
        payload["rid"] = json!(format!("{RID}{}", s.presses));
        s.pressed = Some(now);
        s.outbox.push_back(("aid", payload));
    });
}

/// The `rid` of the key's orders: a refusal is said (`crate::rp::answered`), nothing waits for them.
pub const RID: &str = "chat-aid-";

/// The effects to show now (none off an RP server or with no character: the fiber asks
/// `crate::rp::is_rp()` itself).
pub fn effects() -> Effects {
    state(|s| s.effects.clone())
}

pub fn in_bed() -> Option<(String, [f32; 3])> {
    state(|s| s.bed.clone())
}

/// A line for the corner of the screen.
pub fn take_line() -> Option<String> {
    state(|s| s.lines.pop_front())
}

/// The mod itself has just set this player's health: raised at a share of it, healed.
static GIVEN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn health_given() {
    GIVEN.store(true, std::sync::atomic::Ordering::Relaxed);
}

/// The fiber: the health now, `last` the one seen before: how much a wound took of it. Not the
/// health the mod gave (a knocked-out player lies at full health, raised at a share of it: taken
/// for a blow, every raise put a new wound on the one just treated, seen in game 22.12).
pub fn lost(last: &mut Option<i32>, hp: i32, down: bool) -> Option<i32> {
    let given = GIVEN.swap(false, std::sync::atomic::Ordering::Relaxed);
    let was = last.replace(hp)?;
    (!given && !down && was > hp).then_some(was - hp)
}

/// The fiber: health lost, `pct` of the most, of this cause at this part.
pub fn hurt(cause: &str, part: &str, pct: f32, now: Instant) {
    if pct.is_nan() || pct <= 0.0 {
        return;
    }
    state(|s| {
        s.last = Some((cause.to_string(), part.to_string(), now));
        match &mut s.pending {
            // The same within the merge: one hurt, its percents summed; the worse cause kept.
            Some((c, p, n, since)) if now < *since + MERGE => {
                *n += pct;
                if rank(cause) > rank(c) {
                    *c = cause.to_string();
                    *p = part.to_string();
                }
            }
            _ => {
                flush(s);
                s.pending = Some((cause.to_string(), part.to_string(), pct, now));
            }
        }
    });
}

/// Which cause says more of a wound.
fn rank(cause: &str) -> u8 {
    match cause {
        "gun" => 6,
        "stab" => 5,
        "crash" => 4,
        "burn" => 3,
        "fall" => 2,
        "beat" => 1,
        _ => 0,
    }
}

fn flush(s: &mut State) {
    if let Some((cause, part, pct, _)) = s.pending.take() {
        if s.outbox.len() >= MOST_OUT {
            s.outbox.pop_front();
        }
        s.outbox.push_back(("hurt", json!({ "cause": cause, "part": part, "pct": (pct.min(100.0) * 10.0).round() / 10.0 })));
    }
}

/// The net thread: what to send.
pub fn take_outgoing(now: Instant) -> Option<(&'static str, Value)> {
    state(|s| {
        if s.pending.as_ref().is_some_and(|p| now >= p.3 + MERGE) {
            flush(s);
        }
        s.outbox.pop_front()
    })
}

/// `downed`'s payload: the cause of the last hurt, if lately.
pub fn downed_payload(now: Instant) -> Value {
    state(|s| {
        flush(s);
        match &s.last {
            Some((c, p, at)) if now < *at + CAUSE_KEPT => json!({ "cause": c, "part": p }),
            _ => json!({}),
        }
    })
}

/// The session is over.
pub fn reset() {
    state(|s| *s = State::default());
}

/// A bone the game says was hit last (RAGE's skeleton tags, as GTA V's) — its part.
pub fn part_of_bone(bone: u32) -> Option<&'static str> {
    Some(match bone {
        31086 | 39317 | 12844 | 65068 => "head",
        58271 | 51826 | 63931 | 36864 | 14201 | 52301 | 2108 | 20781 | 46078 | 16335 => "leg",
        45509 | 40269 | 61163 | 28252 | 18905 | 57005 | 64729 | 10706 => "arm",
        11816 | 23553 | 24816 | 24817 | 24818 | 57597 => "torso",
        _ => return None,
    })
}

/// The cause of a hurt by what the game says of the moment.
pub fn cause_of(on_fire: bool, in_car: bool, by_car: bool, falling: bool, by_ped: bool, pct: f32) -> &'static str {
    if on_fire {
        "burn"
    } else if in_car || by_car {
        "crash"
    } else if by_ped {
        // A shot takes a lot at once; a fist or a kick a little.
        if pct >= 10.0 { "gun" } else { "beat" }
    } else if falling {
        "fall"
    } else {
        "other"
    }
}

/// `[rp]` keys for F10 beyond the server's part (`status.ini`).
pub fn rp_keys(now: Instant) -> String {
    state(|s| {
        let mut t = String::new();
        // The one key, for F10: what it does now.
        if let Some(h) = &s.hint {
            let left = h.until.map_or(0, |u| u.saturating_duration_since(now).as_secs());
            t.push_str(&format!("aid_to={}\naid_text={}\naid_act={}\naid_key={}\n", h.to, h.text.replace("{left}", &clock(left)), u8::from(h.act), h.key));
        }
        // Someone at work, for the build's window: the lines are there only while it lasts.
        if let Some(w) = &s.treating
            && now < w.until
        {
            t.push_str(&format!(
                "ems_treating={}\nems_treating_s={}\nems_treating_all_s={}\nems_treating_item={}\nems_treating_mine={}\nems_treating_name={}\n",
                w.title,
                w.until.duration_since(now).as_secs(),
                w.all.as_secs(),
                w.item,
                u8::from(w.mine),
                w.name
            ));
        }
        t
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_key_does_what_the_server_said_and_the_lying_see_the_time() {
        let _one = crate::rp::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        reset();
        let t = Instant::now();
        press(t);
        assert!(take_outgoing(t).is_none(), "nothing told of: nothing sent");
        incoming("aid_hint", &json!({ "to": "p_1", "name": "Вера Раненая", "text": "Осмотреть", "act": true, "key": "h", "hold_ms": 700, "left_s": null }), t);
        let h = hint(t).unwrap();
        assert_eq!((h.text.as_str(), h.vk, h.hold_ms, h.act), ("Вера Раненая: осмотреть", b'H', 700, true));
        assert_eq!(key_of("", Some(&h)), (u32::from(b'H'), "H".into()));
        assert_eq!(key_of("", None), (u32::from(b'Y'), "Y".into()));
        assert_eq!(key_of("o", Some(&h)), (u32::from(b'O'), "O".into()));
        assert!(rp_keys(t).contains("aid_text=Вера Раненая: осмотреть\naid_act=1\naid_key=H"));
        press(t);
        press(t);
        assert_eq!(take_outgoing(t), Some(("aid", json!({ "uid": "p_1", "rid": "chat-aid-1" }))));
        assert!(take_outgoing(t).is_none(), "once a second");
        assert!(!hint(t).unwrap().act && hint(t + AGAIN_AFTER).unwrap().act);
        // Only told: the key does nothing.
        incoming("aid_hint", &json!({ "to": "p_1", "name": "Вера Раненая", "text": "Вера Раненая лежит в 9 м от вас", "act": false }), t);
        assert_eq!(hint(t).unwrap().text, "Вера Раненая лежит в 9 м от вас");
        press(t + AGAIN_AFTER);
        assert!(take_outgoing(t + AGAIN_AFTER).is_none());
        // Lying: the seconds count here.
        incoming("aid_hint", &json!({ "to": "self", "text": "Ушиб. Больница по кнопке: {left}.", "act": false, "left_s": 95 }), t);
        assert_eq!(hint(t).unwrap().text, "Ушиб. Больница по кнопке: 1 мин 35 с.");
        assert_eq!(hint(t + Duration::from_secs(60)).unwrap().text, "Ушиб. Больница по кнопке: 35 с.");
        incoming("aid_hint", &json!({ "to": null }), t);
        assert!(hint(t).is_none());
        reset();
    }

    #[test]
    fn being_raised_at_a_share_of_the_health_is_no_wound() {
        let _one = crate::rp::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let mut last = None;
        assert_eq!(lost(&mut last, 150, false), None);
        assert_eq!(lost(&mut last, 0, false), Some(150), "a blow");
        // Lying: raised in place at full health, unhurt.
        assert_eq!(lost(&mut last, 150, true), None);
        // The order of the game: awake already, then given 60 % of the health.
        assert_eq!(lost(&mut last, 150, false), None);
        health_given();
        assert_eq!(lost(&mut last, 90, false), None, "the mod's own 90, no wound of 40 %");
        assert_eq!(lost(&mut last, 60, false), Some(30), "the next blow is one again");
    }

    #[test]
    fn hurts_merge_and_the_knockout_knows_its_cause() {
        // `crate::rp::reset` resets this module too: not while another test of `rp` runs.
        let _one = crate::rp::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        reset();
        let t = Instant::now();
        hurt("beat", "torso", 4.0, t);
        hurt("gun", "leg", 30.0, t + Duration::from_millis(100));
        assert!(take_outgoing(t + Duration::from_millis(150)).is_none());
        let (op, p) = take_outgoing(t + Duration::from_millis(400)).unwrap();
        assert_eq!((op, p["cause"].clone(), p["part"].clone(), p["pct"].clone()), ("hurt", json!("gun"), json!("leg"), json!(34.0)));
        assert_eq!(downed_payload(t + Duration::from_secs(1))["cause"], "gun");
        assert_eq!(downed_payload(t + Duration::from_secs(30)), json!({}));
        incoming("injury", &json!({ "blood": 70, "bleeding": 3, "limp": 2, "arm": false, "blur": 1, "title": "Огнестрел" }), t);
        let e = effects();
        assert_eq!((e.limp, e.blur, e.bleeding), (2, 1, 3));
        assert!(take_line().unwrap().starts_with("Сильное кровотечение"));
        incoming("ems_treating", &json!({ "item": "bandage", "title": "Бинт", "seconds": 4 }), t);
        assert!(rp_keys(t).contains("ems_treating=Бинт\nems_treating_s=4"));
        assert!(work(t).is_some_and(|w| w.0 == "Бинт" && w.1 == 5 && w.2 < 0.01 && !w.3));
        stop(t);
        assert!(take_outgoing(t + Duration::from_secs(1)).is_none(), "another's work is not stopped by the key");
        incoming("ems_treating", &json!({ "item": "bandage", "title": "Бинт", "seconds": 4, "mine": true, "name": "Вера Раненая" }), t);
        assert!(rp_keys(t).contains("ems_treating_all_s=4\nems_treating_item=bandage\nems_treating_mine=1\nems_treating_name=Вера Раненая\n"));
        assert_eq!(work(t).unwrap().0, "Бинт: Вера Раненая");
        stop(t);
        assert_eq!(take_outgoing(t).map(|o| o.0), Some("ems_cancel"));
        incoming("ems_treating", &json!({ "item": null }), t);
        assert!(!rp_keys(t).contains("ems_treating"));
        incoming("hospital_bed", &json!({ "name": "Больница", "pos": [1, 2, 3] }), t);
        assert_eq!(in_bed().unwrap().1, [1.0, 2.0, 3.0]);
        incoming("hospital_bed", &json!({ "name": null }), t);
        assert!(in_bed().is_none());
        assert_eq!(part_of_bone(31086), Some("head"));
        assert_eq!(cause_of(false, false, false, true, false, 20.0), "fall");
        assert_eq!(cause_of(false, false, false, false, true, 20.0), "gun");
        let (op, p) = crate::rppanel::request("rp_ems_call_priority", &[("id".into(), "m3".into()), ("priority".into(), "1".into())]).unwrap();
        assert_eq!((op, p), ("ems_call_priority", json!({ "id": "m3", "priority": 1 })));
        let (_, p) = crate::rppanel::request("rp_ems_carry", &[("uid".into(), "7".into()), ("on".into(), "0".into())]).unwrap();
        assert_eq!(p, json!({ "uid": "7", "on": false }));
        reset();
    }
}
