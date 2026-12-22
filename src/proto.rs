//! The ROCKNITE ONLINE wire protocol, as `online-api.md` documents it.
//!
//! Everything with a node is one JSON envelope `{v, op, payload}`; the gameplay
//! payload inside `relay` is opaque to the node and ours to define.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

pub const PROTOCOL: i64 = 1;

/// A 64-bit model key on the wire.
///
/// A model key is a 64-bit hash, and a JSON number does not survive the lobby
/// relay: the node re-serialises the payload through a double, and doubles keep
/// 53 bits, so `0x4892BE1F9E76DE37` left one side and `0x4892BE1F9E76E1F0`
/// arrived at the other (measured with two probes and no game: the sender is
/// told the key by name, the receiver prints what it got).  A key that has
/// been rounded like that is not a model the game has, so `HAS_MODEL_LOADED`
/// never says yes and no car is ever made.  Written as hex text it crosses the
/// relay unchanged; a number is still read, so an older build is understood.
pub mod u64hex {
    use serde::de::{self, Visitor};
    use serde::{Deserializer, Serializer};
    use std::fmt;

    pub fn serialize<S: Serializer>(key: &u64, out: S) -> Result<S::Ok, S::Error> {
        out.serialize_str(&format!("{key:016X}"))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(input: D) -> Result<u64, D::Error> {
        struct Key;

        impl Visitor<'_> for Key {
            type Value = u64;

            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("a 16-digit hex model key, or a number")
            }

            fn visit_str<E: de::Error>(self, text: &str) -> Result<u64, E> {
                let text = text.trim();
                let digits = text
                    .strip_prefix("0x")
                    .or_else(|| text.strip_prefix("0X"))
                    .unwrap_or(text);
                u64::from_str_radix(digits, 16)
                    .map_err(|_| E::custom(format!("{text:?} is not a model key")))
            }

            fn visit_u64<E: de::Error>(self, value: u64) -> Result<u64, E> {
                Ok(value)
            }

            fn visit_i64<E: de::Error>(self, value: i64) -> Result<u64, E> {
                Ok(value as u64)
            }

            fn visit_f64<E: de::Error>(self, value: f64) -> Result<u64, E> {
                Ok(value as u64)
            }
        }

        input.deserialize_any(Key)
    }
}

/// `{"v":1,"op":…,"payload":…}`.
pub fn envelope(op: &str, payload: Value) -> String {
    json!({ "v": PROTOCOL, "op": op, "payload": payload }).to_string()
}

/// One message from a node.
#[derive(Debug, Clone, Deserialize)]
pub struct Message {
    #[serde(default)]
    pub v: i64,
    pub op: String,
    #[serde(default)]
    pub payload: Value,
}

impl Message {
    pub fn parse(text: &str) -> Result<Message, String> {
        serde_json::from_str(text).map_err(|e| format!("bad node message: {e}"))
    }

    /// `payload.<field>` as a string.
    pub fn text(&self, field: &str) -> String {
        self.payload
            .get(field)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string()
    }

    /// The error code a node used, if this message is one.
    pub fn error(&self) -> Option<(&str, &str)> {
        if self.op != "error" {
            return None;
        }
        Some((
            self.payload.get("code").and_then(Value::as_str).unwrap_or("error"),
            self.payload.get("message").and_then(Value::as_str).unwrap_or(""),
        ))
    }
}

// ---- nodes.json -----------------------------------------------------------

#[derive(Debug, Clone, Deserialize)]
pub struct NodesResponse {
    pub success: bool,
    #[serde(default)]
    pub data: Option<Nodes>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct Nodes {
    #[serde(default)]
    pub generated_at: u64,
    #[serde(default)]
    pub ttl: u32,
    #[serde(default)]
    pub nodes: Vec<Node>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct Node {
    pub id: String,
    #[serde(default)]
    pub name: String,
    pub url: String,
    #[serde(default)]
    pub region: String,
    #[serde(default)]
    pub games: Vec<String>,
    #[serde(default)]
    pub lobby_classes: Vec<String>,
    #[serde(default)]
    pub trust: String,
    #[serde(default)]
    pub max_players: u32,
    #[serde(default)]
    pub current_players: u32,
    #[serde(default)]
    pub version: u32,
    #[serde(default)]
    pub ttl: u32,
}

impl Node {
    /// The node takes this game: either it names it, or it is a `generic` node.
    pub fn accepts(&self, game_id: &str) -> bool {
        self.names_game(game_id) || self.games.iter().any(|g| g == "generic")
    }

    /// The node lists this game by name, so it is the one that hosts its
    /// lobbies; a `generic` node only takes it for games it knows nothing of.
    pub fn names_game(&self, game_id: &str) -> bool {
        self.games.iter().any(|g| g == game_id)
    }

    /// The node hosts the anonymous lobby class we land in.
    pub fn takes_anonymous(&self) -> bool {
        self.lobby_classes.iter().any(|c| c == "crack")
    }

    /// `wss://host` becomes `wss://host/ws`; a node that names a path keeps it.
    pub fn ws_url(&self) -> String {
        let base = self.url.trim_end_matches('/');
        format!("{base}/ws")
    }
}

// ---- the lobby list -------------------------------------------------------

/// `GET <MAIN>/v1/online/lobbies?game_id=…`, which MAIN answers, not a node.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct LobbiesResponse {
    pub success: bool,
    #[serde(default)]
    pub data: Option<Lobbies>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct Lobbies {
    #[serde(default)]
    pub generated_at: u64,
    #[serde(default)]
    pub ttl: u32,
    #[serde(default)]
    pub lobbies: Vec<Lobby>,
}

/// One public lobby, as the list gives it: private lobbies never appear here.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct Lobby {
    /// The lobby on **its** node; opaque, and what `join { room_id }` takes.
    pub lobby_id: String,
    /// The node that hosts it, and the one to dial.
    #[serde(default)]
    pub node_id: String,
    #[serde(default)]
    pub game_id: String,
    /// `official`, `modded`, `community`, `crack` or `cheater`.
    #[serde(default)]
    pub class: String,
    /// `waiting`, `in_game`, `full` or `maintenance`.
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub players: u32,
    #[serde(default)]
    pub max_players: u32,
    #[serde(default)]
    pub full: bool,
    #[serde(default)]
    pub region: String,
    #[serde(default)]
    pub version: u32,
}

// ---- our relay payload ----------------------------------------------------
//
// Small keys on purpose: this is the one thing we send ten times a second.
//   t  the kind ("s" = state, "bye" = leaving)
//   n  the player's name, as the lobby knows it
//   p  position [x, y, z]
//   h  heading, radians
//   hp health
//   a  alive
//   r  the player's role: "host" on the one whose lobby it is, else "client"
//   w  the host's world (clock, weather, wanted level): the host's packets only
//   v  the car the sender is sitting in, when it is in one
//   g  the gun in the sender's hands, and whether they are firing
//
// A shot does not ride along with the state: it is an event of its own (see
// [`Shot`]), sent the moment it happens.

/// The parts of the world one player owns and the others copy.  The host reads
/// them from its own game and sends them; every client applies them, so the
/// time of day, the sky and the police are the same on both sides.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct World {
    /// Hour and minute of the host's clock.
    #[serde(default)]
    pub tm: [i32; 2],
    /// The weather the host has, as the game's hash of its own name (`0`: none).
    #[serde(default)]
    pub wt: u32,
    /// The host's wanted level.
    #[serde(default)]
    pub wl: i32,
}

impl World {
    pub fn at(hour: i32, minute: i32, weather: u32, wanted: i32) -> World {
        World { tm: [hour.rem_euclid(24), minute.rem_euclid(60)], wt: weather, wl: wanted.max(0) }
    }
}

/// The gun a player has in hand, and what they are doing with it.  The other
/// clients give the same weapon to the player's puppet, so what is pointed at
/// them across the street is what is on the wire; the shots themselves are
/// [`Shot`] events, because a gun's cadence is faster than the state rate.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Gun {
    /// The weapon's hash (`GET_CURRENT_PED_WEAPON`); `0` when bare-handed.
    #[serde(default)]
    pub w: u32,
    /// Firing at this instant (`IS_PED_SHOOTING`).
    #[serde(default)]
    pub sg: bool,
    /// LinkoArts: the stars the carrier has (`GET_PLAYER_WANTED_LEVEL`), 0-5. They ride on the gun
    /// because the gun goes in every state packet; a mod without the field ignores it.
    #[serde(default, skip_serializing_if = "is_zero8")]
    pub wl: u8,
    /// LinkoArts: the carrier is reloading (`IS_PED_RELOADING`).
    #[serde(default, skip_serializing_if = "is_false")]
    pub rl: bool,
}

/// One round, as its shooter's game computed it: from the muzzle to whatever
/// the crosshair was on.  Every other client fires that same round in its own
/// world, so the bullet, the impact, the sound and the damage are the game's
/// own rather than a drawing of somebody else's.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct Shot {
    /// The weapon's hash: what the round is fired from.
    #[serde(default)]
    pub w: u32,
    /// Where the round leaves the shooter, in world coordinates.
    #[serde(default)]
    pub o: [f32; 3],
    /// Where it lands: an entity, a wall, or a point far down the crosshair.
    #[serde(default)]
    pub p: [f32; 3],
    /// What the round takes off what it hits.
    #[serde(default)]
    pub dm: i32,
    /// LinkoArts: not a round but an explosion at `p` (a grenade went off in the thrower's game),
    /// of this type (`ADD_EXPLOSION`'s). Sent with `dm` 0, so a mod without the field fires nothing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ex: Option<i32>,
    /// LinkoArts: a throw (a grenade leaving the hand) whose explosion follows as an `ex` event: a
    /// mod that draws explosions fires nothing for it, an older one fires it as before.
    #[serde(default, skip_serializing_if = "is_false")]
    pub th: bool,
}

impl Shot {
    pub fn new(w: u32, o: [f32; 3], p: [f32; 3], dm: i32) -> Shot {
        Shot { w, o, p, dm: dm.max(0), ..Shot::default() }
    }

    /// LinkoArts: an explosion of type `kind` at `p`, set off by weapon `w`. It takes nothing off
    /// on the wire (`dm` 0): an older mod drops it, a newer one sets the explosion off in its world.
    pub fn explosion(w: u32, p: [f32; 3], kind: i32) -> Shot {
        Shot { w, o: p, p, dm: 0, ex: Some(kind), th: false }
    }

    /// This round as a relay payload: the round's own keys plus the `t` kind
    /// that says it is one (`"f"`, like the state's `"s"` and the
    /// neighbourhood's `"e"`).
    pub fn value(&self) -> Value {
        let mut value = serde_json::to_value(self).unwrap_or(Value::Null);
        value["t"] = Value::String("f".into());
        value
    }
}

/// The car a player is sitting in, as they last saw it: which car, where it is
/// and which way it points.  A player who takes a car is that car on the other
/// side's screen, not a pedestrian running after it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct Ride {
    /// The game's model key of the vehicle (`GET_ENTITY_MODEL`).
    #[serde(default, with = "u64hex")]
    pub m: u64,
    /// The vehicle's own origin, on the ground.
    #[serde(default)]
    pub p: [f32; 3],
    /// Which way it points, in radians.
    #[serde(default)]
    pub h: f32,
    // LinkoArts: what the car looks like, read by its driver's game (`game::world_sync`). Every
    // field is left out at its default, and a mod without them ignores them.
    /// Doors standing fully open, a bit each (0 the driver's, 1 the front passenger's, 2 and 3
    /// the back ones, 4 the bonnet, 5 the boot).
    #[serde(default, skip_serializing_if = "is_zero8")]
    pub dr: u8,
    /// Doors torn off, the same bits.
    #[serde(default, skip_serializing_if = "is_zero8")]
    pub db: u8,
    /// Windows broken, a bit each (0..7, the game's window indices).
    #[serde(default, skip_serializing_if = "is_zero8")]
    pub wb: u8,
    /// Body health (`GET_VEHICLE_BODY_HEALTH`, 1000 new), when it was read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bh: Option<i16>,
    /// Engine health (`GET_VEHICLE_ENGINE_HEALTH`, 1000 new, below 0 on fire), when it was read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub eh: Option<i16>,
    /// The siren is on (`IS_VEHICLE_SIREN_ON`).
    #[serde(default, skip_serializing_if = "is_false")]
    pub sr: bool,
    /// The car is a wreck (`IS_ENTITY_DEAD`).
    #[serde(default, skip_serializing_if = "is_false")]
    pub dd: bool,
    /// The car's version: a preset of its current kit (`_GET_POSSIBLE_PRESETS_FOR_VEHICLE`), which
    /// is what makes a police or a taxi car of a plain model in this game. `0`: none read.
    #[serde(default, skip_serializing_if = "is_zero32")]
    pub pr: u32,
    /// LinkoArts: a service car's light bar, the mod's own (`crate::police`): 1 with the siren,
    /// 2 the lights alone. The RP server passes it on only from a service on duty.
    #[serde(default, skip_serializing_if = "is_zero8")]
    pub lb: u8,
    /// LinkoArts: where the car's spotlight falls, when it is on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sl: Option<[f32; 3]>,
    /// LinkoArts: the car's nitro burns now (`crate::nitro`): its level, 1–3, the flame's size.
    /// The others draw the flame on their copy.
    #[serde(default, skip_serializing_if = "is_zero8")]
    pub nx: u8,
    /// LinkoArts: its pitch and roll, thousandths of a radian; left out when not known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rt: Option<[i16; 2]>,
    /// LinkoArts: the RP garage's id of this car (`crate::garage`), when it is the driver's own:
    /// the others put its parts on their copy (`car_look`). An older mod ignores it.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub gl: u64,
}

impl Ride {
    /// A car at a place, of nothing but its model: the state a mod before LinkoArts' sends.
    pub fn at(m: u64, p: [f32; 3], h: f32) -> Ride {
        Ride { m, p, h, ..Ride::default() }
    }
}

/// LinkoArts: the seat a player has in another player's car: whose car (the name that player
/// goes by in the lobby) and which seat (`0` the front passenger's, `1` and on the back ones).
/// A passenger sends this instead of a car of their own ([`State::v`]), so the others put their
/// copy in that car rather than drawing a second car on the same spot.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Seat {
    /// The car's driver: the name their packets carry (`n`).
    pub o: String,
    /// The seat.
    #[serde(default)]
    pub s: i32,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct State {
    pub t: String,
    #[serde(default)]
    pub n: String,
    #[serde(default)]
    pub p: [f32; 3],
    #[serde(default)]
    pub h: f32,
    #[serde(default)]
    pub hp: i32,
    #[serde(default)]
    pub a: bool,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub r: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub w: Option<World>,
    /// The car this player is in, when it is in one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub v: Option<Ride>,
    /// The gun in this player's hands, when they have one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub g: Option<Gun>,
    /// LinkoArts: the model this player's ped is (`GET_ENTITY_MODEL`), so the others draw the
    /// look this player has chosen (Kerosene's model changer, a protagonist swap) instead of
    /// `ped_model`. Left out when unknown; a mod without it ignores the field. Hex text, as
    /// the author's other model keys since 1.1.1 ([`u64hex`]): a number is rounded by the relay.
    #[serde(default, skip_serializing_if = "is_zero", with = "u64hex")]
    pub pm: u64,
    /// LinkoArts: the seat this player has in another player's car, when they ride in one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ps: Option<Seat>,
    /// LinkoArts: knocked out on an RP server (`crate::rp`): the others draw them lying.
    #[serde(default, skip_serializing_if = "is_false")]
    pub dn: bool,
    /// LinkoArts: when this player stood there, ms on their own mod's clock (`crate::glide::stamp`):
    /// the others play the packets back on it. `0`, left out: a mod that does not say.
    #[serde(default, skip_serializing_if = "is_zero32")]
    pub ts: u32,
}

fn is_zero(v: &u64) -> bool {
    *v == 0
}

pub(crate) fn is_zero8(v: &u8) -> bool {
    *v == 0
}

pub(crate) fn is_zero32(v: &u32) -> bool {
    *v == 0
}

pub(crate) fn is_false(v: &bool) -> bool {
    !*v
}

impl State {
    pub fn alive(name: &str, p: [f32; 3], h: f32, hp: i32, alive: bool) -> State {
        State { t: "s".into(), n: name.into(), p, h, hp, a: alive, ..State::default() }
    }

    /// Says whose packet this is: `"host"` or `"client"`.
    pub fn owned_by(mut self, role: &str) -> State {
        self.r = role.to_string();
        self
    }

    /// Attaches the world this player owns; only a host has one.
    pub fn with_world(mut self, world: World) -> State {
        self.w = Some(world);
        self
    }

    /// Attaches the car this player is sitting in, when it is in one.
    pub fn with_ride(mut self, ride: Ride) -> State {
        self.v = Some(ride);
        self
    }

    /// Attaches the seat this player has in another player's car.
    pub fn with_seat(mut self, seat: Seat) -> State {
        self.ps = Some(seat);
        self
    }

    /// Attaches the model this player's ped is.
    pub fn with_model(mut self, model: u64) -> State {
        self.pm = model;
        self
    }

    /// Attaches the gun this player has in hand; an empty `Gun` is left out of
    /// the packet, since bare hands are the default anyway.  LinkoArts: a gun of
    /// nothing still goes when it carries the player's stars.
    pub fn with_gun(mut self, gun: Gun) -> State {
        if gun != Gun::default() {
            self.g = Some(gun);
        }
        self
    }

    /// The car this player is sitting in, if any.
    pub fn ride(&self) -> Option<Ride> {
        self.v
    }

    /// The gun this player has in hand; bare hands when the packet has none.
    pub fn gun(&self) -> Gun {
        self.g.unwrap_or_default()
    }

    /// The world this packet carries, if it carries one.  A world of nothing
    /// (midnight, no weather, no stars) is still the host's clock.
    pub fn world(&self) -> Option<World> {
        self.w
    }

    /// Whether the sender is the host of the lobby.
    pub fn from_host(&self) -> bool {
        self.r == "host"
    }

    pub fn bye(name: &str) -> State {
        State { t: "bye".into(), n: name.into(), ..State::default() }
    }

    pub fn is_state(&self) -> bool {
        self.t == "s"
    }

    pub fn value(&self) -> Value {
        serde_json::to_value(self).unwrap_or(Value::Null)
    }
}

/// A player a lobby told us about.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct Player {
    #[serde(default)]
    pub player_uid: String,
    #[serde(default)]
    pub username: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_node_names_the_socket_to_open() {
        let node = Node { url: "wss://node-eu-fr-1.rocknite-studio.com".into(), ..Node::default() };
        assert_eq!(node.ws_url(), "wss://node-eu-fr-1.rocknite-studio.com/ws");
        let node = Node { url: "wss://example.test/base/".into(), ..Node::default() };
        assert_eq!(node.ws_url(), "wss://example.test/base/ws");
    }

    #[test]
    fn generic_nodes_take_any_game() {
        let node = Node { games: vec!["generic".into()], ..Node::default() };
        assert!(node.accepts("gta-vi"));
        let node = Node { games: vec!["other".into()], ..Node::default() };
        assert!(!node.accepts("gta-vi"));
    }

    #[test]
    fn a_generic_node_does_not_name_the_game() {
        let node = Node { games: vec!["generic".into()], ..Node::default() };
        assert!(node.accepts("gta-vi"));
        assert!(!node.names_game("gta-vi"));
        let node = Node { games: vec!["generic".into(), "gta-vi".into()], ..Node::default() };
        assert!(node.names_game("gta-vi"));
    }

    #[test]
    fn the_nodes_list_of_the_service_parses() {
        let text = r#"{"success":true,"data":{"generated_at":1,"ttl":30,"nodes":[
            {"id":"rs-eu-fr-two","name":"ROCKNITE EU-FR 2","url":"wss://node-eu-fr-2.rocknite-studio.com",
             "region":"eu-fr","games":["generic","gta-vi"],"lobby_classes":["official","crack"],
             "trust":"official","max_players":64,"current_players":0,"version":24,"ttl":30}]}}"#;
        let parsed: NodesResponse = serde_json::from_str(text).unwrap();
        let nodes = parsed.data.unwrap();
        assert_eq!(nodes.nodes.len(), 1);
        assert!(nodes.nodes[0].accepts("gta-vi"));
        assert!(nodes.nodes[0].takes_anonymous());
    }

    #[test]
    fn a_model_key_crosses_the_relay_as_text() {
        // The relay rounds a big JSON number through a double; a hex string is
        // the same key on both sides.
        let car = Ride::at(0x4892_BE1F_9E76_DE37, [1.0, 2.0, 3.0], 0.5);
        let text = serde_json::to_string(&car).unwrap();
        assert!(text.contains("\"m\":\"4892BE1F9E76DE37\""), "{text}");
        let back: Ride = serde_json::from_str(&text).unwrap();
        assert_eq!(back.m, 0x4892_BE1F_9E76_DE37);
        // An older peer's number, and a 0x-prefixed one, are both understood.
        let old: Ride = serde_json::from_str(r#"{"m":4892,"p":[0.0,0.0,0.0],"h":0.0}"#).unwrap();
        assert_eq!(old.m, 4892);
        let hex: Ride =
            serde_json::from_str(r#"{"m":"0x4892BE1F9E76DE37","p":[0.0,0.0,0.0],"h":0.0}"#)
                .unwrap();
        assert_eq!(hex.m, 0x4892_BE1F_9E76_DE37);
    }

    #[test]
    fn a_players_own_model_crosses_the_relay_as_text() {
        // LinkoArts' `pm`: the same rounding would make a player's model one the game lacks.
        let state = State::alive("Ann", [0.0; 3], 0.0, 200, true).with_model(0x4892_BE1F_9E76_DE37);
        let text = serde_json::to_string(&state).unwrap();
        assert!(text.contains("\"pm\":\"4892BE1F9E76DE37\""), "{text}");
        let back: State = serde_json::from_str(&text).unwrap();
        assert_eq!(back.pm, 0x4892_BE1F_9E76_DE37);
        // Unknown: left out, and a packet without it reads as 0.
        let none = serde_json::to_string(&State::alive("Ann", [0.0; 3], 0.0, 200, true)).unwrap();
        assert!(!none.contains("pm"), "{none}");
        let old: State = serde_json::from_str(r#"{"t":"s","pm":1234}"#).unwrap();
        assert_eq!(old.pm, 1234);
    }

    #[test]
    fn a_packet_carries_the_car_the_player_is_in() {
        let car = Ride::at(0x1234, [1.0, 2.0, 3.0], 0.5);
        let s = State::alive("a", [1.0, 2.0, 3.0], 0.5, 200, true).with_ride(car);
        let back: State = serde_json::from_value(s.value()).unwrap();
        assert_eq!(back.ride(), Some(car));
        // On foot there is no car, and nothing is spent saying so.
        let foot = State::alive("a", [0.0; 3], 0.0, 200, true);
        assert!(!foot.value().as_object().unwrap().contains_key("v"));
    }

    #[test]
    fn the_public_lobby_list_parses() {
        let text = r#"{"success":true,"data":{"game_id":"america","node_id":null,
            "generated_at":1796813323,"ttl":30,"lobbies":[
            {"lobby_id":"public::1bb4","node_id":"rs-eu-fr-one","game_id":"america","class":"crack",
             "status":"waiting","players":1,"max_players":8,"full":false,"region":"eu-fr","version":1}]}}"#;
        let parsed: LobbiesResponse = serde_json::from_str(text).unwrap();
        let list = parsed.data.unwrap().lobbies;
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].lobby_id, "public::1bb4");
        assert_eq!(list[0].node_id, "rs-eu-fr-one");
        assert_eq!((list[0].players, list[0].max_players), (1, 8));
        assert!(!list[0].full);
        // An empty list is a list, not an error.
        let parsed: LobbiesResponse =
            serde_json::from_str(r#"{"success":true,"data":{"lobbies":[]}}"#).unwrap();
        assert!(parsed.data.unwrap().lobbies.is_empty());
    }

    #[test]
    fn a_message_carries_its_error() {
        let m = Message::parse(r#"{"v":1,"op":"error","payload":{"code":"lobby_full","message":"plein"}}"#).unwrap();
        assert_eq!(m.error(), Some(("lobby_full", "plein")));
    }

    #[test]
    fn a_state_packet_survives_the_round_trip() {
        let s = State::alive("joueur-1", [1.5, -2.0, 3.25], 0.5, 100, true);
        let back: State = serde_json::from_value(s.value()).unwrap();
        assert!(back.is_state());
        assert_eq!(back.p, [1.5, -2.0, 3.25]);
        assert_eq!(back.h, 0.5);
        assert_eq!(back.hp, 100);
        assert!(back.a);
        assert!(!back.from_host()); // no role: an old client
        assert!(back.world().is_none());
    }

    #[test]
    fn the_hosts_world_survives_the_round_trip() {
        let world = World::at(21, 40, 0x1234_5678, 3);
        let s = State::alive("hote", [0.0; 3], 0.0, 200, true)
            .owned_by("host")
            .with_world(world);
        let back: State = serde_json::from_value(s.value()).unwrap();
        assert!(back.from_host());
        assert_eq!(back.world(), Some(world));
        assert_eq!(back.world().unwrap().tm, [21, 40]);
    }

    #[test]
    fn a_packet_without_a_world_says_so() {
        let s = State::alive("a", [0.0; 3], 0.0, 200, true).owned_by("client");
        assert!(s.world().is_none());
        // Midnight with a clear sky is still the host's clock: it is sent.
        let midnight = State::alive("h", [0.0; 3], 0.0, 200, true)
            .owned_by("host")
            .with_world(World::default());
        assert_eq!(midnight.world(), Some(World::default()));
        assert!(midnight.from_host());
    }

    #[test]
    fn a_packet_carries_the_gun_in_the_players_hands() {
        let gun = Gun { w: 0x5875_B5DC, sg: true, ..Gun::default() };
        let s = State::alive("a", [0.0; 3], 0.0, 200, true).with_gun(gun);
        let back: State = serde_json::from_value(s.value()).unwrap();
        assert_eq!(back.gun(), gun);
        assert!(back.gun().sg);
        // Bare hands spend nothing saying so.
        let empty = State::alive("a", [0.0; 3], 0.0, 200, true).with_gun(Gun::default());
        assert!(!empty.value().as_object().unwrap().contains_key("g"));
        assert_eq!(empty.gun(), Gun::default());
    }

    #[test]
    fn a_shot_survives_the_round_trip() {
        let shot = Shot::new(0x5875_B5DC, [1.0, 2.0, 3.0], [4.0, 5.0, 6.0], 24);
        let text = serde_json::to_string(&shot).unwrap();
        // Four short keys: this is the one event a burst can send many of.
        let value: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(value.as_object().unwrap().len(), 4);
        let back: Shot = serde_json::from_str(&text).unwrap();
        assert_eq!(back, shot);
        assert_eq!(Shot::new(1, [0.0; 3], [0.0; 3], -5).dm, 0);
    }

    #[test]
    fn the_clock_stays_inside_a_day() {
        assert_eq!(World::at(25, 70, 0, 0).tm, [1, 10]);
        assert_eq!(World::at(-1, -1, 0, -3), World::at(23, 59, 0, 0));
    }

    #[test]
    fn a_passenger_says_whose_car_and_which_seat() {
        let seat = Seat { o: "zoe".into(), s: 2 };
        let state = State::alive("adam", [1.0, 2.0, 3.0], 0.5, 200, true).with_seat(seat.clone());
        let text = serde_json::to_string(&state).unwrap();
        assert!(text.contains(r#""ps":{"o":"zoe","s":2}"#), "{text}");
        let back: State = serde_json::from_str(&text).unwrap();
        assert_eq!(back.ps, Some(seat));
        assert!(back.v.is_none());
        // A mod before the seat leaves it out, and one without it reads none.
        let old: State = serde_json::from_str(r#"{"t":"s","n":"bob","p":[0,0,0],"h":0,"hp":200,"a":true}"#).unwrap();
        assert!(old.ps.is_none());
        assert!(!serde_json::to_string(&old).unwrap().contains("ps"));
    }

    #[test]
    fn a_cars_state_rides_with_it_and_an_older_mod_reads_the_car_alone() {
        let car = Ride { dr: 0b10_0001, db: 0b100, wb: 0b11, bh: Some(640), eh: Some(-200), sr: true, dd: false, pr: 0x5542_604E, ..Ride::at(0x1234, [1.0, 2.0, 3.0], 0.5) };
        let text = serde_json::to_string(&car).unwrap();
        let back: Ride = serde_json::from_str(&text).unwrap();
        assert_eq!(back, car);
        // What an older mod's Ride has is all it reads: the same car at the same place.
        let value: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(value["m"], "0000000000001234");
        assert_eq!(value["h"], 0.5);
        // A plain car spends nothing on what it does not have.
        let plain = serde_json::to_string(&Ride::at(0x1234, [0.0; 3], 0.0)).unwrap();
        assert_eq!(serde_json::from_str::<Value>(&plain).unwrap().as_object().unwrap().len(), 3, "{plain}");
        // And an older mod's car reads as one with nothing open, broken or on.
        let old: Ride = serde_json::from_str(r#"{"m":"1234","p":[0,0,0],"h":0}"#).unwrap();
        assert_eq!(old, Ride::at(0x1234, [0.0; 3], 0.0));
    }

    #[test]
    fn a_cars_garage_id_rides_with_it_only_when_it_is_one() {
        let car = Ride { gl: 7, ..Ride::at(0x1234, [0.0; 3], 0.0) };
        let text = serde_json::to_string(&car).unwrap();
        assert!(text.contains(r#""gl":7"#), "{text}");
        assert_eq!(serde_json::from_str::<Ride>(&text).unwrap().gl, 7);
        assert!(!serde_json::to_string(&Ride::at(0x1234, [0.0; 3], 0.0)).unwrap().contains("gl"));
    }

    #[test]
    fn a_cars_nitro_flame_rides_with_it_only_while_it_burns() {
        let burning = Ride { nx: 3, ..Ride::at(0x1234, [0.0; 3], 0.0) };
        let text = serde_json::to_string(&burning).unwrap();
        assert!(text.contains(r#""nx":3"#), "{text}");
        assert_eq!(serde_json::from_str::<Ride>(&text).unwrap().nx, 3);
        assert!(!serde_json::to_string(&Ride::at(0x1234, [0.0; 3], 0.0)).unwrap().contains("nx"));
    }

    #[test]
    fn a_players_stars_go_even_with_empty_hands() {
        let stars = Gun { wl: 3, ..Gun::default() };
        let s = State::alive("a", [0.0; 3], 0.0, 200, true).with_gun(stars);
        let back: State = serde_json::from_value(s.value()).unwrap();
        assert_eq!(back.gun().wl, 3);
        assert_eq!(back.gun().w, 0);
        // A reload goes with the gun, and neither is spent when there is none.
        let reloading = Gun { w: 1, rl: true, ..Gun::default() };
        let text = serde_json::to_string(&reloading).unwrap();
        assert!(text.contains(r#""rl":true"#) && !text.contains("wl"), "{text}");
        let old: Gun = serde_json::from_str(r#"{"w":5,"sg":false}"#).unwrap();
        assert_eq!((old.wl, old.rl), (0, false));
    }

    #[test]
    fn an_explosion_takes_nothing_off_on_an_older_mod() {
        let boom = Shot::explosion(0x93E2_20BD, [1.0, 2.0, 3.0], 0);
        let back: Shot = serde_json::from_value(boom.value()).unwrap();
        assert_eq!(back.ex, Some(0));
        assert_eq!(back.p, [1.0, 2.0, 3.0]);
        // An older mod fires only rounds that take something off.
        assert_eq!(back.dm, 0);
        let throw = Shot { th: true, ..Shot::new(1, [0.0; 3], [1.0; 3], 60) };
        let text = serde_json::to_string(&throw).unwrap();
        assert!(text.contains(r#""th":true"#) && !text.contains("ex"), "{text}");
    }
}
