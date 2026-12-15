//! LinkoArts: the account's saved looks, «Мои облики» in Home (server-core 218df52 `lookbook.rs`;
//! the plan `облики-Modmee-в-Home-план-15.12.md`, «Договор»).
//!
//! * The server's `looks {list: [{id, name, lead, current}], limit, plus, full}` (after the sign-in
//!   and each change) goes to `status.ini`: `[account] looks_most`, `look_answer`, and one `[look]`
//!   section a look (`id`, `name`, `lead`, `worn`).
//! * F10's `command=look_use`, `look=<id>` → `look_use {rid, id}`; its `ok` carries the look:
//!   `character` (the mod's own, what the others see) and `modmee` (Modmee's file as text). The look
//!   is put on through Modmee's look entry when the build has it (`MODMEE_LOOK_API`, LinkoArts'
//!   modmee_core.dll: the same path as Enter in «Сохранённые персонажи»), else the mod's own way
//!   (the character, as at the sign-in). `look_answer=<id>:going|ok|error:<code>`.
//! * A character saved on the server (`character_save`) carries Modmee's text of the look worn, its
//!   name (the file's `# name`) and the lead, when Modmee's entry gives it within [`CURRENT_WAIT`].
//!
//! No natives here: the wire format, the checks, Modmee's table, and the state the fiber and the net
//! thread share (`game.rs` asks Modmee).

use std::collections::VecDeque;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::lead::Lead;

/// Modmee's person hash of each lead (its files' `character_<hash>_<n>.txt`).
pub const LUCIA: u32 = 0xD058_819F;
pub const JASON: u32 = 0x072B_3FF4;

pub fn who(lead: Lead) -> u32 {
    match lead {
        Lead::Jason => JASON,
        Lead::Lucia => LUCIA,
    }
}

/// How long a look put on through Modmee is waited for (its own limit is 30 s).
pub const WEAR_WAIT: Duration = Duration::from_secs(35);
/// How long a save waits for Modmee's text of the look worn.
pub const CURRENT_WAIT: Duration = Duration::from_secs(5);
/// How long the server's answer to `look_use` is waited for.
pub const ANSWER_WAIT: Duration = Duration::from_secs(15);
/// The longest Modmee text the server keeps (server-core's `MODMEE_MAX`).
pub const MODMEE_MAX: usize = 64 * 1024;

#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub id: i64,
    pub name: String,
    pub lead: String,
    pub worn: bool,
}

/// What the game's fiber is to do with Modmee.
#[derive(Debug, Clone, PartialEq)]
pub enum Ask {
    /// Put this text on the lead.
    Wear { who: u32, text: String },
    /// Read the look worn by the lead.
    Current { who: u32 },
}

/// A look put on: through Modmee, or the character the mod puts on itself.
#[derive(Debug, Clone, PartialEq)]
pub enum Put {
    Modmee,
    Character(Value),
}

#[derive(Default)]
struct State {
    list: Vec<Entry>,
    limit: Option<usize>,
    answer: String,
    /// `look_use` sent: F10's order id, the rid, since when.
    waiting: Option<(String, String, Instant)>,
    /// The look the server gave, being put on through Modmee: F10's order id, the character (the
    /// mod's way, if Modmee cannot), since when.
    wearing: Option<(String, Value, Instant)>,
    outbox: VecDeque<(&'static str, Value)>,
    asks: VecDeque<Ask>,
    /// Modmee's look entry seen by the fiber.
    api: bool,
    /// A `character_save` waiting for Modmee's text: F10's order id, the payload, since when.
    save: Option<(String, Value, Instant)>,
    /// The text Modmee gave of the look worn (`None` in it: none).
    current: Option<Option<String>>,
    next_rid: u64,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);

fn state<T>(f: impl FnOnce(&mut State) -> T) -> T {
    let mut guard = STATE.lock().unwrap_or_else(|e| e.into_inner());
    f(guard.get_or_insert_with(State::default))
}

/// A new server, or signed out: nothing of the last one's list.
pub fn reset() {
    state(|s| {
        let api = s.api;
        *s = State { api, ..State::default() };
    });
}

/// The server's `looks`.
pub fn listed(payload: &Value) {
    let list: Vec<Entry> = payload
        .get("list")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|l| {
                    let id = l.get("id")?.as_i64()?;
                    let text = |k: &str| l.get(k).and_then(Value::as_str).unwrap_or_default().to_string();
                    Some(Entry { id, name: text("name"), lead: text("lead").to_lowercase(), worn: l.get("current").and_then(Value::as_bool) == Some(true) })
                })
                .collect()
        })
        .unwrap_or_default();
    let limit = payload.get("limit").and_then(Value::as_u64).map(|n| n as usize);
    state(|s| {
        s.list = list;
        s.limit = limit.or(s.limit);
    });
}

/// `[account]`'s keys: none until the server keeps a list.
pub fn status_keys() -> Vec<(&'static str, String)> {
    state(|s| match s.limit {
        Some(most) => vec![("looks_most", most.to_string()), ("look_answer", s.answer.clone())],
        None => Vec::new(),
    })
}

/// One `[look]` section a look, in the server's order.
pub fn status_sections() -> String {
    let one = |v: &str| v.chars().map(|c| if c == '\r' || c == '\n' { ' ' } else { c }).collect::<String>();
    state(|s| {
        if s.limit.is_none() {
            return String::new();
        }
        s.list
            .iter()
            .map(|l| format!("[look]\nid={}\nname={}\nlead={}\nworn={}\n", l.id, one(&l.name), one(&l.lead), u8::from(l.worn)))
            .collect()
    })
}

/// F10's `look_use`: refused at once (`unknown_look`, `busy`), else sent.
pub fn order(id: &str, look: i64, now: Instant) -> Result<(), String> {
    state(|s| {
        if s.limit.is_none() || !s.list.iter().any(|l| l.id == look) {
            return Err("unknown_look".to_string());
        }
        if s.waiting.is_some() || s.wearing.is_some() {
            return Err("busy".to_string());
        }
        s.next_rid += 1;
        let rid = format!("look{}", s.next_rid);
        s.outbox.push_back(("look_use", json!({ "rid": rid, "id": look })));
        s.waiting = Some((id.to_string(), rid, now));
        s.answer = format!("{id}:going");
        Ok(())
    })
}

pub fn take_outgoing() -> Option<(&'static str, Value)> {
    state(|s| s.outbox.pop_front())
}

/// An `ok` or an `error` (`error`: its code): whether it was `look_use`'s, and when it was the
/// look given, how it is to be put on (the character: the net thread puts it on itself).
pub fn answered(payload: &Value, error: Option<&str>, lead_now: Option<Lead>, now: Instant) -> Option<Option<Put>> {
    let rid = payload.get("rid").and_then(Value::as_str)?;
    state(|s| {
        let (id, _, _) = s.waiting.clone().filter(|(_, r, _)| r == rid)?;
        s.waiting = None;
        if let Some(code) = error {
            s.answer = format!("{id}:error:{code}");
            return Some(None);
        }
        let character = payload.get("character").cloned().unwrap_or(Value::Null);
        let text = payload.get("modmee").and_then(Value::as_str).filter(|t| !t.trim().is_empty());
        let lead = payload.get("lead").and_then(Value::as_str).and_then(Lead::parse).or(lead_now);
        match (text, lead, s.api) {
            (Some(text), Some(lead), true) => {
                s.asks.push_back(Ask::Wear { who: who(lead), text: text.to_string() });
                s.wearing = Some((id, character, now));
                Some(Some(Put::Modmee))
            }
            _ => {
                s.answer = format!("{id}:ok");
                Some(Some(Put::Character(character)))
            }
        }
    })
}

/// The server never answered `look_use`: given up.
pub fn expire(now: Instant) {
    state(|s| {
        if let Some((id, _, at)) = &s.waiting
            && now >= *at + ANSWER_WAIT
        {
            s.answer = format!("{id}:error:no_answer");
            s.waiting = None;
        }
    });
}

/// The fiber: Modmee's look entry is there (or not).
pub fn api_seen(on: bool) {
    state(|s| s.api = on);
}

pub fn take_ask() -> Option<Ask> {
    state(|s| s.asks.pop_front())
}

/// The fiber: Modmee put the look on (`Ok`) or could not (its code): then the character is put on
/// the mod's way (returned) and F10 told why.
pub fn worn(result: Result<(), i32>) -> Option<Value> {
    state(|s| {
        let (id, character, _) = s.wearing.take()?;
        match result {
            Ok(()) => {
                s.answer = format!("{id}:ok");
                None
            }
            Err(code) => {
                s.answer = format!("{id}:error:{}", modmee_code(code));
                Some(character)
            }
        }
    })
}

/// Modmee's answer, as F10 is told it.
pub fn modmee_code(code: i32) -> &'static str {
    match code {
        -3 => "busy",
        -4 => "other_lead",
        -5 => "no_preset",
        -1 | -2 => "bad_look",
        _ => "modmee_failed",
    }
}

/// A save of the character: wait for Modmee's text of the look worn when its entry is there.
/// `false`: no entry, send it now as it is.
pub fn hold_save(id: &str, payload: Value, lead: Option<Lead>, now: Instant) -> bool {
    state(|s| {
        let Some(lead) = lead.filter(|_| s.api) else { return false };
        s.asks.push_back(Ask::Current { who: who(lead) });
        s.current = None;
        s.save = Some((id.to_string(), payload, now));
        true
    })
}

/// The fiber: Modmee's text of the look worn (`None`: it could not give it).
pub fn current(text: Option<String>) {
    state(|s| s.current = Some(text));
}

/// The save to send now (its id and payload, with Modmee's text, name and lead when there are), once
/// the text came or [`CURRENT_WAIT`] is over.
pub fn take_save(lead: Option<Lead>, now: Instant) -> Option<(String, Value)> {
    state(|s| {
        let (_, _, at) = s.save.as_ref()?;
        if s.current.is_none() && now < *at + CURRENT_WAIT {
            return None;
        }
        let (id, mut payload, _) = s.save.take()?;
        if let Some(text) = s.current.take().flatten().filter(|t| !t.trim().is_empty() && t.len() <= MODMEE_MAX) {
            if let Some(name) = name_of(&text) {
                payload["name"] = json!(name);
            }
            payload["modmee"] = json!(text);
        }
        if let Some(lead) = lead {
            payload["lead"] = json!(lead.word());
        }
        Some((id, payload))
    })
}

/// A Modmee file's name: its first line `# name`.
pub fn name_of(text: &str) -> Option<String> {
    let first = text.lines().next()?.trim();
    let name: String = first.strip_prefix('#')?.trim().chars().filter(|c| !c.is_control()).take(32).collect();
    (!name.is_empty()).then_some(name)
}

// ---- Modmee's look entry (LinkoArts' modmee_core.dll, `MODMEE_LOOK_API`) ----------------------

/// "LOOKAPI1".
pub const MAGIC: u64 = 0x3149_5041_4B4F_4F4C;
pub const VERSION: u32 = 1;

pub type WearText = unsafe extern "C" fn(who: u32, text: *const u8, len: u32) -> i32;
pub type CurrentText = unsafe extern "C" fn(who: u32) -> i32;
pub type Poll = unsafe extern "C" fn(ticket: i32, out: *mut u8, cap: u32, len: *mut u32) -> i32;

/// Modmee's table, as it lies in memory.
#[repr(C)]
pub struct Table {
    pub magic: u64,
    pub version: u32,
    pub size: u32,
    pub wear_text: Option<WearText>,
    pub current_text: Option<CurrentText>,
    pub poll: Option<Poll>,
}

/// `MODMEE_LOOK_API`'s address (hex, with or without `0x`).
pub fn address(value: &str) -> Option<usize> {
    let v = value.trim();
    let v = v.strip_prefix("0x").or_else(|| v.strip_prefix("0X")).unwrap_or(v);
    usize::from_str_radix(v, 16).ok().filter(|a| *a >= 0x1_0000)
}

/// The table at `address` when it is Modmee's (its magic, version 1, its size, its three entries).
///
/// # Safety
/// `address` must point to readable memory of at least `size_of::<Table>()` bytes.
pub unsafe fn table_at(address: usize) -> Option<(WearText, CurrentText, Poll)> {
    let t = unsafe { &*(address as *const Table) };
    if t.magic != MAGIC || t.version != VERSION || (t.size as usize) < std::mem::size_of::<Table>() {
        return None;
    }
    Some((t.wear_text?, t.current_text?, t.poll?))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `net`'s greeting resets the list: its tests' locks, in their order (perks, rp).
    fn lock() -> (std::sync::MutexGuard<'static, ()>, std::sync::MutexGuard<'static, ()>) {
        let perks = crate::perks::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let rp = crate::rp::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        (perks, rp)
    }

    fn at(ms: u64) -> Instant {
        static BASE: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
        *BASE.get_or_init(Instant::now) + Duration::from_millis(ms)
    }

    fn sent() -> Vec<(&'static str, Value)> {
        std::iter::from_fn(take_outgoing).collect()
    }

    #[test]
    fn the_servers_looks_go_to_status_ini_and_one_is_put_on() {
        let _g = lock();
        reset();
        api_seen(false);
        assert!(status_keys().is_empty() && status_sections().is_empty(), "no list from the server: F10 shows none");
        assert_eq!(order("50", 3, at(0)), Err("unknown_look".into()));
        listed(&json!({ "list": [
            { "id": 3, "name": "Character 1", "lead": "Lucia", "current": true },
            { "id": 7, "name": "Пляж\nновый", "lead": "jason", "current": false }
        ], "limit": 5, "plus": false, "full": false }));
        assert_eq!(status_keys(), vec![("looks_most", "5".to_string()), ("look_answer", String::new())]);
        assert_eq!(
            status_sections(),
            "[look]\nid=3\nname=Character 1\nlead=lucia\nworn=1\n[look]\nid=7\nname=Пляж новый\nlead=jason\nworn=0\n"
        );
        assert_eq!(order("51", 9, at(0)), Err("unknown_look".into()));
        assert_eq!(order("51", 7, at(0)), Ok(()));
        assert_eq!(order("52", 3, at(0)), Err("busy".into()), "one at a time");
        assert_eq!(sent(), vec![("look_use", json!({ "rid": "look1", "id": 7 }))]);
        assert_eq!(status_keys()[1].1, "51:going");
        // Another answer is not this one's.
        assert_eq!(answered(&json!({ "op": "rp_x", "rid": "rp9" }), None, None, at(10)), None);
        // No Modmee entry: the character, the mod's way.
        let ok = json!({ "op": "look_use", "rid": "look1", "id": 7, "lead": "jason", "character": { "v": 1, "w": ["1"] }, "modmee": "# Пляж\nlook x\n" });
        assert_eq!(answered(&ok, None, Some(Lead::Jason), at(20)), Some(Some(Put::Character(json!({ "v": 1, "w": ["1"] })))));
        assert_eq!(status_keys()[1].1, "51:ok");

        // Refused by the server.
        assert_eq!(order("53", 3, at(30)), Ok(()));
        let _ = sent();
        assert_eq!(answered(&json!({ "op": "look_use", "rid": "look2", "code": "downed" }), Some("downed"), None, at(40)), Some(None));
        assert_eq!(status_keys()[1].1, "53:error:downed");
        // Never answered.
        assert_eq!(order("54", 3, at(50)), Ok(()));
        expire(at(50) + ANSWER_WAIT);
        assert_eq!(status_keys()[1].1, "54:error:no_answer");
        assert_eq!(order("55", 3, at(20_000)), Ok(()), "free again");
        reset();
        assert!(status_keys().is_empty(), "another server: no list");
    }

    #[test]
    fn with_modmees_entry_the_look_is_its_text_and_a_save_carries_it() {
        let _g = lock();
        reset();
        api_seen(true);
        listed(&json!({ "list": [{ "id": 3, "name": "A", "lead": "lucia", "current": false }], "limit": 15 }));
        assert_eq!(order("60", 3, at(0)), Ok(()));
        let _ = sent();
        let ok = json!({ "op": "look_use", "rid": "look1", "id": 3, "lead": "lucia", "character": { "v": 1 }, "modmee": "# A\nc 1 0.5\n" });
        assert_eq!(answered(&ok, None, Some(Lead::Lucia), at(1)), Some(Some(Put::Modmee)));
        assert_eq!(take_ask(), Some(Ask::Wear { who: LUCIA, text: "# A\nc 1 0.5\n".into() }));
        assert_eq!(status_keys()[1].1, "60:going", "until Modmee has put it on");
        assert_eq!(order("61", 3, at(2)), Err("busy".into()));
        assert_eq!(worn(Ok(())), None);
        assert_eq!(status_keys()[1].1, "60:ok");
        // Modmee could not (another lead is played): the mod's way, and F10 told.
        assert_eq!(order("62", 3, at(3)), Ok(()));
        let _ = sent();
        let ok = json!({ "op": "look_use", "rid": "look2", "id": 3, "lead": "lucia", "character": { "v": 1, "w": ["2"] }, "modmee": "# A\n" });
        assert_eq!(answered(&ok, None, None, at(4)), Some(Some(Put::Modmee)));
        let _ = take_ask();
        assert_eq!(worn(Err(-4)), Some(json!({ "v": 1, "w": ["2"] })));
        assert_eq!(status_keys()[1].1, "62:error:other_lead");

        // A save waits for Modmee's text, then carries it with its name and the lead.
        assert!(hold_save("70", json!({ "character": { "v": 1 } }), Some(Lead::Jason), at(100)));
        assert_eq!(take_ask(), Some(Ask::Current { who: JASON }));
        assert_eq!(take_save(Some(Lead::Jason), at(200)), None, "not yet");
        current(Some("# Вечер у моря\nlook p\n".into()));
        assert_eq!(
            take_save(Some(Lead::Jason), at(300)),
            Some(("70".into(), json!({ "character": { "v": 1 }, "name": "Вечер у моря", "modmee": "# Вечер у моря\nlook p\n", "lead": "jason" })))
        );
        // No text in time: sent without it.
        assert!(hold_save("71", json!({ "character": { "v": 2 } }), Some(Lead::Lucia), at(400)));
        let _ = take_ask();
        assert_eq!(take_save(Some(Lead::Lucia), at(400) + CURRENT_WAIT), Some(("71".into(), json!({ "character": { "v": 2 }, "lead": "lucia" }))));
        api_seen(false);
        assert!(!hold_save("72", json!({}), Some(Lead::Lucia), at(500)), "no entry: at once");
        reset();
    }

    unsafe extern "C" fn fake_wear(_who: u32, _text: *const u8, _len: u32) -> i32 {
        7
    }
    unsafe extern "C" fn fake_current(_who: u32) -> i32 {
        8
    }
    unsafe extern "C" fn fake_poll(_ticket: i32, _out: *mut u8, _cap: u32, _len: *mut u32) -> i32 {
        1
    }

    #[test]
    fn modmees_table_is_taken_only_when_it_is_its() {
        assert_eq!(address("0x7ffe12340000"), Some(0x7ffe_1234_0000));
        assert_eq!(address("000001A2B3C4D5E0"), Some(0x1A2_B3C4_D5E0));
        assert_eq!(address(""), None);
        assert_eq!(address("zz"), None);
        let good = Table { magic: MAGIC, version: 1, size: 40, wear_text: Some(fake_wear), current_text: Some(fake_current), poll: Some(fake_poll) };
        assert_eq!(std::mem::size_of::<Table>(), 40, "the table Modmee lays out");
        let (wear, current, poll) = unsafe { table_at(&good as *const Table as usize) }.expect("Modmee's");
        assert_eq!(unsafe { (wear(LUCIA, b"x".as_ptr(), 1), current(JASON), poll(7, std::ptr::null_mut(), 0, std::ptr::null_mut())) }, (7, 8, 1));
        let other = Table { magic: MAGIC + 1, ..good };
        assert!(unsafe { table_at(&other as *const Table as usize) }.is_none());
        let newer = Table { version: 2, ..Table { magic: MAGIC, version: 1, size: 40, wear_text: Some(fake_wear), current_text: Some(fake_current), poll: Some(fake_poll) } };
        assert!(unsafe { table_at(&newer as *const Table as usize) }.is_none());
        let empty = Table { magic: MAGIC, version: 1, size: 40, wear_text: None, current_text: Some(fake_current), poll: Some(fake_poll) };
        assert!(unsafe { table_at(&empty as *const Table as usize) }.is_none());
        assert_eq!(name_of("#  Character 1 \nlook x"), Some("Character 1".into()));
        assert_eq!(name_of("look x"), None);
    }
}
