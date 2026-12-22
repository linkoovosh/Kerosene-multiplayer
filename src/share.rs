//! What the two halves of the mod share: the local player's state (written by
//! the script fiber, read by the net thread) and the other players' (the other
//! way round), plus what the HUD shows.

use std::collections::HashMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use crate::entities::Seen;
use crate::proto::{Gun, Ride, Shot, World};

/// How long the host's neighbourhood stays usable without a new packet.
const REMOTES_ALIVE: Duration = Duration::from_secs(2);
/// How long a player who left is still listed as gone.
const LEFT_KEPT: Duration = Duration::from_secs(60);

/// How many rounds may wait in either direction.  A burst is a dozen; past
/// this the oldest is dropped rather than the queue growing without end.
const MAX_SHOTS: usize = 96;

/// The local player, as the fiber last saw it.
#[derive(Debug, Clone)]
pub struct Local {
    pub p: [f32; 3],
    pub h: f32,
    pub hp: i32,
    pub alive: bool,
    pub at: Instant,
    /// The car this player is sitting in, when it is in one.
    pub vehicle: Option<Ride>,
    /// The gun in this player's hands, and whether it is firing.
    pub gun: Gun,
    /// The model the player's ped is (`0`: unknown).
    pub model: u64,
    /// LinkoArts: the seat this player has in another player's car (then `vehicle` is none).
    pub seat: Option<crate::proto::Seat>,
}

/// Another player, as their packets describe them.
#[derive(Debug, Clone)]
pub struct Peer {
    pub name: String,
    pub p: [f32; 3],
    pub h: f32,
    pub hp: i32,
    pub alive: bool,
    pub seen: Instant,
    /// The car this peer is sitting in, when the packet said it was in one.
    pub vehicle: Option<Ride>,
    /// The gun this peer has in hand, as their own game read it.
    pub gun: Gun,
    /// The model their ped is, when their mod says (`0`: draw `ped_model`).
    pub model: u64,
    /// LinkoArts: the seat they have in another player's car, when they ride in one.
    pub seat: Option<crate::proto::Seat>,
}

/// LinkoArts: a player's peds and cars as a packet of theirs has them: the host's street, or their
/// mods' spawns.
#[derive(Debug, Clone)]
pub struct Street {
    pub list: Vec<Seen>,
    /// When it landed.
    pub at: Instant,
    /// The sender's clock when it was read out of their game, ms (`crate::glide::stamp`).
    pub ts: Option<u32>,
}

/// What the HUD says, and what `multiprobe` prints.
#[derive(Debug, Clone, Default)]
pub struct Status {
    /// The switch (`enabled` in `settings.ini`): off means nothing is sent.
    pub enabled: bool,
    pub connected: bool,
    pub node: String,
    /// The node's id, which a public lobby is rejoined by.
    pub node_id: String,
    pub code: String,
    /// A public lobby's id (`public::…`); empty for a private one.
    pub room: String,
    pub lobby: String,
    /// The name this player is in the lobby under.
    pub name: String,
    pub players: Vec<String>,
    /// LinkoArts: the places the node said its lobby has (`max_players` of `lobby_info` /
    /// `lobby_created`); 0 when it said none, and the settings' own number is shown.
    pub max_players: u32,
    pub ping_ms: u32,
    /// `"host"` on the player whose lobby it is, `"client"` on the others.
    pub role: String,
    pub error: String,
    pub since: Option<Instant>,
    /// Last line worth logging, so the fiber logs a change once.
    pub note: String,
    /// LinkoArts: what came of the last `Multi/command.ini` (`<id>:ok` or
    /// `<id>:error:<reason>`); empty until the first one.
    pub command: String,
    /// LinkoArts: a LinkoArts server's greeting, the sign-in and the profile (`crate::account`).
    pub account: crate::account::AccountState,
    /// LinkoArts: the player is in the world, past the loading screen (`game::settled`).
    pub in_world: bool,
}

/// A public lobby the service lists (LinkoArts: `Multi/lobbies.ini` for F10).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Room {
    pub id: String,
    pub node: String,
    pub class: String,
    pub status: String,
    pub players: u32,
    pub max: u32,
    pub full: bool,
    pub region: String,
}

impl Room {
    /// The lobby on one line, as the author's list row showed it: its id, how
    /// full it is, and what it plays (`abc12345   3/8   open   crack`).
    pub fn label(&self) -> String {
        let id = self.id.strip_prefix("public::").unwrap_or(&self.id);
        let id: String = id.chars().take(8).collect();
        let space = if self.max == 0 {
            self.players.to_string()
        } else {
            format!("{}/{}", self.players, self.max)
        };
        let mut label = format!("{id}   {space}   {}", if self.full { "full" } else { "open" });
        if !self.class.is_empty() {
            label.push_str("   ");
            let class: String = if self.class.chars().count() <= 16 {
                self.class.clone()
            } else {
                format!("{}..", self.class.chars().take(14).collect::<String>())
            };
            label.push_str(&class);
        }
        label
    }
}

/// What the player asks the net thread to do (LinkoArts: from F10's
/// `Multi/command.ini`, see [`crate::control`]).  The thread owns the socket;
/// everything else only ever queues these.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    /// Switch the mod on or off (`enabled` in the file too).
    Enabled(bool),
    /// Play under another name: the session drops and rejoins its lobby.
    Name(String),
    /// Leave whatever we are in and create a lobby of our own.
    Create { public: bool },
    /// Leave whatever we are in and join a private lobby by its code.
    JoinCode(String),
    /// Leave whatever we are in and join a listed lobby by its id.
    JoinRoom { id: String, node: String },
    /// Leave, and stay out until told otherwise.
    Leave,
    /// Fetch the public lobby list again.
    Refresh,
    /// LinkoArts: dial again and sign in with what `settings.ini` says now, back into the lobby
    /// the settings name if the mod was staying out (sent away, or no sign-in).
    Redial,
}

pub struct Shared {
    local: Mutex<Option<Local>>,
    /// What this player's own game says: the fiber writes it, the net thread
    /// sends it when this player is the host.
    local_world: Mutex<Option<World>>,
    /// What the host's game says: the net thread writes it, the fiber applies
    /// it when this player is a client.
    world: Mutex<Option<World>>,
    /// The peds and vehicles around this player, for the net thread to send
    /// when this player is the host.
    local_remotes: Mutex<Option<(Vec<Seen>, Instant)>>,
    /// The peds and vehicles around the host, and when the packet arrived.
    remotes: Mutex<Option<Street>>,
    peers: Mutex<HashMap<String, Peer>>,
    /// LinkoArts: their packets not played back yet ([`Shared::push_move`]).
    moves: Mutex<HashMap<String, Vec<crate::glide::Move>>>,
    status: Mutex<Status>,
    /// Queued menu actions, taken by the net thread.
    commands: Mutex<Vec<Command>>,
    /// Bumped when the session must drop and dial again (a rename, a new
    /// lobby); the relay loop compares it with the one it started with.
    epoch: AtomicU64,
    /// The public lobby list the net thread last fetched.
    rooms: Mutex<Rooms>,
    /// LinkoArts: the list was asked for and not fetched yet.  One request is
    /// one fetch: nothing keeps it refreshing while the player plays.
    ask: AtomicBool,
    /// Rounds this game fired, waiting for the net thread to send them.
    fired: Mutex<Vec<Shot>>,
    /// Rounds the other players fired, waiting for the fiber to fire them here.
    shots: Mutex<Vec<(String, Shot)>>,
    /// LinkoArts: the peds and vehicles this player's mods made (Kerosene's spawn event), for
    /// the net thread to send whatever this player's role; `None` until there was one.
    local_spawns: Mutex<Option<(Vec<Seen>, Instant)>>,
    /// What each other player's mods made, and when it arrived.
    spawns: Mutex<HashMap<String, Street>>,
    /// LinkoArts: who left the lobby, and when (for the status file's "left").
    left: Mutex<Vec<(String, Instant)>>,
    /// LinkoArts: what this player wears (`crate::outfit`), for the net thread to send.
    local_outfit: Mutex<Option<Vec<u64>>>,
    /// What each other player wears, as their last packet said.
    outfits: Mutex<HashMap<String, Vec<u64>>>,
    /// LinkoArts: this player's body shape (`crate::shape`), and each other player's.
    local_shape: Mutex<Option<crate::shape::Shape>>,
    shapes: Mutex<HashMap<String, crate::shape::Shape>>,
    /// LinkoArts: this player's face shape (`crate::face`), and each other player's.
    local_face: Mutex<Option<crate::face::Face>>,
    /// LinkoArts: who we are in the lobby, and the hits and kills going out and coming in
    /// (`crate::fight`): (player, damage, weapon), killers' ids, (killer, victim) ids.
    self_uid: Mutex<String>,
    hits_out: Mutex<Vec<(String, i32, u32)>>,
    hurts: Mutex<Vec<(String, i32, u32)>>,
    killed_by: Mutex<Vec<String>>,
    kill_feed: Mutex<Vec<(String, String)>>,
    faces: Mutex<HashMap<String, crate::face::Face>>,
    /// LinkoArts: the lobby's server made this player the world's owner after the one before
    /// left (LinkoArts' own server, `promote`); cleared with each new session.
    promoted: AtomicBool,
    /// LinkoArts: F10's orders for the server's account (`crate::account`), for the net thread.
    account_asks: Mutex<Vec<AccountAsk>>,
    /// LinkoArts: the saved character's clothes and body, to put on this player's ped (the
    /// fiber's `Dresser` and `Shaper` take them).
    restore_outfit: Mutex<Option<Vec<u64>>>,
    restore_shape: Mutex<Option<crate::shape::Shape>>,
    /// The saved character's face, worn from then on (nothing of the game keeps it).
    saved_face: Mutex<crate::face::Face>,
    /// LinkoArts: a new look is being seen before it is kept (`crate::preview`), and the look the
    /// lobby is sent meanwhile: kept in step with the status by [`Shared::update`].
    previewing: AtomicBool,
    /// LinkoArts: where the server moved this player (`teleport`), for the fiber.
    teleport: Mutex<Option<[f32; 3]>>,
    /// LinkoArts: the player is in the world, past the loading screen (`game::settled`).
    in_world: AtomicBool,
    look_out: Mutex<(Option<serde_json::Value>, Option<crate::account::Look>)>,
}

/// LinkoArts: an order of F10's welcome page for the server, with the order's id.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AccountAsk {
    /// Buy a shop item (`buy { item }`); `save`: the look is saved once it is bought.
    Buy { id: String, item: String, arg: String, save: bool },
    /// An admin's «режим админа» on or off (`admin { cmd: "admin_mode", args: ["on"|"off"] }`).
    AdminMode { on: bool },
    /// An admin's panel: the players and the reports asked for (`admin_players`, `admin_reports`).
    AdminRefresh,
    /// An admin's panel: one of its actions (`admin { cmd, args }`, `crate::admin::payload`).
    AdminDo { id: String, payload: serde_json::Value },
    /// Save this player's look as their character (`character_save`).
    SaveCharacter { id: String },
    /// Report a player of the lobby, by the name it lists them under (`report`).
    Report { player: String, text: String },
}

/// The public lobby list, and what went wrong fetching it.
#[derive(Debug, Clone, Default)]
pub struct Rooms {
    pub list: Vec<Room>,
    pub error: String,
    pub at: Option<Instant>,
}

impl Default for Shared {
    fn default() -> Self {
        Self::new()
    }
}

impl Shared {
    pub fn new() -> Shared {
        Shared {
            local: Mutex::new(None),
            local_world: Mutex::new(None),
            world: Mutex::new(None),
            local_remotes: Mutex::new(None),
            remotes: Mutex::new(None),
            local_spawns: Mutex::new(None),
            spawns: Mutex::new(HashMap::new()),
            left: Mutex::new(Vec::new()),
            local_outfit: Mutex::new(None),
            outfits: Mutex::new(HashMap::new()),
            local_shape: Mutex::new(None),
            shapes: Mutex::new(HashMap::new()),
            local_face: Mutex::new(None),
            self_uid: Mutex::new(String::new()),
            hits_out: Mutex::new(Vec::new()),
            hurts: Mutex::new(Vec::new()),
            killed_by: Mutex::new(Vec::new()),
            kill_feed: Mutex::new(Vec::new()),
            faces: Mutex::new(HashMap::new()),
            promoted: AtomicBool::new(false),
            account_asks: Mutex::new(Vec::new()),
            restore_outfit: Mutex::new(None),
            restore_shape: Mutex::new(None),
            saved_face: Mutex::default(),
            previewing: AtomicBool::new(false),
            teleport: Mutex::new(None),
            in_world: AtomicBool::new(false),
            look_out: Mutex::new((None, None)),
            peers: Mutex::new(HashMap::new()),
            moves: Mutex::new(HashMap::new()),
            status: Mutex::new(Status::default()),
            commands: Mutex::new(Vec::new()),
            epoch: AtomicU64::new(0),
            rooms: Mutex::new(Rooms::default()),
            ask: AtomicBool::new(false),
            fired: Mutex::new(Vec::new()),
            shots: Mutex::new(Vec::new()),
        }
    }

    /// Queues one menu action for the net thread.
    ///
    /// Anything but a refresh also drops the session in progress: the thread
    /// that owns the socket only looks at the queue between two sessions, so
    /// without this a player inside a lobby could not leave it, create another
    /// one or join one -- the action would sit there until the socket died.
    pub fn ask(&self, command: Command) {
        let refresh = command == Command::Refresh;
        let queued = if let Ok(mut queue) = self.commands.lock() {
            // One refresh is enough, however many times the page asks.
            if refresh && queue.iter().any(|c| *c == Command::Refresh) {
                return;
            }
            queue.push(command);
            true
        } else {
            false
        };
        if queued && !refresh {
            self.bump_epoch();
        }
    }

    /// Everything the page asked since the last call, oldest first.
    pub fn take_commands(&self) -> Vec<Command> {
        self.commands.lock().map(|mut q| std::mem::take(&mut *q)).unwrap_or_default()
    }

    /// Makes the running session drop and dial again.
    pub fn bump_epoch(&self) {
        self.epoch.fetch_add(1, Ordering::Relaxed);
    }

    pub fn epoch(&self) -> u64 {
        self.epoch.load(Ordering::Relaxed)
    }

    /// The list is wanted: the listing thread fetches it once.
    pub fn ask_lobbies(&self) {
        self.ask.store(true, Ordering::Relaxed);
    }

    /// Whether the list was asked for since the last call (and clears it).
    pub fn take_lobby_ask(&self) -> bool {
        self.ask.swap(false, Ordering::Relaxed)
    }

    pub fn set_rooms(&self, list: Vec<Room>, error: String) {
        if let Ok(mut rooms) = self.rooms.lock() {
            rooms.list = list;
            rooms.error = error;
            rooms.at = Some(Instant::now());
        }
    }

    pub fn rooms(&self) -> Rooms {
        self.rooms.lock().map(|r| r.clone()).unwrap_or_default()
    }

    /// One round this game fired, for the net thread.  A burst can produce
    /// more than a state packet could carry, so they are queued rather than
    /// squeezed into one: the queue is bounded, and the oldest goes first.
    pub fn fire(&self, shot: Shot) {
        if let Ok(mut queue) = self.fired.lock() {
            if queue.len() >= MAX_SHOTS {
                queue.remove(0);
            }
            queue.push(shot);
        }
    }

    /// The rounds fired since the last call, oldest first.
    pub fn take_fired(&self) -> Vec<Shot> {
        self.fired.lock().map(|mut q| std::mem::take(&mut *q)).unwrap_or_default()
    }

    /// One round another player fired, for the fiber.
    pub fn push_shot(&self, from: &str, shot: Shot) {
        if let Ok(mut queue) = self.shots.lock() {
            if queue.len() >= MAX_SHOTS {
                queue.remove(0);
            }
            queue.push((from.to_string(), shot));
        }
    }

    /// The rounds the other players fired since the last call, oldest first.
    pub fn take_shots(&self) -> Vec<(String, Shot)> {
        self.shots.lock().map(|mut q| std::mem::take(&mut *q)).unwrap_or_default()
    }

    pub fn set_local(&self, local: Option<Local>) {
        if let Ok(mut slot) = self.local.lock() {
            *slot = local;
        }
    }

    pub fn local(&self) -> Option<Local> {
        self.local.lock().ok().and_then(|l| l.clone())
    }

    /// The world this player's own game has, as the fiber last read it.
    pub fn set_local_world(&self, world: Option<World>) {
        if let Ok(mut slot) = self.local_world.lock() {
            *slot = world;
        }
    }

    pub fn local_world(&self) -> Option<World> {
        self.local_world.lock().ok().and_then(|w| *w)
    }

    /// The world the host's game has, as the net thread last heard it.
    pub fn set_world(&self, world: Option<World>) {
        if let Ok(mut slot) = self.world.lock() {
            *slot = world;
        }
    }

    pub fn world(&self) -> Option<World> {
        self.world.lock().ok().and_then(|w| *w)
    }

    /// The neighbourhood this player's own game has, as the fiber last read it.
    pub fn set_local_remotes(&self, list: Option<Vec<Seen>>) {
        if let Ok(mut slot) = self.local_remotes.lock() {
            *slot = list.map(|l| (l, Instant::now()));
        }
    }

    /// With when it was read out of the game.
    pub fn local_remotes(&self) -> Option<(Vec<Seen>, Instant)> {
        self.local_remotes.lock().ok().and_then(|l| l.clone())
    }

    /// The neighbourhood the host last sent.
    /// `ts`: the sender's clock when it was read (`crate::glide::stamp`), if said.
    pub fn set_remotes(&self, list: Vec<Seen>, ts: Option<u32>) {
        if let Ok(mut slot) = self.remotes.lock() {
            *slot = Some(Street { list, at: Instant::now(), ts });
        }
    }

    /// The host's neighbourhood, while it is fresh.
    pub fn remotes(&self) -> Option<Vec<Seen>> {
        self.remotes_stamped().map(|s| s.list)
    }

    /// The same list with the instant its packet arrived, so a caller can tell
    /// a new packet from the one it already applied.
    pub fn remotes_stamped(&self) -> Option<Street> {
        let slot = self.remotes.lock().ok()?;
        slot.as_ref().filter(|s| s.at.elapsed() <= REMOTES_ALIVE).cloned()
    }

    pub fn clear_remotes(&self) {
        if let Ok(mut slot) = self.remotes.lock() {
            *slot = None;
        }
    }

    /// LinkoArts: a player's packet, for the game's loop to play back (`crate::glide`): every one,
    /// not only the newest of a frame.
    pub fn push_move(&self, uid: &str, m: crate::glide::Move) {
        if let Ok(mut moves) = self.moves.lock() {
            let list = moves.entry(uid.to_string()).or_default();
            if list.len() >= 64 {
                list.remove(0);
            }
            list.push(m);
        }
    }

    /// The packets of a player's since the last call, oldest first.
    pub fn take_moves(&self, uid: &str) -> Vec<crate::glide::Move> {
        self.moves.lock().ok().and_then(|mut m| m.get_mut(uid).map(std::mem::take)).unwrap_or_default()
    }

    pub fn upsert_peer(&self, uid: &str, peer: Peer) {
        if let Ok(mut peers) = self.peers.lock() {
            peers.insert(uid.to_string(), peer);
        }
    }

    pub fn drop_peer(&self, uid: &str) {
        if let Ok(mut moves) = self.moves.lock() {
            moves.remove(uid);
        }
        if let Ok(mut peers) = self.peers.lock() {
            peers.remove(uid);
        }
        if let Ok(mut outfits) = self.outfits.lock() {
            outfits.remove(uid);
        }
        if let Ok(mut shapes) = self.shapes.lock() {
            shapes.remove(uid);
        }
        if let Ok(mut faces) = self.faces.lock() {
            faces.remove(uid);
        }
        if let Ok(mut spawns) = self.spawns.lock() {
            spawns.remove(uid);
        }
    }

    pub fn clear_peers(&self) {
        if let Ok(mut moves) = self.moves.lock() {
            moves.clear();
        }
        if let Ok(mut peers) = self.peers.lock() {
            peers.clear();
        }
        if let Ok(mut spawns) = self.spawns.lock() {
            spawns.clear();
        }
    }

    /// Every other player whose packets came, by name, with the seconds since the last one
    /// (none forgotten, unlike [`Shared::peers`]).
    pub fn peer_ages(&self) -> Vec<(String, f32)> {
        let now = Instant::now();
        self.peers
            .lock()
            .map(|peers| peers.values().map(|p| (p.name.clone(), now.duration_since(p.seen).as_secs_f32())).collect())
            .unwrap_or_default()
    }

    /// A player left the lobby.
    pub fn note_left(&self, name: &str) {
        if let Ok(mut left) = self.left.lock() {
            left.retain(|(n, at)| n != name && at.elapsed() < LEFT_KEPT);
            left.push((name.to_string(), Instant::now()));
        }
    }

    /// Who left in the last minute.
    pub fn recent_left(&self) -> Vec<String> {
        self.left
            .lock()
            .map(|left| left.iter().filter(|(_, at)| at.elapsed() < LEFT_KEPT).map(|(n, _)| n.clone()).collect())
            .unwrap_or_default()
    }

    /// What this player's own mods made, as the fiber last read it.
    pub fn set_local_spawns(&self, list: Option<Vec<Seen>>) {
        if let Ok(mut slot) = self.local_spawns.lock() {
            *slot = list.map(|l| (l, Instant::now()));
        }
    }

    /// LinkoArts: this player owns the lobby's world from now on (`promote`).
    pub fn set_promoted(&self, on: bool) {
        self.promoted.store(on, Ordering::Relaxed);
    }

    pub fn promoted(&self) -> bool {
        self.promoted.load(Ordering::Relaxed)
    }

    /// LinkoArts: what this player wears now (the fiber reads it about once a second).
    pub fn set_local_outfit(&self, keys: Vec<u64>) {
        if let Ok(mut mine) = self.local_outfit.lock() {
            *mine = Some(keys);
        }
    }

    pub fn local_outfit(&self) -> Option<Vec<u64>> {
        self.local_outfit.lock().ok().and_then(|l| l.clone())
    }

    /// What another player wears, as their last packet said.
    pub fn set_peer_outfit(&self, uid: &str, keys: Vec<u64>) {
        if let Ok(mut outfits) = self.outfits.lock() {
            outfits.insert(uid.to_string(), keys);
        }
    }

    pub fn peer_outfit(&self, uid: &str) -> Option<Vec<u64>> {
        self.outfits.lock().ok().and_then(|o| o.get(uid).cloned())
    }

    /// LinkoArts: this player's body shape now (the fiber reads it about once a second).
    pub fn set_local_shape(&self, shape: crate::shape::Shape) {
        if let Ok(mut mine) = self.local_shape.lock() {
            *mine = Some(shape);
        }
    }

    pub fn local_shape(&self) -> Option<crate::shape::Shape> {
        self.local_shape.lock().ok().and_then(|l| l.clone())
    }

    /// Another player's body shape, as their last packet said.
    pub fn set_peer_shape(&self, uid: &str, shape: crate::shape::Shape) {
        if let Ok(mut shapes) = self.shapes.lock() {
            shapes.insert(uid.to_string(), shape);
        }
    }

    pub fn peer_shape(&self, uid: &str) -> Option<crate::shape::Shape> {
        self.shapes.lock().ok().and_then(|s| s.get(uid).cloned())
    }

    /// LinkoArts: our own id in the lobby (`player_uid`), set on joining.
    pub fn set_self_uid(&self, uid: &str) {
        if let Ok(mut me) = self.self_uid.lock() {
            *me = uid.to_string();
        }
    }

    pub fn self_uid(&self) -> String {
        self.self_uid.lock().map(|u| u.clone()).unwrap_or_default()
    }

    /// A hit this game made on another player's copy, for the net thread.
    pub fn hit(&self, to: &str, damage: i32, weapon: u32) {
        if let Ok(mut q) = self.hits_out.lock()
            && q.len() < 64
        {
            q.push((to.to_string(), damage, weapon));
        }
    }

    pub fn take_hits(&self) -> Vec<(String, i32, u32)> {
        self.hits_out.lock().map(|mut q| std::mem::take(&mut *q)).unwrap_or_default()
    }

    /// A hit another player's game made on us, for the fiber.
    pub fn hurt(&self, from: &str, damage: i32, weapon: u32) {
        if let Ok(mut q) = self.hurts.lock()
            && q.len() < 64
        {
            q.push((from.to_string(), damage, weapon));
        }
    }

    pub fn take_hurts(&self) -> Vec<(String, i32, u32)> {
        self.hurts.lock().map(|mut q| std::mem::take(&mut *q)).unwrap_or_default()
    }

    /// We died, and `by` did it: for the net thread to tell everyone.
    pub fn killed_by(&self, by: &str) {
        if let Ok(mut q) = self.killed_by.lock()
            && q.len() < 8
        {
            q.push(by.to_string());
        }
    }

    pub fn take_killed_by(&self) -> Vec<String> {
        self.killed_by.lock().map(|mut q| std::mem::take(&mut *q)).unwrap_or_default()
    }

    /// A kill in the lobby (killer, victim), for the fiber to show.
    pub fn kill_seen(&self, by: &str, victim: &str) {
        if let Ok(mut q) = self.kill_feed.lock()
            && q.len() < 16
        {
            q.push((by.to_string(), victim.to_string()));
        }
    }

    pub fn take_kill_feed(&self) -> Vec<(String, String)> {
        self.kill_feed.lock().map(|mut q| std::mem::take(&mut *q)).unwrap_or_default()
    }

    /// LinkoArts: this player's face shape now (the fiber reads it about once a second).
    pub fn set_local_face(&self, face: crate::face::Face) {
        if let Ok(mut mine) = self.local_face.lock() {
            *mine = Some(face);
        }
    }

    /// This player's face: what the editor does to it now, over the saved one.
    pub fn local_face(&self) -> Option<crate::face::Face> {
        let read = self.local_face.lock().ok().and_then(|l| l.clone());
        let saved = self.saved_face();
        if saved.bones.is_empty() { read } else { Some(read.unwrap_or_default().over(&saved)) }
    }

    /// Another player's face shape, as their last packet said.
    pub fn set_peer_face(&self, uid: &str, face: crate::face::Face) {
        if let Ok(mut faces) = self.faces.lock() {
            faces.insert(uid.to_string(), face);
        }
    }

    pub fn peer_face(&self, uid: &str) -> Option<crate::face::Face> {
        self.faces.lock().ok().and_then(|f| f.get(uid).cloned())
    }

    pub fn local_spawns(&self) -> Option<(Vec<Seen>, Instant)> {
        self.local_spawns.lock().ok().and_then(|l| l.clone())
    }

    /// What another player's mods made, as their last packet said.
    pub fn set_peer_spawns(&self, uid: &str, list: Vec<Seen>, ts: Option<u32>) {
        if let Ok(mut spawns) = self.spawns.lock() {
            spawns.insert(uid.to_string(), Street { list, at: Instant::now(), ts });
        }
    }

    /// Every other player's spawns while fresh, by player.
    /// Each player's spawns while fresh, with the instant their packet came (the tracker steps
    /// once per packet, not once per frame).
    pub fn peer_spawns(&self) -> Vec<(String, Street)> {
        let Ok(spawns) = self.spawns.lock() else { return Vec::new() };
        spawns
            .iter()
            .filter(|(_, s)| s.at.elapsed() <= REMOTES_ALIVE)
            .map(|(uid, s)| (uid.clone(), s.clone()))
            .collect()
    }

    pub fn peers(&self) -> Vec<(String, Peer)> {
        let now = Instant::now();
        let mut out: Vec<(String, Peer)> = match self.peers.lock() {
            Ok(peers) => peers.iter().map(|(k, v)| (k.clone(), v.clone())).collect(),
            Err(_) => Vec::new(),
        };
        out.retain(|(_, p)| now.duration_since(p.seen) < Duration::from_secs(15));
        out.sort_by(|a, b| a.1.name.cmp(&b.1.name));
        out
    }

    /// LinkoArts: an order for the server's account, sent by the net thread.
    pub fn ask_account(&self, ask: AccountAsk) {
        if let Ok(mut asks) = self.account_asks.lock() {
            asks.push(ask);
        }
    }

    pub fn take_account_asks(&self) -> Vec<AccountAsk> {
        self.account_asks.lock().map(|mut a| std::mem::take(&mut *a)).unwrap_or_default()
    }

    /// LinkoArts: the saved character to put on this player (its clothes and its body).
    pub fn set_restore(&self, look: &crate::account::Look) {
        if let Ok(mut slot) = self.restore_outfit.lock() {
            *slot = look.outfit.clone();
        }
        if let Ok(mut slot) = self.restore_shape.lock() {
            *slot = look.shape.clone();
        }
        if let Ok(mut slot) = self.saved_face.lock() {
            *slot = look.face.clone().unwrap_or_default();
        }
    }

    /// LinkoArts: the clothes alone to put on this player (their own, after a shift's uniform).
    pub fn set_restore_outfit(&self, keys: Vec<u64>) {
        if let Ok(mut slot) = self.restore_outfit.lock() {
            *slot = Some(keys);
        }
    }

    /// Out of the server: the face is the game's again.
    pub fn forget_saved_face(&self) {
        if let Ok(mut slot) = self.saved_face.lock() {
            *slot = crate::face::Face::default();
        }
    }

    /// The saved character's face, put on this player; empty for none.
    pub fn saved_face(&self) -> crate::face::Face {
        self.saved_face.lock().map(|f| f.clone()).unwrap_or_default()
    }

    /// The clothes still to put on this player; [`Shared::restored_outfit`] once they are.
    pub fn restore_outfit(&self) -> Option<Vec<u64>> {
        self.restore_outfit.lock().ok().and_then(|r| r.clone())
    }

    /// The clothes `fold` are on: nothing left to put on (unless another set came meanwhile).
    pub fn restored_outfit(&self, fold: u64) {
        if let Ok(mut slot) = self.restore_outfit.lock()
            && slot.as_deref().is_some_and(|keys| crate::outfit::fold(keys) == fold)
        {
            *slot = None;
        }
    }

    /// Whether a body is waiting to be given to this player.
    pub fn restore_shape_waiting(&self) -> bool {
        self.restore_shape.lock().is_ok_and(|r| r.is_some())
    }

    /// The body to give this player, once.
    pub fn take_restore_shape(&self) -> Option<crate::shape::Shape> {
        self.restore_shape.lock().ok().and_then(|mut r| r.take())
    }

    pub fn status(&self) -> Status {
        self.status.lock().map(|s| s.clone()).unwrap_or_default()
    }

    pub fn update(&self, f: impl FnOnce(&mut Status)) {
        if let Ok(mut status) = self.status.lock() {
            f(&mut status);
            self.follow_preview(&status);
        }
    }

    /// [`Shared::update`] that says what `f` returned (`None` when the lock was poisoned).
    pub fn update_with<T>(&self, f: impl FnOnce(&mut Status) -> T) -> Option<T> {
        self.status.lock().ok().map(|mut status| {
            let out = f(&mut status);
            self.follow_preview(&status);
            out
        })
    }

    /// LinkoArts: the preview's flag and the look sent, as the status now says.
    fn follow_preview(&self, status: &Status) {
        let preview = &status.account.preview;
        self.previewing.store(preview.active, Ordering::Relaxed);
        if let Ok(mut out) = self.look_out.lock()
            && out.0 != preview.shown
        {
            *out = (preview.shown.clone(), preview.shown.as_ref().map(crate::account::Look::parse));
        }
    }

    /// LinkoArts: a new look is being seen before it is kept: the player stands still, the mod's
    /// status line and names are hidden, the lobby is sent nothing of the look.
    pub fn previewing(&self) -> bool {
        self.previewing.load(Ordering::Relaxed)
    }

    /// LinkoArts: the server moves this player there (`teleport`).
    pub fn set_teleport(&self, p: [f32; 3]) {
        if let Ok(mut slot) = self.teleport.lock() {
            *slot = Some(p);
        }
    }

    pub fn take_teleport(&self) -> Option<[f32; 3]> {
        self.teleport.lock().ok().and_then(|mut t| t.take())
    }

    /// LinkoArts: the fiber says whether the player is in the world yet (`status.ini`'s
    /// `in_world=`, which the welcome window waits for).
    pub fn set_in_world(&self, on: bool) {
        if self.in_world.swap(on, Ordering::Relaxed) != on {
            self.update(|s| s.in_world = on);
        }
    }

    pub fn in_world(&self) -> bool {
        self.in_world.load(Ordering::Relaxed)
    }

    /// The saved look the lobby is sent instead of the player's own (after «Отмена»).
    fn shown(&self) -> Option<crate::account::Look> {
        self.look_out.lock().ok().and_then(|o| o.1.clone())
    }

    /// What the lobby is sent of this player's clothes: nothing while a preview lasts, the saved
    /// look's after «Отмена», else what the player wears.
    pub fn outfit_out(&self) -> Option<Vec<u64>> {
        if self.previewing() {
            return None;
        }
        self.shown().and_then(|l| l.outfit).or_else(|| self.local_outfit())
    }

    /// The same for the body.
    pub fn shape_out(&self) -> Option<crate::shape::Shape> {
        if self.previewing() {
            return None;
        }
        self.shown().and_then(|l| l.shape).or_else(|| self.local_shape())
    }

    /// The same for the face.
    pub fn face_out(&self) -> Option<crate::face::Face> {
        if self.previewing() {
            return None;
        }
        self.shown().and_then(|l| l.face).or_else(|| self.local_face())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn peer(name: &str) -> Peer {
        Peer {
            name: name.into(),
            p: [0.0; 3],
            h: 0.0,
            hp: 100,
            alive: true,
            seen: Instant::now(),
            vehicle: None,
            gun: Gun::default(),
            model: 0,
            seat: None,
        }
    }

    #[test]
    fn peers_are_kept_by_player_uid_and_sorted_by_name() {
        let s = Shared::new();
        s.upsert_peer("b", peer("zoe"));
        s.upsert_peer("a", peer("adam"));
        let names: Vec<String> = s.peers().into_iter().map(|(_, p)| p.name).collect();
        assert_eq!(names, vec!["adam", "zoe"]);
    }

    #[test]
    fn an_old_peer_is_no_longer_listed() {
        let s = Shared::new();
        let mut old = peer("gone");
        old.seen = Instant::now() - Duration::from_secs(60);
        s.upsert_peer("x", old);
        assert!(s.peers().is_empty());
    }

    #[test]
    fn the_hosts_world_and_our_own_are_kept_apart() {
        let s = Shared::new();
        let mine = World::at(9, 15, 1, 0);
        let theirs = World::at(21, 40, 2, 3);
        s.set_local_world(Some(mine));
        assert!(s.world().is_none());
        s.set_world(Some(theirs));
        assert_eq!(s.local_world(), Some(mine));
        assert_eq!(s.world(), Some(theirs));
        s.set_world(None);
        assert!(s.world().is_none());
    }

    #[test]
    fn a_neighbourhood_is_dropped_when_the_host_goes_quiet() {
        let s = Shared::new();
        assert!(s.remotes().is_none());
        s.set_remotes(vec![Seen::ped(1, [0.0; 3], 0.0)], None);
        assert_eq!(s.remotes().unwrap().len(), 1);
        s.set_local_remotes(Some(vec![Seen::vehicle(2, [1.0; 3], 0.5)]));
        assert_eq!(s.local_remotes().unwrap().0[0].m, 2);
        s.clear_remotes();
        assert!(s.remotes().is_none());
    }

    #[test]
    fn menu_actions_are_queued_once_and_taken_once() {
        let s = Shared::new();
        assert!(s.take_commands().is_empty());
        s.ask(Command::Refresh);
        s.ask(Command::Refresh);
        s.ask(Command::Create { public: true });
        s.ask(Command::JoinCode("ABC234".into()));
        assert_eq!(
            s.take_commands(),
            vec![Command::Refresh, Command::Create { public: true }, Command::JoinCode("ABC234".into())]
        );
        assert!(s.take_commands().is_empty());
    }

    #[test]
    fn a_menu_action_drops_the_session_it_was_asked_in() {
        let s = Shared::new();
        let before = s.epoch();
        // A refresh is not a reason to leave the lobby we are in.
        s.ask(Command::Refresh);
        assert_eq!(s.epoch(), before);
        // Leaving, creating or joining one is: the socket is dropped for it.
        for command in [Command::Leave, Command::Create { public: true }, Command::JoinCode("ABC234".into())] {
            let epoch = s.epoch();
            s.ask(command);
            assert_ne!(s.epoch(), epoch);
        }
    }

    #[test]
    fn an_epoch_change_is_what_drops_a_session() {
        let s = Shared::new();
        let before = s.epoch();
        s.bump_epoch();
        assert_ne!(s.epoch(), before);
    }

    #[test]
    fn the_menu_asks_for_the_list_and_gets_it() {
        let s = Shared::new();
        assert!(!s.take_lobby_ask());
        s.ask_lobbies();
        s.ask_lobbies();
        // Asked twice before the fetch: one fetch.
        assert!(s.take_lobby_ask());
        assert!(!s.take_lobby_ask());
        s.set_rooms(
            vec![Room { id: "public::1".into(), players: 2, ..Room::default() }],
            String::new(),
        );
        let rooms = s.rooms();
        assert_eq!(rooms.list.len(), 1);
        assert_eq!(rooms.list[0].players, 2);
        assert!(rooms.error.is_empty());
        assert!(rooms.at.is_some());
    }

    #[test]
    fn a_players_spawns_are_kept_by_player_and_go_with_them() {
        let s = Shared::new();
        assert!(s.peer_spawns().is_empty());
        s.set_peer_spawns("a", vec![Seen::vehicle(7, [1.0; 3], 0.0)], None);
        s.set_peer_spawns("b", vec![Seen::ped(8, [2.0; 3], 0.0)], None);
        assert_eq!(s.peer_spawns().len(), 2);
        s.drop_peer("a");
        let left = s.peer_spawns();
        assert_eq!(left.len(), 1);
        assert_eq!(left[0].0, "b");
        s.clear_peers();
        assert!(s.peer_spawns().is_empty());
    }

    #[test]
    fn the_local_state_is_the_last_one_written() {
        let s = Shared::new();
        assert!(s.local().is_none());
        s.set_local(Some(Local {
            p: [1.0, 2.0, 3.0],
            h: 1.0,
            hp: 200,
            alive: true,
            at: Instant::now(),
            vehicle: None,
            gun: Gun::default(),
            model: 0,
            seat: None,
        }));
        assert_eq!(s.local().unwrap().p, [1.0, 2.0, 3.0]);
        s.set_local(None);
        assert!(s.local().is_none());
    }

    #[test]
    fn shots_are_queued_once_and_taken_once() {
        let s = Shared::new();
        assert!(s.take_fired().is_empty());
        assert!(s.take_shots().is_empty());
        let a = Shot::new(1, [0.0; 3], [1.0; 3], 20);
        let b = Shot::new(2, [2.0; 3], [3.0; 3], 30);
        s.fire(a);
        s.fire(b);
        assert_eq!(s.take_fired(), vec![a, b]);
        assert!(s.take_fired().is_empty());
        s.push_shot("peer", a);
        let got = s.take_shots();
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].0, "peer");
        assert_eq!(got[0].1, a);
        assert!(s.take_shots().is_empty());
    }

    #[test]
    fn a_burst_is_bounded_in_both_directions() {
        let s = Shared::new();
        for i in 0..(MAX_SHOTS as i32 + 10) {
            s.fire(Shot::new(1, [0.0; 3], [0.0; 3], i));
            s.push_shot("p", Shot::new(1, [0.0; 3], [0.0; 3], i));
        }
        let fired = s.take_fired();
        assert_eq!(fired.len(), MAX_SHOTS);
        // The oldest went, the newest stayed.
        assert_eq!(fired.last().unwrap().dm, MAX_SHOTS as i32 + 9);
        assert_eq!(s.take_shots().len(), MAX_SHOTS);
    }
}
