//! The connection: node list, lobby, and the relay loop.
//!
//! One thread owns the socket and does everything blocking; the script fiber
//! only reads and writes the [`Shared`] state. A disconnect is never fatal:
//! the loop backs off and dials again.

use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::account::{self, Accounts, Kind, Welcome};
use crate::config::Config;
use crate::entities::Seen;
use crate::live::Live;
use crate::netio::{self, Url};
use crate::proto::{self, Gun, Lobby, LobbiesResponse, Message, Node, NodesResponse, Shot, State};
use crate::share::{AccountAsk, Command, Peer, Room, Shared};
use crate::ws::{Event, Ws};

/// Where the net thread writes what happened.
pub type Log = Arc<dyn Fn(&str) + Send + Sync>;

/// What a session returns when the settings file changed under it: not a
/// failure, and no line to log as one.
const CHANGED: &str = "settings changed";

/// The role of the player whose lobby it is.
const HOST: &str = "host";

/// What the player chose (LinkoArts: F10's `command.ini`), on top of the
/// settings file.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
enum Target {
    /// Whatever `settings.ini` says: a code to join, a room, or create one.
    #[default]
    Auto,
    /// Create our own lobby: public (listed, no code) or private (with one).
    Create { public: bool },
    /// Join a private lobby by its 6-character code.
    JoinCode(String),
    /// Join a listed lobby by its id, on the node that hosts it.
    JoinRoom { id: String, node: String },
    /// Stay out of every lobby.
    Idle,
}

/// The menu's wishes, kept across sessions: a rename drops the socket and
/// dials the same lobby again, so what was asked has to outlive the session.
#[derive(Debug, Default)]
struct Want {
    name: Option<String>,
    target: Option<Target>,
    /// The target is a rejoin after a rename: a lobby that is gone stops it
    /// instead of (re)creating one.
    rejoin: bool,
    /// Stop dialling until the page says otherwise.
    idle: bool,
    /// LinkoArts: the lobby this game made, to go back to after a drop (its
    /// code or room), with the settings' [`lobby_key`] it was made under.
    /// Without it a dropped host made a new lobby at every reconnect and lost
    /// everyone in the old one.  Any order from F10, or a lobby setting
    /// changed in the file, lets it go.
    made: Option<(Target, String)>,
}

/// LinkoArts: the settings a session is dialled with.  A change of any other
/// (the status line, the names, the rate, what is taken at the next start)
/// leaves the session as it is: F10 writes those into the same file, and every
/// click on them used to drop the player out of the lobby for a moment.
pub(crate) fn dial_key(cfg: &Config) -> String {
    format!(
        "{}|{}|{}|{}|{}|{}|{}|{}|{}|{}",
        cfg.enabled,
        cfg.nodes_url,
        cfg.game_id,
        cfg.node_id,
        cfg.max_players,
        cfg.name,
        cfg.lobby_code,
        cfg.lobby_public,
        cfg.lobby_room,
        cfg.lobby_node,
    )
}

/// [`dial_key`] without the name: a new name goes back to the same lobby.
fn lobby_key(cfg: &Config) -> String {
    dial_key(&Config { name: String::new(), ..cfg.clone() })
}

/// The lobbies a target makes rather than joins.
fn creates(target: &Target, cfg: &Config) -> bool {
    matches!(target, Target::Create { .. })
        || (matches!(target, Target::Auto) && cfg.lobby_room.is_empty() && cfg.lobby_code.is_empty())
}

/// A target for the log.
fn describe(target: &Target) -> String {
    match target {
        Target::JoinCode(code) => format!("code {code}"),
        Target::JoinRoom { id, .. } => format!("public lobby {id}"),
        other => format!("{other:?}"),
    }
}

/// What goes back to a lobby just made: its code, else its room.
fn back_to(joined: &Joined) -> Option<Target> {
    if !joined.code.is_empty() {
        Some(Target::JoinCode(joined.code.clone()))
    } else if !joined.room.is_empty() {
        Some(Target::JoinRoom { id: joined.room.clone(), node: joined.node_id.clone() })
    } else {
        None
    }
}

impl Want {
    /// The settings, with what the page changed on top.  LinkoArts: the switch
    /// is the file's alone (an order to switch writes it there), so LinkoArts
    /// Launcher turning it off in the file is obeyed after F10 turned it on.
    fn effective(&self, cfg: &Config) -> Config {
        let mut cfg = cfg.clone();
        if let Some(name) = &self.name {
            cfg.name = name.clone();
        }
        cfg
    }

    /// One menu action.  Every change of lobby drops the session by bumping
    /// the shared epoch; the relay loop is what notices.
    fn apply(&mut self, command: Command, shared: &Shared, live: &Live, log: &Log) {
        if command != Command::Refresh {
            self.made = None;
        }
        match command {
            Command::Enabled(on) => {
                // LinkoArts: switching off forgets the lobby asked for; on
                // again, the mod does what `settings.ini` says.
                if !on {
                    self.target = None;
                    self.rejoin = false;
                    self.idle = false;
                }
                let mut cfg = live.config();
                cfg.enabled = on;
                live.save(&cfg);
                shared.bump_epoch();
                (log)(&format!("multi: {}", if on { "switched on" } else { "switched off" }));
            }
            Command::Name(name) => {
                // Play under the new name, in the lobby we are in: a private
                // lobby is rejoined by its code, a public one by its id.
                let status = shared.status();
                self.name = Some(name.clone());
                // In a lobby: rejoin that one.  Out of every lobby: stay out,
                // renaming is not a reason to create one nobody asked for.
                self.target = if !status.code.is_empty() {
                    Some(Target::JoinCode(status.code.clone()))
                } else if !status.room.is_empty() {
                    Some(Target::JoinRoom { id: status.room.clone(), node: status.node_id.clone() })
                } else if self.idle {
                    Some(Target::Idle)
                } else {
                    None
                };
                self.rejoin = self.target.is_some();
                self.idle = false;
                let mut cfg = live.config();
                cfg.name = name.clone();
                live.save(&cfg);
                shared.bump_epoch();
                (log)(&format!("multi: renaming to {name}; rejoining the lobby"));
            }
            Command::Create { public } => {
                self.target = Some(Target::Create { public });
                self.rejoin = false;
                self.idle = false;
                // LinkoArts: kept in the file, so a restart does the same.
                remember_lobby(live, |cfg| {
                    cfg.lobby_public = public;
                });
                shared.bump_epoch();
                (log)(&format!(
                    "multi: creating a {} lobby",
                    if public { "public" } else { "private" }
                ));
            }
            Command::JoinCode(code) => {
                remember_lobby(live, |cfg| cfg.lobby_code = code.clone());
                self.target = Some(Target::JoinCode(code));
                self.rejoin = false;
                self.idle = false;
                shared.bump_epoch();
            }
            Command::JoinRoom { id, node } => {
                remember_lobby(live, |cfg| {
                    cfg.lobby_room = id.clone();
                    cfg.lobby_node = node.clone();
                });
                self.target = Some(Target::JoinRoom { id, node });
                self.rejoin = false;
                self.idle = false;
                shared.bump_epoch();
            }
            Command::Leave => {
                // LinkoArts: the lobby left is not the one a restart goes back to.
                remember_lobby(live, |_| {});
                self.target = Some(Target::Idle);
                self.rejoin = false;
                self.idle = true;
                shared.bump_epoch();
            }
            Command::Refresh => shared.ask_lobbies(),
            Command::Redial => {
                if self.target == Some(Target::Idle) {
                    self.target = None;
                }
                self.idle = false;
                self.rejoin = false;
                shared.bump_epoch();
                (log)("multi: dialling again to sign in");
            }
        }
    }
}

/// LinkoArts: writes the lobby the player chose into `settings.ini`, so a
/// restart goes back to it: every lobby field cleared, then `set`.
fn remember_lobby(live: &Live, set: impl FnOnce(&mut Config)) {
    let mut cfg = live.config();
    cfg.lobby_code.clear();
    cfg.lobby_room.clear();
    cfg.lobby_node.clear();
    cfg.lobby_public = false;
    set(&mut cfg);
    live.save(&cfg);
}

/// Connects, relays, and reconnects, for the life of the process.  The settings
/// are read again every round, so LinkoArts Launcher (or a hand edit) can switch
/// the mod off (nothing dialled, nothing drawn) or change the lobby under it;
/// F10's orders are queued in [`Shared`] and win over the file.
pub fn run(shared: Arc<Shared>, live: Arc<Live>, log: Log) -> ! {
    let listed = Arc::clone(&shared);
    let listing_live = Arc::clone(&live);
    let listing_log = Arc::clone(&log);
    let _ = std::thread::Builder::new()
        .name("multi-lobbies".into())
        .spawn(move || listing(listed, listing_live, listing_log));

    let mut want = Want::default();
    let mut backoff = 2u64;
    let mut was_on = false;
    // LinkoArts: «Нет входа на сервер» was said for this stretch without a token.
    let mut told_no_token = false;
    loop {
        // LinkoArts: a newer copy of the mod took over (`crate::unload`). This copy's session
        // ended (its epoch moved: the progress was sent as on any leaving); it lets go of the
        // connection, and the newer copy dials.
        if crate::unload::retired() {
            shared.update(|s| s.connected = false);
            crate::unload::let_go();
            (log)("multi: a newer copy of the mod took over (hot reload); this one left the lobby");
            crate::unload::park();
        }
        for command in shared.take_commands() {
            want.apply(command, &shared, &live, &log);
        }
        let mut cfg = want.effective(&live.config());
        // LinkoArts: a single-player start (`crate::saves::solo`): never online, whatever the file says.
        if crate::saves::solo() {
            cfg.enabled = false;
        }
        // LinkoArts: the public list once each time the mod is switched on
        // (at startup too), so F10 has one before it asks.
        if cfg.enabled && !was_on && live.has_lobbies_file() {
            shared.ask_lobbies();
        }
        was_on = cfg.enabled;
        if !cfg.enabled || want.idle {
            shared.update(|s| {
                s.enabled = cfg.enabled;
                s.connected = false;
                s.players.clear();
                s.role.clear();
                // Nothing of the lobby we just left stays behind: a stale code
                // would make the next rename look like a rejoin of it.
                s.code.clear();
                s.room.clear();
                s.lobby.clear();
                s.error.clear();
                s.account.offline();
                s.note = if crate::saves::solo() {
                    "Multi: одиночная игра (онлайн — из лаунчера)".into()
                } else if cfg.enabled {
                    "Multi: out of the lobby (F10 > Linkomods > Party)".into()
                } else {
                    "Multi: off (F10 > Linkomods > Party)".into()
                };
            });
            shared.clear_peers();
            crate::peer_looks::clear();
            crate::emotes::clear();
            shared.forget_saved_face();
            shared.set_world(None);
            shared.clear_remotes();
            crate::street::reset();
            // LinkoArts: out of the server: nothing of its RP stays (`crate::rp`).
            crate::rp::reset();
            crate::story::left();
            crate::money::left();
            crate::rpranks::reset();
            backoff = 2;
            std::thread::sleep(Duration::from_millis(200));
            continue;
        }
        shared.update(|s| s.enabled = true);
        let started = Instant::now();
        let mut target = want.target.clone().unwrap_or_default();
        // LinkoArts: a lobby this game made goes on being the one dialled, as
        // long as nothing asked for another.
        if let Some((again, key)) = want.made.clone() {
            if creates(&target, &cfg) && key == lobby_key(&live.config()) {
                (log)(&format!("multi: back to the lobby this game made ({})", describe(&again)));
                target = again;
            } else {
                want.made = None;
            }
        }
        let epoch = shared.epoch();
        let mut no_token = false;
        let ended = session(&shared, &cfg, &target, &mut want, &live, &log, epoch);
        crate::rpstart::lost();
        if let Err(why) = ended {
            if why == CHANGED {
                // The menu asked for another lobby (or the settings file
                // changed under us): drop this session and dial the next one
                // straight away, with no backoff and no wait in between.
                backoff = 2;
                shared.update(|s| s.connected = false);
                continue;
            } else {
                (log)(&format!("multi: {why}"));
                // LinkoArts: a server that wants a newer release of the mod says so at once; it
                // will say the same until the launcher updates the mod, so ask far less often.
                // (Inside another dial's words too: «no node knows lobby X (mod_outdated: …)».)
                if why.contains("mod_outdated") || why.contains("pack_outdated") {
                    backoff = backoff.max(30);
                }
                // LinkoArts: a mod the server does not let in (`forbidden_mods`): it will say the same
                // until the game is started again with other mods; the player is told once a dial.
                if forbidden_mods(&why) {
                    backoff = backoff.max(60);
                    let text = why.split_once("forbidden_mods: ").map_or(why.as_str(), |(_, t)| t).trim_end_matches(')');
                    crate::chat::local("bad", "Посторонние моды", text);
                    // Shown out of a lobby too (`[account] auth_error`, `auth_message`).
                    let text: String = text.chars().take(200).collect();
                    shared.update(|st| {
                        st.account.auth_error = "forbidden_mods".into();
                        st.account.auth_message = text;
                    });
                }
                // LinkoArts: a server that wants a sign-in this game has not got waits for one
                // (a new `mur_token` from the launcher ends the wait at once); one that sent the
                // player away is not dialled again until F10 says so.
                if why.contains("auth_required") {
                    backoff = backoff.max(30);
                }
                // LinkoArts: no token at all: said once, and not dialled again until the settings
                // file (where the launcher writes one) or F10 says otherwise (`NO_TOKEN_WAIT`).
                no_token = has_no_token(&why);
                if no_token && !told_no_token {
                    told_no_token = true;
                    (log)("multi: no sign-in token: waiting for the launcher to write one");
                }
                let sent_away = sent_away(&why);
                if sent_away {
                    want.target = Some(Target::Idle);
                    want.rejoin = false;
                    want.idle = true;
                    want.made = None;
                }
                shared.update(|s| {
                    s.connected = false;
                    s.error = why.clone();
                    s.players.clear();
                    s.role.clear();
                    s.note = if no_token { format!("{NO_SIGN_IN_TITLE}: {NO_SIGN_IN_TEXT}") } else { format!("Multi: {why}") };
                    s.account.waiting.clear();
                });
                if sent_away {
                    continue;
                }
                shared.clear_peers();
                crate::peer_looks::clear();
                crate::emotes::clear();
                shared.set_world(None);
                shared.clear_remotes();
                crate::street::reset();
                // LinkoArts: the lobby this game made closed while we were out
                // (nobody stayed in it): the next round makes a new one.
                // (A sign-in that failed is said in the same words, and is not a closed lobby.)
                if want.made.is_some() && lobbies_gone(&why) && !no_token {
                    (log)("multi: the lobby this game made is closed; making a new one");
                    want.made = None;
                }
                // A rename keeps its lobby or stops: it never creates one in
                // its place, which is what the player asked not to happen.
                if want.rejoin && lobbies_gone(&why) && !no_token {
                    want.rejoin = false;
                    want.idle = true;
                    shared.update(|s| {
                        s.error = "the lobby is gone; pick one from the lobby list".into();
                        s.note = "Multi: the lobby is gone".into();
                    });
                }
            }
        } else {
            want.rejoin = false;
        }
        if !no_token {
            told_no_token = false;
        }
        // A session that lasted is not a failure loop: start the wait over.
        if started.elapsed() > Duration::from_secs(30) {
            backoff = 2;
        }
        let jitter = Duration::from_millis(u64::from((started.elapsed().subsec_nanos()) % 1000));
        let wait = if no_token { NO_TOKEN_WAIT } else { Duration::from_secs(backoff) + jitter };
        if !no_token {
            (log)(&format!("multi: retrying in {} s", wait.as_secs()));
        }
        shared.update(|s| s.connected = false);
        // LinkoArts: an order from F10 (or a settings change) ends the wait,
        // rather than sitting up to 30 s behind a failed dial.
        let (epoch, version) = (shared.epoch(), live.version());
        let until = Instant::now() + wait;
        while Instant::now() < until && shared.epoch() == epoch && live.version() == version && !crate::unload::retired() {
            std::thread::sleep(Duration::from_millis(100));
        }
        if shared.epoch() != epoch || live.version() != version {
            backoff = 2;
            continue;
        }
        backoff = (backoff * 2).min(30);
    }
}

/// The node list, as the public service publishes it.
pub fn fetch_nodes(url: &str) -> Result<Vec<Node>, String> {
    let url = Url::parse(url)?;
    let text = netio::http_get(&url).map_err(|e| format!("the node list: {e}"))?;
    let parsed: NodesResponse =
        serde_json::from_str(&text).map_err(|e| format!("the node list is not JSON: {e}"))?;
    if !parsed.success {
        return Err("the node list says it failed".into());
    }
    let data = parsed.data.ok_or("the node list is empty")?;
    if data.nodes.is_empty() {
        return Err("no node is published".into());
    }
    Ok(data.nodes)
}

/// Every node worth dialling, best first: the configured one alone, else the
/// official nodes from the one that names this game and carries the fewest
/// players.  Order matters: a lobby lives on the node that made it.
pub fn pick_all<'a>(nodes: &'a [Node], cfg: &Config) -> Result<Vec<&'a Node>, String> {
    let usable: Vec<&Node> = nodes
        .iter()
        .filter(|n| n.accepts(&cfg.game_id) && n.takes_anonymous())
        .collect();
    if usable.is_empty() {
        return Err(format!("no node takes {} with an anonymous lobby", cfg.game_id));
    }
    if !cfg.node_id.is_empty() {
        let node = usable
            .into_iter()
            .find(|n| n.id.eq_ignore_ascii_case(&cfg.node_id))
            .ok_or_else(|| format!("node {} is not in the list", cfg.node_id))?;
        return Ok(vec![node]);
    }
    let mut ordered = usable;
    ordered.sort_by_key(|n| {
        (
            u8::from(n.trust != "official"),
            u8::from(!n.names_game(&cfg.game_id)),
            n.current_players,
            u8::from(!n.region.starts_with("eu")),
            n.id.clone(),
        )
    });
    Ok(ordered)
}

/// The node to use first, out of [`pick_all`].
pub fn pick<'a>(nodes: &'a [Node], cfg: &Config) -> Result<&'a Node, String> {
    let ordered = pick_all(nodes, cfg)?;
    Ok(ordered.into_iter().next().expect("pick_all offers at least one node"))
}

fn session(
    shared: &Shared,
    cfg: &Config,
    target: &Target,
    want: &mut Want,
    live: &Live,
    log: &Log,
    epoch: u64,
) -> Result<(), String> {
    // LinkoArts: nothing an earlier connection's waits kept is this one's.
    drop(take_held());
    let nodes = fetch_nodes(&cfg.nodes_url)?;
    let version = live.version();
    let key = dial_key(&live.config());
    let mut order = pick_all(&nodes, cfg)?;
    // A public lobby lives on the node the list named: try that one first.
    // LinkoArts: one kept in `settings.ini` as well (`lobby_node`).
    let home = match target {
        Target::JoinRoom { node, .. } => node.as_str(),
        Target::Auto if !cfg.lobby_room.is_empty() => cfg.lobby_node.as_str(),
        _ => "",
    };
    if !home.is_empty() {
        order.sort_by_key(|n| u8::from(n.id != home));
    }
    let creates = creates(target, cfg);
    let code = match target {
        Target::JoinCode(code) => Some(code.clone()),
        Target::Auto if cfg.lobby_room.is_empty() => Some(cfg.lobby_code.clone()).filter(|c| !c.is_empty()),
        _ => None,
    };
    let mut failure = String::new();
    for node in order {
        match attach(shared, live, cfg, log, node, target, epoch) {
            Ok(mut joined) => {
                want.rejoin = false;
                // LinkoArts: a new lobby: the chat and notices of the last one are not shown.
                crate::chat::clear();
                crate::pack::remind();
                crate::admin::clear();
                if creates && let Some(again) = back_to(&joined) {
                    want.made = Some((again, lobby_key(&live.config())));
                }
                return relay(shared, cfg, live, log, &mut joined, version, &key, epoch);
            }
            Err(why) => {
                (log)(&format!("multi: {why}"));
                failure = why;
                // A lobby exists on the one node it was made on: another node
                // not knowing it is not a dead end, only a miss.  Creating one
                // has nothing to look for anywhere else.
                if creates {
                    break;
                }
            }
        }
    }
    match code {
        Some(code) => Err(format!("no node knows lobby {code} ({failure})")),
        None => Err(failure),
    }
}

/// One node's socket, said hello to and in the lobby.
struct Joined {
    ws: Ws,
    lobby: String,
    code: String,
    players: Vec<String>,
    /// LinkoArts: the lobby's places as the node said them (0: not said).
    max_players: u32,
    me: String,
    /// `"host"` when we created the lobby, `"client"` when we joined one:
    /// the host's game owns the world the others copy.
    role: String,
    /// The public lobby's id, when this is one; empty for a private lobby.
    room: String,
    /// The node's id, which a public lobby is rejoined by.
    node_id: String,
    /// The name we are in the lobby under.
    name: String,
    /// LinkoArts: when the server is next told what is loaded (`crate::modules`): the clock
    /// runs from the greeting, through the RP character's window, into the lobby.
    next_modules: Instant,
}

/// Dials one node, says who we are, and enters (or creates) the lobby.
fn attach(
    shared: &Shared,
    live: &Live,
    cfg: &Config,
    log: &Log,
    node: &Node,
    target: &Target,
    epoch: u64,
) -> Result<Joined, String> {
    let name = if node.name.is_empty() { node.id.clone() } else { node.name.clone() };
    (log)(&format!("multi: node {name} ({})", node.id));
    shared.update(|s| {
        s.node = name.clone();
        s.node_id = node.id.clone();
        s.error.clear();
    });

    let mut ws = Ws::connect(&Url::parse(&node.ws_url())?)?;
    // LinkoArts: the RP voice's connection goes to the same node (`crate::voice_net`).
    crate::voice_net::set_node(&node.url);
    let mut hello = json!({
        "version": proto::PROTOCOL,
        "build": crate::VERSION,
        // LinkoArts: which of our releases this is, for a server that lets in only new ones.
        "linkoarts": crate::linkoarts_release(),
        "game_id": cfg.game_id,
        "client_kind": "modded",
        "modded_client": true,
        // LinkoArts: the windows of Home the server may open (`crate::jobs`: the employers').
        "windows": crate::jobs::WINDOWS,
        // LinkoArts: one street for everyone (`crate::street`), for a server that has it.
        "street": crate::street::VERSION,
    });
    crate::street::reset();
    // LinkoArts: the RP pack on disk (`crate::pack`), for a server that wants a given one.
    if let Some(pack) = crate::pack::hello() {
        hello["pack"] = pack;
    }
    ws.send_text(&proto::envelope("hello", hello))?;
    let ack = wait_for(&mut ws, "hello_ack", Duration::from_secs(10))?;
    let answered = ack.text("node_id");
    if !answered.is_empty() && answered != node.id {
        return Err(format!("the node answered as {answered}, not {}", node.id));
    }

    // LinkoArts: a LinkoArts server's greeting, and its sign-in when it keeps accounts.
    greet(&mut ws, shared, live, cfg, &node.id, log)?;
    // Signed in: the lobby lists this player under the account's name.
    let signed = shared.status().account.signed.map(|s| s.name).filter(|n| !n.is_empty());
    let named;
    let cfg = match signed {
        Some(name) => {
            named = Config { name, ..cfg.clone() };
            &named
        }
        None => cfg,
    };

    // LinkoArts: what is loaded in the game, to a LinkoArts server only (it greeted us), before
    // any lobby (`crate::modules`).
    send_modules(&mut ws, shared, log)?;
    let mut next_modules = Instant::now() + MODULES_EVERY;
    // LinkoArts: an RP server lets no one into a lobby without a character (`no_character`):
    // the account's is taken, or made in the build's window first (`crate::rp`).
    if crate::rp::is_rp() && shared.status().account.signed.is_some() {
        character_first(&mut ws, shared, log, epoch, &mut next_modules)?;
    }
    // The menu changed its mind while we were shaking hands: drop this one.
    if epoch != shared.epoch() {
        return Err(CHANGED.into());
    }
    let entered = enter_lobby(&mut ws, cfg, target)?;
    shared.set_self_uid(&entered.uid);
    let role = if entered.created { "host" } else { "client" };
    if !entered.code.is_empty() {
        (log)(&format!(
            "multi: {role} of lobby {} ({} players)",
            entered.code,
            entered.players.len().max(1)
        ));
    } else {
        (log)(&format!(
            "multi: {role} of {} ({} players)",
            entered.lobby,
            entered.players.len().max(1)
        ));
    }
    Ok(Joined {
        ws,
        lobby: entered.lobby,
        code: entered.code,
        players: entered.players,
        max_players: entered.max_players,
        me: entered.me,
        role: role.into(),
        room: entered.room,
        node_id: node.id.clone(),
        name: entered.name,
        next_modules,
    })
}

/// Our state out, theirs in, until the socket dies or the settings change.
#[allow(clippy::too_many_arguments)]
fn relay(
    shared: &Shared,
    cfg: &Config,
    live: &Live,
    log: &Log,
    joined: &mut Joined,
    version: u64,
    key: &str,
    epoch: u64,
) -> Result<(), String> {
    let mut version = version;
    let Joined { ws, lobby, code, players, max_players, me, role, room, node_id, name, next_modules } = joined;
    shared.set_promoted(false);
    let (lobby_id, code, me, role) = (lobby.as_str(), code.as_str(), me.as_str(), role.as_str());
    let (room, node_id, name) = (room.as_str(), node_id.as_str(), name.as_str());
    shared.update(|s| {
        s.connected = true;
        s.lobby = lobby_id.to_string();
        s.code = code.to_string();
        s.room = room.to_string();
        s.node_id = node_id.to_string();
        s.name = name.to_string();
        s.players = players.clone();
        s.max_players = *max_players;
        s.role = role.to_string();
        s.error.clear();
        s.note = if !code.is_empty() {
            format!("Multi: lobby {code}")
        } else if !room.is_empty() {
            "Multi: public lobby".to_string()
        } else {
            "Multi: connected".to_string()
        };
        s.since = Some(Instant::now());
    });

    let mut period = Duration::from_millis(1000 / cfg.sync_hz.clamp(1, 30) as u64);
    let mut ent_period = Duration::from_millis(1000 / cfg.ent_hz.clamp(1, 10) as u64);
    let mut next_state = Instant::now();
    // LinkoArts: the forbidden look the player was last told of (`crate::looks`).
    let mut told_look = 0u64;
    let mut next_entities = Instant::now();
    let mut next_ping = Instant::now();
    let mut ping_ms = 0u32;
    // LinkoArts: what this player wears goes out when it changes, and every few seconds for
    // whoever joined since (`crate::outfit`).
    let mut outfit_sent = 0u64;
    let mut next_outfit = Instant::now();
    // The same for the body's shape (`crate::shape`).
    let mut shape_sent = 0u64;
    let mut next_shape = Instant::now();
    // And for the face (`crate::face`).
    let mut face_sent = 0u64;
    let mut next_face = Instant::now();
    // LinkoArts: the progress kept on the server (`crate::progress`), every 30 s and on leaving.
    let mut next_progress = Instant::now() + crate::progress::EVERY;
    let mut progress_said = false;
    // LinkoArts: what came while the lobby's answer was waited for ([`HELD_OPS`]).
    for text in take_held() {
        handle(shared, &text, players, &mut ping_ms, log)?;
    }
    loop {
        if shared.epoch() != epoch {
            (log)("multi: an order from F10; leaving this lobby for the one asked");
            send_progress(ws, shared, log, true);
            return Err(CHANGED.to_string());
        }
        // LinkoArts: the file changed.  Only a setting the session was dialled
        // with drops it; the rest (names, status line, rates) is taken in place.
        if live.version() != version {
            version = live.version();
            let now = live.config();
            if dial_key(&now) != key {
                send_progress(ws, shared, log, true);
                (log)("multi: the lobby settings changed in settings.ini; dialling again with them");
                return Err(CHANGED.to_string());
            }
            let (sync_hz, ent_hz) = (now.sync_hz.clamp(1, 30), now.ent_hz.clamp(1, 10));
            period = Duration::from_millis(1000 / sync_hz as u64);
            ent_period = Duration::from_millis(1000 / ent_hz as u64);
            (log)(&format!(
                "multi: settings.ini changed; still in the lobby (positions {sync_hz}/s, street {ent_hz}/s)"
            ));
        }
        let now = Instant::now();
        if now >= next_state {
            next_state = now + period;
            // LinkoArts: not before the way into an RP server's world (`crate::entry`): nobody sees them load.
            if let Some(local) = shared.local().filter(|_| !crate::rp::is_rp() || crate::entry::entered()) {
                // LinkoArts: a server that made this player the world's owner (`promote`).
                let role = if shared.promoted() { HOST } else { role };
                let mut packet =
                    State::alive(me, local.p, local.h, local.hp, local.alive).owned_by(role);
                // A player in a car sends the car, not just where he is in it:
                // the other side then draws a car instead of a pedestrian
                // chasing one at walking speed.
                if let Some(ride) = local.vehicle {
                    packet = packet.with_ride(ride);
                }
                // LinkoArts: a passenger in another player's car says whose and which seat.
                if let Some(seat) = local.seat.clone() {
                    packet = packet.with_seat(seat);
                }
                // What is in this player's hands, so the other side can put the
                // same gun in the puppet's: a player carrying a rifle reads as
                // one from across the street, not as a man with empty hands.
                packet = packet.with_gun(local.gun);
                // LinkoArts: an animal's or a child's look is not shown on our servers (`crate::looks`).
                let model = if crate::looks::forbidden(local.model) && shared.status().account.welcome.is_some() {
                    if told_look != local.model {
                        told_look = local.model;
                        (log)("multi: a look not taken on this server (an animal's or a child's)");
                        crate::chat::local("warn", "Облик", crate::looks::REFUSED);
                    }
                    0
                } else {
                    local.model
                };
                packet = packet.with_model(model);
                // LinkoArts: when the game had this player there, not when it is sent (`crate::glide`).
                packet.ts = crate::glide::stamp(local.at);
                // LinkoArts: knocked out on an RP server: the others draw this player lying.
                packet.dn = crate::rp::is_down();
                // LinkoArts: who is near, for the build's «передать наличные» (`crate::rp`).
                if crate::rp::is_rp() {
                    let near = shared
                        .peers()
                        .into_iter()
                        .map(|(uid, peer)| {
                            let d = ((peer.p[0] - local.p[0]).powi(2) + (peer.p[1] - local.p[1]).powi(2) + (peer.p[2] - local.p[2]).powi(2)).sqrt();
                            (uid, peer.name, d)
                        })
                        .collect();
                    crate::rp::set_near(near);
                }
                // The host's game owns the clock, the weather and the police;
                // the other clients copy them (see `game::follow`).
                if role == HOST
                    && let Some(world) = shared.local_world()
                {
                    packet = packet.with_world(world);
                }
                ws.send_text(&proto::envelope(
                    "relay",
                    json!({ "lobby_id": lobby_id, "data": packet.value() }),
                ))?;
            }
        }
        // The rounds fired since the last pass, on their own messages: a burst
        // is faster than the state rate, and a bullet that waited for the next
        // packet would land after the player had moved.
        for shot in shared.take_fired() {
            ws.send_text(&proto::envelope(
                "relay",
                json!({ "lobby_id": lobby_id, "data": shot.value() }),
            ))?;
        }
        // LinkoArts: what this game's shots took off other players, and who killed us (`crate::fight`).
        for (to, dm, w) in shared.take_hits() {
            ws.send_text(&proto::envelope(
                "relay",
                json!({ "lobby_id": lobby_id, "data": { "t": "d", "to": to, "dm": dm, "w": w } }),
            ))?;
        }
        for by in shared.take_killed_by() {
            ws.send_text(&proto::envelope(
                "relay",
                json!({ "lobby_id": lobby_id, "data": { "t": "k", "by": by } }),
            ))?;
        }
        // LinkoArts: F10's welcome page: a purchase, or the look saved as the character.
        for ask in shared.take_account_asks() {
            send_account_ask(ws, shared, ask, log)?;
        }
        // LinkoArts: what is loaded in the game, again now and then (`crate::modules`).
        if modules_due(now, next_modules) {
            send_modules(ws, shared, log)?;
        }
        // LinkoArts: the build's RP orders (`crate::rp`).
        while let Some((op, payload)) = crate::rp::take_outgoing() {
            (log)(&format!("multi: rp {op}"));
            ws.send_text(&proto::envelope(op, payload))?;
        }
        // LinkoArts: «Мои облики» (`crate::lookbook`): a look asked for, and a save once Modmee
        // wrote the look worn out (or did not in time).
        while let Some((op, payload)) = crate::lookbook::take_outgoing() {
            (log)(&format!("multi: {op}"));
            ws.send_text(&proto::envelope(op, payload))?;
        }
        crate::lookbook::expire(now);
        if let Some((_, payload)) = crate::lookbook::take_save(crate::lead::now(), now) {
            (log)(&format!("multi: saving the character on the server{}", if payload.get("modmee").is_some() { " (with Modmee's look)" } else { "" }));
            ws.send_text(&proto::envelope("character_save", payload))?;
        }
        // LinkoArts: knocked out on an RP server (`crate::rp`).
        if crate::rp::take_downed() {
            (log)("multi: knocked out: the server is told");
            ws.send_text(&proto::envelope("downed", crate::rpems::downed_payload(now)))?;
        }
        // LinkoArts: the hurts this player took (`crate::rpems`).
        while let Some((op, payload)) = crate::rpems::take_outgoing(now) {
            ws.send_text(&proto::envelope(op, payload))?;
        }
        if crate::progress::take_spawn_ask() {
            (log)("multi: asking the server for its spawn point");
            ws.send_text(&proto::envelope("spawn_point", json!({})))?;
        }
        if now >= next_progress {
            next_progress = now + crate::progress::EVERY;
            send_progress(ws, shared, log, !progress_said);
            progress_said = true;
        }
        // LinkoArts: F10's chat lines (`crate::chat`).
        for line in crate::chat::outgoing() {
            ws.send_text(&proto::envelope("chat", line))?;
        }
        // LinkoArts: this game's part of everybody's street (`crate::street`).
        for data in crate::street::take_out() {
            ws.send_text(&proto::envelope("relay", json!({ "lobby_id": lobby_id, "data": data })))?;
        }
        // The host's neighbourhood: the peds and the vehicles around it, on
        // their own packet, so a client can rebuild what it would not see.
        if cfg.entities && now >= next_entities {
            next_entities = now + ent_period;
            if (role == HOST || shared.promoted())
                && let Some((list, read)) = shared.local_remotes()
            {
                ws.send_text(&proto::envelope(
                    "relay",
                    json!({
                        "lobby_id": lobby_id,
                        "data": { "t": "e", "r": HOST, "e": list, "ts": crate::glide::stamp(read) },
                    }),
                ))?;
            }
            // LinkoArts: what this player's mods made, whatever its role, on a packet of its
            // own (`t` = "o"): a client's spawns are not in the host's street, and a mod
            // without this ignores the packet.
            if let Some((list, read)) = shared.local_spawns() {
                ws.send_text(&proto::envelope(
                    "relay",
                    json!({
                        "lobby_id": lobby_id,
                        "data": { "t": "o", "o": list, "ts": crate::glide::stamp(read) },
                    }),
                ))?;
            }
        }
        // LinkoArts: a look being previewed is not sent (`crate::preview`).
        if crate::peer_looks::synced(cfg.outfit_sync)
            && let Some(keys) = shared.outfit_out()
        {
            let fold = crate::outfit::fold(&keys);
            if fold != outfit_sent || now >= next_outfit {
                outfit_sent = fold;
                next_outfit = now + crate::peer_looks::again_after(Duration::from_secs(6));
                ws.send_text(&proto::envelope(
                    "relay",
                    json!({
                        "lobby_id": lobby_id,
                        "data": { "t": "w", "w": crate::outfit::to_wire(&keys) },
                    }),
                ))?;
            }
        }
        if crate::peer_looks::synced(cfg.outfit_sync)
            && let Some(shape) = shared.shape_out()
        {
            let fold = shape.fold();
            if fold != shape_sent || now >= next_shape {
                shape_sent = fold;
                next_shape = now + crate::peer_looks::again_after(Duration::from_secs(8));
                ws.send_text(&proto::envelope(
                    "relay",
                    json!({
                        "lobby_id": lobby_id,
                        "data": { "t": "b", "b": crate::shape::to_wire(&shape) },
                    }),
                ))?;
            }
        }
        if crate::peer_looks::synced(cfg.outfit_sync)
            && let Some(face) = shared.face_out()
        {
            let fold = face.fold();
            if fold != face_sent || now >= next_face {
                face_sent = fold;
                next_face = now + crate::peer_looks::again_after(Duration::from_secs(8));
                ws.send_text(&proto::envelope(
                    "relay",
                    json!({
                        "lobby_id": lobby_id,
                        "data": { "t": "h", "h": crate::face::to_wire(&face) },
                    }),
                ))?;
            }
        }
        if now >= next_ping {
            next_ping = now + Duration::from_secs(20);
            ws.send_text(&proto::envelope(
                "ping",
                json!({ "ts": now_millis() }),
            ))?;
        }
        if let Some(event) = ws.next(Duration::from_millis(10))? {
            match event {
                Event::Closed => return Err("the node closed the connection".into()),
                Event::Text(text) => {
                    let changed = handle(shared, &text, players, &mut ping_ms, log)?;
                    if changed {
                        let list = players.clone();
                        shared.update(|s| {
                            s.players = list.clone();
                            s.ping_ms = ping_ms;
                        });
                    }
                }
            }
        }
    }
}

/// What a node answered to `create_lobby` or `join`.
struct Entered {
    lobby: String,
    code: String,
    /// A public lobby's id, which is how it is rejoined.
    room: String,
    players: Vec<String>,
    max_players: u32,
    me: String,
    created: bool,
    /// The name the lobby lists us under (the node may have made one up).
    name: String,
    /// Our id in the lobby (`player_uid`).
    uid: String,
}

/// Joins the lobby the target names, or creates one, and says what the node
/// answered.
fn enter_lobby(ws: &mut Ws, cfg: &Config, target: &Target) -> Result<Entered, String> {
    let mut payload = json!({
        "game_id": cfg.game_id,
        "max_players": cfg.max_players,
    });
    if !cfg.name.is_empty() {
        payload["username"] = Value::String(cfg.name.clone());
    }

    match target {
        Target::Idle => Err(CHANGED.into()),
        Target::JoinCode(code) => {
            payload["code"] = Value::String(code.clone());
            join_lobby(ws, payload, code)
        }
        Target::JoinRoom { id, .. } => {
            payload["room_id"] = Value::String(id.clone());
            join_lobby(ws, payload, "")
        }
        Target::Create { public } => create_lobby(ws, payload, *public),
        // The settings file decides: a room to rejoin, a code to join, or a
        // lobby of ours to create.
        Target::Auto => {
            if !cfg.lobby_room.is_empty() {
                payload["room_id"] = Value::String(cfg.lobby_room.clone());
                join_lobby(ws, payload, "")
            } else if !cfg.lobby_code.is_empty() {
                payload["code"] = Value::String(cfg.lobby_code.clone());
                join_lobby(ws, payload, &cfg.lobby_code)
            } else {
                create_lobby(ws, payload, cfg.lobby_public)
            }
        }
    }
}

fn create_lobby(ws: &mut Ws, mut payload: Value, public: bool) -> Result<Entered, String> {
    // `public` is what makes the service list it; without it the node makes a
    // private lobby and hands back a 6-character code.
    if public {
        payload["public"] = Value::Bool(true);
    }
    ws.send_text(&proto::envelope("create_lobby", payload))?;
    let created = wait_for(ws, "lobby_created", Duration::from_secs(10))?;
    let lobby = created.text("lobby_id");
    if lobby.is_empty() {
        return Err("the node created no lobby".into());
    }
    let entered = answered(&created.payload, lobby, created.text("code"), true);
    Ok(entered)
}

fn join_lobby(ws: &mut Ws, payload: Value, code: &str) -> Result<Entered, String> {
    ws.send_text(&proto::envelope("join", payload))?;
    let info = wait_for(ws, "lobby_info", Duration::from_secs(10))?;
    let lobby = info.text("lobby_id");
    if lobby.is_empty() {
        return Err("the node joined us to no lobby".into());
    }
    let echoed = info.text("code");
    let code = if echoed.is_empty() { code.to_string() } else { echoed };
    Ok(answered(&info.payload, lobby, code, false))
}

fn answered(payload: &Value, lobby: String, code: String, created: bool) -> Entered {
    // LinkoArts' own server: the first to join a lobby it keeps owns the world, as a creator does.
    let created = created || payload.get("host").and_then(Value::as_bool) == Some(true);
    let (players, me) = lobby_people(payload);
    // A public lobby carries no code: its own id is what brings us back to it.
    let room = if code.is_empty() && lobby.starts_with("public::") {
        lobby.clone()
    } else {
        String::new()
    };
    let uid = payload.get("player_uid").and_then(Value::as_str).unwrap_or_default().to_string();
    // LinkoArts: the places the node keeps (LinkoArts' own server: 100 on the RP one), not the
    // number the mod asked for: a join asks for none.
    let max_players = payload.get("max_players").and_then(Value::as_u64).unwrap_or(0).min(10_000) as u32;
    Entered { lobby, code, room, players, max_players, me: me.clone(), created, name: me, uid }
}

// ---- The public lobby list ------------------------------------------------
//
// MAIN publishes it, not a node: `GET <main>/v1/online/lobbies?game_id=…`.  A
// private lobby is never in it; a `"public": true` one is, and is joined by its
// `lobby_id` on the node the list names.

/// The list's URL, taken from the node list's URL (same host, no file name).
pub fn lobbies_url(nodes_url: &str, game_id: &str) -> String {
    let base = nodes_url
        .strip_suffix("/nodes.json")
        .unwrap_or_else(|| nodes_url.trim_end_matches('/'));
    format!("{base}/v1/online/lobbies?game_id={game_id}")
}

pub fn fetch_lobbies(url: &str) -> Result<Vec<Room>, String> {
    let url = Url::parse(url)?;
    let text = netio::http_get(&url).map_err(|e| format!("the lobby list: {e}"))?;
    let parsed: LobbiesResponse = serde_json::from_str(&text)
        .map_err(|e| format!("the lobby list is not JSON: {e}"))?;
    if !parsed.success {
        return Err("the lobby list says it failed".into());
    }
    let data = parsed.data.ok_or("the lobby list is empty")?;
    Ok(data.lobbies.into_iter().map(as_room).collect())
}

fn as_room(lobby: Lobby) -> Room {
    Room {
        id: lobby.lobby_id,
        node: lobby.node_id,
        class: lobby.class,
        status: lobby.status,
        players: lobby.players,
        max: lobby.max_players,
        full: lobby.full,
        region: lobby.region,
    }
}

/// Fetches the list when it is asked for, and only then (LinkoArts: F10's
/// `refresh`, and once when the mod is switched on): nothing refreshes it
/// while the player plays.  Asks closer than [`LIST_GAP`] wait for it (MAIN
/// publishes the list with a 30 s ttl).  Each fetch is written to
/// `Multi/lobbies.ini`: `loading` when it starts, then `ok` or `error:...`.
fn listing(shared: Arc<Shared>, live: Arc<Live>, log: Log) -> ! {
    loop {
        std::thread::sleep(Duration::from_millis(100));
        // LinkoArts: the thread whose wake-up hit the unmapped image (`crate::unload`).
        if crate::unload::retired() {
            crate::unload::park();
        }
        if let Some(at) = shared.rooms().at
            && at.elapsed() < LIST_GAP
        {
            continue; // an ask now stays pending until the gap is over
        }
        if !shared.take_lobby_ask() {
            continue;
        }
        live.write_lobbies("loading", &shared.rooms().list);
        let cfg = live.config();
        let url = lobbies_url(&cfg.nodes_url, &cfg.game_id);
        match fetch_lobbies(&url) {
            Ok(list) => {
                live.write_lobbies("ok", &list);
                shared.set_rooms(list, String::new());
            }
            Err(why) => {
                (log)(&format!("multi: {why}"));
                let old = shared.rooms().list;
                live.write_lobbies(&format!("error:{}", short_reason(&why)), &old);
                shared.set_rooms(old, why);
            }
        }
    }
}

/// The shortest time between two fetches of the public list.
const LIST_GAP: Duration = Duration::from_secs(3);

/// A reason short enough for one line of F10.
fn short_reason(why: &str) -> String {
    let line: String = why.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
    if line.chars().count() <= 80 {
        return line;
    }
    format!("{}..", line.chars().take(78).collect::<String>())
}

/// The service no longer has that lobby: a rejoin after a rename stops here
/// rather than making a new one in its place.
fn lobbies_gone(why: &str) -> bool {
    why.contains("lobby_not_found") || why.starts_with("no node knows lobby")
}

/// The players a lobby payload lists, and which of them is us.
fn lobby_people(payload: &Value) -> (Vec<String>, String) {
    let me_uid = payload.get("player_uid").and_then(Value::as_str).unwrap_or_default();
    let mut names = Vec::new();
    let mut me = String::new();
    if let Some(players) = payload.get("players").and_then(Value::as_array) {
        for player in players {
            let uid = player.get("player_uid").and_then(Value::as_str).unwrap_or_default();
            let name = player.get("username").and_then(Value::as_str).unwrap_or_default();
            let name = if name.is_empty() { short(uid) } else { name.to_string() };
            if !me_uid.is_empty() && uid == me_uid {
                me = name.clone();
            }
            names.push(name);
        }
    }
    if me.is_empty() {
        me = names.first().cloned().unwrap_or_default();
    }
    (names, me)
}

/// One message from the node. `Ok(true)` when the player list changed.
fn handle(
    shared: &Shared,
    text: &str,
    players: &mut Vec<String>,
    ping_ms: &mut u32,
    log: &Log,
) -> Result<bool, String> {
    let message = Message::parse(text)?;
    if let Some((code, why)) = message.error() {
        // LinkoArts: the RP voice's ticket or a call refused (`crate::voice_net`): the game goes on.
        if crate::voice_net::refused(&message.payload) {
            (log)(&format!("multi: the server refused {}: {code}", message.text("op")));
            return Ok(false);
        }
        // LinkoArts: a look of «Мои облики» refused (`crate::lookbook`): `look_answer=` says why.
        if crate::lookbook::answered(&message.payload, Some(code), crate::lead::now(), Instant::now()).is_some() {
            (log)(&format!("multi: the server did not put the look on: {code}"));
            return Ok(false);
        }
        // LinkoArts: an RP order of the build's refused (`crate::rp`): `answer=` says why.
        if crate::rp::answered(&message.payload, Some(code)) {
            (log)(&format!("multi: the server refused {}: {code}", message.text("op")));
            return Ok(false);
        }
        // LinkoArts: the spawn point refused (too soon, none here): shown as a notice.
        if message.payload.get("op").and_then(Value::as_str) == Some("spawn_point") {
            (log)(&format!("multi: no spawn point now: {code}"));
            let text = message.payload.get("message").and_then(Value::as_str).unwrap_or(why).to_string();
            crate::chat::local("warn", "Точка появления", &text);
            return Ok(false);
        }
        // LinkoArts: the progress refused (`crate::progress`): only said in the log.
        if message.payload.get("op").and_then(Value::as_str) == Some("progress") {
            (log)(&format!("multi: the server did not keep the progress: {code} {why}"));
            return Ok(false);
        }
        // LinkoArts: an admin's panel refused (`crate::admin`): its answer, not the shop's.
        if crate::admin::takes(code) {
            (log)(&format!("multi: the admin panel's order refused: {code}"));
            crate::admin::refused(code, &message.payload);
            return Ok(false);
        }
        // LinkoArts: a chat line refused (`crate::chat`): shown in the chat, the session goes on.
        if crate::chat::is_refusal(&message.payload) {
            crate::chat::refused(code, &message.payload);
            return Ok(false);
        }
        // LinkoArts: an order of F10's refused (no tokens, MurCHAT away…): the session goes on.  A
        // LinkoArts server ends a session only by `kicked` or by closing it: none of its errors
        // does (server-core, 13.12).
        if account::is_answer(code) || shared.status().account.welcome.is_some() {
            (log)(&format!("multi: the server refused: {code} {why}"));
            let code = code.to_string();
            shared.update(|s| s.account.refused_with(&code, &message.payload));
            return Ok(false);
        }
        (log)(&format!("multi: node error {code}: {why}"));
        return Err(format!("{code}: {why}"));
    }
    match message.op.as_str() {
        "data_relay" => {
            let from = message.text("from");
            let data = message.payload.get("data").cloned().unwrap_or(Value::Null);
            // A round another player fired: the fiber fires it in this world,
            // so the bullet, the impact and the damage are this game's own.
            if data.get("t").and_then(Value::as_str) == Some("f") {
                if let Ok(shot) = serde_json::from_value::<Shot>(data) {
                    shared.push_shot(&from, shot);
                }
                return Ok(false);
            }
            // LinkoArts: another player's game hit us (`t` = "d"), or a player was killed (`t` = "k").
            if data.get("t").and_then(Value::as_str) == Some("d") {
                let me = shared.self_uid();
                if !me.is_empty() && data.get("to").and_then(Value::as_str) == Some(me.as_str()) {
                    let dm = data.get("dm").and_then(Value::as_i64).unwrap_or(0).clamp(0, crate::fight::MAX_HIT as i64) as i32;
                    let w = data.get("w").and_then(Value::as_u64).unwrap_or(0) as u32;
                    if dm > 0 {
                        shared.hurt(&from, dm, w);
                    }
                }
                return Ok(false);
            }
            if data.get("t").and_then(Value::as_str) == Some("k") {
                if let Some(by) = data.get("by").and_then(Value::as_str) {
                    shared.kill_seen(by, &from);
                }
                return Ok(false);
            }
            // LinkoArts: what another player wears (`t` = "w", `crate::outfit`).
            if data.get("t").and_then(Value::as_str) == Some("w") {
                if let Some(list) = data.get("w")
                    && let Ok(words) = serde_json::from_value::<Vec<String>>(list.clone())
                {
                    shared.set_peer_outfit(&from, crate::outfit::from_wire(&words));
                }
                return Ok(false);
            }
            // LinkoArts: another player's body shape (`t` = "b", `crate::shape`).
            if data.get("t").and_then(Value::as_str) == Some("b") {
                if let Some(shape) = data.get("b").and_then(Value::as_str).and_then(crate::shape::from_wire) {
                    shared.set_peer_shape(&from, shape);
                }
                return Ok(false);
            }
            // LinkoArts: another player's face shape (`t` = "h", `crate::face`).
            if data.get("t").and_then(Value::as_str) == Some("h") {
                if let Some(face) = data.get("h").and_then(Value::as_str).and_then(crate::face::from_wire) {
                    shared.set_peer_face(&from, face);
                }
                return Ok(false);
            }
            // Another player's own spawns (`t` = "o"), from whoever sent them.
            if data.get("t").and_then(Value::as_str) == Some("o") {
                if let Some(list) = data.get("o")
                    && let Ok(list) = serde_json::from_value::<Vec<Seen>>(list.clone())
                {
                    shared.set_peer_spawns(&from, list, stamp_of(&data));
                }
                return Ok(false);
            }
            // LinkoArts: an owner's street, every one by its number (`t` = "e2", `crate::street`).
            if data.get("t").and_then(Value::as_str) == Some("e2") {
                crate::street::hear(crate::street::read_street(&from, &data, Instant::now()));
                return Ok(false);
            }
            // The host's neighbourhood is its own packet kind (`t` = "e").
            if data.get("t").and_then(Value::as_str) == Some("e") {
                let host = data.get("r").and_then(Value::as_str) == Some(HOST);
                if host
                    && let Some(list) = data.get("e")
                    && let Ok(list) = serde_json::from_value::<Vec<Seen>>(list.clone())
                {
                    shared.set_remotes(list, stamp_of(&data));
                }
                return Ok(false);
            }
            let Ok(state) = serde_json::from_value::<State>(data) else { return Ok(false) };
            if !state.is_state() {
                if state.t == "bye" {
                    shared.drop_peer(&from);
                }
                return Ok(false);
            }
            // A host says what its game has; the others follow it.
            if state.from_host()
                && let Some(world) = state.world()
            {
                shared.set_world(Some(world));
            }
            let name = if state.n.is_empty() { short(&from) } else { state.n.clone() };
            crate::rp::peer_down(&from, state.dn);
            shared.push_move(&from, crate::glide::Move::of(&state, Instant::now()));
            shared.upsert_peer(
                &from,
                Peer {
                    name,
                    p: state.p,
                    h: state.h,
                    hp: state.hp,
                    alive: state.a,
                    seen: Instant::now(),
                    vehicle: state.v,
                    gun: state.g.unwrap_or_else(Gun::default),
                    model: state.pm,
                    seat: state.ps.clone(),
                },
            );
            Ok(false)
        }
        "player_joined" => {
            let player = message.payload.get("player").cloned().unwrap_or(Value::Null);
            let uid = player.get("player_uid").and_then(Value::as_str).unwrap_or_default();
            let name = player.get("username").and_then(Value::as_str).unwrap_or_default();
            let name = if name.is_empty() { short(uid) } else { name.to_string() };
            (log)(&format!("multi: {name} joined"));
            crate::chat::joined(&name, &message.payload);
            if !name.is_empty() && !players.contains(&name) {
                players.push(name);
            }
            Ok(true)
        }
        "player_left" => {
            let player = message.payload.get("player").cloned().unwrap_or(Value::Null);
            let uid = player.get("player_uid").and_then(Value::as_str).unwrap_or_default();
            let name = player.get("username").and_then(Value::as_str).unwrap_or_default();
            let name = if name.is_empty() { short(uid) } else { name.to_string() };
            (log)(&format!("multi: {name} left"));
            crate::chat::left(&name, &message.payload);
            players.retain(|p| p != &name);
            shared.drop_peer(uid);
            crate::peer_looks::left(uid);
            crate::emotes::left(uid);
            shared.note_left(&name);
            Ok(true)
        }
        "lobby_info" => {
            let (people, _) = lobby_people(&message.payload);
            *players = people;
            Ok(true)
        }
        "kicked" => {
            let why = message.text("reason");
            // LinkoArts: F10 says why; the mod stays out until the player picks a lobby again.
            let reason: String = why.chars().take(200).collect();
            shared.update(|s| s.account.kicked = if reason.is_empty() { "kicked".into() } else { reason.clone() });
            Err(format!("kicked from the lobby: {why}"))
        }
        // LinkoArts: the server's side of the account (`crate::account`).
        "welcome" => {
            let welcome = Welcome::parse(&message.payload);
            crate::progress::set_spawn(message.payload.get("spawn"));
            crate::pack::wanted(message.payload.get("pack"));
            crate::rp::welcome(Some(&message.payload));
            crate::voice_net::welcome(&message.payload);
            crate::traffic::welcome(Some(&message.payload));
            crate::emotes::welcome(Some(&message.payload));
            crate::story::welcome(Some(&message.payload));
            (log)(&format!("multi: the server greets: {}", welcome.server));
            shared.update(|s| {
                let key = s.account.key.clone();
                s.account.greet(welcome, &key);
            });
            Ok(false)
        }
        "auth_ok" => {
            let restore = shared.update_with(|s| s.account.signed_in(&message.payload));
            // LinkoArts: what the server kept of this player, put back once per entry (`crate::progress`).
            crate::progress::received(&progress_entry(shared, &message.payload), message.payload.get("profile").unwrap_or(&Value::Null));
            money_of(message.payload.get("profile"));
            if let Some(character) = restore.flatten() {
                restore_character(shared, &character, log);
            }
            Ok(false)
        }
        // LinkoArts: an admin's `tp`.
        // LinkoArts: who of the lobby is in which home (`crate::indoors`).
        // LinkoArts: the server changed this account's role (`staff.rs`): a moderator's or an
        // admin's panel at once; no longer staff, the panel's lists are dropped.
        "role" => {
            let staff = shared.update_with(|s| s.account.role_changed(&message.payload)).unwrap_or(false);
            (log)(&format!("multi: role {}", message.payload.get("role").and_then(Value::as_str).unwrap_or("?")));
            if !staff {
                crate::admin::clear();
            }
            Ok(false)
        }
        "inside_tags" => {
            crate::indoors::tags(&message.payload, &shared.self_uid());
            Ok(false)
        }
        "teleport" => {
            // LinkoArts: onto a floor that is waited for (a home's rooms, its door in the street).
            // LinkoArts: wherever the server puts the player, the place is veiled until it is in (`crate::veil`).
            crate::veil::ask(message.payload.get("name").and_then(Value::as_str).unwrap_or("the server's move"));
            if crate::indoors::hold(&message.payload) {
                (log)("multi: the server puts this player on a floor (held until it is there)");
                return Ok(false);
            }
            // LinkoArts: to the spawn (`spawn_point`'s answer, or z unknown): the game finds the
            // ground there and a spot not in a wall or a car (`crate::progress`).
            let spawn = message.payload.get("spawn").and_then(Value::as_bool) == Some(true)
                || message.payload.get("p").and_then(|p| p.get(2)).is_some_and(Value::is_null);
            if spawn {
                if crate::progress::spawn_teleport(message.payload.get("p").unwrap_or(&Value::Null), message.payload.get("h")) {
                    (log)("multi: the server sends this player to its spawn point");
                }
                return Ok(false);
            }
            if let Some(p) = message.payload.get("p").and_then(|p| serde_json::from_value::<[f32; 3]>(p.clone()).ok())
                && p.iter().all(|v| v.is_finite())
            {
                (log)("multi: the server moves this player");
                shared.set_teleport(p);
            }
            Ok(false)
        }
        // LinkoArts: an admin's panel: the players and the reports (`crate::admin`).
        "admin_players" => {
            crate::admin::players(&message.payload);
            Ok(false)
        }
        "admin_reports" => {
            crate::admin::reports(&message.payload);
            Ok(false)
        }
        "profile" => {
            money_of(Some(&message.payload));
            // LinkoArts: the base of the RP character now played (its look's model): Kerosene's model changer.
            crate::rpstart::want_look(message.payload.get("character"));
            shared.update(|s| {
                if let Some(p) = s.account.profile.as_mut() {
                    p.merge(&message.payload);
                }
            });
            Ok(false)
        }
        "ok" => {
            (log)(&format!("multi: the server did {}", message.text("op")));
            // LinkoArts: an RP order of the build's (`crate::rp`).
            crate::rp::answered(&message.payload, None);
            // LinkoArts: the dealer's and the stash's answer opens its page of «Криминал» (`crate::crime`).
            crate::crime::answered(&message.payload);
            // LinkoArts: a look of «Мои облики» given (`crate::lookbook`): Modmee puts it on, or the mod.
            match crate::lookbook::answered(&message.payload, None, crate::lead::now(), Instant::now()) {
                Some(Some(crate::lookbook::Put::Modmee)) => (log)("multi: a saved look: Modmee puts it on"),
                Some(Some(crate::lookbook::Put::Character(c))) => restore_character(shared, &c, log),
                _ => {}
            }
            // A change of look bought to be saved: saved now.
            if let Some(id) = shared.update_with(|s| s.account.done(&message.payload)).flatten() {
                shared.ask_account(AccountAsk::SaveCharacter { id });
            }
            // An admin's panel: its order done.
            if message.text("op") == "admin" {
                crate::admin::done(&message.payload);
            }
            // A purchase to do in the world: world-sync's `perks` has the fiber do it, once.
            if message.text("op") == "buy" && crate::perks::granted(&message.payload) {
                (log)(&format!("multi: bought {}: the game does it now", message.text("item")));
            }
            Ok(false)
        }
        // LinkoArts: the server's new list of F5's parts turned off (an admin's «режим админа»).
        "locks" => {
            let locks = account::parse_locks(message.payload.get("locks"));
            (log)(&format!("multi: the server locks {} of F5's parts", locks.len()));
            shared.update(|s| s.account.set_locks(locks));
            Ok(false)
        }
        // LinkoArts: whose the street here is, and what of it is handed over (`crate::street`).
        "street" => {
            crate::street::hear(crate::street::read_part(&message.payload));
            Ok(false)
        }
        // LinkoArts' own server: the world's owner left and this player owns it now.
        "promote" => {
            (log)("multi: this game owns the lobby's world now (time, weather, the street)");
            shared.set_promoted(true);
            shared.update(|s| s.role = HOST.to_string());
            Ok(false)
        }
        "pong" => {
            let sent = message.payload.get("ts").and_then(Value::as_u64).unwrap_or(0);
            if sent > 0 {
                *ping_ms = (now_millis().saturating_sub(sent)).min(u64::from(u32::MAX)) as u32;
            }
            Ok(true)
        }
        // LinkoArts: an RP server (`crate::rp`): the names over heads, this player's character,
        // knockout and jail.
        "char_tags" => {
            crate::rp::tags(&message.payload);
            crate::cuffs::tags(&message.payload);
            crate::rpranks::tags(&message.payload);
            Ok(false)
        }
        "char" => {
            crate::rp::character(&message.payload);
            crate::rpranks::mine(&message.payload);
            rp_char(&message.payload);
            Ok(false)
        }
        "characters" => {
            crate::rp::characters(&message.payload);
            Ok(false)
        }
        "money_log" => {
            crate::rp::money_log(&message.payload);
            Ok(false)
        }
        // LinkoArts: an RP job's shift and its point (`crate::rp`; the fiber marks it on the map).
        "job" => {
            crate::rp::job(&message.payload);
            Ok(false)
        }
        // LinkoArts: an RP server's city (`crate::rpcity`): the taxi, the factions, homes, the phone.
        "taxi" => {
            crate::rpcity::taxi(&message.payload, &crate::rp::my_name());
            Ok(false)
        }
        "taxi_calls" => {
            crate::rpcity::taxi_calls(&message.payload);
            Ok(false)
        }
        // LinkoArts: the civil jobs (`crate::jobs`): the work vehicle, a repair, the mechanic's
        // calls, the orders and the work's levels.
        "job_vehicle" => {
            (log)(&format!(
                "multi: job_vehicle {} {}",
                message.text("job"),
                if message.payload.get("gone").and_then(Value::as_bool) == Some(true) { "gone".to_string() } else { message.text("model") }
            ));
            if crate::rp::is_rp() {
                crate::jobs::job_vehicle(&message.payload);
            }
            Ok(false)
        }
        // LinkoArts: the employers at the jobs' bases (`crate::jobs`).
        "employer" => {
            (log)(&format!("multi: employer {}", message.text("id")));
            if crate::rp::is_rp() {
                crate::jobs::employer(&message.payload);
            }
            Ok(false)
        }
        "breakdown" => {
            (log)(&format!("multi: breakdown {} {}", message.text("id"), message.text("model")));
            if crate::rp::is_rp() {
                crate::jobs::breakdown(&message.payload);
            }
            Ok(false)
        }
        "taxi_shift" => {
            crate::rpcity::taxi_shift(&message.payload);
            Ok(false)
        }
        "employed" => {
            crate::jobs::employed(&message.payload);
            Ok(false)
        }
        "vehicle_repair" => {
            (log)(&format!("multi: vehicle_repair {}", message.text("id")));
            if crate::rp::is_rp() {
                crate::jobs::vehicle_repair(&message.payload);
            }
            Ok(false)
        }
        "mech_calls" => {
            crate::jobs::mech_calls(&message.payload);
            Ok(false)
        }
        "mech" => {
            crate::jobs::mech(&message.payload);
            Ok(false)
        }
        "job_orders" => {
            crate::jobs::job_orders(&message.payload);
            Ok(false)
        }
        "work" => {
            crate::jobs::work(&message.payload);
            Ok(false)
        }
        "cuffed" => {
            (log)(&format!("multi: cuffed: {}", message.payload.get("active").and_then(Value::as_bool) == Some(true)));
            crate::rpcity::cuffed(&message.payload);
            crate::cuffs::over();
            Ok(false)
        }
        // LinkoArts: where the game's law leaves this player be (`crate::lawpass`).
        "law_pass" => {
            let n = crate::lawpass::pass(&message.payload);
            (log)(&format!("multi: law_pass: {n} zone(s)"));
            Ok(false)
        }
        "law_stars" => {
            crate::lawpass::want(&message.payload);
            Ok(false)
        }
        // LinkoArts: handcuffs by hand (`crate::cuffs`).
        "cuff_right" => {
            crate::cuffs::right(&message.payload);
            Ok(false)
        }
        "cuffing" => {
            crate::cuffs::cuffing(&message.payload, Instant::now());
            Ok(false)
        }
        "cuffing_stopped" => {
            crate::cuffs::over();
            Ok(false)
        }
        "faction" => {
            crate::rpcity::faction(&message.payload);
            crate::rpranks::faction(&message.payload);
            Ok(false)
        }
        // LinkoArts: a police department's car out or given back (`crate::rpranks`: its board,
        // the rank on it, its livery).
        "fleet_car" => {
            crate::rpranks::fleet_car(&message.payload);
            // Given back (`despawn`): the car is taken away (`crate::depts`).
            crate::depts::fleet_car(&message.payload);
            Ok(false)
        }
        "homes" => {
            crate::rpcity::homes(&message.payload);
            Ok(false)
        }
        // LinkoArts: the start (`crate::rpstart`): the guide, the slums' shacks.
        "guide" | "shack" | "shacks" | "shack_alarm" | "backstories" => {
            crate::rpstart::message(&message.op, &message.payload, Instant::now());
            Ok(false)
        }
        // LinkoArts: the convoy: led by a policeman, put in his car (`crate::rp`).
        "escort" => {
            crate::rp::escort(&message.payload);
            Ok(false)
        }
        "seat" => {
            crate::rp::seat(&message.payload);
            Ok(false)
        }
        // LinkoArts: EMS deeper: injuries, a hospital bed, a medic at work (`crate::rpems`).
        "injury" | "hospital_bed" | "ems_treating" | "aid_hint" => {
            crate::rpems::incoming(message.op.as_str(), &message.payload, Instant::now());
            Ok(false)
        }
        // LinkoArts: what the RP server shows in Home / F10 (`crate::rppanel`).
        "rp_panel" => {
            crate::rppanel::panel(&message.payload);
            Ok(false)
        }
        "properties" => {
            crate::rppanel::properties(&message.payload);
            Ok(false)
        }
        "vehicles" => {
            crate::rppanel::vehicles(&message.payload);
            Ok(false)
        }
        "car_shop" => {
            crate::rppanel::car_shop(&message.payload);
            Ok(false)
        }
        // LinkoArts: the police's tools (`crate::police`): the kit's weapons, the radio's line.
        "kit" => {
            crate::police::kit(&message.payload);
            Ok(false)
        }
        "colleagues" => {
            crate::police::heard_colleagues(&message.payload, Instant::now());
            Ok(false)
        }
        "radio" => {
            if let Some(line) = crate::police::radio(&message.payload) {
                crate::chat::heard(&line, &shared.self_uid());
            }
            Ok(false)
        }
        // LinkoArts: the RP voice's ticket and a phone call's state (`crate::voice_net`).
        "voice" => {
            (log)("multi: voice: the server gave a ticket");
            crate::voice_net::ticket(&message.payload);
            Ok(false)
        }
        "voice_call" => {
            crate::voice_net::call_told(&message.payload);
            Ok(false)
        }
        // LinkoArts: the black market's weapons this character carries (`crate::crime`).
        "crime_gear" => {
            crate::crime::gear(&message.payload);
            Ok(false)
        }
        // LinkoArts: a hospital's care (server-core's places): the fiber restores the health.
        "heal" => {
            crate::rp::heal_now();
            Ok(false)
        }
        // LinkoArts: what the others look like, by the server (`crate::peer_looks`).
        "peer_looks" => {
            crate::peer_looks::told(&message.payload);
            Ok(false)
        }
        // LinkoArts: who plays which emote, by the server (`crate::emotes`).
        "emote" | "emotes" | "emote_stop" | "emote_offer" | "emote_answer" => {
            crate::emotes::told(&message.op, &message.payload, std::time::Instant::now());
            Ok(false)
        }
        // LinkoArts: the RP server's places, the whole list again (`crate::places`).
        "places" => {
            crate::places::set_list(message.payload.get("list"));
            crate::npcs::set_list(message.payload.get("list"));
            Ok(false)
        }
        // LinkoArts: a shift's or a duty's uniform on or off (`crate::uniform`).
        "uniform" => {
            crate::uniform::received(&message.payload);
            (log)(&format!(
                "multi: uniform {}",
                if message.payload.get("on").and_then(Value::as_bool) == Some(true) { message.text("job") } else { "off".into() }
            ));
            Ok(false)
        }
        // LinkoArts: the RP's public buildings: their places, doors, service doors (`crate::halls`).
        "halls" => {
            crate::halls::set_list(&message.payload);
            Ok(false)
        }
        // LinkoArts: the RP garages' parked cars near, and the parts of the cars out (`crate::garage`).
        "garage_cars" => {
            crate::garage::set_parked(&message.payload);
            Ok(false)
        }
        "car_look" => {
            crate::garage::car_look(&message.payload);
            Ok(false)
        }
        "vehicle_gone" => {
            crate::garage::gone(&message.payload);
            (log)(&format!("multi: vehicle_gone {}", message.text("id")));
            Ok(false)
        }
        // LinkoArts: the RP server's fires (`crate::fire`), whole each time.
        "fires" => {
            crate::fire::set_list(message.payload.get("list"));
            Ok(false)
        }
        "contacts" => {
            crate::rpcity::contacts(&message.payload);
            Ok(false)
        }
        "sms" => {
            crate::rpcity::sms(&message.payload);
            Ok(false)
        }
        "dispatch" => {
            crate::rpcity::dispatch(&message.payload, Instant::now());
            Ok(false)
        }
        // LinkoArts: an RP server's businesses (`crate::rpbiz`): the list, a business's card and its
        // owner's page, the inventory, a trucker's supplies, a robbery and its alarm, what a thing
        // bought does in the game. A list answers the build's order that asked for it.
        op @ ("biz_list" | "biz" | "biz_manage" | "biz_log" | "inventory" | "supply_orders" | "biz_rob" | "biz_alarm" | "item_effect") => {
            crate::rpbiz::received(op, &message.payload, Instant::now());
            if crate::rpbiz::is_list(op) {
                crate::rp::listed(op);
            } else {
                // A robbery's state, an alarm's business, an effect and its thing.
                let said = [message.text("state"), message.text("effect"), message.text("item"), message.text("id")];
                (log)(&format!("multi: {op} {}", said.iter().filter(|t| !t.is_empty()).cloned().collect::<Vec<_>>().join(" ")));
            }
            Ok(false)
        }
        // LinkoArts: the RP character's fines unpaid (`crate::rp`).
        "fines" => {
            crate::rp::fines(&message.payload);
            Ok(false)
        }
        // LinkoArts: a passport another RP player showed (`crate::rp`).
        "passport" => {
            crate::rp::passport(&message.payload, Instant::now());
            Ok(false)
        }
        // LinkoArts: the account's saved looks (`crate::lookbook`).
        "looks" => {
            crate::lookbook::listed(&message.payload);
            Ok(false)
        }
        "offer" => {
            crate::rp::offer(&message.payload, true, Instant::now());
            Ok(false)
        }
        "offer_closed" => {
            crate::rp::offer(&message.payload, false, Instant::now());
            Ok(false)
        }
        "reviving" => {
            crate::rp::reviving(Some(&message.payload), Instant::now());
            Ok(false)
        }
        "reviving_stopped" => {
            crate::rp::reviving(None, Instant::now());
            Ok(false)
        }
        "life" => {
            let p = &message.payload;
            crate::rp::life_payload(p);
            let word = p.get("state").and_then(Value::as_str).unwrap_or_default();
            (log)(&format!("multi: life {word}"));
            crate::rp::life(word, p.get("left_s").and_then(Value::as_u64), p.get("can_hospital").and_then(Value::as_bool) == Some(true), Instant::now());
            Ok(false)
        }
        "effect" => {
            if message.payload.get("kind").and_then(Value::as_str) == Some("revive") {
                (log)("multi: revived by the server");
                crate::rp::revive();
            }
            Ok(false)
        }
        "jail" => {
            (log)(&format!("multi: jail {}", message.payload.get("left_s").and_then(Value::as_u64).unwrap_or(0)));
            crate::rp::jail(&message.payload, Instant::now());
            Ok(false)
        }
        // LinkoArts: the server's RP pack changed (`pack {}`: none any more).
        "pack" => {
            (log)("multi: the server's RP pack changed");
            crate::pack::wanted(Some(&message.payload));
            Ok(false)
        }
        // LinkoArts: the lobby chat (`crate::chat`).
        "chat" => {
            crate::chat::heard(&message.payload, &shared.self_uid());
            Ok(false)
        }
        "notice" => {
            crate::chat::notice(&message.payload);
            (log)(&format!(
                "multi: notice {}: {}{}",
                message.text("code"),
                message.text("message"),
                message.text("text")
            ));
            Ok(false)
        }
        _ => Ok(false),
    }
}

/// LinkoArts: which entry a sign-in is, for `crate::progress`: the server (its greeting and
/// address) and the account.
fn progress_entry(shared: &Shared, payload: &Value) -> String {
    let account = payload.get("account").and_then(Value::as_i64).unwrap_or(0);
    format!("{}|{account}", shared.status().account.key)
}

/// LinkoArts: this player's progress to the server, when signed in and the game has a fresh one.
/// Said in the log when `say` (on leaving, and the first of a session).
fn send_progress(ws: &mut Ws, shared: &Shared, log: &Log, say: bool) {
    if shared.status().account.signed.is_none() {
        return;
    }
    let Some(mut progress) = crate::progress::payload(Instant::now()) else {
        if say {
            (log)("multi: no progress to keep yet (the game has not put the player back, or no fresh one)");
        }
        return;
    };
    let weapons = progress.get("weapons").and_then(Value::as_array).map_or(0, Vec::len);
    // What was spent in the game since the last one (`crate::money`): the server takes it off.
    let spent = crate::money::take_spent(Instant::now());
    if let Some(spent) = spent {
        progress["spent"] = json!(spent);
    }
    // LinkoArts: an RP server: what the game's shops charged to the bank (an older server takes
    // only `spent`: then the account stays and the game's bank is set back to it).
    let spent_bank = crate::money::take_spent_in(crate::money::Acct::Bank, Instant::now());
    if let Some(spent) = spent_bank {
        progress["spent_bank"] = json!(spent);
    }
    match ws.send_text(&proto::envelope("progress", progress)) {
        Ok(()) if say || spent.is_some() || spent_bank.is_some() => (log)(&format!(
            "multi: progress sent to the server ({weapons} weapons, ${} spent, ${} from the bank)",
            spent.unwrap_or(0),
            spent_bank.unwrap_or(0)
        )),
        Ok(()) => {}
        Err(_) => {
            if let Some(spent) = spent {
                crate::money::unsend(spent);
            }
            if let Some(spent) = spent_bank {
                crate::money::unsend_in(crate::money::Acct::Bank, spent);
            }
            (log)("multi: the progress could not be sent");
        }
    }
}

/// LinkoArts: the server's `money` (a profile), which the game follows on a server with accounts.
/// LinkoArts: an RP server's `char` (`character_select`'s answer, and any change): the cash in
/// the game's pocket, a knockout and the jail it is in.
fn rp_char(c: &Value) {
    if !crate::rp::is_rp() {
        return;
    }
    if let Some(cash) = c.get("cash").and_then(Value::as_i64) {
        crate::money::server(cash, Instant::now());
    }
    // LinkoArts: its bank account is the game's bank (the owner, 22.12).
    if let Some(bank) = c.get("bank").and_then(Value::as_i64) {
        crate::money::server_in(crate::money::Acct::Bank, bank, Instant::now());
    }
    let now = Instant::now();
    match c.get("life").and_then(Value::as_str) {
        Some(word @ ("downed" | "down")) => crate::rp::life(word, c.get("life_left_s").and_then(Value::as_u64), c.get("can_hospital").and_then(Value::as_bool) == Some(true), now),
        Some("alive") => crate::rp::life("alive", None, false, now),
        _ => {}
    }
    if let Some(jail) = c.get("jail") {
        crate::rp::jail(jail, now);
    }
}

fn money_of(profile: Option<&Value>) {
    if let Some(money) = profile.and_then(|p| p.get("money")).and_then(Value::as_i64) {
        crate::money::server(money, Instant::now());
    }
}

/// LinkoArts: the server refused the mods loaded in this game (`crate::modules`).
fn forbidden_mods(why: &str) -> bool {
    why.contains("forbidden_mods")
}

/// LinkoArts: what ends a session for good until the player chooses again: the server sent
/// this player away (`kicked`) or does not let them in (`banned`).
fn sent_away(why: &str) -> bool {
    why.starts_with("kicked") || why.starts_with("banned")
}

/// How long a LinkoArts server's `welcome` is waited for after `hello_ack` (it is sent with it,
/// so it is there at once; a server that sends none costs this much once per dial).
const WELCOME_WAIT: Duration = Duration::from_millis(800);

/// How long a sign-in may take: the server asks MurCHAT about a `mur_token`.
const LOGIN_WAIT: Duration = Duration::from_secs(15);

/// LinkoArts: what the player is told, once, when a server wants a sign-in and this game has
/// no token at all: on the screen (the status' note) and in F10's account part (`auth_message`;
/// the chat is written only in a lobby, so not there).
const NO_SIGN_IN_TITLE: &str = "Нет входа на сервер";
const NO_SIGN_IN_TEXT: &str = "откройте лаунчер, войдите через MurCHAT и нажмите «Играть»";

/// How long a dial with no token waits for the launcher to write one before it looks again
/// anyway: a new token (or any change of the settings file, or an order from F10) ends the
/// wait at once.
const NO_TOKEN_WAIT: Duration = Duration::from_secs(600);

/// Whether a dial ended for want of any token to sign in with (`greet`'s `auth_required`, as it
/// is or inside the lobby search's words: «no node knows lobby X (auth_required: …)»).
fn has_no_token(why: &str) -> bool {
    why.contains("auth_required: no sign-in (no_token)")
}

/// How often a LinkoArts server is told again what is loaded in the game.
const MODULES_EVERY: Duration = Duration::from_secs(120);

/// LinkoArts: `modules {plugins, flagged, other}` (`crate::modules`) to a server that greeted us
/// (a LinkoArts one): never to anyone else's nodes, whose greeting there is none of.
fn send_modules(ws: &mut Ws, shared: &Shared, log: &Log) -> Result<(), String> {
    let mut flagged = Vec::new();
    let payload = modules_payload(shared.status().account.welcome.is_some(), || {
        let m = crate::modules::now();
        flagged = m.flagged.clone();
        m
    });
    let Some(payload) = payload else { return Ok(()) };
    if !flagged.is_empty() {
        (log)(&format!("multi: cheat menus loaded: {}", flagged.join(", ")));
    }
    ws.send_text(&proto::envelope("modules", payload))
}

/// Whether `modules` is due now; the next time is moved on when it is.
fn modules_due(now: Instant, next: &mut Instant) -> bool {
    if now < *next {
        return false;
    }
    *next = now + MODULES_EVERY;
    true
}

/// What `modules` carries, when the server is a LinkoArts one (`greeted`); what is loaded is
/// not even looked at otherwise.
fn modules_payload(greeted: bool, now: impl FnOnce() -> crate::modules::Modules) -> Option<Value> {
    greeted.then(|| json!({ "modules": now().to_json() }))
}

/// LinkoArts: signed in on an RP server, before any lobby: the account's character (the server
/// sends `characters` and, for the one there is, `char`), or none yet: the connection is kept
/// while the build's window makes one (`rp_char_create`), its `char` then lets the player in.
fn character_first(ws: &mut Ws, shared: &Shared, log: &Log, epoch: u64, next_modules: &mut Instant) -> Result<(), String> {
    let started = Instant::now();
    let mut asked = false;
    let mut said = false;
    let mut next_ping = started + Duration::from_secs(20);
    let (mut players, mut ping) = (Vec::new(), 0u32);
    let mut chosen: Option<Instant> = None;
    loop {
        // Chosen: the answer to the window's order is waited for a moment, so `answer=` has it.
        if crate::rp::has_char() {
            let at = *chosen.get_or_insert_with(Instant::now);
            if !crate::rp::waiting_any() || at.elapsed() > Duration::from_secs(2) {
                (log)("multi: the RP character is chosen");
                crate::rp::character_kept();
                return Ok(());
            }
        }
        if epoch != shared.epoch() {
            return Err(CHANGED.into());
        }
        let now = Instant::now();
        // The server sends its list after `auth_ok` by itself; asked for when it has not.
        if !asked && now >= started + Duration::from_secs(3) {
            asked = true;
            ws.send_text(&proto::envelope("character_list", json!({})))?;
        }
        if !said && crate::rp::needs_char() {
            said = true;
            (log)("multi: no RP character yet: the build's window makes one");
        }
        while let Some((op, payload)) = crate::rp::take_outgoing() {
            (log)(&format!("multi: rp {op}"));
            ws.send_text(&proto::envelope(op, payload))?;
        }
        if now >= next_ping {
            next_ping = now + Duration::from_secs(20);
            ws.send_text(&proto::envelope("ping", json!({ "ts": now_millis() })))?;
        }
        // What is loaded, every 2 minutes here too: the window may stay open for long, and the
        // server counts from the last list it had.
        if modules_due(now, next_modules) {
            send_modules(ws, shared, log)?;
        }
        match ws.next(Duration::from_millis(50))? {
            Some(Event::Text(text)) => {
                handle(shared, &text, &mut players, &mut ping, log)?;
            }
            Some(Event::Closed) => return Err("the node closed the connection".into()),
            _ => {}
        }
    }
}

/// LinkoArts: the server's greeting, then the sign-in if it keeps accounts: MurCHAT's one-time
/// token first, then the 30-day one.  A server that requires one and gets none ends the dial
/// (`auth_required`); one that bans this player too (`banned`).
fn greet(ws: &mut Ws, shared: &Shared, live: &Live, cfg: &Config, node_id: &str, log: &Log) -> Result<(), String> {
    // ROCKNITE's own nodes greet nobody: no wait for them.
    let welcome = if cfg.nodes_url.contains("rocknite-studio.com") {
        None
    } else {
        wait_welcome(ws, WELCOME_WAIT)?
    };
    crate::lookbook::reset();
    let Some(welcome) = welcome else {
        crate::pack::wanted(None);
        crate::rp::welcome(None);
        crate::traffic::welcome(None);
        crate::emotes::welcome(None);
        crate::story::welcome(None);
        shared.update(|s| s.account.offline());
        crate::progress::signed_out();
        crate::money::reset();
        crate::money::left();
        return Ok(());
    };
    let key = account::welcome_key(&welcome, &cfg.nodes_url);
    let accounts = welcome.accounts;
    let name = welcome.server.clone();
    (log)(&format!(
        "multi: the server greets: {} (accounts {}, {} rules of server.toml{}, {} in the shop)",
        welcome.server,
        accounts.word(),
        welcome.rules.len(),
        // LinkoArts: an RP server's own rules (`[[rule]]` of the pack's rp.toml) are not in the
        // greeting: the build reads them from the pack, and this count is not theirs.
        if crate::rp::is_rp() { "; the RP rules come with the pack" } else { "" },
        welcome.shop.len()
    ));
    shared.update(|s| {
        s.account.sign_out();
        crate::progress::signed_out();
        crate::money::reset();
        crate::lead::reset();
        s.account.greet(welcome, &key);
    });
    if accounts == Accounts::Off {
        // LinkoArts: no account here: the spawn, once (`crate::progress`).
        crate::progress::guest(&key);
        crate::money::left();
        return Ok(());
    }
    crate::money::stays();
    // LinkoArts: what this server puts on the player reaches the game's saves; a start with no
    // saves profile at all keeps them apart from nothing (`crate::saves`).
    let profile = crate::saves::profile();
    // The same rule as F10's join (`control::saves_allow`), for the server the file names at the
    // start: on other saves than its own there is no sign-in, so nothing of the server is put on
    // the player and nothing of this game is kept there.
    let test = crate::places::test_orders();
    if crate::saves::join_at_start(profile.as_deref(), &account::server_address(&cfg.nodes_url), test) == crate::saves::Join::Refused {
        (log)("multi: this start's saves are not this server's: no sign-in");
        crate::chat::local("warn", "Сохранения", crate::saves::REFUSED);
        shared.update(|s| s.account.offline());
        crate::progress::signed_out();
        crate::money::left();
        crate::money::reset();
        return Ok(());
    }
    if profile.is_none() {
        (log)("multi: no saves profile in this start (an older launcher): the game's autosave writes the single-player saves");
        crate::saves::warn_once();
    }
    // The file as it is now: the launcher may have written a new token since the dial.
    let now = live.config();
    let server = account::Server { nodes_url: &cfg.nodes_url, name: &name, node_id };
    let tries = account::logins(accounts, account::Tokens::of(&now), &server);
    let mut failed = ("no_token".to_string(), String::new());
    for (kind, payload) in tries {
        ws.send_text(&proto::envelope("login", payload))?;
        match wait_auth(ws, LOGIN_WAIT)? {
            Ok(ok) => {
                (log)(&format!("multi: signed in{}", if ok.payload.get("new").and_then(Value::as_bool) == Some(true) { " (a new account)" } else { "" }));
                keep_tokens(live, kind, &ok.text("token"), &cfg.nodes_url);
                let restore = shared.update_with(|s| s.account.signed_in(&ok.payload));
                crate::progress::received(&progress_entry(shared, &ok.payload), ok.payload.get("profile").unwrap_or(&Value::Null));
                money_of(ok.payload.get("profile"));
                if let Some(character) = restore.flatten() {
                    restore_character(shared, &character, log);
                }
                return Ok(());
            }
            Err((code, why)) => {
                (log)(&format!("multi: sign-in refused: {code}"));
                // A MurCHAT token is spent or bad unless MurCHAT was not there to say so; a
                // 30-day token refused is over.
                if code != "murchat_unavailable" {
                    forget_token(live, kind);
                }
                if code == "banned" {
                    let why2 = why.clone();
                    shared.update(|s| {
                        s.account.auth_error = "banned".into();
                        s.account.auth_message = why2.chars().take(200).collect();
                        s.account.kicked = s.account.auth_message.clone();
                    });
                    return Err(format!("banned: {why}"));
                }
                failed = (code, why);
            }
        }
    }
    let (code, why) = failed;
    // LinkoArts: no token at all: what to do, for F10's account part.
    let why = if code == "no_token" && why.is_empty() { format!("{NO_SIGN_IN_TITLE}: {NO_SIGN_IN_TEXT}") } else { why };
    shared.update(|s| {
        s.account.need_login = true;
        s.account.auth_error = code.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '_').take(40).collect();
        s.account.auth_message = why.chars().take(200).collect();
    });
    if accounts == Accounts::Required {
        return Err(format!("auth_required: no sign-in ({code})"));
    }
    crate::progress::guest(&key);
    Ok(())
}

/// The server's `welcome`, if it sends one before `within` is out.
fn wait_welcome(ws: &mut Ws, within: Duration) -> Result<Option<Welcome>, String> {
    let deadline = Instant::now() + within;
    while Instant::now() < deadline {
        match ws.next(Duration::from_millis(50))? {
            Some(Event::Text(text)) => {
                let message = Message::parse(&text)?;
                if message.op == "welcome" {
                    // LinkoArts: where a player with no place appears (`crate::progress`), and the
                    // RP pack it wants (`crate::pack`).
                    crate::progress::set_spawn(message.payload.get("spawn"));
                    crate::pack::wanted(message.payload.get("pack"));
                    crate::rp::welcome(Some(&message.payload));
                    crate::voice_net::welcome(&message.payload);
                    crate::traffic::welcome(Some(&message.payload));
                    crate::emotes::welcome(Some(&message.payload));
            crate::story::welcome(Some(&message.payload));
                    // A new greeting: the server says again whether a shift goes on.
                    crate::uniform::reset();
                    return Ok(Some(Welcome::parse(&message.payload)));
                }
                if let Some((code, why)) = message.error() {
                    return Err(format!("{code}: {why}"));
                }
            }
            Some(Event::Closed) => return Err("the node closed the connection".into()),
            None => {}
        }
    }
    Ok(None)
}

/// The answer to `login`: `auth_ok`, or the error's code and message.
fn wait_auth(ws: &mut Ws, within: Duration) -> Result<Result<Message, (String, String)>, String> {
    let deadline = Instant::now() + within;
    while Instant::now() < deadline {
        match ws.next(Duration::from_millis(50))? {
            Some(Event::Text(text)) => {
                let message = Message::parse(&text)?;
                if message.op == "auth_ok" {
                    return Ok(Ok(message));
                }
                if let Some((code, why)) = message.error() {
                    return Ok(Err((code.to_string(), why.to_string())));
                }
            }
            Some(Event::Closed) => return Err("the node closed the connection".into()),
            None => {}
        }
    }
    Err("the server did not answer the sign-in".into())
}

/// A sign-in that worked: the server's 30-day token kept, MurCHAT's one-time one let go.
fn keep_tokens(live: &Live, kind: Kind, token: &str, nodes_url: &str) {
    let mut cfg = live.config();
    if kind == Kind::Mur {
        cfg.mur_token.clear();
        cfg.mur_token_server.clear();
    }
    if !token.is_empty() {
        cfg.token = token.chars().filter(|c| !c.is_whitespace()).take(512).collect();
        // The token is this server's: another one is not given it.
        cfg.token_server = account::server_address(nodes_url);
    }
    live.save(&cfg);
}

/// A token the server refused, out of the settings.
fn forget_token(live: &Live, kind: Kind) {
    let mut cfg = live.config();
    match kind {
        Kind::Mur => {
            cfg.mur_token.clear();
            cfg.mur_token_server.clear();
        }
        Kind::Token => {
            cfg.token.clear();
            cfg.token_server.clear();
        }
    }
    live.save(&cfg);
}

/// The saved character put on this player: its clothes and body (the fiber does it).
fn restore_character(shared: &Shared, character: &Value, log: &Log) {
    // The base of an RP character (a preset's or a street model's): Kerosene's model changer.
    crate::rpstart::want_look(Some(character));
    let look = account::Look::parse(character);
    if look.is_empty() {
        return;
    }
    (log)(&format!(
        "multi: putting the saved character on ({} items{})",
        look.outfit.as_ref().map_or(0, Vec::len),
        if look.shape.is_some() { ", the body" } else { "" }
    ));
    shared.set_restore(&look);
}

/// One order of F10's welcome page, sent to the server.
fn send_account_ask(ws: &mut Ws, shared: &Shared, ask: AccountAsk, log: &Log) -> Result<(), String> {
    match ask {
        AccountAsk::Buy { id, item, arg, save } => {
            (log)(&format!("multi: buying {item}{}", if save { ", then saving the look" } else { "" }));
            shared.update(|s| {
                s.account.waiting.push((id.clone(), "buy".into()));
                s.account.shop.save_after = save.then_some(id);
            });
            ws.send_text(&proto::envelope("buy", crate::shop::buy_payload(&item, &arg)))?;
        }
        AccountAsk::AdminRefresh => {
            ws.send_text(&proto::envelope("admin_players", json!({})))?;
            ws.send_text(&proto::envelope("admin_reports", json!({ "limit": 50 })))?;
        }
        AccountAsk::AdminDo { id, payload } => {
            let cmd = payload.get("cmd").and_then(Value::as_str).unwrap_or_default().to_string();
            (log)(&format!("multi: the admin panel: {cmd}"));
            crate::admin::sent(&id, &cmd);
            ws.send_text(&proto::envelope("admin", payload))?;
        }
        AccountAsk::AdminMode { on } => {
            (log)(&format!("multi: asking for the admin mode {}", if on { "on" } else { "off" }));
            let args = [if on { "on" } else { "off" }];
            shared.update(|s| s.account.admin_mode = on);
            ws.send_text(&proto::envelope("admin", json!({ "cmd": "admin_mode", "args": args })))?;
        }
        AccountAsk::Report { player, text } => {
            // The server is told who by their id in the lobby; the name when the id is not known.
            let about = shared.peers().into_iter().find(|(_, p)| p.name == player).map_or(player.clone(), |(uid, _)| uid);
            (log)("multi: reporting a player to the server's admins");
            ws.send_text(&proto::envelope("report", json!({ "about": about, "text": text })))?;
        }
        AccountAsk::SaveCharacter { id } => {
            let ped = shared.local().map_or(0, |l| l.model);
            // LinkoArts: an RP character is saved with its base, not the hero under it (22.12).
            let model = match account::save_model(ped, crate::rp::is_rp(), crate::rpstart::worn_base()) {
                Ok(m) => m,
                Err(why) => {
                    shared.update(|s| {
                        s.account.waiting.push((id, "character_save".into()));
                        s.account.refused(why);
                    });
                    crate::chat::local("warn", "Облик", account::STORY_LOOK);
                    (log)("multi: the look is a hero's (no base worn): not sent to the server");
                    return Ok(());
                }
            };
            // LinkoArts: an animal's or a child's look is not saved (`crate::looks`).
            if crate::looks::forbidden(model) {
                shared.update(|s| {
                    s.account.waiting.push((id, "character_save".into()));
                    s.account.refused("forbidden_look");
                });
                crate::chat::local("warn", "Облик", crate::looks::REFUSED);
                return Ok(());
            }
            let character = account::character(
                model,
                shared.local_outfit().as_deref(),
                shared.local_shape().as_ref(),
                shared.local_face().as_ref(),
            );
            shared.update(|s| s.account.waiting.push((id.clone(), "character_save".into())));
            let Some(character) = character else {
                shared.update(|s| s.account.refused("not_read"));
                return Ok(());
            };
            shared.update(|s| s.account.saving = Some(character.clone()));
            // LinkoArts: with Modmee's look entry, the save waits a moment for its text of the look
            // worn (the account's «Мои облики» keep it, `crate::lookbook`).
            let payload = json!({ "character": character });
            if crate::lookbook::hold_save(&id, payload.clone(), crate::lead::now(), Instant::now()) {
                (log)("multi: asking Modmee for the look worn, to save it");
                return Ok(());
            }
            (log)("multi: saving the character on the server");
            ws.send_text(&proto::envelope("character_save", payload))?;
        }
    }
    Ok(())
}

/// LinkoArts: the sender's clock on a street or spawns packet (`crate::glide::stamp`), if it says.
fn stamp_of(data: &Value) -> Option<u32> {
    data.get("ts").and_then(Value::as_u64).and_then(|t| u32::try_from(t).ok()).filter(|t| *t != 0)
}

/// LinkoArts: what the server says while a lobby's answer is waited for and the session would
/// lose: kept, and handled as the session starts ([`take_held`]). MurCHAT's balance (`profile`
/// with `mur_tokens`, sent when MurCHAT answers after a sign-in by the server's token) came in
/// that wait and was dropped: «Mur-токены —» in Home (15.12).
const HELD_OPS: [&str; 7] = ["profile", "notice", "places", "char", "homes", "chat", "uniform"];
static HELD: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

/// The messages kept by [`wait_for`], in the order they came; none kept after.
fn take_held() -> Vec<String> {
    HELD.lock().map(|mut held| std::mem::take(&mut *held)).unwrap_or_default()
}

fn wait_for(ws: &mut Ws, op: &str, within: Duration) -> Result<Message, String> {
    let deadline = Instant::now() + within;
    while Instant::now() < deadline {
        match ws.next(Duration::from_millis(50))? {
            Some(Event::Text(text)) => {
                let message = Message::parse(&text)?;
                if message.op == op {
                    return Ok(message);
                }
                if let Some((code, why)) = message.error() {
                    return Err(format!("{code}: {why}"));
                }
                if HELD_OPS.contains(&message.op.as_str())
                    && let Ok(mut held) = HELD.lock()
                    && held.len() < 64
                {
                    held.push(text);
                }
            }
            Some(Event::Closed) => return Err("the node closed the connection".into()),
            None => {}
        }
    }
    Err(format!("the node did not answer {op}"))
}

fn now_millis() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// The first characters of a player uid, for a name the node did not give.
fn short(uid: &str) -> String {
    let tail: String = uid.chars().rev().take(6).collect::<Vec<_>>().into_iter().rev().collect();
    if tail.is_empty() { "player".into() } else { format!("player-{tail}") }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_refusal_of_the_mods_is_told_apart() {
        assert!(super::forbidden_mods("no node knows lobby MODCHK (forbidden_mods: Отключите на нашем сервере: cptntrainer.dll.)"));
        assert!(super::forbidden_mods("forbidden_mods: (нет списка модулей)"));
        assert!(!super::forbidden_mods("mod_outdated: обновите мод"));
    }

    #[test]
    fn what_is_loaded_goes_only_to_a_server_that_greeted_us() {
        let mut looked = false;
        assert_eq!(super::modules_payload(false, || { looked = true; crate::modules::Modules::default() }), None);
        assert!(!looked, "not even looked at for another's nodes");
        let m = crate::modules::Modules { plugins: vec!["Multi.asi".into()], flagged: vec![], other: vec!["version.dll".into()] };
        let sent = super::modules_payload(true, || m).unwrap();
        assert_eq!(sent["modules"]["plugins"][0], "Multi.asi");
        assert_eq!(sent["modules"]["other"][0], "version.dll");
    }

    #[test]
    fn what_is_loaded_is_said_again_every_two_minutes_wherever_the_player_is() {
        // One clock from the greeting: the RP character's window and the lobby share it, so a
        // window kept open for minutes does not leave the server without a list.
        let start = Instant::now();
        let mut next = start + super::MODULES_EVERY;
        assert!(!super::modules_due(start + Duration::from_secs(119), &mut next));
        assert!(super::modules_due(start + Duration::from_secs(120), &mut next));
        assert_eq!(next, start + Duration::from_secs(240));
        assert!(!super::modules_due(start + Duration::from_secs(121), &mut next));
        // Late (a long frame): the next is two minutes from when it went, not from when it was due.
        assert!(super::modules_due(start + Duration::from_secs(300), &mut next));
        assert_eq!(next, start + Duration::from_secs(420));
    }

    use super::*;

    fn want_for(cfg: Config) -> (Shared, Live, Log) {
        let shared = Shared::new();
        let live = Live::new(std::path::PathBuf::new(), std::path::PathBuf::new(), cfg);
        let log: Log = Arc::new(|_| {});
        (shared, live, log)
    }

    #[test]
    fn only_the_lobby_settings_drop_a_session() {
        let base = Config { enabled: true, lobby_code: "ABC234".into(), ..Config::default() };
        let key = dial_key(&base);
        // What F10 changes while playing is taken in place.
        for other in [
            Config { hud: !base.hud, ..base.clone() },
            Config { names: !base.names, ..base.clone() },
            Config { sync_hz: 30, ..base.clone() },
            Config { ent_hz: 10, ..base.clone() },
            Config { entities: !base.entities, ..base.clone() },
            Config { pvp: !base.pvp, ..base.clone() },
        ] {
            assert_eq!(dial_key(&other), key);
        }
        // What the session was dialled with is not.
        for other in [
            Config { enabled: false, ..base.clone() },
            Config { lobby_code: "XYZ987".into(), ..base.clone() },
            Config { lobby_room: "public::x".into(), ..base.clone() },
            Config { name: "moi".into(), ..base.clone() },
            Config { nodes_url: "https://x/nodes.json".into(), ..base.clone() },
        ] {
            assert_ne!(dial_key(&other), key);
        }
    }

    #[test]
    fn a_lobby_made_here_is_gone_back_to_until_an_order_comes() {
        let none = Config::default();
        let code = Config { lobby_code: "ABC234".into(), ..Config::default() };
        assert!(creates(&Target::Create { public: false }, &code));
        assert!(creates(&Target::Auto, &none));
        assert!(!creates(&Target::Auto, &code));
        assert!(!creates(&Target::JoinCode("ABC234".into()), &none));

        let (shared, live, log) = want_for(Config { enabled: true, ..Config::default() });
        let mut want = Want {
            made: Some((Target::JoinCode("ABC234".into()), lobby_key(&live.config()))),
            ..Want::default()
        };
        want.apply(Command::Refresh, &shared, &live, &log);
        assert!(want.made.is_some(), "the list asked for is not an order to leave");
        want.apply(Command::Create { public: false }, &shared, &live, &log);
        assert!(want.made.is_none());
    }

    #[test]
    fn the_menu_decides_what_the_next_session_does() {
        let (shared, live, log) = want_for(Config { enabled: true, ..Config::default() });
        let mut want = Want::default();
        let before = shared.epoch();
        want.apply(Command::Create { public: true }, &shared, &live, &log);
        assert_eq!(want.target, Some(Target::Create { public: true }));
        assert!(!want.idle);
        assert_ne!(shared.epoch(), before); // the session drops and dials again
        want.apply(
            Command::JoinRoom { id: "public::y".into(), node: "n2".into() },
            &shared,
            &live,
            &log,
        );
        assert_eq!(want.target, Some(Target::JoinRoom { id: "public::y".into(), node: "n2".into() }));
        want.apply(Command::Leave, &shared, &live, &log);
        assert!(want.idle);
        assert_eq!(want.target, Some(Target::Idle));
        // The menu's switch wins over the file it was started with.
        want.apply(Command::Enabled(false), &shared, &live, &log);
        assert!(!want.effective(&live.config()).enabled);
        // LinkoArts: and off forgets the lobby: on again follows the file.
        assert_eq!(want.target, None);
        assert!(!want.idle);
    }

    #[test]
    fn a_chosen_lobby_is_kept_in_the_settings() {
        let (shared, live, log) = want_for(Config { enabled: true, lobby_code: "OLD234".into(), ..Config::default() });
        let mut want = Want::default();
        want.apply(Command::Create { public: true }, &shared, &live, &log);
        let cfg = live.config();
        assert!(cfg.lobby_public && cfg.lobby_code.is_empty() && cfg.lobby_room.is_empty());
        want.apply(Command::JoinCode("ABC234".into()), &shared, &live, &log);
        let cfg = live.config();
        assert_eq!(cfg.lobby_code, "ABC234");
        assert!(!cfg.lobby_public);
        want.apply(Command::JoinRoom { id: "public::x".into(), node: "n1".into() }, &shared, &live, &log);
        let cfg = live.config();
        assert_eq!((cfg.lobby_room.as_str(), cfg.lobby_node.as_str(), cfg.lobby_code.as_str()), ("public::x", "n1", ""));
        want.apply(Command::Leave, &shared, &live, &log);
        let cfg = live.config();
        assert!(cfg.lobby_room.is_empty() && cfg.lobby_node.is_empty() && cfg.lobby_code.is_empty());
        assert!(cfg.enabled);
        assert_eq!(short_reason("a\nb"), "a b");
        assert_eq!(short_reason(&"x".repeat(200)).chars().count(), 80);
    }

    #[test]
    fn a_rename_rejoins_the_lobby_we_are_in_and_never_makes_one() {
        let (shared, live, log) = want_for(Config { enabled: true, ..Config::default() });
        let mut want = Want::default();

        // In a private lobby: the code is what brings us back.
        shared.update(|s| {
            s.code = "ABC234".into();
            s.node_id = "n1".into();
        });
        want.apply(Command::Name("moi".into()), &shared, &live, &log);
        assert_eq!(want.target, Some(Target::JoinCode("ABC234".into())));
        assert!(want.rejoin);
        let cfg = want.effective(&live.config());
        assert_eq!(cfg.name, "moi");
        assert!(cfg.enabled);

        // In a public one: its id, on the node that hosts it.
        let (shared, live, log) = want_for(Config::default());
        shared.update(|s| {
            s.room = "public::x".into();
            s.node_id = "n1".into();
        });
        let mut want = Want::default();
        want.apply(Command::Name("moi".into()), &shared, &live, &log);
        assert_eq!(
            want.target,
            Some(Target::JoinRoom { id: "public::x".into(), node: "n1".into() })
        );

        // In no lobby at all: nothing to rejoin, and nothing is created.
        let (shared, live, log) = want_for(Config::default());
        let mut want = Want::default();
        want.apply(Command::Name("moi".into()), &shared, &live, &log);
        assert_eq!(want.target, None);
        assert!(!want.rejoin);
    }

    #[test]
    fn the_lobby_list_lives_beside_the_node_list() {
        assert_eq!(
            lobbies_url("https://online-services.rocknite-studio.com/nodes.json", "america"),
            "https://online-services.rocknite-studio.com/v1/online/lobbies?game_id=america"
        );
        assert_eq!(
            lobbies_url("https://example.test/base/", "america"),
            "https://example.test/base/v1/online/lobbies?game_id=america"
        );
    }

    #[test]
    fn a_public_lobby_is_rejoined_by_its_id_and_a_private_one_by_its_code() {
        let payload = serde_json::json!({
            "lobby_id": "public::abc",
            "player_uid": "anon_1",
            "players": [{ "player_uid": "anon_1", "username": "moi" }]
        });
        let public = answered(&payload, "public::abc".into(), String::new(), true);
        assert_eq!(public.room, "public::abc");
        assert!(public.code.is_empty());
        assert!(public.created);
        assert_eq!(public.name, "moi");

        let mut private = payload.clone();
        private["lobby_id"] = "private::x".into();
        let private = answered(&private, "private::x".into(), "ABC234".into(), true);
        assert!(private.room.is_empty());
        assert_eq!(private.code, "ABC234");
        assert_eq!(private.max_players, 0, "no places said: the settings' number is shown");

        // LinkoArts' own server says its places (100 on the RP one), not the 30 the mod asks for.
        let mut said = payload.clone();
        said["max_players"] = 100.into();
        assert_eq!(answered(&said, "public::abc".into(), String::new(), false).max_players, 100);
    }

    #[test]
    fn a_lobby_the_service_lost_is_not_dialled_again() {
        assert!(lobbies_gone("lobby_not_found: Lobby introuvable"));
        assert!(lobbies_gone("no node knows lobby ABC234 (lobby_not_found: plein)"));
        assert!(!lobbies_gone("the node closed the connection"));
    }

    fn node(id: &str, trust: &str, players: u32, region: &str) -> Node {
        Node {
            id: id.into(),
            url: format!("wss://{id}.test"),
            games: vec![Config::default().game_id],
            lobby_classes: vec!["crack".into()],
            trust: trust.into(),
            current_players: players,
            region: region.into(),
            ..Node::default()
        }
    }

    #[test]
    fn an_official_quiet_node_wins() {
        let nodes = vec![node("busy", "official", 40, "eu-fr"), node("quiet", "official", 0, "us")];
        let cfg = Config::default();
        assert_eq!(pick(&nodes, &cfg).unwrap().id, "quiet");
    }

    #[test]
    fn a_named_node_is_honoured() {
        let nodes = vec![node("a", "official", 0, "eu"), node("b", "official", 9, "eu")];
        let cfg = Config { node_id: "b".into(), ..Config::default() };
        assert_eq!(pick(&nodes, &cfg).unwrap().id, "b");
    }

    #[test]
    fn a_node_that_takes_no_anonymous_player_is_skipped() {
        let mut n = node("closed", "official", 0, "eu");
        n.lobby_classes.clear();
        let nodes = vec![n, node("open", "official", 50, "eu")];
        assert_eq!(pick(&nodes, &Config::default()).unwrap().id, "open");
    }

    #[test]
    fn the_node_that_names_the_game_wins_even_if_it_is_busier() {
        let mut generic = node("generic", "official", 0, "eu-fr");
        generic.games = vec!["generic".into()];
        let nodes = vec![generic, node("named", "official", 12, "eu-fr")];
        assert_eq!(pick(&nodes, &Config::default()).unwrap().id, "named");
    }

    #[test]
    fn every_usable_node_is_offered_as_a_place_to_look() {
        let nodes = vec![node("a", "official", 5, "eu"), node("b", "official", 1, "us")];
        let order: Vec<&str> = pick_all(&nodes, &Config::default())
            .unwrap()
            .into_iter()
            .map(|n| n.id.as_str())
            .collect();
        assert_eq!(order, vec!["b", "a"]);
    }

    #[test]
    fn an_error_message_is_an_error() {
        let mut players = Vec::new();
        let mut ping = 0;
        let log: Log = Arc::new(|_| {});
        let shared = Shared::new();
        let err = handle(
            &shared,
            r#"{"v":1,"op":"error","payload":{"code":"lobby_full","message":"plein"}}"#,
            &mut players,
            &mut ping,
            &log,
        );
        assert_eq!(err.unwrap_err(), "lobby_full: plein");
        // A LinkoArts server ends a session only by `kicked`: its errors are logged, no more.
        shared.update(|s| s.account.greet(account::Welcome::parse(&json!({ "server": "S" })), "k"));
        let other = r#"{"v":1,"op":"error","payload":{"code":"bad_report","message":"?"}}"#;
        assert_eq!(handle(&shared, other, &mut players, &mut ping, &log), Ok(false));
        // An admin's `tp` moves this player.
        handle(&shared, r#"{"v":1,"op":"teleport","payload":{"p":[1.0,2.0,3.0]}}"#, &mut players, &mut ping, &log).unwrap();
        assert_eq!(shared.take_teleport(), Some([1.0, 2.0, 3.0]));
        assert!(handle(&shared, r#"{"v":1,"op":"kicked","payload":{"reason":"x"}}"#, &mut players, &mut ping, &log).is_err());
    }

    #[test]
    fn a_state_relay_becomes_a_peer() {
        let shared = Shared::new();
        let mut players = Vec::new();
        let mut ping = 0;
        let log: Log = Arc::new(|_| {});
        let text = r#"{"v":1,"op":"data_relay","payload":{"from":"anon_1","data":{"t":"s","n":"bob","p":[1.0,2.0,3.0],"h":0.5,"hp":200,"a":true}}}"#;
        handle(&shared, text, &mut players, &mut ping, &log).unwrap();
        let peers = shared.peers();
        assert_eq!(peers.len(), 1);
        assert_eq!(peers[0].1.name, "bob");
        assert_eq!(peers[0].1.p, [1.0, 2.0, 3.0]);
    }

    #[test]
    fn a_hit_on_us_is_taken_and_one_on_someone_else_is_not() {
        let shared = Shared::new();
        shared.set_self_uid("anon_2");
        let mut players = Vec::new();
        let mut ping = 0;
        let log: Log = Arc::new(|_| {});
        let on_us = relay_of("anon_1", r#"{"t":"d","to":"anon_2","dm":35,"w":7}"#);
        let on_them = relay_of("anon_1", r#"{"t":"d","to":"anon_3","dm":35,"w":7}"#);
        let huge = relay_of("anon_1", r#"{"t":"d","to":"anon_2","dm":99999,"w":7}"#);
        for text in [&on_us, &on_them, &huge] {
            handle(&shared, text, &mut players, &mut ping, &log).unwrap();
        }
        assert_eq!(shared.take_hurts(), vec![("anon_1".to_string(), 35, 7), ("anon_1".to_string(), crate::fight::MAX_HIT, 7)]);
        handle(&shared, &relay_of("anon_3", r#"{"t":"k","by":"anon_1"}"#), &mut players, &mut ping, &log).unwrap();
        assert_eq!(shared.take_kill_feed(), vec![("anon_1".to_string(), "anon_3".to_string())]);
        assert!(shared.peers().is_empty(), "a hit is not a player's state");
    }

    fn relay_of(from: &str, data: &str) -> String {
        format!(r#"{{"v":1,"op":"data_relay","payload":{{"from":"{from}","data":{data}}}}}"#)
    }

    #[test]
    fn the_hosts_world_is_taken_and_a_clients_is_not() {
        let shared = Shared::new();
        let mut players = Vec::new();
        let mut ping = 0;
        let log: Log = Arc::new(|_| {});
        let host = relay_of(
            "anon_host",
            r#"{"t":"s","n":"bob","p":[1.0,2.0,3.0],"h":0.5,"hp":200,"a":true,
                "r":"host","w":{"tm":[21,40],"wt":305419896,"wl":3}}"#,
        );
        handle(&shared, &host, &mut players, &mut ping, &log).unwrap();
        let world = shared.world().expect("the host's world is kept");
        assert_eq!(world.tm, [21, 40]);
        assert_eq!(world.wt, 305_419_896);
        assert_eq!(world.wl, 3);

        let client = relay_of(
            "anon_client",
            r#"{"t":"s","n":"eve","p":[4.0,5.0,6.0],"h":0.0,"hp":200,"a":true,
                "r":"client","w":{"tm":[1,1],"wt":7,"wl":0}}"#,
        );
        handle(&shared, &client, &mut players, &mut ping, &log).unwrap();
        assert_eq!(shared.world().unwrap().tm, [21, 40]); // unchanged
        assert_eq!(shared.peers().len(), 2);
    }

    #[test]
    fn the_hosts_neighbourhood_is_taken_and_a_clients_is_not() {
        let shared = Shared::new();
        let mut players = Vec::new();
        let mut ping = 0;
        let log: Log = Arc::new(|_| {});
        let host = relay_of(
            "anon_host",
            r#"{"t":"e","r":"host","e":[{"m":100,"p":[1,2,3],"h":0.5,"k":1}],"ts":5000}"#,
        );
        handle(&shared, &host, &mut players, &mut ping, &log).unwrap();
        let list = shared.remotes().expect("the host's neighbourhood is kept");
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].m, 100);
        assert_eq!(list[0].k, 1);
        assert_eq!(shared.remotes_stamped().unwrap().ts, Some(5000));

        shared.clear_remotes();
        let client = relay_of(
            "anon_client",
            r#"{"t":"e","r":"client","e":[{"m":9,"p":[0,0,0],"h":0.0,"k":0}]}"#,
        );
        handle(&shared, &client, &mut players, &mut ping, &log).unwrap();
        assert!(shared.remotes().is_none());
    }

    #[test]
    fn any_players_spawns_are_taken_and_kept_by_player() {
        let shared = Shared::new();
        let mut players = Vec::new();
        let mut ping = 0;
        let log: Log = Arc::new(|_| {});
        let client = relay_of(
            "anon_client",
            r#"{"t":"o","o":[{"m":77,"p":[4,5,6],"h":1.0,"k":1}]}"#,
        );
        handle(&shared, &client, &mut players, &mut ping, &log).unwrap();
        let all = shared.peer_spawns();
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].0, "anon_client");
        assert_eq!(all[0].1.list[0].m, 77);
        assert_eq!(all[0].1.ts, None, "a mod that says no time");
        // Not a player's state: nobody is drawn for it.
        assert!(shared.peers().is_empty());
        // A state with the player's model carries it to the peer.
        let state = relay_of(
            "anon_client",
            r#"{"t":"s","n":"Ann","p":[0,0,0],"h":0,"hp":200,"a":true,"pm":1234}"#,
        );
        handle(&shared, &state, &mut players, &mut ping, &log).unwrap();
        assert_eq!(shared.peers()[0].1.model, 1234);
    }

    // ---- LinkoArts: a LinkoArts server's greeting, sign-in and shop, against a fake server ----

    /// A WebSocket server of one connection, as much of one as the tests need.
    struct Fake {
        s: std::net::TcpStream,
    }

    impl Fake {
        fn accept(listener: &std::net::TcpListener) -> Fake {
            use base64::Engine;
            use sha1::Digest;
            use std::io::{Read, Write};
            let (mut s, _) = listener.accept().unwrap();
            let mut head = Vec::new();
            let mut b = [0u8; 1];
            while !head.ends_with(b"\r\n\r\n") {
                s.read_exact(&mut b).unwrap();
                head.push(b[0]);
            }
            let head = String::from_utf8(head).unwrap();
            let key = head
                .lines()
                .find_map(|l| l.split_once(':').filter(|(k, _)| k.eq_ignore_ascii_case("sec-websocket-key")).map(|(_, v)| v.trim().to_string()))
                .unwrap();
            let mut h = sha1::Sha1::new();
            h.update(key.as_bytes());
            h.update(b"258EAFA5-E914-47DA-95CA-C5AB0DC85B11");
            let accept = base64::engine::general_purpose::STANDARD.encode(h.finalize());
            write!(s, "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {accept}\r\n\r\n").unwrap();
            Fake { s }
        }

        fn send(&mut self, op: &str, payload: Value) {
            use std::io::Write;
            let text = proto::envelope(op, payload);
            let mut frame = vec![0x81u8];
            if text.len() < 126 {
                frame.push(text.len() as u8);
            } else {
                frame.push(126);
                frame.extend_from_slice(&(text.len() as u16).to_be_bytes());
            }
            frame.extend_from_slice(text.as_bytes());
            self.s.write_all(&frame).unwrap();
        }

        fn recv(&mut self) -> Value {
            use std::io::Read;
            let mut h = [0u8; 2];
            self.s.read_exact(&mut h).unwrap();
            let mut len = u64::from(h[1] & 0x7F);
            if len == 126 {
                let mut l = [0u8; 2];
                self.s.read_exact(&mut l).unwrap();
                len = u64::from(u16::from_be_bytes(l));
            } else if len == 127 {
                let mut l = [0u8; 8];
                self.s.read_exact(&mut l).unwrap();
                len = u64::from_be_bytes(l);
            }
            let mut mask = [0u8; 4];
            self.s.read_exact(&mut mask).unwrap();
            let mut data = vec![0u8; len as usize];
            self.s.read_exact(&mut data).unwrap();
            for (i, b) in data.iter_mut().enumerate() {
                *b ^= mask[i % 4];
            }
            serde_json::from_slice(&data).unwrap()
        }
    }

    /// A temporary `settings.ini` with `text`, and the [`Live`] over it.
    fn settings(name: &str, text: &str) -> (std::path::PathBuf, Live) {
        let dir = std::env::temp_dir().join(format!("kerosene-multi-net-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("settings.ini");
        std::fs::write(&file, text).unwrap();
        let live = Live::new(file.clone(), dir.join("status.ini"), Config::default());
        live.reload();
        (file, live)
    }

    /// Runs `server` on a fake server's one connection while `client` dials it.
    fn against<T>(server: impl FnOnce(Fake) + Send + 'static, client: impl FnOnce(&mut Ws, &Config) -> T) -> T {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let handle = std::thread::spawn(move || server(Fake::accept(&listener)));
        let mut ws = Ws::connect(&Url::parse(&format!("ws://127.0.0.1:{port}/ws")).unwrap()).unwrap();
        let cfg = Config { nodes_url: format!("http://127.0.0.1:{port}/nodes.json"), ..Config::default() };
        let out = client(&mut ws, &cfg);
        handle.join().unwrap();
        out
    }

    fn welcome_payload(accounts: &str) -> Value {
        json!({
            "server": "LinkoArts", "motd": "Добро пожаловать", "rules": ["Без читов"],
            "accounts": accounts, "min_release": 6, "spawn": null,
            "shop": [{ "id": "character_edit", "title": "Смена внешности", "price": 50 }]
        })
    }

    #[test]
    fn a_server_with_accounts_is_signed_in_to_with_murchats_token_and_the_character_comes_back() {
        // `greet` resets the RP state (`crate::rp::welcome`) and the progress: these tests and
        // theirs never overlap (always in this order: perks, rp, progress, lead).
        let _perks = crate::perks::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _rp = crate::rp::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _progress = crate::progress::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _lead = crate::lead::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let (file, live) = settings("mur", "enabled=1\nmur_token=one-time\nmur_token_server=LinkoArts\n");
        let shared = Shared::new();
        let log: Log = Arc::new(|_| {});
        let sent = account::character(7, Some(&[0x1_0000_0002]), None, None).unwrap();
        let result = against(
            move |mut fake| {
                fake.send("welcome", welcome_payload("required"));
                let login = fake.recv();
                assert_eq!(login["op"], "login");
                assert_eq!(login["payload"], json!({ "mur_token": "one-time" }));
                fake.send(
                    "auth_ok",
                    json!({ "account": 17, "name": "Linko", "token": "thirty-days", "role": "player", "new": false,
                            "profile": { "money": 300, "character": sent, "mur_tokens": 120, "playtime_s": 5 } }),
                );
            },
            |ws, cfg| greet(ws, &shared, &live, cfg, "linkoarts-host", &log),
        );
        assert_eq!(result, Ok(()));
        let account = shared.status().account;
        assert_eq!(account.signed.as_ref().map(|s| s.name.as_str()), Some("Linko"));
        assert!(account.welcome_pending);
        assert_eq!(account.profile.as_ref().and_then(|p| p.mur_tokens), Some(120));
        assert_eq!(account.edit(), account::Edit::Paid);
        assert_eq!(shared.restore_outfit(), Some(vec![0x1_0000_0002]), "the saved clothes go on");
        // The one-time token is spent; the 30-day one is kept for the next sign-in.
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(text.contains("\nmur_token=\n") && text.contains("\ntoken=thirty-days\n"), "{text}");
        assert!(text.contains("\ntoken_server=127.0.0.1:"), "the token is kept for this server: {text}");
    }

    #[test]
    fn a_bad_murchat_token_falls_back_to_the_kept_one() {
        // `greet` resets the RP state (`crate::rp::welcome`) and the progress: these tests and
        // theirs never overlap (always in this order: perks, rp, progress, lead).
        let _perks = crate::perks::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _rp = crate::rp::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _progress = crate::progress::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _lead = crate::lead::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let (file, live) = settings("fallback", "enabled=1\nmur_token=old\nmur_token_server=linkoarts-host\ntoken=kept\n");
        let shared = Shared::new();
        let log: Log = Arc::new(|_| {});
        let result = against(
            |mut fake| {
                fake.send("welcome", welcome_payload("optional"));
                assert_eq!(fake.recv()["payload"], json!({ "mur_token": "old" }));
                fake.send("error", json!({ "code": "bad_login", "message": "expired" }));
                assert_eq!(fake.recv()["payload"], json!({ "token": "kept" }));
                fake.send("auth_ok", json!({ "account": 3, "name": "Linko", "token": "", "role": "admin", "new": true, "profile": { "money": 0, "character": null } }));
            },
            |ws, cfg| greet(ws, &shared, &live, cfg, "linkoarts-host", &log),
        );
        assert_eq!(result, Ok(()));
        let account = shared.status().account;
        assert_eq!(account.edit(), account::Edit::Free, "a new player's first look is free");
        assert_eq!(account.signed.unwrap().role, "admin");
        assert!(shared.restore_outfit().is_none());
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(text.contains("\nmur_token=\n") && text.contains("\ntoken=kept\n"), "{text}");
    }

    #[test]
    fn only_a_dial_with_no_token_at_all_waits_for_the_launcher() {
        assert!(super::has_no_token("auth_required: no sign-in (no_token)"));
        assert!(super::has_no_token("no node knows lobby RPLOBD (auth_required: no sign-in (no_token))"));
        assert!(!super::has_no_token("auth_required: no sign-in (invalid_token)"), "a refused token is forgotten: the next dial says no_token");
        assert!(!super::has_no_token("mod_outdated: release 30"));
    }

    #[test]
    fn a_server_that_requires_a_sign_in_this_game_has_not_got_says_so() {
        // `greet` resets the RP state (`crate::rp::welcome`) and the progress: these tests and
        // theirs never overlap (always in this order: perks, rp, progress, lead).
        let _perks = crate::perks::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _rp = crate::rp::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _progress = crate::progress::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _lead = crate::lead::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let (_, live) = settings("none", "enabled=1\n");
        let shared = Shared::new();
        let log: Log = Arc::new(|_| {});
        let result = against(|mut fake| fake.send("welcome", welcome_payload("required")), |ws, cfg| greet(ws, &shared, &live, cfg, "linkoarts-host", &log));
        assert!(result.unwrap_err().starts_with("auth_required"));
        let account = shared.status().account;
        assert!(account.need_login);
        assert_eq!(account.auth_error, "no_token");
        assert_eq!(account.auth_message, "Нет входа на сервер: откройте лаунчер, войдите через MurCHAT и нажмите «Играть»");
        assert!(account.welcome.is_some(), "the greeting is shown all the same");

        // Optional: the game plays without one.
        let (_, live) = settings("optional", "enabled=1\n");
        let shared = Shared::new();
        let result = against(|mut fake| fake.send("welcome", welcome_payload("optional")), |ws, cfg| greet(ws, &shared, &live, cfg, "linkoarts-host", &log));
        assert_eq!(result, Ok(()));
        assert!(shared.status().account.need_login);

        // Banned: the dial ends, and the reason is kept for F10.
        let (_, live) = settings("banned", "enabled=1\ntoken=t\n");
        let shared = Shared::new();
        let result = against(
            |mut fake| {
                fake.send("welcome", welcome_payload("optional"));
                let _ = fake.recv();
                fake.send("error", json!({ "code": "banned", "message": "читы, до 20.12" }));
            },
            |ws, cfg| greet(ws, &shared, &live, cfg, "linkoarts-host", &log),
        );
        assert!(sent_away(&result.unwrap_err()));
        assert_eq!(shared.status().account.kicked, "читы, до 20.12");
    }

    #[test]
    fn an_old_server_greets_nobody_and_nothing_waits_long() {
        // `greet` resets the RP state (`crate::rp::welcome`) and the progress: these tests and
        // theirs never overlap (always in this order: perks, rp, progress, lead).
        let _perks = crate::perks::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _rp = crate::rp::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _progress = crate::progress::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _lead = crate::lead::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let (_, live) = settings("old", "enabled=1\ntoken=t\n");
        let shared = Shared::new();
        let log: Log = Arc::new(|_| {});
        let started = Instant::now();
        let result = against(|_fake| std::thread::sleep(Duration::from_millis(1200)), |ws, cfg| greet(ws, &shared, &live, cfg, "linkoarts-host", &log));
        assert_eq!(result, Ok(()));
        assert!(started.elapsed() < Duration::from_secs(2));
        assert_eq!(shared.status().account, account::AccountState::default());
    }

    #[test]
    fn a_purchase_and_a_save_go_to_the_server_and_their_answers_come_back() {
        let shared = Shared::new();
        let log: Log = Arc::new(|_| {});
        shared.update(|s| {
            s.account.greet(account::Welcome::parse(&welcome_payload("required")), "k");
            s.account.signed_in(&json!({ "account": 1, "name": "Linko", "profile": { "money": 0, "character": { "v": 1 }, "mur_tokens": 120 } }));
        });
        shared.set_local_outfit(vec![5, 6]);
        let shape = crate::shape::Shape { size: None, controls: vec![(0x12, 0.5)] }.tidy();
        shared.set_local_shape(shape.clone());
        let wire = crate::shape::to_wire(&shape);
        against(
            move |mut fake| {
                let buy = fake.recv();
                assert_eq!((buy["op"].as_str(), &buy["payload"]), (Some("buy"), &json!({ "item": "character_edit" })));
                let save = fake.recv();
                assert_eq!(save["op"], "character_save");
                assert_eq!(save["payload"]["character"]["w"], json!(crate::outfit::to_wire(&[5, 6])));
                assert_eq!(save["payload"]["character"]["b"], wire);
            },
            |ws, _| {
                send_account_ask(ws, &shared, AccountAsk::Buy { id: "41".into(), item: "character_edit".into(), arg: String::new(), save: false }, &log).unwrap();
                send_account_ask(ws, &shared, AccountAsk::SaveCharacter { id: "42".into() }, &log).unwrap();
            },
        );
        let mut players = Vec::new();
        let mut ping = 0;
        // The server's answers: the purchase taken (and the balance), the save refused for want
        // of tokens: neither ends the session.
        handle(&shared, r#"{"v":1,"op":"ok","payload":{"op":"buy","item":"character_edit"}}"#, &mut players, &mut ping, &log).unwrap();
        handle(&shared, r#"{"v":1,"op":"profile","payload":{"mur_tokens":70}}"#, &mut players, &mut ping, &log).unwrap();
        let account = shared.status().account;
        assert_eq!(account.answer, "41:buy:ok");
        assert_eq!(account.edit(), account::Edit::Bought);
        assert_eq!(account.profile.as_ref().unwrap().mur_tokens, Some(70));
        handle(&shared, r#"{"v":1,"op":"ok","payload":{"op":"character_save"}}"#, &mut players, &mut ping, &log).unwrap();
        let account = shared.status().account;
        assert_eq!(account.answer, "42:character_save:ok");
        assert_eq!(account.edit(), account::Edit::Paid, "the next change is paid for again");
        assert!(account.profile.unwrap().character.unwrap().get("w").is_some());
        // A refusal answers the order waiting and the session goes on.
        shared.update(|s| s.account.waiting.push(("43".into(), "buy".into())));
        let refused = handle(&shared, r#"{"v":1,"op":"error","payload":{"code":"insufficient_tokens","message":"мало"}}"#, &mut players, &mut ping, &log);
        assert_eq!(refused, Ok(false));
        assert_eq!(shared.status().account.answer, "43:buy:error:insufficient_tokens");
        // Kicked: the reason is kept and the session ends.
        let kicked = handle(&shared, r#"{"v":1,"op":"kicked","payload":{"reason":"AFK"}}"#, &mut players, &mut ping, &log);
        assert!(sent_away(&kicked.unwrap_err()));
        assert_eq!(shared.status().account.kicked, "AFK");
    }

    #[test]
    fn a_purchase_done_in_the_world_goes_to_the_game_once_and_locks_follow_the_server() {
        let _one = crate::perks::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        crate::perks::reset();
        crate::perks::set_world(true, None);
        let shared = Shared::new();
        let log: Log = Arc::new(|_| {});
        let (mut players, mut ping) = (Vec::new(), 0);
        shared.update(|s| {
            s.account.greet(account::Welcome::parse(&json!({ "server": "S", "accounts": "required", "locks": ["god", "teleport"] })), "k");
            s.account.signed_in(&json!({ "name": "Linko", "role": "admin", "profile": { "mur_tokens": 100 } }));
            s.account.waiting.push(("5".into(), "buy".into()));
        });
        let ok = r#"{"v":1,"op":"ok","payload":{"op":"buy","item":"teleport_place","arg":"airport","mur_tokens":95,"grant":"g7"}}"#;
        handle(&shared, ok, &mut players, &mut ping, &log).unwrap();
        handle(&shared, ok, &mut players, &mut ping, &log).unwrap();
        let grant = crate::perks::take().expect("queued for the fiber");
        assert_eq!((grant.grant.as_str(), grant.item.as_str(), grant.arg.as_str()), ("g7", "teleport_place", "airport"));
        crate::perks::finished(&grant, Ok(()));
        assert!(crate::perks::take().is_none(), "once per grant");
        let text = account::status_text(&shared.status().account);
        assert!(text.contains("grant=g7\n") && text.contains("grant_state=done\n"), "{text}");
        assert!(text.contains("mur_tokens=95\n"));
        // A refusal of the server's for a bad choice leaves the session as it is.
        assert!(account::is_answer("bad_arg"));
        // «Режим админа»: the server sends an empty list, then the usual one.
        assert!(text.contains("locks=god,teleport\n"));
        handle(&shared, r#"{"v":1,"op":"locks","payload":{"locks":[]}}"#, &mut players, &mut ping, &log).unwrap();
        assert!(account::status_text(&shared.status().account).contains("locks=\n"));
        handle(&shared, r#"{"v":1,"op":"locks","payload":{"locks":["god"]}}"#, &mut players, &mut ping, &log).unwrap();
        assert!(account::status_text(&shared.status().account).contains("locks=god\n"));
        crate::perks::reset();
    }

    #[test]
    fn the_admin_panels_answers_are_its_own_and_daily_left_is_kept() {
        let _one = crate::admin::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        crate::admin::clear();
        let shared = Shared::new();
        let log: Log = Arc::new(|_| {});
        let (mut players, mut ping) = (Vec::new(), 0);
        shared.update(|s| {
            s.account.greet(account::Welcome::parse(&json!({ "server": "S", "accounts": "required" })), "k");
            s.account.signed_in(&json!({ "name": "Linko", "role": "admin", "profile": { "mur_tokens": 100 } }));
            s.account.waiting.push(("3".into(), "buy".into()));
        });
        handle(&shared, r#"{"v":1,"op":"admin_players","payload":{"at":5,"players":[{"uid":"u1","name":"Оля"}]}}"#, &mut players, &mut ping, &log).unwrap();
        crate::admin::sent("9", "kick");
        // The panel's refusal: not the purchase's.
        handle(&shared, r#"{"v":1,"op":"error","payload":{"code":"admin_failed","message":"нет такого"}}"#, &mut players, &mut ping, &log).unwrap();
        assert_eq!(shared.status().account.waiting.len(), 1, "the purchase still waits");
        let text = crate::admin::status_text(true);
        assert!(text.contains("answer=9:kick:error:admin_failed\nanswer_text=нет такого\n") && text.contains("players_at=5\n"), "{text}");
        handle(&shared, r#"{"v":1,"op":"ok","payload":{"op":"buy","item":"money_m","mur_tokens":50,"daily_left":100}}"#, &mut players, &mut ping, &log).unwrap();
        assert!(account::status_text(&shared.status().account).contains("daily_left=100\n"));
        crate::admin::clear();
    }

    #[test]
    fn a_moderator_named_by_the_server_gets_the_admin_panel_at_once_and_loses_it() {
        let _one = crate::admin::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        crate::admin::clear();
        let shared = Shared::new();
        let log: Log = Arc::new(|_| {});
        let (mut players, mut ping) = (Vec::new(), 0);
        shared.update(|s| {
            s.account.greet(account::Welcome::parse(&json!({ "server": "S", "accounts": "required" })), "k");
            s.account.signed_in(&json!({ "name": "Linko", "role": "player", "profile": {} }));
        });
        let staff = || shared.status().account.signed.as_ref().is_some_and(account::Signed::staff);
        assert!(!staff());
        handle(&shared, r#"{"v":1,"op":"role","payload":{"role":"moderator"}}"#, &mut players, &mut ping, &log).unwrap();
        assert!(staff(), "a moderator: the panel");
        assert_eq!(shared.status().account.signed.unwrap().role, "moderator");
        assert!(account::status_text(&shared.status().account).contains("account_role=moderator\n"));
        handle(&shared, r#"{"v":1,"op":"admin_players","payload":{"at":5,"players":[{"uid":"u1","name":"Оля"}]}}"#, &mut players, &mut ping, &log).unwrap();
        assert!(crate::admin::status_text(true).contains("players_at=5\n"));
        handle(&shared, r#"{"v":1,"op":"role","payload":{"role":"player"}}"#, &mut players, &mut ping, &log).unwrap();
        assert!(!staff());
        assert!(crate::admin::status_text(true).contains("players_at=\n"), "no longer staff: the lists dropped");
        crate::admin::clear();
    }

    #[test]
    fn a_change_of_look_bought_to_save_is_saved_once_paid_and_the_preview_ends() {
        let shared = Shared::new();
        let log: Log = Arc::new(|_| {});
        let (mut players, mut ping) = (Vec::new(), 0);
        shared.update(|s| {
            s.account.greet(account::Welcome::parse(&welcome_payload("required")), "k");
            s.account.signed_in(&json!({ "name": "Linko", "profile": { "character": { "v": 1 }, "mur_tokens": 120 } }));
            crate::preview::open(&mut s.account, None);
            s.account.waiting.push(("7".into(), "buy".into()));
            s.account.shop.save_after = Some("7".into());
        });
        assert!(shared.previewing());
        handle(&shared, r#"{"v":1,"op":"ok","payload":{"op":"buy","item":"character_edit","mur_tokens":70}}"#, &mut players, &mut ping, &log).unwrap();
        assert_eq!(shared.take_account_asks(), vec![AccountAsk::SaveCharacter { id: "7".into() }]);
        shared.update(|s| {
            s.account.waiting.push(("7".into(), "character_save".into()));
            s.account.saving = Some(json!({ "v": 1, "w": ["2"] }));
        });
        handle(&shared, r#"{"v":1,"op":"ok","payload":{"op":"character_save"}}"#, &mut players, &mut ping, &log).unwrap();
        assert!(!shared.previewing(), "saved: the preview is over");
        let account = shared.status().account;
        assert_eq!(account.answer, "7:character_save:ok");
        assert_eq!(account.edit(), account::Edit::Paid, "the next change is paid for again");
        // Not enough tokens: MurCHAT's balance is shown, and nothing is saved after.
        shared.update(|s| {
            crate::preview::open(&mut s.account, None);
            s.account.waiting.push(("8".into(), "buy".into()));
            s.account.shop.save_after = Some("8".into());
        });
        handle(&shared, r#"{"v":1,"op":"error","payload":{"code":"insufficient_tokens","message":"","tokens":20,"price":50}}"#, &mut players, &mut ping, &log).unwrap();
        let account = shared.status().account;
        assert_eq!(account.answer, "8:buy:error:insufficient_tokens");
        assert_eq!(account.profile.unwrap().mur_tokens, Some(20));
        assert!(shared.take_account_asks().is_empty());
        assert!(shared.previewing(), "still previewing: the player may cancel");
    }

    #[test]
    fn a_report_names_the_player_by_their_id_in_the_lobby() {
        let shared = Shared::new();
        let log: Log = Arc::new(|_| {});
        let (mut players, mut ping) = (Vec::new(), 0);
        handle(&shared, &relay_of("anon_7", r#"{"t":"s","n":"Ann","p":[0,0,0],"h":0,"hp":200,"a":true}"#), &mut players, &mut ping, &log).unwrap();
        against(
            |mut fake| {
                let report = fake.recv();
                assert_eq!(report["op"], "report");
                assert_eq!(report["payload"], json!({ "about": "anon_7", "text": "cheats" }));
                let unknown = fake.recv();
                assert_eq!(unknown["payload"]["about"], "Nobody");
            },
            |ws, _| {
                send_account_ask(ws, &shared, AccountAsk::Report { player: "Ann".into(), text: "cheats".into() }, &log).unwrap();
                send_account_ask(ws, &shared, AccountAsk::Report { player: "Nobody".into(), text: "dm".into() }, &log).unwrap();
            },
        );
    }

    #[test]
    fn the_status_file_carries_the_account_for_f10() {
        let dir = std::env::temp_dir().join(format!("kerosene-multi-net-status-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let live = Live::new(dir.join("settings.ini"), dir.join("status.ini"), Config::default());
        let mut status = crate::share::Status { enabled: true, connected: true, name: "Linko".into(), players: vec!["Linko".into(), "Ann".into()], ..Default::default() };
        status.account.greet(account::Welcome::parse(&welcome_payload("required")), "k");
        live.publish(&status, 2);
        let text = std::fs::read_to_string(dir.join("status.ini")).unwrap();
        let account = text.find("[account]").unwrap();
        assert!(text.find("[player]").unwrap() < account, "the account comes after the players");
        assert!(text[account..].contains("welcome=1\n"));
        assert!(text[account..].contains("edit=local\n"));
    }
}
