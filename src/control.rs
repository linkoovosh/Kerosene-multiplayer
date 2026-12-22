//! LinkoArts: `Multi/command.ini`, how LinkoArts' F10 menu (Linkomods > Party)
//! drives the mod.  It replaces the author's Kerosene Addons page.
//!
//! F10 writes one order at a time:
//!
//! ```text
//! id=1733850000123
//! command=join_room
//! room=public::abc
//! node=rs-eu-fr-one
//! ```
//!
//! The `multi-live` thread reads the file every [`POLL`], acts once per new
//! `id`, deletes the file, and says what came of it in `Multi/status.ini` as
//! `command=<id>:ok` or `command=<id>:error:<reason>`.  Every order becomes one
//! of the [`Command`]s the author's page queued, applied by the net thread,
//! which also writes the choice back to `settings.ini`.

use std::time::Duration;

use crate::live::Live;
use crate::share::{AccountAsk, Command, Shared};

/// How often the file is looked at.
pub const POLL: Duration = Duration::from_millis(250);

/// A file older than this is not an order anyone is waiting on (one left
/// behind while the game was not running): it is dropped, not obeyed.
const STALE: Duration = Duration::from_secs(30);

/// An empty file younger than this is one F10 is still writing.
const WRITING: Duration = Duration::from_secs(5);

/// What one order asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Order {
    Create { public: bool },
    JoinCode(String),
    JoinRoom { room: String, node: String },
    /// LinkoArts: a lobby on a LinkoArts server (`host:port`), by its code: the mod is pointed at
    /// the server and joins.
    JoinServer { server: String, code: String },
    Leave,
    Refresh,
    Enabled(bool),
    /// LinkoArts: the welcome page's «Играть»: the server's greeting answered.
    WelcomeDone,
    /// LinkoArts: buy an item of the server's shop (`buy`), paid in Mur tokens (`crate::shop`);
    /// `save=1`: the look is saved once it is bought.
    /// `arg=`: which car, aircraft or place (stage 2's things done in the world).
    Buy { item: String, arg: String, save: bool },
    /// LinkoArts: an admin's «режим админа» (`value=on|off`): F5's locks lifted for them.
    AdminMode(bool),
    /// LinkoArts: an admin's panel: its lists asked for again (`crate::admin`).
    AdminRefresh,
    /// LinkoArts: an admin's panel: an action (`cmd=`, `uid=`, `arg=`, `text=`).
    AdminDo { cmd: String, uid: String, arg: String, text: String },
    /// LinkoArts: the character editor opens: a preview of the new look starts (`crate::preview`).
    EditorOpen,
    /// LinkoArts, research only (`LINKOARTS_TEST_ORDERS=1`): the place the player stands in used
    /// once, as its key held would be (a test run without the keyboard).
    PlaceUse,
    /// LinkoArts, research only (`LINKOARTS_TEST_ORDERS=1`): `x=`, `y=`: the shift's work vehicle
    /// driven there by the game's own driving, the player at the wheel (a real route, no keyboard).
    /// (Tenths of a metre.)
    DriveTo { x: i32, y: i32 },
    /// LinkoArts, research only (`LINKOARTS_TEST_ORDERS=1`): `vk=48` (hex), `ms=2200`: the mod's own
    /// keys have this one down for so long, whatever window is in front (`crate::keys`).
    Key { vk: i32, ms: u64 },
    /// LinkoArts: «Отмена»: the saved look goes back on.
    EditorCancel,
    /// LinkoArts: «Готово»: the preview ends, keeping the look where nothing is to be paid.
    EditorClose,
    /// LinkoArts: report a player of the lobby (by name) to the server's admins, with why.
    Report { player: String, text: String },
    /// LinkoArts: save this player's look as their character on the server.
    SaveCharacter,
    /// LinkoArts: sign in again with what `settings.ini` has now (a new `mur_token`).
    Login,
    /// LinkoArts: the RP voice's settings and a phone call (`crate::voice_net`): done at once.
    Voice { cmd: String, fields: Vec<(String, String)> },
    /// LinkoArts: Home's free «Точка появления»: the server's spawn (`crate::progress`).
    SpawnPoint,
    /// LinkoArts: a line of the lobby chat (`crate::chat`): `ch` all or near, `text` as typed.
    Chat { ch: String, text: String },
    /// LinkoArts: Home's «Сменить персонажа»: Jason <-> Lucia through Kerosene (`crate::lead`).
    SwitchLead,
    /// LinkoArts: Home's «Мои облики»: a look of the account's list put on (`crate::lookbook`).
    LookUse { look: i64 },
    /// LinkoArts: an RP server's window order (`rp_*`, `crate::rp::order`), with its fields.
    Rp { cmd: String, fields: Vec<(String, String)> },
}

/// One `command.ini`: its id, and the order or why it is not one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    pub id: String,
    pub order: Result<Order, String>,
}

/// Reads the file's text.  `None`: no `id`, so nothing can be answered (junk).
pub fn parse(text: &str) -> Option<Request> {
    let mut id = String::new();
    let mut command = String::new();
    let mut code = String::new();
    let mut room = String::new();
    let mut node = String::new();
    let mut server = String::new();
    let mut value = String::new();
    let mut item = String::new();
    let mut arg = String::new();
    let mut save = String::new();
    let mut player = String::new();
    let mut why = String::new();
    // LinkoArts: a chat line as typed: a `;` in it is part of it, not a note.
    let mut said = String::new();
    let mut ch = String::new();
    let mut cmd = String::new();
    let mut uid = String::new();
    // LinkoArts: the other fields, for an RP order.
    let mut fields: Vec<(String, String)> = Vec::new();
    for line in text.lines() {
        let line = line.trim().trim_start_matches('\u{feff}');
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') || line.starts_with('[') {
            continue;
        }
        let Some((key, val)) = line.split_once('=') else { continue };
        if key.trim().eq_ignore_ascii_case("text") {
            said = val.trim().to_string();
        }
        // A note after the value (`room=public::abc   ; from lobbies.ini`).
        let val = match val.find([' ', '\t']).and_then(|at| val[at..].find(';').map(|semi| (at, semi))) {
            Some((at, semi)) if val[at..at + semi].trim().is_empty() => &val[..at],
            _ => val,
        };
        let val = val.trim().trim_matches('"').trim().to_string();
        let key = key.trim().to_ascii_lowercase();
        // LinkoArts: the first `id` is the order's own. F10 writes `id = <the order>`, `command = …`
        // and then the order's keys, and an RP order has an `id` among them (a property, a fine, a
        // business): it is one of the order's fields, not the order's id over again.
        if key == "id" && id.is_empty() {
            id = val;
            continue;
        }
        if key == "command" {
            command = val;
            continue;
        }
        // An RP order takes every key of its own, those other orders read too (`item`, `uid`,
        // `text` as typed).
        fields.push((key.clone(), if key == "text" { said.clone() } else { val.clone() }));
        match key.as_str() {
            "code" => code = val,
            "room" => room = val,
            "node" => node = val,
            "server" => server = val,
            "value" => value = val,
            "item" => item = val,
            "arg" => arg = val,
            "save" => save = val,
            "player" => player = val,
            "text" => why = val,
            "ch" => ch = val,
            "cmd" => cmd = val,
            "uid" => uid = val,
            _ => {}
        }
    }
    if id.is_empty() || id.chars().count() > 64 || id.chars().any(char::is_control) {
        return None;
    }
    let order = match command.to_ascii_lowercase().replace('-', "_").as_str() {
        "create_private" => Ok(Order::Create { public: false }),
        "create_public" => Ok(Order::Create { public: true }),
        "join_code" => {
            let code: String = code
                .chars()
                .filter(|c| c.is_ascii_alphanumeric())
                .collect::<String>()
                .to_ascii_uppercase();
            if code.chars().count() == 6 {
                Ok(Order::JoinCode(code))
            } else {
                Err("bad code".to_string())
            }
        }
        "join_room" => {
            if room.is_empty() || room.chars().any(char::is_whitespace) {
                Err("no room".to_string())
            } else {
                // The full id is `public::<id>`; a bare id is taken as that.
                let room = if room.contains("::") { room } else { format!("public::{room}") };
                Ok(Order::JoinRoom { room, node })
            }
        }
        "join_server" => {
            let code: String = code.chars().filter(|c| c.is_ascii_alphanumeric()).collect::<String>().to_ascii_uppercase();
            let ok_server = !server.is_empty()
                && server.len() <= 100
                && server
                    .strip_prefix("https://")
                    .unwrap_or(&server)
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b".-:/_".contains(&b));
            if !ok_server {
                Err("bad server".to_string())
            } else if code.chars().count() != 6 {
                Err("bad code".to_string())
            } else {
                Ok(Order::JoinServer { server, code })
            }
        }
        "leave" => Ok(Order::Leave),
        "refresh" => Ok(Order::Refresh),
        "enabled" => match value.to_ascii_lowercase().as_str() {
            "1" | "on" | "true" | "yes" => Ok(Order::Enabled(true)),
            "0" | "off" | "false" | "no" => Ok(Order::Enabled(false)),
            _ => Err("bad value".to_string()),
        },
        "welcome_done" | "play" => Ok(Order::WelcomeDone),
        "buy" => {
            if item.is_empty() || item.len() > 64 || !item.bytes().all(|b| b.is_ascii_alphanumeric() || b"_-.".contains(&b)) {
                Err("bad item".to_string())
            } else {
                if !crate::shop::good_arg(&arg) {
                    Err("bad arg".to_string())
                } else {
                    Ok(Order::Buy { item, arg, save: matches!(save.as_str(), "1" | "on" | "true" | "yes") })
                }
            }
        }
        "admin_mode" => match value.to_ascii_lowercase().as_str() {
            "1" | "on" | "true" | "yes" => Ok(Order::AdminMode(true)),
            "0" | "off" | "false" | "no" => Ok(Order::AdminMode(false)),
            _ => Err("bad value".to_string()),
        },
        "admin_refresh" => Ok(Order::AdminRefresh),
        "admin_do" => crate::admin::payload(&cmd, &uid, &arg, &said).map(|_| Order::AdminDo { cmd, uid, arg, text: said }),
        "character_save" | "save_character" => Ok(Order::SaveCharacter),
        "report" => {
            if player.is_empty() || player.chars().count() > 40 {
                Err("bad player".to_string())
            } else {
                Ok(Order::Report { player, text: why.chars().take(300).collect() })
            }
        }
        "editor_open" => Ok(Order::EditorOpen),
        "place_use" if crate::places::test_orders() => Ok(Order::PlaceUse),
        "place_use" => Err("test orders are off".to_string()),
        "drive_to" if crate::places::test_orders() => {
            let num = |k: &str| fields.iter().find(|(f, _)| f == k).and_then(|(_, v)| v.parse::<f32>().ok()).filter(|v| v.is_finite());
            match (num("x"), num("y")) {
                (Some(x), Some(y)) => Ok(Order::DriveTo { x: (x * 10.0).round() as i32, y: (y * 10.0).round() as i32 }),
                _ => Err("bad x or y".to_string()),
            }
        }
        "drive_to" => Err("test orders are off".to_string()),
        "key" if crate::places::test_orders() => key_order(&fields),
        "key" => Err("test orders are off".to_string()),
        "editor_cancel" => Ok(Order::EditorCancel),
        "editor_close" => Ok(Order::EditorClose),
        "login" => Ok(Order::Login),
        "spawn_point" => Ok(Order::SpawnPoint),
        "switch_lead" => Ok(Order::SwitchLead),
        "look_use" => match fields.iter().find(|(k, _)| k == "look").and_then(|(_, v)| v.parse::<i64>().ok()) {
            Some(look) => Ok(Order::LookUse { look }),
            None => Err("bad look".to_string()),
        },
        "chat" => crate::chat::payload(&ch, &said).map(|_| Order::Chat { ch, text: said }),
        rp if rp.starts_with("rp_") => Ok(Order::Rp { cmd: rp.to_string(), fields }),
        v if crate::voice::is_order(v) => Ok(Order::Voice { cmd: v.to_string(), fields }),
        "" => Err("no command".to_string()),
        _ => Err("unknown command".to_string()),
    };
    Some(Request { id, order })
}

/// The ids already answered, so a file read twice is obeyed once.
#[derive(Debug, Default)]
pub struct Commands {
    last: Option<String>,
}

impl Commands {
    pub fn new() -> Commands {
        Commands::default()
    }

    /// The request in `text` when it is a new one: `None` for junk and for the
    /// id answered last.
    pub fn take(&mut self, text: &str) -> Option<Request> {
        let request = parse(text)?;
        if self.last.as_deref() == Some(request.id.as_str()) {
            return None;
        }
        self.last = Some(request.id.clone());
        Some(request)
    }

    /// Looks at `Multi/command.ini` once.  `true` when an order was answered
    /// (so the status file is worth writing now rather than in a second).
    /// Blocking file I/O: never called from the game's fiber.
    pub fn poll(&mut self, live: &Live, shared: &Shared) -> bool {
        let file = live.command_file();
        if file.as_os_str().is_empty() {
            return false;
        }
        let Ok(meta) = std::fs::metadata(file) else { return false };
        let age = meta.modified().ok().and_then(|at| at.elapsed().ok()).unwrap_or_default();
        if meta.len() == 0 && age < WRITING {
            return false; // still being written
        }
        // Claimed by a rename before it is read: an order F10 writes meanwhile
        // is a new `command.ini`, left for the next look, never deleted unread.
        // A writer that still has the file open makes the rename fail: the
        // next look takes it.
        let mut taken = file.as_os_str().to_owned();
        taken.push(".taken");
        let taken = std::path::PathBuf::from(taken);
        if std::fs::rename(file, &taken).is_err() {
            return false;
        }
        let text = std::fs::read(&taken).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
        let _ = std::fs::remove_file(&taken);
        let Some(request) = self.take(&text) else { return false };
        let outcome = if age > STALE {
            Err("stale".to_string())
        } else {
            request.order.and_then(|order| obey_with(order, &request.id, live, shared))
        };
        let line = match outcome {
            Ok(()) => format!("{}:ok", request.id),
            Err(why) => format!("{}:error:{why}", request.id),
        };
        shared.update(|s| s.command = line);
        true
    }
}

/// LinkoArts: the `key` order's fields: `vk` the key's hex code (`48` or `0x48`), `ms` how long.
fn key_order(fields: &[(String, String)]) -> Result<Order, String> {
    let get = |k: &str| fields.iter().find(|(f, _)| f == k).map(|(_, v)| v.trim());
    let vk = get("vk").and_then(|v| i32::from_str_radix(v.trim_start_matches("0x"), 16).ok()).filter(|v| (1..=0xFE).contains(v));
    let ms = get("ms").and_then(|v| v.parse::<u64>().ok()).filter(|v| (1..=60_000).contains(v));
    match (vk, ms) {
        (Some(vk), Some(ms)) => Ok(Order::Key { vk, ms }),
        _ => Err("bad vk or ms".to_string()),
    }
}

/// LinkoArts: whether F10 may join the server at `nodes_url` on this start's saves profile
/// (`crate::saves`): refused (and said in the chat) when its saves are another server's.
fn saves_allow(profile: Option<&str>, nodes_url: &str) -> Result<(), String> {
    match crate::saves::join(profile, &crate::account::server_address(nodes_url)) {
        crate::saves::Join::Allowed => Ok(()),
        crate::saves::Join::Unguarded => {
            crate::saves::warn_once();
            Ok(())
        }
        crate::saves::Join::Refused => {
            crate::chat::local("warn", "Сохранения", crate::saves::REFUSED);
            Err("saves_profile".into())
        }
    }
}

/// Hands one order to the net thread.  `Ok` means it was taken: what came of a
/// join shows in `state`, `code` and `room` of the status file a moment later.
pub fn obey(order: Order, live: &Live, shared: &Shared) -> Result<(), String> {
    obey_with(order, "", live, shared)
}

/// [`obey`] for the order with id `id`: what the server answers to a purchase or a save shows
/// as `shop_answer=<id>:<op>:…` in the status file (`crate::account`).
/// LinkoArts: an admin's order: connected and signed in as an admin, else why not.
fn admin_only(shared: &Shared) -> Result<(), String> {
    let status = shared.status();
    if !status.connected {
        return Err("not_connected".into());
    }
    if status.account.signed.as_ref().is_none_or(|s| s.role != "admin") {
        return Err("not_admin".into());
    }
    Ok(())
}

/// Whether an order is the online's (refused in a single-player start): all but Home's Jason or
/// Lucia, switching off and leaving.
pub fn online_order(order: &Order) -> bool {
    !matches!(order, Order::SwitchLead | Order::Enabled(false) | Order::Leave)
}

pub fn obey_with(order: Order, id: &str, live: &Live, shared: &Shared) -> Result<(), String> {
    // LinkoArts: a single-player start (`crate::saves::solo`): nothing of the online, Home's own
    // (Jason or Lucia) is.
    if crate::saves::solo() && online_order(&order) {
        return Err("solo".into());
    }
    // Creating or joining a lobby is what switching on is for: an order to do
    // either while the mod is off switches it on first.
    let switch_on = || {
        if !live.config().enabled {
            shared.ask(Command::Enabled(true));
        }
    };
    match order {
        Order::Create { public } => {
            switch_on();
            shared.ask(Command::Create { public });
        }
        Order::JoinCode(code) => {
            switch_on();
            shared.ask(Command::JoinCode(code));
        }
        Order::JoinRoom { room, mut node } => {
            let listed = shared.rooms().list.into_iter().find(|r| r.id == room);
            if let Some(listed) = listed {
                if listed.full {
                    return Err("full".into());
                }
                if node.is_empty() {
                    node = listed.node;
                }
            }
            switch_on();
            shared.ask(Command::JoinRoom { id: room, node });
        }
        Order::JoinServer { server, code } => {
            let mut cfg = live.config();
            // LinkoArts: a server behind a web server is a whole address (MurCHAT's,
            // `https://linkoarst-murchat.ru/linkoarts/online`); one at home is `host:port`.
            cfg.nodes_url = if server.starts_with("https://") {
                format!("{}/nodes.json", server.trim_end_matches('/'))
            } else {
                format!("http://{server}/nodes.json")
            };
            // LinkoArts: a server only on its own saves (`crate::saves`).
            saves_allow(crate::saves::profile().as_deref(), &cfg.nodes_url)?;
            cfg.max_players = 30;
            cfg.outfit_sync = true;
            live.save(&cfg);
            switch_on();
            shared.ask(Command::JoinCode(code));
        }
        Order::Leave => shared.ask(Command::Leave),
        // Not through the queue: the net thread only reads it between two
        // sessions, and a refresh is no reason to drop one.
        Order::Refresh => shared.ask_lobbies(),
        Order::Enabled(on) => {
            // Already so: nothing to do, and no session dropped for it.
            if live.config().enabled != on {
                shared.ask(Command::Enabled(on));
            }
        }
        Order::WelcomeDone => shared.update(|s| s.account.play()),
        Order::Buy { item, arg, save } => {
            let status = shared.status();
            crate::shop::check_buy(&status.account, status.connected, &item, &arg)?;
            shared.ask_account(AccountAsk::Buy { id: id.to_string(), item, arg, save });
        }
        Order::AdminMode(on) => {
            admin_only(shared)?;
            shared.ask_account(AccountAsk::AdminMode { on });
        }
        Order::AdminRefresh => {
            admin_only(shared)?;
            shared.ask_account(AccountAsk::AdminRefresh);
        }
        Order::AdminDo { cmd, uid, arg, text } => {
            admin_only(shared)?;
            let payload = crate::admin::payload(&cmd, &uid, &arg, &text)?;
            shared.ask_account(AccountAsk::AdminDo { id: id.to_string(), payload });
        }
        Order::Report { player, text } => {
            let status = shared.status();
            if !status.connected {
                return Err("not_connected".into());
            }
            shared.ask_account(AccountAsk::Report { player, text });
        }
        Order::PlaceUse => crate::places::press(),
        Order::DriveTo { x, y } => crate::places::drive_to(x as f32 / 10.0, y as f32 / 10.0),
        Order::Key { vk, ms } => crate::keys::hold(vk, ms),
        Order::EditorOpen => {
            // The look to go back to when nothing is saved on the server yet: the one on now.
            let current = crate::account::character(
                shared.local().map_or(0, |l| l.model),
                shared.local_outfit().as_deref(),
                shared.local_shape().as_ref(),
                shared.local_face().as_ref(),
            );
            shared.update(|s| crate::preview::open(&mut s.account, current));
        }
        Order::EditorCancel | Order::EditorClose => {
            let cancel = order == Order::EditorCancel;
            let back = shared
                .update_with(|s| if cancel { crate::preview::cancel(&mut s.account) } else { crate::preview::close(&mut s.account) })
                .flatten();
            if let Some(look) = back {
                shared.set_restore(&crate::account::Look::parse(&look));
            }
        }
        Order::SaveCharacter => {
            let status = shared.status();
            if !status.connected {
                return Err("not_connected".into());
            }
            // LinkoArts: an animal's or a child's look is not saved (`crate::looks`).
            if crate::looks::forbidden(shared.local().map_or(0, |l| l.model)) {
                crate::chat::local("warn", "Облик", crate::looks::REFUSED);
                return Err("forbidden_look".into());
            }
            match status.account.edit() {
                crate::account::Edit::Local => return Err("not_signed_in".into()),
                crate::account::Edit::Paid => return Err("pay_first".into()),
                _ => {}
            }
            if status.account.waiting.iter().any(|(_, op)| op == "character_save") {
                return Err("busy".into());
            }
            // LinkoArts: a uniform is not the player's look (`crate::uniform`).
            if crate::uniform::on() {
                return Err("uniform_on".into());
            }
            shared.ask_account(AccountAsk::SaveCharacter { id: id.to_string() });
        }
        Order::LookUse { look } => {
            let status = shared.status();
            if !status.connected {
                return Err("not_connected".into());
            }
            if !status.in_world {
                return Err("not_in_world".into());
            }
            if crate::rp::is_down() {
                return Err("downed".into());
            }
            if crate::rp::jail_now(std::time::Instant::now()).is_some() {
                return Err("jailed".into());
            }
            // LinkoArts: in uniform, the shift's end puts the look back (`crate::uniform`).
            if crate::uniform::on() {
                return Err("uniform_on".into());
            }
            if shared.local().is_some_and(|l| l.vehicle.is_some() || l.seat.is_some()) {
                return Err("in_vehicle".into());
            }
            crate::lookbook::order(id, look, std::time::Instant::now())?;
        }
        Order::SwitchLead => {
            if !shared.status().in_world {
                return Err("not_in_world".into());
            }
            crate::lead::order(id)?;
        }
        Order::SpawnPoint => {
            let status = shared.status();
            if !status.connected {
                return Err("not_connected".into());
            }
            if !status.in_world {
                return Err("not_in_world".into());
            }
            crate::progress::ask_spawn_home(std::time::Instant::now())?;
        }
        Order::Chat { ch, text } => {
            if !shared.status().connected {
                return Err("not_connected".into());
            }
            crate::chat::send(&ch, &text)?;
        }
        Order::Rp { cmd, fields } => {
            // Signed in on an RP server is enough: a character is made before any lobby.
            if !shared.status().connected && !crate::rp::is_rp() {
                return Err("not_connected".into());
            }
            crate::rp::order(&cmd, &fields, id, std::time::Instant::now())?;
        }
        Order::Voice { cmd, fields } => crate::voice_net::order(&cmd, &fields)?,
        Order::Login => {
            if !live.config().enabled {
                shared.ask(Command::Enabled(true));
            }
            // A new dial, which signs in with what the file says now.
            shared.ask(Command::Redial);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;
    use crate::share::Room;
    use std::path::PathBuf;

    fn order(text: &str) -> Result<Order, String> {
        parse(text).expect("a request").order
    }

    /// LinkoArts: the RP voice's orders go to `crate::voice_net` with their fields.
    #[test]
    fn a_voice_order_is_read_with_its_fields() {
        assert_eq!(
            order("id=1\ncommand=voice_mic\nvalue=on\n"),
            Ok(Order::Voice { cmd: "voice_mic".into(), fields: vec![("value".into(), "on".into())] })
        );
        assert_eq!(
            order("id=2\ncommand=call\nnumber=123456\n"),
            Ok(Order::Voice { cmd: "call".into(), fields: vec![("number".into(), "123456".into())] })
        );
    }

    #[test]
    fn each_command_is_read() {
        assert_eq!(order("id=1\ncommand=create_private\n"), Ok(Order::Create { public: false }));
        assert_eq!(order("id=1\ncommand=create_public\n"), Ok(Order::Create { public: true }));
        assert_eq!(order("id = 1\ncommand = join_code\ncode = abc-234\n"), Ok(Order::JoinCode("ABC234".into())));
        assert_eq!(
            order("id = 1733850000123\ncommand = join_room\nroom = public::abc\nnode = rs-eu-fr-one\n"),
            Ok(Order::JoinRoom { room: "public::abc".into(), node: "rs-eu-fr-one".into() })
        );
        assert_eq!(
            order("id=1\ncommand=join_room\nroom=abc\n"),
            Ok(Order::JoinRoom { room: "public::abc".into(), node: String::new() })
        );
        assert_eq!(order("id=1\ncommand=leave\n"), Ok(Order::Leave));
        assert_eq!(
            order("id=1\ncommand=join_server\nserver=95.12.34.56:7790\ncode=linko1\n"),
            Ok(Order::JoinServer { server: "95.12.34.56:7790".into(), code: "LINKO1".into() })
        );
        assert!(order("id=1\ncommand=join_server\nserver=a b\ncode=LINKO1\n").is_err());
        // LinkoArts: a server behind MurCHAT's web server, by its whole address.
        assert_eq!(
            order("id=1\ncommand=join_server\nserver=https://linkoarst-murchat.ru/linkoarts/online\ncode=online\n"),
            Ok(Order::JoinServer { server: "https://linkoarst-murchat.ru/linkoarts/online".into(), code: "ONLINE".into() })
        );
        assert!(order("id=1\ncommand=join_server\nserver=https://x.ru/a b\ncode=ONLINE\n").is_err());
        assert_eq!(order("id=1\ncommand=refresh\n"), Ok(Order::Refresh));
        assert_eq!(order("id=1\ncommand=enabled\nvalue=1\n"), Ok(Order::Enabled(true)));
        assert_eq!(order("id=1\ncommand=enabled\nvalue=0\n"), Ok(Order::Enabled(false)));
        // A note after a value is not part of it.
        assert_eq!(
            parse("id=9   ; new each time\ncommand=join_code\t; F10\ncode=ABC234 ;x\n"),
            Some(Request { id: "9".into(), order: Ok(Order::JoinCode("ABC234".into())) })
        );
        // Windows line ends, a BOM, a section, comments and case are all fine.
        assert_eq!(
            parse("\u{feff}[command]\r\n# F10\r\nID=7\r\nCommand=\"Create_Public\"\r\n"),
            Some(Request { id: "7".into(), order: Ok(Order::Create { public: true }) })
        );
    }

    #[test]
    fn a_bad_order_is_answered_with_why() {
        assert_eq!(order("id=1\ncommand=join_code\ncode=ABC\n"), Err("bad code".into()));
        assert_eq!(order("id=1\ncommand=join_room\n"), Err("no room".into()));
        assert_eq!(order("id=1\ncommand=enabled\nvalue=maybe\n"), Err("bad value".into()));
        assert_eq!(order("id=1\ncommand=fly\n"), Err("unknown command".into()));
        assert_eq!(order("id=1\n"), Err("no command".into()));
    }

    #[test]
    fn junk_is_ignored() {
        assert_eq!(parse(""), None);
        assert_eq!(parse("command=leave\n"), None); // no id: nobody to answer
        assert_eq!(parse("garbage \u{0} \n=\n"), None);
        assert_eq!(parse(&format!("id={}\ncommand=leave\n", "9".repeat(65))), None);
        let mut commands = Commands::new();
        assert_eq!(commands.take("not an ini file at all"), None);
    }

    #[test]
    fn a_repeated_id_is_obeyed_once() {
        let mut commands = Commands::new();
        let first = commands.take("id=5\ncommand=leave\n").expect("new");
        assert_eq!(first.order, Ok(Order::Leave));
        assert_eq!(commands.take("id=5\ncommand=leave\n"), None);
        assert_eq!(commands.take("id=5\ncommand=create_public\n"), None);
        assert!(commands.take("id=6\ncommand=leave\n").is_some());
        // Junk in between does not make the last id new again.
        assert_eq!(commands.take("junk"), None);
        assert_eq!(commands.take("id=6\ncommand=leave\n"), None);
    }

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("kerosene-multi-control-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::create_dir_all(&dir);
        dir
    }

    #[test]
    fn the_file_is_obeyed_answered_and_deleted() {
        let dir = temp("poll");
        let live = Live::new(dir.join("settings.ini"), dir.join("status.ini"), Config::default());
        let shared = Shared::new();
        let mut commands = Commands::new();
        let file = dir.join("command.ini");

        assert!(!commands.poll(&live, &shared)); // no file
        std::fs::write(&file, "id=41\ncommand=create_public\n").unwrap();
        assert!(commands.poll(&live, &shared));
        assert!(!file.exists());
        assert_eq!(shared.status().command, "41:ok");
        // The mod was off: switched on first, then the lobby.
        assert_eq!(
            shared.take_commands(),
            vec![Command::Enabled(true), Command::Create { public: true }]
        );

        // The same id again: deleted, not obeyed, the answer unchanged.
        std::fs::write(&file, "id=41\ncommand=leave\n").unwrap();
        assert!(!commands.poll(&live, &shared));
        assert!(!file.exists());
        assert!(shared.take_commands().is_empty());
        assert_eq!(shared.status().command, "41:ok");

        std::fs::write(&file, "id=42\ncommand=join_code\ncode=12\n").unwrap();
        assert!(commands.poll(&live, &shared));
        assert_eq!(shared.status().command, "42:error:bad code");
        assert!(shared.take_commands().is_empty());

        // A refresh asks the listing thread, not the session.
        std::fs::write(&file, "id=43\ncommand=refresh\n").unwrap();
        assert!(commands.poll(&live, &shared));
        assert!(shared.take_lobby_ask());
        assert!(shared.take_commands().is_empty());

        // A listed lobby that is full is refused; a listed one lends its node.
        shared.set_rooms(
            vec![
                Room { id: "public::full".into(), node: "n1".into(), full: true, ..Room::default() },
                Room { id: "public::open".into(), node: "n2".into(), ..Room::default() },
            ],
            String::new(),
        );
        std::fs::write(&file, "id=44\ncommand=join_room\nroom=public::full\nnode=n1\n").unwrap();
        assert!(commands.poll(&live, &shared));
        assert_eq!(shared.status().command, "44:error:full");
        std::fs::write(&file, "id=45\ncommand=join_room\nroom=public::open\n").unwrap();
        assert!(commands.poll(&live, &shared));
        assert_eq!(shared.status().command, "45:ok");
        assert_eq!(
            shared.take_commands().last(),
            Some(&Command::JoinRoom { id: "public::open".into(), node: "n2".into() })
        );

        // Junk is deleted and answers nothing.
        std::fs::write(&file, "hello").unwrap();
        assert!(!commands.poll(&live, &shared));
        assert!(!file.exists());
        assert!(!dir.join("command.ini.taken").exists());
        assert_eq!(shared.status().command, "45:ok");

        // Left behind while the game was not running: answered, not obeyed.
        std::fs::write(&file, "id=46\ncommand=leave\n").unwrap();
        let old = std::time::SystemTime::now() - Duration::from_secs(120);
        std::fs::File::options().write(true).open(&file).unwrap().set_modified(old).unwrap();
        assert!(commands.poll(&live, &shared));
        assert_eq!(shared.status().command, "46:error:stale");
        assert!(shared.take_commands().is_empty());
    }

    #[test]
    fn switching_to_what_it_already_is_drops_nothing() {
        let live = Live::new(PathBuf::new(), PathBuf::new(), Config { enabled: true, ..Config::default() });
        let shared = Shared::new();
        let epoch = shared.epoch();
        assert_eq!(obey(Order::Enabled(true), &live, &shared), Ok(()));
        assert!(shared.take_commands().is_empty());
        assert_eq!(shared.epoch(), epoch);
        // On already: a join is just the join.
        assert_eq!(obey(Order::JoinCode("ABC234".into()), &live, &shared), Ok(()));
        assert_eq!(shared.take_commands(), vec![Command::JoinCode("ABC234".into())]);
        assert_eq!(obey(Order::Enabled(false), &live, &shared), Ok(()));
        assert_eq!(shared.take_commands(), vec![Command::Enabled(false)]);
    }

    #[test]
    fn the_welcome_pages_orders_are_read() {
        assert_eq!(order("id=1\ncommand=welcome_done\n"), Ok(Order::WelcomeDone));
        assert_eq!(order("id=1\ncommand=play\n"), Ok(Order::WelcomeDone));
        assert_eq!(order("id=1\ncommand=buy\nitem=character_edit\n"), Ok(Order::Buy { item: "character_edit".into(), arg: String::new(), save: false }));
        assert_eq!(order("id=1\ncommand=buy\nitem=character_edit\nsave=1\n"), Ok(Order::Buy { item: "character_edit".into(), arg: String::new(), save: true }));
        assert_eq!(order("id=1\ncommand=buy\nitem=spawn_car\narg=banshee\n"), Ok(Order::Buy { item: "spawn_car".into(), arg: "banshee".into(), save: false }));
        assert_eq!(order("id=1\ncommand=buy\nitem=spawn_car\narg=a;b\n"), Err("bad arg".into()));
        assert_eq!(order("id=1\ncommand=admin_mode\nvalue=on\n"), Ok(Order::AdminMode(true)));
        assert_eq!(order("id=1\ncommand=admin_mode\nvalue=off\n"), Ok(Order::AdminMode(false)));
        assert_eq!(order("id=1\ncommand=admin_refresh\n"), Ok(Order::AdminRefresh));
        assert_eq!(
            order("id=1\ncommand=admin_do\ncmd=ban\nuid=u1\narg=7d\ntext=читы ;)\n"),
            Ok(Order::AdminDo { cmd: "ban".into(), uid: "u1".into(), arg: "7d".into(), text: "читы ;)".into() })
        );
        assert_eq!(order("id=1\ncommand=admin_do\ncmd=ban\nuid=u1\n"), Err("bad_arg".into()));
        assert_eq!(order("id=1\ncommand=editor_open\n"), Ok(Order::EditorOpen));
        let key = |vk: &str, ms: &str| key_order(&[("vk".into(), vk.into()), ("ms".into(), ms.into())]);
        assert_eq!(key("48", "2200"), Ok(Order::Key { vk: 0x48, ms: 2200 }));
        assert_eq!(key("0xdb", "150"), Ok(Order::Key { vk: 0xDB, ms: 150 }));
        assert_eq!(key("h", "2200"), Err("bad vk or ms".into()));
        assert_eq!(key("48", "0"), Err("bad vk or ms".into()));
        // Research only: off unless LINKOARTS_TEST_ORDERS=1 is in the game's environment.
        if !crate::places::test_orders() {
            assert_eq!(order("id=1\ncommand=place_use\n"), Err("test orders are off".to_string()));
            assert_eq!(order("id=1\ncommand=key\nvk=48\nms=2200\n"), Err("test orders are off".to_string()));
        }
        assert_eq!(order("id=1\ncommand=report\nplayer=Ann\ntext=cheats\n"), Ok(Order::Report { player: "Ann".into(), text: "cheats".into() }));
        assert_eq!(order("id=1\ncommand=report\n"), Err("bad player".into()));
        assert_eq!(order("id=1\ncommand=editor_cancel\n"), Ok(Order::EditorCancel));
        assert_eq!(order("id=1\ncommand=editor_close\n"), Ok(Order::EditorClose));
        assert_eq!(order("id=1\ncommand=buy\n"), Err("bad item".into()));
        assert_eq!(order("id=1\ncommand=buy\nitem=a b\n"), Err("bad item".into()));
        assert_eq!(order("id=1\ncommand=character_save\n"), Ok(Order::SaveCharacter));
        assert_eq!(order("id=1\ncommand=login\n"), Ok(Order::Login));
        assert_eq!(order("id=1\ncommand=spawn_point\n"), Ok(Order::SpawnPoint));
        assert_eq!(
            order("id=1\ncommand=chat\nch=near\ntext=привет ;) всем\n"),
            Ok(Order::Chat { ch: "near".into(), text: "привет ;) всем".into() })
        );
        assert_eq!(order("id=1\ncommand=chat\ntext=\n"), Err("chat_empty".into()));
        assert_eq!(order("id=1\ncommand=chat\nch=team\ntext=x\n"), Err("bad_channel".into()));
        // LinkoArts: Home's «Сменить персонажа».
        assert_eq!(order("id=4\ncommand=switch_lead\n"), Ok(Order::SwitchLead));
        assert_eq!(order("id=8\ncommand=look_use\nlook=12\n"), Ok(Order::LookUse { look: 12 }));
        // A single-player start keeps Home's Jason or Lucia only (and switching off, leaving).
        assert!(!online_order(&Order::SwitchLead) && !online_order(&Order::Enabled(false)) && !online_order(&Order::Leave));
        assert!(online_order(&Order::Enabled(true)) && online_order(&Order::JoinServer { server: "x:1".into(), code: "ONLINE".into() }));
        assert!(online_order(&Order::Create { public: false }) && online_order(&Order::LookUse { look: 1 }));
        assert_eq!(order("id=9\ncommand=look_use\nlook=x\n"), Err("bad look".into()));
        // LinkoArts: an RP window's order: its own fields kept for `crate::rp::order`.
        assert_eq!(
            order("id=5\ncommand=rp_offer_answer\noffer=9\nyes=1\n"),
            Ok(Order::Rp { cmd: "rp_offer_answer".into(), fields: vec![("offer".into(), "9".into()), ("yes".into(), "1".into())] })
        );
        // F10 writes the order's id first, then the order's own keys: an `id` among them (a
        // business, a property), an `item`, a `uid`, a `text` are the order's fields.
        let asked = parse("id = 1797300000123\r\ncommand = rp_goods_buy\r\nid = shop_ocean\r\ngood = medkit\r\nqty = 2\r\n").unwrap();
        assert_eq!(asked.id, "1797300000123");
        assert_eq!(
            asked.order,
            Ok(Order::Rp { cmd: "rp_goods_buy".into(), fields: vec![("id".into(), "shop_ocean".into()), ("good".into(), "medkit".into()), ("qty".into(), "2".into())] })
        );
        assert_eq!(
            order("id=7\ncommand=rp_item_use\nitem=medkit\n"),
            Ok(Order::Rp { cmd: "rp_item_use".into(), fields: vec![("item".into(), "medkit".into())] })
        );
        assert_eq!(
            order("id=8\ncommand=rp_sms\nuid=u2\nto=654321\ntext=Где ты; жду\n"),
            Ok(Order::Rp { cmd: "rp_sms".into(), fields: vec![("uid".into(), "u2".into()), ("to".into(), "654321".into()), ("text".into(), "Где ты; жду".into())] })
        );
        assert_eq!(
            order("id=6\ncommand=rp_char_create\nfirst_name=Иван\nlast_name=Петров\nborn=1990-05-12\nsex=m\n"),
            Ok(Order::Rp {
                cmd: "rp_char_create".into(),
                fields: vec![("first_name".into(), "Иван".into()), ("last_name".into(), "Петров".into()), ("born".into(), "1990-05-12".into()), ("sex".into(), "m".into())]
            })
        );
    }

    #[test]
    fn f10_joins_a_server_only_on_its_own_saves() {
        let rp = "https://linkoarst-murchat.ru/linkoarts/rp/nodes.json";
        let official = "https://linkoarst-murchat.ru/linkoarts/online/nodes.json";
        assert_eq!(saves_allow(Some("rp"), rp), Ok(()));
        assert_eq!(saves_allow(Some("online"), official), Ok(()));
        assert_eq!(saves_allow(Some("online"), "http://95.12.34.56:7790/nodes.json"), Ok(()));
        assert_eq!(saves_allow(Some("online"), rp), Err("saves_profile".into()), "the official one's saves, to RP");
        assert_eq!(saves_allow(Some("rp"), official), Err("saves_profile".into()));
        assert_eq!(saves_allow(Some(""), official), Err("saves_profile".into()), "single player's saves");
        assert_eq!(saves_allow(None, official), Ok(()), "an older launcher: warned, not refused");
        assert_eq!(saves_allow(None, rp), Err("saves_profile".into()), "but never RP on the story's saves");
    }

    #[test]
    fn a_purchase_or_a_save_is_refused_here_when_it_cannot_be_done() {
        use crate::account::Welcome;
        use serde_json::json;
        let live = Live::new(PathBuf::new(), PathBuf::new(), Config { enabled: true, ..Config::default() });
        let shared = Shared::new();
        let buy = || obey_with(Order::Buy { item: "character_edit".into(), arg: String::new(), save: true }, "7", &live, &shared);
        let save = || obey_with(Order::SaveCharacter, "8", &live, &shared);
        assert_eq!(buy(), Err("not_connected".into()));
        shared.update(|s| {
            s.connected = true;
            s.account.greet(Welcome::parse(&json!({ "server": "S", "accounts": "required", "shop": [{ "id": "character_edit", "price": 50 }] })), "k");
        });
        assert_eq!(buy(), Err("not_signed_in".into()));
        assert_eq!(save(), Err("not_signed_in".into()));
        // A new player: the first look is free, nothing to buy.
        shared.update(|s| {
            s.account.signed_in(&json!({ "name": "Linko", "profile": { "character": null } }));
        });
        assert_eq!(buy(), Err("not_needed".into()));
        assert_eq!(save(), Ok(()));
        assert_eq!(shared.take_account_asks(), vec![AccountAsk::SaveCharacter { id: "8".into() }]);
        // With a character saved, a change is paid for first.
        shared.update(|s| s.account.profile.as_mut().unwrap().character = Some(json!({ "v": 1 })));
        assert_eq!(save(), Err("pay_first".into()));
        assert_eq!(obey_with(Order::Buy { item: "hat".into(), arg: String::new(), save: false }, "9", &live, &shared), Err("unknown_item".into()));
        assert_eq!(buy(), Ok(()));
        assert_eq!(
            shared.take_account_asks(),
            vec![AccountAsk::Buy { id: "7".into(), item: "character_edit".into(), arg: String::new(), save: true }]
        );
        // The admin mode is an admin's.
        assert_eq!(obey(Order::AdminMode(true), &live, &shared), Err("not_admin".into()));
        shared.update(|s| s.account.signed.as_mut().unwrap().role = "admin".into());
        assert_eq!(obey(Order::AdminMode(true), &live, &shared), Ok(()));
        assert_eq!(shared.take_account_asks(), vec![AccountAsk::AdminMode { on: true }]);
        // The editor: a preview of the look, and «Отмена» puts the saved one back on.
        shared.set_local_outfit(vec![9]);
        shared.update(|s| s.account.profile.as_mut().unwrap().character = Some(json!({ "v": 1, "w": ["1"] })));
        assert_eq!(obey(Order::EditorOpen, &live, &shared), Ok(()));
        assert!(shared.previewing());
        assert_eq!(shared.outfit_out(), None, "nothing of the new look goes to the lobby");
        assert_eq!(obey(Order::EditorCancel, &live, &shared), Ok(()));
        assert!(!shared.previewing());
        assert_eq!(shared.restore_outfit(), Some(vec![1]), "the saved clothes go back on");
        assert_eq!(shared.outfit_out(), Some(vec![1]), "and are what the lobby sees");
        // «Играть» answers the greeting.
        assert!(shared.status().account.welcome_pending);
        assert_eq!(obey(Order::WelcomeDone, &live, &shared), Ok(()));
        assert!(!shared.status().account.welcome_pending);
        // Signing in again dials again.
        assert_eq!(obey(Order::Login, &live, &shared), Ok(()));
        assert_eq!(shared.take_commands(), vec![Command::Redial]);
    }
}
