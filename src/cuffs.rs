//! LinkoArts: handcuffs by hand on an RP server (22.12, the owner: «снятие наручников должно быть
//! вплотную»; the server's `police/cuffs.rs`): whom the prompt names, the key held, the work under way.
//!
//! * `cuff_right {on, start_m, break_m, on_s, off_s}`: whether this player handles cuffs now (the police
//!   on duty, a ranger in a park). Without it — a civilian, a medic, off duty, an older server — no prompt.
//! * The key (`cuff_key`, H) held close to a player in front: `cuff {rid, uid}` or `uncuff {rid, uid}`;
//!   let go sooner: `cuff_stop {}`. How long it takes, how far apart and by whom are the server's.
//! * `cuffing {on, uid, by, by_name, name, seconds}`: the work begun, on both screens;
//!   `cuffing_stopped {…}`, `cuffed` or the answer ends it.
//! * `char_tags`' `cuffed: true`: whose hands are behind their back (the fiber cuffs their doubles).
//! * `[rp]`: `cuff_right`, `cuffing` (`on`, `off`, empty), `cuffing_name`, `cuffing_by`, `cuffing_pct`.
//!
//! The fiber draws, probes for walls and turns the officer (`game::cuffs_act`); no game calls here.

use std::collections::HashSet;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

/// The answer's `rid` begins with this.
pub const RID: &str = "cuffs-";
/// Someone higher or lower by more than this is on another floor or step, metres.
const HEIGHT: f32 = 1.0;
/// The officer looks at them within this angle, radians (60°; the server allows 75°).
const FACING: f32 = 1.05;
/// No answer for this long: the key works again.
const ANSWER_MOST: Duration = Duration::from_secs(10);

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Right {
    pub start_m: f32,
    pub break_m: f32,
}

/// Cuffs being put on (`on`) or taken off.
#[derive(Clone, Debug, PartialEq)]
pub struct Work {
    pub on: bool,
    pub uid: String,
    pub by: String,
    pub by_name: String,
    pub name: String,
    pub took: Duration,
    pub since: Instant,
}

impl Work {
    pub fn progress(&self, now: Instant) -> f32 {
        if self.took.is_zero() { 1.0 } else { (now.duration_since(self.since).as_secs_f32() / self.took.as_secs_f32()).min(1.0) }
    }
}

#[derive(Default)]
struct State {
    right: Option<Right>,
    held: HashSet<String>,
    work: Option<Work>,
    /// The key asked for this (its `rid`), when; and it must be let go before the next.
    asked: Option<(String, Instant)>,
    let_go: bool,
    seq: u64,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);

fn state<R>(f: impl FnOnce(&mut State) -> R) -> R {
    let mut guard = STATE.lock().unwrap_or_else(|e| e.into_inner());
    f(guard.get_or_insert_with(State::default))
}

pub fn reset() {
    state(|s| *s = State::default());
}

fn text_of(v: &Value, k: &str) -> String {
    v.get(k).and_then(Value::as_str).unwrap_or_default().chars().filter(|c| !c.is_control()).take(60).collect()
}

/// `cuff_right`.
pub fn right(payload: &Value) {
    let on = payload.get("on").and_then(Value::as_bool) == Some(true);
    let num = |k: &str, or: f32| payload.get(k).and_then(Value::as_f64).map(|v| v as f32).filter(|v| v.is_finite()).unwrap_or(or).clamp(0.3, 10.0);
    let r = Right { start_m: num("start_m", 1.3), break_m: num("break_m", 1.8) };
    state(|s| s.right = on.then_some(r));
}

pub fn my_right() -> Option<Right> {
    state(|s| s.right)
}

/// `char_tags`: who is cuffed.
pub fn tags(payload: &Value) {
    let held = payload
        .get("tags")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|t| t.get("cuffed").and_then(Value::as_bool) == Some(true))
        .map(|t| text_of(t, "uid"))
        .filter(|u| !u.is_empty())
        .collect();
    state(|s| s.held = held);
}

pub fn is_held(uid: &str) -> bool {
    state(|s| s.held.contains(uid))
}

/// `cuffing`.
pub fn cuffing(payload: &Value, now: Instant) {
    let w = Work {
        on: payload.get("on").and_then(Value::as_bool) == Some(true),
        uid: text_of(payload, "uid"),
        by: text_of(payload, "by"),
        by_name: text_of(payload, "by_name"),
        name: text_of(payload, "name"),
        took: Duration::from_secs(payload.get("seconds").and_then(Value::as_u64).unwrap_or(3).min(60)),
        since: now,
    };
    state(|s| s.work = Some(w));
}

/// `cuffing_stopped`, `cuffed`: over, done or not.
pub fn over() {
    state(|s| s.work = None);
}

/// The answer to the key's own order, or to a command's (`/uncuff`, the tablet's button).
/// `Some(text)`: a refusal to say.
pub fn answered(payload: &Value, error: Option<&str>) -> Option<String> {
    let (rid, op) = (text_of(payload, "rid"), text_of(payload, "op"));
    if matches!(op.as_str(), "cuff" | "uncuff" | "case_release") {
        state(|s| {
            if s.asked.as_ref().is_some_and(|a| a.0 == rid) {
                s.asked = None;
            }
            // «Вы уже заняты»: the one under way goes on.
            if error != Some("busy") {
                s.work = None;
            }
        });
    }
    // The key let go is one's own doing: nothing to say.
    let code = error.filter(|c| *c != "released" && rid.starts_with(RID))?;
    let text: String = payload.get("message").and_then(Value::as_str).unwrap_or(code).to_string();
    Some(text)
}

/// The work under way, and whether this player does it.
pub fn work(now: Instant) -> Option<Work> {
    state(|s| {
        // Its end never came (the connection's): not for ever.
        if s.work.as_ref().is_some_and(|w| now.duration_since(w.since) > w.took + ANSWER_MOST) {
            s.work = None;
        }
        s.work.clone()
    })
}

/// A player near, as the fiber sees their double.
#[derive(Clone, Debug)]
pub struct Near {
    pub uid: String,
    pub at: [f32; 3],
    pub on_foot: bool,
}

/// Whom the prompt is for: on foot, within `reach`, on one's own floor, in front of one at `me`
/// turned `h` (radians, 0 north, growing to the west); the nearest. The wall is the fiber's to probe.
pub fn pick<'a>(me: [f32; 3], h: f32, reach: f32, near: &'a [Near]) -> Option<&'a Near> {
    let far = |n: &Near| (n.at[0] - me[0]).hypot(n.at[1] - me[1]);
    near.iter()
        .filter(|n| {
            let d = far(n);
            let ahead = (-h.sin() * (n.at[0] - me[0]) + h.cos() * (n.at[1] - me[1])) / d.max(0.01);
            n.on_foot && d <= reach && (n.at[2] - me[2]).abs() <= HEIGHT && (d < 0.4 || ahead >= FACING.cos())
        })
        .min_by(|a, b| far(a).total_cmp(&far(b)))
}

/// The key this pass, over `target` (none: nobody the prompt is for): what goes to the server.
pub fn key(down: bool, target: Option<&str>, now: Instant) -> Option<(&'static str, Value)> {
    state(|s| {
        if s.asked.as_ref().is_some_and(|a| now.duration_since(a.1) > ANSWER_MOST) {
            s.asked = None;
        }
        if !down {
            s.let_go = false;
            return s.asked.take().map(|_| ("cuff_stop", json!({})));
        }
        let uid = target.filter(|_| s.right.is_some() && !s.let_go && s.asked.is_none())?;
        s.let_go = true;
        s.seq += 1;
        let rid = format!("{RID}{}", s.seq);
        s.asked = Some((rid.clone(), now));
        Some((if s.held.contains(uid) { "uncuff" } else { "cuff" }, json!({ "rid": rid, "uid": uid })))
    })
}

/// `/uncuff Пётр Иванов причина`: whom of `near` (uid, name; the nearest first) the words name, and the
/// reason after it. Nobody named: the nearest, and all of it is the reason.
pub fn who_and_why(line: &str, near: &[(String, String, f32)]) -> (Option<String>, String) {
    let line = line.trim();
    let low = line.to_lowercase();
    for (uid, name, _) in near {
        let n = name.to_lowercase();
        if !n.is_empty()
            && let Some(rest) = low.strip_prefix(&n)
            && rest.chars().next().is_none_or(char::is_whitespace)
        {
            let why: String = line.chars().skip(n.chars().count()).collect();
            return (Some(uid.clone()), why.trim().to_string());
        }
    }
    let (word, rest) = line.split_once(char::is_whitespace).unwrap_or((line, ""));
    let word = word.to_lowercase();
    // A part of a name, or a whole word of it: at least three letters, so that «по ошибке» is a reason.
    if word.chars().count() >= 3
        && let Some((uid, _, _)) = near.iter().find(|(_, n, _)| n.to_lowercase().split_whitespace().any(|w| w.starts_with(&word)))
    {
        return (Some(uid.clone()), rest.trim().to_string());
    }
    (near.first().map(|n| n.0.clone()), line.to_string())
}

/// `[rp]`'s keys.
pub fn status_keys() -> Vec<(&'static str, String)> {
    let now = Instant::now();
    let w = work(now);
    let get = |f: fn(&Work) -> String| w.as_ref().map(f).unwrap_or_default();
    vec![
        ("cuff_right", u8::from(my_right().is_some()).to_string()),
        ("cuffing", get(|w| if w.on { "on".into() } else { "off".into() })),
        ("cuffing_name", get(|w| w.name.clone())),
        ("cuffing_by", get(|w| w.by_name.clone())),
        ("cuffing_pct", w.as_ref().map(|w| ((w.progress(now) * 100.0) as u32).to_string()).unwrap_or_default()),
    ]
}

/// The tests share this module's state.
#[cfg(test)]
pub(crate) static TESTS: Mutex<()> = Mutex::new(());

/// The key's words over a player in reach; one with the hands up (`crate::emotes`, `surrender`) is said to
/// give up. That is a sign for the officer alone: the wanted level, the stars and the term are as they were.
pub fn prompt(held: bool, name: &str, gives_up: bool) -> String {
    match (held, gives_up) {
        (true, _) => format!("Снять наручники: {name}"),
        (false, true) => format!("Надеть наручники: {name} (сдаётся)"),
        (false, false) => format!("Надеть наручники: {name}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(uid: &str, x: f32, y: f32) -> Near {
        Near { uid: uid.into(), at: [x, y, 5.0], on_foot: true }
    }

    #[test]
    fn who_has_the_hands_up_is_said_to_give_up_until_the_cuffs_are_on() {
        assert_eq!(prompt(false, "Ольга", true), "Надеть наручники: Ольга (сдаётся)");
        assert_eq!(prompt(false, "Ольга", false), "Надеть наручники: Ольга");
        assert_eq!(prompt(true, "Ольга", true), "Снять наручники: Ольга");
    }

    #[test]
    fn the_prompt_is_for_the_nearest_in_front_close_by_on_foot_and_on_ones_floor() {
        let me = [0.0, 0.0, 5.0];
        let who = |h: f32, near: &[Near]| pick(me, h, 1.3, near).map(|n| n.uid.clone());
        // North is ahead at 0; west at a quarter turn.
        assert_eq!(who(0.0, &[at("far", 0.0, 1.25), at("a", 0.0, 1.0)]).as_deref(), Some("a"));
        assert_eq!(who(std::f32::consts::FRAC_PI_2, &[at("w", -1.0, 0.0)]).as_deref(), Some("w"));
        assert_eq!(who(std::f32::consts::PI, &[at("a", 0.0, 1.0)]), None, "behind one's back");
        assert_eq!(who(0.0, &[at("a", 0.0, 1.4)]), None, "1.4 m");
        let mut up = at("a", 0.0, 1.0);
        up.at[2] = 8.0;
        let mut car = at("b", 0.0, 1.0);
        car.on_foot = false;
        assert_eq!(who(0.0, &[up, car]), None);
    }

    #[test]
    fn the_key_held_asks_once_let_go_it_stops_and_without_the_right_it_does_nothing() {
        let _one = TESTS.lock().unwrap_or_else(|e| e.into_inner());
        reset();
        let now = Instant::now();
        assert_eq!(key(true, Some("u3"), now), None, "no right");
        key(false, None, now);
        right(&json!({ "on": true, "start_m": 1.3, "break_m": 1.8 }));
        let (op, p) = key(true, Some("u3"), now).unwrap();
        assert_eq!((op, p["uid"].as_str()), ("cuff", Some("u3")));
        assert_eq!(key(true, Some("u3"), now), None, "held: asked once");
        cuffing(&json!({ "on": true, "uid": "u3", "by": "me", "name": "Пётр", "seconds": 2 }), now);
        assert!((work(now + Duration::from_secs(1)).unwrap().progress(now + Duration::from_secs(1)) - 0.5).abs() < 0.01);
        assert_eq!(key(false, Some("u3"), now).unwrap().0, "cuff_stop");
        assert_eq!(key(false, Some("u3"), now), None);
        // Done while the key is still down: not again till it is let go; then it takes them off.
        let (_, p) = key(true, Some("u3"), now).unwrap();
        assert_eq!(answered(&json!({ "op": "cuff", "rid": p["rid"] }), None), None);
        assert!(work(now).is_none());
        tags(&json!({ "tags": [{ "uid": "u3", "name": "Пётр", "cuffed": true }, { "uid": "u4", "name": "Анна" }] }));
        assert!(is_held("u3") && !is_held("u4"));
        assert_eq!(key(true, Some("u3"), now), None);
        assert_eq!(key(false, Some("u3"), now), None, "nothing to stop");
        let (op, p) = key(true, Some("u3"), now).unwrap();
        assert_eq!(op, "uncuff");
        // Refused: said, but for one's own letting go; a command's refusal is the command's to say.
        let no = |rid: &Value, m: &str| json!({ "op": "uncuff", "rid": rid, "message": m });
        assert_eq!(answered(&no(&p["rid"], "Укажите причину"), Some("need_reason")).as_deref(), Some("Укажите причину"));
        assert_eq!(answered(&no(&p["rid"], "x"), Some("released")), None);
        assert_eq!(answered(&no(&json!("chat4"), "x"), Some("need_reason")), None);
        // The right gone with the duty.
        key(false, None, now);
        right(&json!({ "on": false }));
        assert_eq!(key(true, Some("u3"), now), None);
        reset();
    }

    #[test]
    fn a_command_names_whom_and_why() {
        let near = vec![("u2".to_string(), "Анна Ли".to_string(), 1.0), ("u3".to_string(), "Пётр Иванов".to_string(), 2.0)];
        let ask = |l: &str| who_and_why(l, &near);
        assert_eq!(ask("Пётр Иванов ошиблись человеком"), (Some("u3".into()), "ошиблись человеком".into()));
        assert_eq!(ask("иванов алиби"), (Some("u3".into()), "алиби".into()));
        assert_eq!(ask("пёт"), (Some("u3".into()), String::new()));
        assert_eq!(ask("по ошибке"), (Some("u2".into()), "по ошибке".into()));
        assert_eq!(ask(""), (Some("u2".into()), String::new()));
        assert_eq!(who_and_why("алиби", &[]), (None, "алиби".into()));
    }
}
