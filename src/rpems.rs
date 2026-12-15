//! LinkoArts: EMS deeper on the RP server (server `ems.rs`, «РП-EMS-глубже-договор-15.12.md»): the
//! injuries the server keeps, shown here, and the hurts this player takes, told to it.
//!
//! * In: `injury {blood, bleeding, limp, arm, blur, cardiac, title, wounds, bed}` — what the game
//!   fiber shows ([`effects`]: a limp, a shaking aim, a blurred view); `hospital_bed {name, pos}`;
//!   `ems_treating {item, title, seconds}` — a medic at work on this player or by it.
//! * Out: `hurt {cause, part, pct}` when health is lost ([`hurt`], several hits within
//!   [`MERGE`] one message), and the cause of the last hurt with `downed` ([`downed_payload`]).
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
pub const THROUGH: [&str; 19] = [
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

#[derive(Default)]
struct State {
    effects: Effects,
    bed: Option<(String, [f32; 3])>,
    /// A medic's work: what, until when.
    treating: Option<(String, Instant)>,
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
            Some(_) => {
                let title = p.get("title").and_then(Value::as_str).unwrap_or("Процедура").to_string();
                let secs = p.get("seconds").and_then(Value::as_u64).unwrap_or(0).min(120);
                s.lines.push_back(format!("EMS: {title} — {secs} с"));
                s.treating = Some((title, now + Duration::from_secs(secs)));
            }
            None => s.treating = None,
        },
        _ => {}
    });
}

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
        if let Some((title, until)) = &s.treating
            && now < *until
        {
            t.push_str(&format!("ems_treating={title}\nems_treating_s={}\n", until.duration_since(now).as_secs()));
        }
        t
    })
}

#[cfg(test)]
mod tests {
    use super::*;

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
