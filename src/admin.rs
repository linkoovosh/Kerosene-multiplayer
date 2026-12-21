//! LinkoArts: an admin's panel in the Home menu (`LinkoArts-Online-план.md`, «(14.12) server-core:
//! админ-панель в Home»), the mod's side.
//!
//! The build's orders (`Multi\command.ini`): `admin_refresh` asks the server for the players and
//! the reports (`admin_players {}`, `admin_reports { limit: 50 }`); `admin_do cmd= uid= arg=
//! text=` is one of the panel's actions (`kick`, `ban`, `mute`, `unmute`, `warn`, `goto`,
//! `resolve`, `revive`) as `admin { cmd, args }`. What came back is written to `status.ini` for the build:
//!
//! ```ini
//! [admin]
//! players_at = 1797000000     ; when the list came (empty: not yet)
//! reports_open = 2
//! answer = <order id>:<cmd>:ok    ; or <id>:<cmd>:error:<code>
//! answer_text = <the server's text>
//! [admin_player]              ; one per player: uid, name, account, admin, ping_ms, lobby, muted,
//!                             ; muted_until, playtime_s
//! [admin_report]              ; up to 50, newest first: id, at, from, about, about_uid, text,
//! chat = <at>|<ch>|<text>     ; resolved, resolved_by, then up to 5 chat lines
//! ```
//!
//! Only what needs no game and no socket is here; the state is the module's own (one panel per
//! game), cleared with each new session.

use std::collections::VecDeque;
use std::sync::Mutex;

use serde_json::{Value, json};

/// The panel's actions and what their `arg` may be.
const CMDS: &[(&str, &[&str])] = &[
    ("kick", &[]),
    ("ban", &["30m", "2h", "7d", "perm"]),
    ("mute", &["30m", "2h", "perm"]),
    ("unmute", &[]),
    ("warn", &[]),
    ("goto", &[]),
    ("resolve", &[]),
    // The RP server's `revive` (`staff.rs`, 22.12): up at once from a knock-out, healed, no bill.
    ("revive", &[]),
];

/// The most players and reports written.
const MOST_PLAYERS: usize = 200;
const MOST_REPORTS: usize = 50;

#[derive(Default)]
struct State {
    players_at: Option<u64>,
    reports_open: u64,
    players: Vec<Value>,
    reports: Vec<Value>,
    /// Orders sent, oldest first: their id and command (the server answers in order).
    waiting: VecDeque<(String, String)>,
    answer: String,
    answer_text: String,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);

fn state<T>(f: impl FnOnce(&mut State) -> T) -> T {
    let mut guard = STATE.lock().unwrap_or_else(|e| e.into_inner());
    f(guard.get_or_insert_with(State::default))
}

/// A new session: nothing of the last server's panel is kept.
pub fn clear() {
    state(|s| *s = State::default());
}

/// `admin_do`'s order as the server's `admin { cmd, args }`, or why it is not one. `uid` is the
/// player's id in the lobby (the report's id for `resolve`); `arg` the time of a ban or mute;
/// `text` a reason (a warning's words).
pub fn payload(cmd: &str, uid: &str, arg: &str, text: &str) -> Result<Value, String> {
    let Some((_, args)) = CMDS.iter().find(|(c, _)| *c == cmd) else { return Err("bad_cmd".into()) };
    if uid.is_empty() || uid.len() > 64 || uid.chars().any(char::is_whitespace) {
        return Err("bad_uid".into());
    }
    if args.is_empty() != arg.is_empty() || (!arg.is_empty() && !args.contains(&arg)) {
        return Err("bad_arg".into());
    }
    if cmd == "warn" && text.trim().is_empty() {
        return Err("bad_text".into());
    }
    let mut list = vec![Value::from(uid)];
    if !arg.is_empty() {
        list.push(Value::from(arg));
    }
    let text: String = text.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(200).collect();
    if !text.is_empty() {
        list.push(Value::from(text));
    }
    Ok(json!({ "cmd": cmd, "args": list }))
}

/// An order went to the server: its answer is awaited.
pub fn sent(id: &str, cmd: &str) {
    state(|s| {
        s.waiting.push_back((id.to_string(), cmd.to_string()));
        while s.waiting.len() > 8 {
            s.waiting.pop_front();
        }
    });
}

/// The server's `admin_players { at, players }`.
pub fn players(payload: &Value) {
    state(|s| {
        s.players_at = Some(payload.get("at").and_then(Value::as_u64).unwrap_or(1));
        s.players = payload.get("players").and_then(Value::as_array).map(|l| l.iter().take(MOST_PLAYERS).cloned().collect()).unwrap_or_default();
    });
}

/// The server's `admin_reports { open, reports }`.
pub fn reports(payload: &Value) {
    state(|s| {
        s.reports_open = payload.get("open").and_then(Value::as_u64).unwrap_or(0);
        s.reports = payload.get("reports").and_then(Value::as_array).map(|l| l.iter().take(MOST_REPORTS).cloned().collect()).unwrap_or_default();
    });
}

/// `ok { op: "admin", cmd, text }`: the order waiting longest for `cmd` is answered. The admin
/// mode's own answer (F10's) is not the panel's.
pub fn done(payload: &Value) {
    let cmd = payload.get("cmd").and_then(Value::as_str).unwrap_or_default();
    if cmd == "admin_mode" {
        return;
    }
    let text = payload.get("text").and_then(Value::as_str).unwrap_or_default();
    state(|s| {
        let at = s.waiting.iter().position(|(_, c)| c == cmd).or(if s.waiting.is_empty() { None } else { Some(0) });
        let Some((id, cmd)) = at.and_then(|at| s.waiting.remove(at)) else { return };
        s.answer = format!("{id}:{cmd}:ok");
        s.answer_text = one_line(text, 300);
    });
}

/// Whether the server's error `code` is the panel's: `admin_failed` always, `forbidden` while an
/// order waits. Taken here, the shop's orders are not answered by it.
pub fn takes(code: &str) -> bool {
    code == "admin_failed" || (code == "forbidden" && state(|s| !s.waiting.is_empty()))
}

/// The server refused the order waiting longest (`admin_failed`, `forbidden`).
pub fn refused(code: &str, payload: &Value) {
    let text = payload.get("message").and_then(Value::as_str).unwrap_or_default();
    let code: String = code.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '_').take(40).collect();
    state(|s| {
        // Asked for the lists and refused: nothing waits, the answer still says so.
        let (id, cmd) = s.waiting.pop_front().unwrap_or_else(|| (String::new(), "refresh".to_string()));
        s.answer = format!("{id}:{cmd}:error:{code}");
        s.answer_text = one_line(text, 300);
    });
}

fn one_line(text: &str, most: usize) -> String {
    text.chars().map(|c| if c == '\r' || c == '\n' { ' ' } else { c }).take(most).collect()
}

/// A value as `status.ini` writes it: text as it is, a number as digits, `null` as nothing.
fn plain(v: Option<&Value>) -> String {
    match v {
        Some(Value::String(s)) => one_line(s, 300),
        Some(Value::Bool(b)) => if *b { "1" } else { "0" }.to_string(),
        Some(Value::Number(n)) => n.to_string(),
        _ => String::new(),
    }
}

/// The panel's sections of `status.ini`, after the account; nothing for a player who is not an
/// admin.
pub fn status_text(admin: bool) -> String {
    if !admin {
        return String::new();
    }
    state(|s| {
        let mut text = format!(
            "[admin]\nplayers_at={}\nreports_open={}\nanswer={}\nanswer_text={}\n",
            s.players_at.map_or(String::new(), |at| at.to_string()),
            s.reports_open,
            s.answer,
            s.answer_text
        );
        for p in &s.players {
            text.push_str("[admin_player]\n");
            for key in ["uid", "name", "account", "admin", "ping_ms", "lobby", "muted", "muted_until", "playtime_s"] {
                text.push_str(&format!("{key}={}\n", plain(p.get(key))));
            }
        }
        for r in &s.reports {
            text.push_str("[admin_report]\n");
            for key in ["id", "at", "from", "about", "about_uid", "text"] {
                text.push_str(&format!("{key}={}\n", plain(r.get(key))));
            }
            let resolved = r.get("resolved").filter(|v| !v.is_null());
            text.push_str(&format!("resolved={}\n", u8::from(resolved.is_some())));
            text.push_str(&format!("resolved_by={}\n", plain(resolved.and_then(|v| v.get("by")))));
            for line in r.get("chat").and_then(Value::as_array).into_iter().flatten().take(5) {
                text.push_str(&format!("chat={}|{}|{}\n", plain(line.get("at")), plain(line.get("ch")), plain(line.get("text"))));
            }
        }
        text
    })
}

/// Tests share the one state: each takes this first.
#[cfg(test)]
pub(crate) static TEST_LOCK: Mutex<()> = Mutex::new(());

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_order_is_checked_and_becomes_the_servers_admin() {
        assert_eq!(payload("ban", "u1", "7d", " читы \n в чате "), Ok(json!({ "cmd": "ban", "args": ["u1", "7d", "читы в чате"] })));
        assert_eq!(payload("kick", "u1", "", ""), Ok(json!({ "cmd": "kick", "args": ["u1"] })));
        assert_eq!(payload("warn", "u1", "", "Соблюдайте правила"), Ok(json!({ "cmd": "warn", "args": ["u1", "Соблюдайте правила"] })));
        assert_eq!(payload("resolve", "5", "", ""), Ok(json!({ "cmd": "resolve", "args": ["5"] })));
        assert_eq!(payload("ban", "u1", "", ""), Err("bad_arg".into()), "a ban needs its time");
        assert_eq!(payload("mute", "u1", "7d", ""), Err("bad_arg".into()));
        assert_eq!(payload("kick", "u1", "2h", ""), Err("bad_arg".into()));
        assert_eq!(payload("warn", "u1", "", " "), Err("bad_text".into()));
        assert_eq!(payload("money", "u1", "", ""), Err("bad_cmd".into()));
        assert_eq!(payload("revive", "u1", "", ""), Ok(json!({ "cmd": "revive", "args": ["u1"] })));
        assert_eq!(payload("goto", "", "", ""), Err("bad_uid".into()));
    }

    #[test]
    fn the_lists_and_the_answers_go_to_the_status_file() {
        let _one = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        clear();
        assert_eq!(status_text(false), "", "not an admin: nothing");
        assert!(status_text(true).starts_with("[admin]\nplayers_at=\n"));
        players(&json!({ "at": 1797000000, "players": [
            { "uid": "u1", "name": "Оля", "account": 17, "admin": false, "ping_ms": 42, "lobby": "ABC123", "muted": true, "muted_until": null, "playtime_s": 3600 },
            { "uid": null, "name": "Гость", "account": null, "admin": false, "ping_ms": null, "lobby": null, "muted": false, "muted_until": null, "playtime_s": 5 }
        ] }));
        reports(&json!({ "open": 1, "reports": [
            { "id": 5, "at": 1797000000, "from": "Миша", "about": "Оля", "about_uid": "u1", "text": "оскорбляет",
              "chat": [{ "at": 1796999990, "ch": "all", "text": "a|b" }], "resolved": null },
            { "id": 4, "at": 1, "from": "Дима", "about": "Оля", "about_uid": null, "text": "x", "chat": [], "resolved": { "at": 2, "by": "Linko" } }
        ] }));
        sent("71", "kick");
        sent("72", "resolve");
        done(&json!({ "op": "admin", "cmd": "admin_mode", "text": "x" }));
        assert!(takes("forbidden"), "an order waits");
        done(&json!({ "op": "admin", "cmd": "kick", "text": "Оля выгнан(а)" }));
        let text = status_text(true);
        for want in [
            "players_at=1797000000\n",
            "reports_open=1\n",
            "answer=71:kick:ok\nanswer_text=Оля выгнан(а)\n",
            "[admin_player]\nuid=u1\nname=Оля\naccount=17\nadmin=0\nping_ms=42\nlobby=ABC123\nmuted=1\nmuted_until=\nplaytime_s=3600\n",
            "uid=\nname=Гость\naccount=\n",
            "[admin_report]\nid=5\nat=1797000000\nfrom=Миша\nabout=Оля\nabout_uid=u1\ntext=оскорбляет\nresolved=0\nresolved_by=\nchat=1796999990|all|a|b\n",
            "resolved=1\nresolved_by=Linko\n",
        ] {
            assert!(text.contains(want), "{want:?} in {text}");
        }
        refused("admin_failed", &json!({ "code": "admin_failed", "message": "уже разобрано" }));
        assert!(status_text(true).contains("answer=72:resolve:error:admin_failed\nanswer_text=уже разобрано\n"));
        assert!(!takes("forbidden"), "nothing waits: a shop's refusal");
        assert!(takes("admin_failed"));
        clear();
    }
}
