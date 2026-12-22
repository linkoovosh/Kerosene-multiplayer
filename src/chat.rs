//! LinkoArts: the lobby chat and the server's notices, the mod's half (`LinkoArts-Online-план.md`,
//! «Вопросы к протоколу» → «(14.12) server-scale: чат»).
//!
//! * F10 asks with `command=chat`, `ch=all|near`, `text=` ([`send`]); the net thread sends it as
//!   `chat {ch, text}` ([`outgoing`]). One's own line shows only when the server sends it back.
//! * The server's `chat` ([`heard`]), `notice` ([`notice`]), `player_joined` / `player_left`
//!   with `count` ([`joined`], [`left`]) and its refusals of a `chat` ([`refused`]) are kept here
//!   and written to `status.ini` ([`status_text`]): `[chat]`, the last 30 `[chat_line]`, the last
//!   5 `[notice]`.
//! * All of it goes when the session ends (leaving the lobby, another server): [`clear`].
//!
//! No natives and no `Shared`: a module of its own, so the chat window of the build reads one
//! format whoever writes the rest of the file.

use std::collections::VecDeque;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};

/// The longest message the server takes (its `MAX_CHARS`).
pub const MAX_CHARS: usize = 200;
/// How many chat lines `status.ini` keeps.
pub const LINES: usize = 30;
/// How many notices `status.ini` keeps.
pub const NOTICES: usize = 5;
/// Joins and leaves are noticed only in a lobby this small at most.
pub const JOIN_NOTICE_MOST: u64 = 30;
/// Messages waiting for the net thread at most: F10 cannot send faster than the server takes.
const OUTBOX_MOST: usize = 8;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Line {
    /// LinkoArts: `try`'s outcome, as the server decided it.
    pub ok: Option<bool>,
    /// LinkoArts: an RP server's line as it is shown («* Имя кивает»), when it sends one.
    pub line: String,
    pub n: u64,
    pub at: u64,
    pub ch: String,
    pub name: String,
    pub admin: bool,
    pub mine: bool,
    pub text: String,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Notice {
    pub n: u64,
    pub kind: String,
    pub title: String,
    pub text: String,
}

/// The last refusal of a `chat`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Refusal {
    pub code: String,
    pub message: String,
    /// `rate_limited`: how long to wait.
    pub retry_ms: Option<u64>,
    /// The chat line number at the time.
    pub seq: u64,
}

#[derive(Default)]
struct State {
    seq: u64,
    lines: VecDeque<Line>,
    notice_seq: u64,
    notices: VecDeque<Notice>,
    /// Unix seconds, or `perm`; empty: the chat is open.
    muted_until: String,
    error: Option<Refusal>,
    outbox: VecDeque<Value>,
}

#[cfg(not(test))]
static STATE: Mutex<State> = Mutex::new(State {
    seq: 0,
    lines: VecDeque::new(),
    notice_seq: 0,
    notices: VecDeque::new(),
    muted_until: String::new(),
    error: None,
    outbox: VecDeque::new(),
});

/// A test's own state: the ones beside it (the net module's) write to theirs.
#[cfg(test)]
fn state<T>(f: impl FnOnce(&mut State) -> T) -> T {
    thread_local!(static MINE: std::cell::RefCell<State> = std::cell::RefCell::new(State::default()));
    MINE.with(|s| f(&mut s.borrow_mut()))
}

#[cfg(not(test))]
fn state<T>(f: impl FnOnce(&mut State) -> T) -> T {
    let mut guard = STATE.lock().unwrap_or_else(|e| e.into_inner());
    f(&mut guard)
}

fn unix_now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// One line of `status.ini`: no line breaks, no control characters, at most `most` characters.
fn one_line(text: &str, most: usize) -> String {
    let mut out = String::new();
    let mut space = false;
    for c in text.chars() {
        if c.is_whitespace() || c.is_control() {
            space = !out.is_empty();
            continue;
        }
        if space {
            out.push(' ');
            space = false;
        }
        out.push(c);
    }
    out.chars().take(most).collect()
}

/// A message to send, checked as the server would: `ch` all or near, one line, not empty, at
/// most 200 characters. The `chat` payload, or the code the server would refuse it with.
/// An RP server's chat channels: said aloud (15 m), shouted (40 m), whispered (3 m), the
/// character's acts (`me`, `do`, `try`, whose outcome the server decides) and out of character.
pub const RP_CHANNELS: [&str; 7] = ["say", "shout", "whisper", "me", "do", "try", "ooc"];

pub fn payload(ch: &str, text: &str) -> Result<Value, String> {
    let lower = ch.trim().to_ascii_lowercase();
    let ch = match lower.as_str() {
        "" | "all" => "all",
        "near" => "near",
        // LinkoArts: an RP server's channels (`crate::rp`), only there.
        rp if RP_CHANNELS.contains(&rp) && crate::rp::is_rp() => rp,
        _ => return Err("bad_channel".into()),
    };
    let text = one_line(text, usize::MAX);
    if text.is_empty() {
        return Err("chat_empty".into());
    }
    if text.chars().count() > MAX_CHARS {
        return Err("chat_too_long".into());
    }
    Ok(json!({ "ch": ch, "text": text }))
}

/// F10's `command=chat`: queued for the net thread. Refused at once when it is not one the
/// server takes, or the chat is closed for this player. On an RP server a line that begins with
/// `/` is a command ([`command`]).
pub fn send(ch: &str, text: &str) -> Result<(), String> {
    if crate::rp::is_rp()
        && let Some(rest) = text.trim().strip_prefix('/')
    {
        return command(rest);
    }
    let payload = payload(ch, text)?;
    state(|s| {
        expire(s);
        if !s.muted_until.is_empty() {
            return Err("muted".to_string());
        }
        if s.outbox.len() >= OUTBOX_MOST {
            return Err("busy".to_string());
        }
        s.outbox.push_back(payload);
        Ok(())
    })
}

/// What `/help` says.
pub const HELP: &str = "/s — крикнуть, /w — шёпотом, /me — действие, /do — обстановка, /try — попытка, \
/b — не в роли; /pass [имя] — показать паспорт, /pay <паспорт> <сумма> — перевод, /give <сумма> — наличные рядом; \
/sms <паспорт> <текст>, /911 <текст> — полиция, /ems <текст> — медики, /taxi — вызвать такси; \
задержанному: /lawyer — потребовать адвоката, /silent — право молчать; \
полиция на службе: /cuff [имя], /uncuff [имя] [причина] (или удерживать H вплотную), /escort [имя] — вести за собой, /seat [имя] — посадить в свою машину, \
/unseat [имя] — высадить, /fine <паспорт> <сумма> <причина>; с комплектом: /r <текст> — рация службы, \
/d <текст> — рация департамента; /frisk [имя] — обыскать задержанного; \
/mask — надеть или снять маску, /surrender — сдаться при ограблении, /gang — банда и вещи";

static CHAT_ORDERS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

/// LinkoArts: an RP server's chat command (the text after `/`): a channel's line, or an RP order
/// (`crate::rp::order`, answered in the chat when refused).
pub fn command(rest: &str) -> Result<(), String> {
    let (word, arg) = rest.split_once(char::is_whitespace).map_or((rest, ""), |(w, a)| (w, a.trim()));
    let ch = match word.to_lowercase().as_str() {
        "s" | "shout" => "shout",
        "w" | "whisper" => "whisper",
        "say" => "say",
        "me" => "me",
        "do" => "do",
        "try" => "try",
        "b" | "ooc" => "ooc",
        "help" | "?" => {
            local("info", "Команды", HELP);
            return Ok(());
        }
        "pass" => return rp_order("rp_show_passport", &[("name", arg)]),
        "pay" => {
            let mut it = arg.split_whitespace();
            return match (it.next(), it.next()) {
                (Some(passport), Some(amount)) => rp_order("rp_transfer", &[("to_passport", passport), ("amount", amount)]),
                _ => said("usage", "/pay <паспорт> <сумма>"),
            };
        }
        "cuff" => return rp_order("rp_cuff", &[("name", arg)]),
        "uncuff" => return rp_order("rp_uncuff", &[("line", arg)]),
        "escort" => return rp_order("rp_escort", &[("name", arg), ("on", "1")]),
        "unescort" => return rp_order("rp_escort", &[("name", arg), ("on", "0")]),
        "seat" => return rp_order("rp_seat", &[("name", arg)]),
        "unseat" => return rp_order("rp_unseat", &[("name", arg)]),
        // LinkoArts: the service's radio (`crate::police`).
        "r" | "radio" | "р" | "рация" | "d" | "dep" | "д" => {
            let ch = if matches!(word.to_lowercase().as_str(), "d" | "dep" | "д") { "d" } else { "f" };
            return match crate::police::radio_fields(ch, arg) {
                Ok(_) => rp_order("rp_radio", &[("ch", ch), ("text", arg)]),
                Err(_) => said("usage", "/r <текст> — рация службы, /d <текст> — департамента"),
            };
        }
        // LinkoArts: the criminal world (`crate::crime`).
        "frisk" | "обыск" => return rp_order("rp_frisk", &[("name", arg)]),
        // `/mask` alone: the server turns it over.
        "mask" | "маска" => {
            return match arg.trim().to_lowercase().as_str() {
                "off" | "0" | "снять" => rp_order("rp_mask", &[("on", "0")]),
                "on" | "1" | "надеть" => rp_order("rp_mask", &[("on", "1")]),
                _ => rp_order("rp_mask", &[]),
            };
        }
        "surrender" | "сдаюсь" => return rp_order("rp_heist_surrender", &[]),
        "gang" | "банда" => return rp_order("rp_crime", &[]),
        // LinkoArts: an emote by its name (`crate::emotes`).
        "e" | "emote" | "э" => {
            return match crate::emotes::chat(arg) {
                Ok(Some((op, payload))) => {
                    crate::rp::send_soon(op, payload);
                    Ok(())
                }
                Ok(None) => said("usage", "Подойдите к танцующему и нажмите клавишу «Танцевать вместе»."),
                Err(text) => said("emote", &text),
            };
        }
        "lawyer" | "адвокат" => return rp_order("rp_lawyer_ask", &[]),
        "silent" | "молчу" => return rp_order("rp_silent", &[("on", "1")]),
        "fine" => {
            // `/fine <паспорт> <сумма> <причина>`, or `/fine <сумма> <причина>` to the nearest.
            let words: Vec<&str> = arg.split_whitespace().collect();
            let by_passport = words.len() >= 3 && words[1].parse::<i64>().is_ok();
            let (passport, amount, at) = if by_passport { (words[0], words[1], 2) } else { ("", words.first().copied().unwrap_or_default(), 1) };
            let reason = words.get(at..).map(|w| w.join(" ")).unwrap_or_default();
            return if amount.is_empty() || reason.is_empty() {
                said("usage", "/fine <паспорт> <сумма> <причина>")
            } else {
                rp_order("rp_police_fine", &[("passport", passport), ("amount", amount), ("reason", &reason)])
            };
        }
        "sms" => {
            let (to, text) = arg.split_once(char::is_whitespace).map_or((arg, ""), |(t, x)| (t, x.trim()));
            return if to.is_empty() || text.is_empty() { said("usage", "/sms <паспорт> <текст>") } else { rp_order("rp_sms", &[("to", to), ("text", text)]) };
        }
        "911" | "police" => return rp_order("rp_call", &[("service", "police"), ("text", arg)]),
        "ems" => return rp_order("rp_call", &[("service", "ems"), ("text", arg)]),
        "taxi" => return rp_order("rp_taxi_call", &[]),
        "give" => {
            return match arg.split_whitespace().next() {
                Some(amount) => rp_order("rp_give_cash", &[("amount", amount)]),
                None => said("usage", "/give <сумма>"),
            };
        }
        _ => return said("unknown_command", "Нет такой команды: /help — список."),
    };
    send(ch, arg)
}

/// A command refused at once: said in the chat, and the code for F10.
fn said(code: &str, text: &str) -> Result<(), String> {
    local("warn", "Команда", text);
    Err(code.to_string())
}

fn rp_order(cmd: &str, fields: &[(&str, &str)]) -> Result<(), String> {
    let id = format!("chat{}", CHAT_ORDERS.fetch_add(1, std::sync::atomic::Ordering::Relaxed));
    let fields: Vec<(String, String)> = fields.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
    crate::rp::order(cmd, &fields, &id, std::time::Instant::now()).or_else(|code| {
        let text = match code.as_str() {
            "too_far" => "Рядом никого нет.",
            "not_enough" => "Не хватает денег.",
            "bad_amount" => "Сумма — целое число от 1.",
            "no_passport" => "Номер паспорта не тот.",
            "self" => "Себе нельзя.",
            "busy" => "Подождите ответа на прошлую команду.",
            "downed" => "Без сознания нельзя.",
            "no_reason" => "Нужна причина штрафа.",
            "empty" => "Пустое сообщение.",
            _ => code.as_str(),
        };
        said(&code, text)
    })
}

/// The net thread: the messages to send now, as `chat` payloads.
pub fn outgoing() -> Vec<Value> {
    state(|s| s.outbox.drain(..).collect())
}

/// The server's `chat`: a line for the window. `me` is this player's uid in the lobby.
pub fn heard(payload: &Value, me: &str) {
    let text = one_line(payload.get("text").and_then(Value::as_str).unwrap_or_default(), MAX_CHARS * 2);
    if text.is_empty() {
        return;
    }
    let from = payload.get("from").and_then(Value::as_str).unwrap_or_default();
    let name = one_line(payload.get("name").and_then(Value::as_str).unwrap_or_default(), 40);
    let line = Line {
        n: 0,
        at: payload.get("at").and_then(Value::as_u64).unwrap_or_else(unix_now),
        ch: match payload.get("ch").and_then(Value::as_str) {
            Some(ch) if ch == "near" || RP_CHANNELS.contains(&ch) => ch,
            _ => "all",
        }
        .into(),
        ok: payload.get("ok").and_then(Value::as_bool),
        line: one_line(payload.get("line").and_then(Value::as_str).unwrap_or_default(), MAX_CHARS * 2 + 60),
        name: if name.is_empty() { one_line(from, 12) } else { name },
        admin: payload.get("admin").and_then(Value::as_bool).unwrap_or(false),
        mine: !me.is_empty() && from == me,
        text,
    };
    state(|s| {
        s.seq += 1;
        let line = Line { n: s.seq, ..line };
        s.lines.push_back(line);
        while s.lines.len() > LINES {
            s.lines.pop_front();
        }
    });
}

fn push_notice(s: &mut State, kind: &str, title: &str, text: &str) {
    s.notice_seq += 1;
    let kind = match kind {
        "ok" | "warn" | "bad" => kind,
        _ => "info",
    };
    s.notices.push_back(Notice { n: s.notice_seq, kind: kind.into(), title: one_line(title, 100), text: one_line(text, 400) });
    while s.notices.len() > NOTICES {
        s.notices.pop_front();
    }
}

/// A notice of this mod's own (`[notice]`, as the server's are shown): «Вы там, где вышли».
pub fn local(kind: &str, title: &str, text: &str) {
    state(|s| push_notice(s, kind, title, text));
}

/// The server's `notice` (`kind`, `title`, `text`; an older server's `code` and `message`).
/// «Чат закрыт» closes the chat here until «Чат открыт»; the refusal `muted` says until when.
pub fn notice(payload: &Value) {
    let get = |k: &str| payload.get(k).and_then(Value::as_str).unwrap_or_default();
    let kind = if get("kind").is_empty() { get("code") } else { get("kind") };
    let text = if get("text").is_empty() { get("message") } else { get("text") };
    let title = get("title");
    if title.is_empty() && text.is_empty() {
        return;
    }
    state(|s| {
        match title {
            "Чат закрыт" if s.muted_until.is_empty() => s.muted_until = "perm".into(),
            "Чат открыт" => {
                s.muted_until.clear();
                s.error = None;
            }
            _ => {}
        }
        push_notice(s, kind, title, text);
    });
}

/// `count` of a `player_joined` / `player_left`, when it is there and small enough to notice.
fn noticed_count(payload: &Value) -> Option<u64> {
    payload.get("count").and_then(Value::as_u64).filter(|n| *n <= JOIN_NOTICE_MOST)
}

/// `player_joined` with `count`: «‹имя› зашёл на сервер», «Сейчас онлайн: N».
pub fn joined(name: &str, payload: &Value) {
    if let Some(count) = noticed_count(payload) {
        state(|s| push_notice(s, "info", &format!("{} зашёл на сервер", one_line(name, 40)), &format!("Сейчас онлайн: {count}")));
    }
}

/// `player_left` with `count`: «‹имя› вышел», «Сейчас онлайн: N».
pub fn left(name: &str, payload: &Value) {
    if let Some(count) = noticed_count(payload) {
        state(|s| push_notice(s, "info", &format!("{} вышел", one_line(name, 40)), &format!("Сейчас онлайн: {count}")));
    }
}

/// Whether an `error` answers a `chat` (its payload says `op` = chat).
pub fn is_refusal(payload: &Value) -> bool {
    payload.get("op").and_then(Value::as_str) == Some("chat")
}

/// The server's `error {op: "chat", code, message, retry_ms?, until?}`: `[chat] error`, and
/// `muted` closes the chat here until `until` (`null`: until the server restarts).
pub fn refused(code: &str, payload: &Value) {
    let message = one_line(payload.get("message").and_then(Value::as_str).unwrap_or_default(), 200);
    state(|s| {
        s.error = Some(Refusal {
            code: one_line(code, 40),
            message: message.clone(),
            retry_ms: payload.get("retry_ms").and_then(Value::as_u64),
            seq: s.seq,
        });
        if code == "muted" {
            s.muted_until = match payload.get("until").and_then(Value::as_u64) {
                Some(until) => until.to_string(),
                None => "perm".into(),
            };
            let text = if message.is_empty() { "Вы не можете писать в чат." } else { message.as_str() };
            push_notice(s, "warn", "Чат закрыт", text);
        }
    });
}

/// A mute whose time has come is over.
fn expire(s: &mut State) {
    if let Ok(until) = s.muted_until.parse::<u64>()
        && until <= unix_now()
    {
        s.muted_until.clear();
    }
}

/// The session is over (the lobby left, another server): nothing of it is shown any more.
pub fn clear() {
    state(|s| {
        let outbox = std::mem::take(&mut s.outbox);
        // The numbers go on, so a window that showed line 40 does not take a new line 1 as old.
        let (seq, notice_seq) = (s.seq, s.notice_seq);
        *s = State { seq, notice_seq, ..State::default() };
        drop(outbox);
    });
}

/// `[chat]`, `[chat_line]` (the last 30, oldest first) and `[notice]` (the last 5) of
/// `status.ini`; nothing while not in a lobby (what there was is cleared when the next one is
/// joined, [`clear`]).
pub fn status_text(connected: bool) -> String {
    if !connected {
        return String::new();
    }
    state(|s| {
        expire(s);
        let mut text = String::new();
        text.push_str(&format!("[chat]\nseq={}\nmuted_until={}\n", s.seq, s.muted_until));
        match &s.error {
            Some(e) => {
                text.push_str(&format!("error={}:{}:{}\n", e.code, e.message, e.seq));
                text.push_str(&format!(
                    "error_code={}\nerror_text={}\nretry_ms={}\n",
                    e.code,
                    e.message,
                    e.retry_ms.map_or(String::new(), |ms| ms.to_string())
                ));
            }
            None => text.push_str("error=\nerror_code=\nerror_text=\nretry_ms=\n"),
        }
        for l in &s.lines {
            text.push_str(&format!(
                "[chat_line]\nn={}\nat={}\nch={}\nname={}\nadmin={}\nmine={}\ntext={}\n{}{}",
                l.n,
                l.at,
                l.ch,
                l.name,
                u8::from(l.admin),
                u8::from(l.mine),
                l.text,
                // LinkoArts: `try`'s outcome, and the RP server's shown line, only when there are.
                l.ok.map_or(String::new(), |ok| format!("ok={}\n", u8::from(ok))),
                if l.line.is_empty() { String::new() } else { format!("line={}\n", l.line) }
            ));
        }
        for n in &s.notices {
            text.push_str(&format!("[notice]\nn={}\nkind={}\ntitle={}\ntext={}\n", n.n, n.kind, n.title, n.text));
        }
        text
    })
}

/// Tests share the one state: each takes this first.
#[cfg(test)]
pub(crate) static TEST_LOCK: Mutex<()> = Mutex::new(());

#[cfg(test)]
pub(crate) fn reset() {
    state(|s| *s = State::default());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_message_is_checked_like_the_server_does() {
        assert_eq!(payload("all", "  привет \n мир ;) "), Ok(json!({ "ch": "all", "text": "привет мир ;)" })));
        assert_eq!(payload("", "x"), Ok(json!({ "ch": "all", "text": "x" })));
        assert_eq!(payload("NEAR", "x").unwrap()["ch"], "near");
        assert_eq!(payload("team", "x"), Err("bad_channel".into()));
        assert_eq!(payload("all", " \t "), Err("chat_empty".into()));
        assert_eq!(payload("all", &"я".repeat(200)).map(|_| ()), Ok(()));
        assert_eq!(payload("all", &"я".repeat(201)), Err("chat_too_long".into()));
    }

    /// Fell once in many runs: a net test's «зашёл» went into this module's list between two lines.
    #[test]
    fn a_test_beside_does_not_write_into_this_one() {
        let _one = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        reset();
        std::thread::spawn(|| joined("Чужой", &json!({ "count": 2 }))).join().unwrap();
        assert!(!status_text(true).contains("Чужой"));
    }

    #[test]
    fn lines_notices_and_refusals_go_to_the_status() {
        let _one = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        reset();
        assert_eq!(status_text(false), "", "not in a lobby: nothing");
        assert!(send("all", "привет").is_ok());
        assert_eq!(outgoing(), vec![json!({ "ch": "all", "text": "привет" })]);
        assert!(outgoing().is_empty());
        heard(&json!({ "from": "u1", "name": "Ann", "ch": "all", "text": "привет", "at": 1797225158u64, "admin": false }), "u1");
        heard(&json!({ "from": "u2", "name": "Bob\nX", "ch": "near", "text": "hi\r\nthere", "at": 1797225159u64, "admin": true }), "u1");
        let text = status_text(true);
        assert!(text.starts_with("[chat]\nseq=2\nmuted_until=\nerror=\n"), "{text}");
        assert!(text.contains("[chat_line]\nn=1\nat=1797225158\nch=all\nname=Ann\nadmin=0\nmine=1\ntext=привет\n"), "{text}");
        assert!(text.contains("[chat_line]\nn=2\nat=1797225159\nch=near\nname=Bob X\nadmin=1\nmine=0\ntext=hi there\n"), "{text}");
        // LinkoArts: an RP server's `try`, its outcome after the text.
        heard(&json!({ "from": "u2", "name": "Анна Смирнова", "ch": "try", "text": "открыть дверь", "ok": false, "line": "* Анна Смирнова открыть дверь — неудачно", "at": 1797225160u64 }), "u1");
        assert!(status_text(true).contains("ch=try\nname=Анна Смирнова\nadmin=0\nmine=0\ntext=открыть дверь\nok=0\nline=* Анна Смирнова открыть дверь — неудачно\n"));

        for i in 0..40 {
            heard(&json!({ "from": "u2", "name": "Bob", "text": format!("m{i}") }), "u1");
        }
        let text = status_text(true);
        assert_eq!(text.matches("[chat_line]").count(), LINES);
        assert!(text.contains("seq=43\n") && text.contains("text=m39\n") && !text.contains("text=m9\n"));

        notice(&json!({ "kind": "warn", "title": "Перезапуск сервера", "text": "Через 5 мин.", "message": "Через 5 мин.", "code": "warn" }));
        notice(&json!({ "code": "info", "message": "старый сервер" }));
        joined("Ann", &json!({ "player": {}, "count": 3 }));
        left("Ann", &json!({ "player": {}, "count": 2 }));
        joined("Crowd", &json!({ "count": 31 }));
        joined("Old", &json!({}));
        let text = status_text(true);
        assert!(text.contains("[notice]\nn=1\nkind=warn\ntitle=Перезапуск сервера\ntext=Через 5 мин.\n"), "{text}");
        assert!(text.contains("[notice]\nn=2\nkind=info\ntitle=\ntext=старый сервер\n"));
        assert!(text.contains("title=Ann зашёл на сервер\ntext=Сейчас онлайн: 3\n"));
        assert!(text.contains("title=Ann вышел\ntext=Сейчас онлайн: 2\n"));
        assert_eq!(text.matches("[notice]").count(), 4, "no notice past 30 players or without count");

        // Refusals.
        assert!(is_refusal(&json!({ "op": "chat", "code": "rate_limited" })));
        assert!(!is_refusal(&json!({ "op": "buy" })));
        refused("rate_limited", &json!({ "op": "chat", "code": "rate_limited", "message": "Слишком часто: подождите 1 с.", "retry_ms": 640 }));
        let text = status_text(true);
        assert!(text.contains("error=rate_limited:Слишком часто: подождите 1 с.:43\n"), "{text}");
        assert!(text.contains("error_code=rate_limited\n") && text.contains("retry_ms=640\n"));
        refused("muted", &json!({ "op": "chat", "code": "muted", "message": "Чат закрыт для вас до 20:00.", "until": 4102444800u64 }));
        assert!(status_text(true).contains("muted_until=4102444800\n"));
        assert_eq!(send("all", "x"), Err("muted".into()), "closed here too");
        notice(&json!({ "kind": "ok", "title": "Чат открыт", "text": "Вы снова можете писать в чат." }));
        assert!(status_text(true).contains("muted_until=\nerror=\n"));
        notice(&json!({ "kind": "warn", "title": "Чат закрыт", "text": "до 20:00" }));
        assert!(status_text(true).contains("muted_until=perm\n"));
        refused("muted", &json!({ "op": "chat", "code": "muted", "message": "до перезапуска", "until": null }));
        assert!(status_text(true).contains("muted_until=perm\n"));
        // A mute whose time has passed is over.
        refused("muted", &json!({ "op": "chat", "code": "muted", "message": "", "until": 1u64 }));
        assert!(status_text(true).contains("muted_until=\n"));
        assert!(send("all", "x").is_ok());

        // Out of the lobby: nothing shown; the next lobby starts clean, the numbers go on.
        assert_eq!(status_text(false), "");
        clear();
        let text = status_text(true);
        assert!(text.starts_with("[chat]\nseq=43\n") && !text.contains("[chat_line]") && !text.contains("[notice]"));
        assert!(outgoing().is_empty(), "what was not sent is not sent in the next lobby");
        reset();
    }
}
