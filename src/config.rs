//! `Multi/settings.ini`, next to the `.asi` (ViceHook's mods folder).
//!
//! A plain `key=value` file; `#` and `;` start a comment, `[sections]` are
//! accepted and ignored so the file reads like the other mods' settings.

#[derive(Debug, Clone, PartialEq)]
pub struct Config {
    /// Run at all: the switch F10's Party page and LinkoArts Launcher turn.  Off until the
    /// player turns it on: a mod that dials out on its
    /// own the first time it is installed does not.
    pub enabled: bool,
    /// Where the node list comes from.
    pub nodes_url: String,
    /// The product the nodes must accept.
    pub game_id: String,
    /// The private lobby's 6-character code; empty creates a lobby and shows
    /// the code instead.
    pub lobby_code: String,
    /// Create a public lobby (listed for everyone, no code) instead of a
    /// private one.  F10 sets this when it creates one.
    pub lobby_public: bool,
    /// A public lobby to join, by the id the lobby list shows, and the node
    /// that hosts it.  Empty: none.
    pub lobby_room: String,
    pub lobby_node: String,
    /// A name to show the other players; empty lets the node invent one.
    pub name: String,
    /// Room size asked for when we create the lobby.
    pub max_players: u32,
    /// A node id to use instead of picking the quietest one that names the
    /// game.
    pub node_id: String,
    /// State packets per second (1..=30).
    pub sync_hz: u32,
    /// The ped remote players are drawn with: a name or `0x…` key.
    pub ped_model: String,
    /// Draw the status line and the player list.
    pub hud: bool,
    /// The key held down to show the player list (a key name, see
    /// [`key_code`]).  Empty or `none`: no key.
    pub players_key: String,
    /// LinkoArts: the key that hides and shows the status line (F8 by default). A LinkoArts
    /// build uses F8 for its car camera, so its launcher sets another one.
    pub hud_key: String,
    /// LinkoArts: each player's name above their head.
    pub names: bool,
    /// Replicate the host's pedestrians and vehicles: the host reads what is
    /// around it and the clients spawn puppets for it.
    pub entities: bool,
    /// How far around the host the replicated entities are, in metres.
    pub ent_radius: f32,
    /// Neighbourhood packets per second (1..=10).
    pub ent_hz: u32,
    /// Whether a client keeps its own pedestrians and traffic.  Off: while the
    /// host's world is being received, the game's own population is held at
    /// zero, so what the client draws is the host's street and not a second
    /// copy of its own.  It comes back the moment the host goes quiet.
    pub local_population: bool,
    /// Whether a replicated pedestrian walks on its own legs: the packet then
    /// sets where it is going and the game plays the gait.
    pub peds_walk: bool,
    /// Seat a driver in every replicated car and let it drive the packet's
    /// route, so the wheels and the engine are the game's.
    pub drivers: bool,
    /// How a remote player's double is given legs while its peer moves.
    /// `0`: carried on the segment, no task (it slides).  `1`: a long walk
    /// task, kept alive by a placement that keeps tasks.  `2`: that, and the
    /// locomotion state forced as well.  `3`: the forced state alone.  `4`:
    /// the walk task alone, the ped put back only when it strays.  `5`: as
    /// `1`, without the velocity the placement is given.  `6`, `7`: as `1`,
    /// with other cells in the walk task.  `8`: the follow order Kerosene's
    /// bodyguards are given, after a hidden guide that goes ahead of the
    /// double, which is held on its path.  `9`: the same on its own legs, put
    /// back when it strays.  `10`: the double in the hidden guide's ped group,
    /// on its own legs.  `11`: automatic: `1`, or where the game refuses it the
    /// first of `15`, `13`, `3`, `12`, `9` that shows a walk, or `0` when none does.
    /// `12`: as `9`, pushed onto its path instead of put back.  `13`: the
    /// forced state, pushed onto its path instead of held on it.  `14`: as
    /// `12`, nudged only once its legs are up to its peer's speed.  `15`: as
    /// `14`, on one order at a sprint: its guide's distance sets its gait.
    /// `16`: as `15`, put into its run or sprint once as it sets off.
    ///
    /// `11`, the automatic way, is the default.
    pub gait: u8,
    /// Whether a player off the ground (flying in Kerosene's noclip, on a
    /// ladder, swimming) has its double placed where it is, frame by frame,
    /// instead of walked after it.
    pub in_air: bool,
    /// LinkoArts: each player's look is sent and the others' copies given theirs: clothes
    /// (`crate::outfit`), body (`crate::shape`), face (`crate::face`).
    pub outfit_sync: bool,
    /// LinkoArts: players hurt each other (`crate::fight`). On unless `pvp=0`.
    pub pvp: bool,
    /// The legs test: a double of the mod's own walks, runs and sprints in
    /// front of the player, with no lobby, while the ways of giving it legs
    /// are tried in turn, after a probe of which movement orders the game
    /// takes.  `1`: the guided ways (`gait` 16, 15, 14) and the automatic way.
    /// `2`: those, then the forced state held, the guided ways of the first
    /// runs, the carried double and the walk orders.
    pub legs_test: u8,
    // ---- LinkoArts: the world the same on every screen (`game::world_sync`) ----
    /// A driver's car goes out with its doors, windows, health and siren, and the copies of the
    /// others' cars are given theirs.
    pub car_state: bool,
    /// A car's version (a police, taxi or paint preset of its kit) goes out, and a copy whose kit
    /// differs is given it: a police car is a police car on every screen.
    pub car_presets: bool,
    /// The copy of a car its driver's game wrecked is blown up here too.
    pub car_wreck: bool,
    /// The id of a native `(vehicle, on)` that turns a siren on (`0x…`). This build's natives have
    /// no named one, so it is empty (none) until one is found in game.
    pub siren_native: String,
    /// Each player's stars go out and are shown by their name and in the player list.
    pub wanted_sync: bool,
    /// The host's stars are forced on every client (the mod's behaviour before LinkoArts' 1.1.2).
    pub host_wanted: bool,
    /// A player with stars sends the police around them, and the others draw it there.
    pub police_sync: bool,
    /// How far around the wanted player the police is sent, in metres (20-300).
    pub police_radius: f32,
    /// How many of the nearest police are sent (1-16).
    pub police_most: u32,
    /// The relationship groups the game files its police under (names, comma-separated): a ped
    /// in one of them is police even when it is not fighting the player.
    pub police_groups: String,
    /// A player's reload is played on their double.
    pub reload_sync: bool,
    /// A grenade that goes off in its thrower's game goes off in every other game too.
    pub explosions: bool,
    /// The explosion type that is set off (`ADD_EXPLOSION`'s; 0 is a grenade's in the earlier games).
    pub explosion_type: i32,
    /// LinkoArts: what the Home menu sells is carried out here (`crate::perks`): a bought car, a
    /// teleport. Off: nothing of it can be bought from this game (`perks_off`).
    pub perks: bool,
    /// LinkoArts: on a server with accounts the game's money is the server's $ (`crate::money`).
    pub money_sync: bool,
    /// LinkoArts: research only: the game's script threads logged and `Multi\debug.txt` obeyed
    /// (`game::story_debug`). Off for players.
    pub story_debug: bool,
    /// LinkoArts: MurCHAT's one-time token for a LinkoArts server's sign-in (10 minutes), written
    /// by LinkoArts Launcher; spent by the sign-in, which then clears it (`crate::account`).
    pub mur_token: String,
    /// LinkoArts: the server that token is for (a host or an address); empty: any.
    pub mur_token_server: String,
    /// LinkoArts: the 30-day token a sign-in gave (`auth_ok.token`), for the next ones.
    pub token: String,
    /// LinkoArts: the server that token is for (`https://host/path` or `host:port`); empty: any.
    pub token_server: String,
    /// LinkoArts: while a new look is previewed (`crate::preview`), a camera of the mod's looks at
    /// the player from the front (Z / X turn it, C goes close on the face).  Off by default:
    /// Modmee turns its own camera onto the character while its editor is open.
    pub preview_camera: bool,
    /// The camera type it is made with (`0`: the one Kerosene's freecam found, then
    /// `DEFAULT_SCRIPTED_CAMERA`).
    pub preview_cam_hash: u32,
    /// LinkoArts: a car's nitro (`crate::nitro`): on (single player and a lobby: any car; an RP
    /// server: a car tuned at a workshop), the key held at the wheel, its gauge over the minimap,
    /// the camera's kick and shake, the game's own nitrous kept to the tank (its gauge, its flame).
    pub nitro: bool,
    pub nitro_key: String,
    /// Where its gauge is: 1 over the minimap (bottom left), 2 bottom right, 0 none.
    pub nitro_hud: u8,
    pub nitro_fx: bool,
    pub nitro_native: bool,
    /// LinkoArts: a service car's keys on an RP server (`crate::police`): the light bar and the
    /// siren, the spotlight; and the police's tablet (F10's page).
    pub siren_key: String,
    pub spot_key: String,
    /// LinkoArts: an RP garage's car gets its plate written into the game's memory
    /// (`game::garage_act`). Off until it is seen in game with no crash (the coordinator, 22.12).
    pub garage_plate: bool,
    pub tablet_key: String,
    /// LinkoArts: first aid and the medics' one key on an RP server; empty: the server's (Y).
    pub aid_key: String,
    /// Held close to a player: the cuffs on or off (`crate::cuffs`); `cuff_task`: the game's own
    /// arrest task on the officer meanwhile (a trial).
    pub cuff_key: String,
    pub cuff_task: bool,
    /// The game's own light bar and siren in place of the mod's lamps (`game::police_act`). On, as the
    /// two below (22.12); 0 in settings.ini turns each off without a build.
    pub game_siren: bool,
    /// Marks on the map moved and flashed in place of put anew (`game::colleagues_act`).
    pub blips_move: bool,
    /// The led walks by the game's own task, not moved by the mod (`game::convoy_act`).
    pub lead_task: bool,
    /// LinkoArts: the key held at an RP place where the server says E ([`key_code`]).
    pub use_key: String,
    /// LinkoArts: the emote wheel, held, and the key to dance along or say yes to a pair (`crate::emotes`).
    pub emote_key: String,
    pub dance_key: String,
    /// The wheel's pages back and on, while it is open.
    pub emote_back: String,
    pub emote_on: String,
    /// The same on a pad: the game's own actions (its emotes'), held; empty: none.
    pub emote_pad: String,
    pub dance_pad: String,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            enabled: false,
            // The service the game's own node list is published at.
            nodes_url: "https://online-services.rocknite-studio.com/nodes.json".into(),
            game_id: "america".into(),
            lobby_code: String::new(),
            lobby_public: false,
            lobby_room: String::new(),
            lobby_node: String::new(),
            name: String::new(),
            max_players: 8,
            node_id: String::new(),
            sync_hz: 20,
            ped_model: "player_story000_00".into(),
            hud: true,
            players_key: "alt".into(),
            hud_key: "f8".into(),
            names: true,
            entities: true,
            ent_radius: 80.0,
            ent_hz: 6,
            local_population: false,
            peds_walk: true,
            drivers: true,
            in_air: true,
            outfit_sync: false,
            pvp: true,
            gait: crate::legs::AUTO,
            legs_test: 0,
            car_state: true,
            car_presets: true,
            car_wreck: true,
            siren_native: String::new(),
            wanted_sync: true,
            host_wanted: false,
            police_sync: true,
            police_radius: 120.0,
            police_most: 8,
            police_groups: "COP".into(),
            reload_sync: true,
            explosions: true,
            explosion_type: 0,
            perks: true,
            money_sync: true,
            story_debug: false,
            mur_token: String::new(),
            mur_token_server: String::new(),
            token: String::new(),
            token_server: String::new(),
            preview_camera: false,
            preview_cam_hash: 0,
            nitro: true,
            nitro_key: "lshift".into(),
            nitro_hud: 1,
            nitro_fx: true,
            nitro_native: true,
            siren_key: "g".into(),
            garage_plate: false,
            spot_key: "l".into(),
            tablet_key: "b".into(),
            aid_key: String::new(),
            cuff_key: "h".into(),
            cuff_task: false,
            game_siren: true,
            blips_move: true,
            lead_task: true,
            use_key: "e".into(),
            emote_key: "5".into(),
            dance_key: "o".into(),
            emote_back: "[".into(),
            emote_on: "]".into(),
            emote_pad: "INPUT_OPEN_EMOTE_WHEEL".into(),
            dance_pad: "INPUT_EMOTE_DANCE".into(),
        }
    }
}

impl Config {
    pub fn parse(text: &str) -> Config {
        let mut cfg = Config::default();
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') || line.starts_with(';') || line.starts_with('[') {
                continue;
            }
            let Some((key, value)) = line.split_once('=') else { continue };
            let key = key.trim().to_ascii_lowercase();
            let value = value.trim().trim_matches('"').trim();
            match key.as_str() {
                "enabled" | "on" => {
                    cfg.enabled = !matches!(value.to_ascii_lowercase().as_str(), "0" | "off" | "no")
                }
                "nodes_url" if !value.is_empty() => cfg.nodes_url = value.into(),
                "game_id" if !value.is_empty() => cfg.game_id = value.into(),
                "lobby_code" | "lobby" => cfg.lobby_code = value.to_ascii_uppercase(),
                "lobby_public" | "public_lobby" => {
                    cfg.lobby_public =
                        !matches!(value.to_ascii_lowercase().as_str(), "0" | "off" | "no")
                }
                "lobby_room" | "room_id" | "room" => cfg.lobby_room = value.into(),
                "lobby_node" | "room_node" => cfg.lobby_node = value.into(),
                "name" | "username" => cfg.name = value.chars().take(20).collect(),
                "max_players" => {
                    if let Ok(n) = value.parse::<u32>() {
                        cfg.max_players = n.clamp(1, 64);
                    }
                }
                "node" | "node_id" => cfg.node_id = value.into(),
                "sync_hz" => {
                    if let Ok(n) = value.parse::<u32>() {
                        cfg.sync_hz = n.clamp(1, 30);
                    }
                }
                "ped_model" if !value.is_empty() => cfg.ped_model = value.into(),
                "hud" => cfg.hud = !matches!(value.to_ascii_lowercase().as_str(), "0" | "off" | "no"),
                "names" => cfg.names = !matches!(value.to_ascii_lowercase().as_str(), "0" | "off" | "no"),
                "hud_key" => {
                    cfg.hud_key = value.to_ascii_lowercase()
                }
                "players_key" | "list_key" | "scoreboard_key" => {
                    cfg.players_key = value.to_ascii_lowercase()
                }
                "entities" | "sync_entities" => {
                    cfg.entities = !matches!(value.to_ascii_lowercase().as_str(), "0" | "off" | "no")
                }
                "ent_radius" => {
                    if let Ok(n) = value.parse::<f32>() {
                        cfg.ent_radius = n.clamp(20.0, 300.0);
                    }
                }
                "ent_hz" => {
                    if let Ok(n) = value.parse::<u32>() {
                        cfg.ent_hz = n.clamp(1, 10);
                    }
                }
                "local_population" | "own_city" => {
                    cfg.local_population =
                        !matches!(value.to_ascii_lowercase().as_str(), "0" | "off" | "no")
                }
                "peds_walk" | "walk" => {
                    cfg.peds_walk = !matches!(value.to_ascii_lowercase().as_str(), "0" | "off" | "no")
                }
                "drivers" | "driver" => {
                    cfg.drivers = !matches!(value.to_ascii_lowercase().as_str(), "0" | "off" | "no")
                }
                "gait" | "puppet_gait" => {
                    if let Ok(n) = value.parse::<u8>() {
                        cfg.gait = if n <= crate::legs::LAST_GAIT { n } else { crate::legs::AUTO };
                    }
                }
                "in_air" | "aloft" => {
                    cfg.in_air = !matches!(value.to_ascii_lowercase().as_str(), "0" | "off" | "no")
                }
                "pvp" | "damage" => {
                    cfg.pvp = !matches!(value.to_ascii_lowercase().as_str(), "0" | "off" | "no" | "false")
                }
                "outfit_sync" | "outfits" => {
                    cfg.outfit_sync = matches!(value.to_ascii_lowercase().as_str(), "1" | "on" | "yes" | "true")
                }
                "mur_token" => cfg.mur_token = value.chars().filter(|c| !c.is_whitespace()).take(512).collect(),
                "mur_token_server" => cfg.mur_token_server = value.chars().take(200).collect(),
                "token" => cfg.token = value.chars().filter(|c| !c.is_whitespace()).take(512).collect(),
                "token_server" => cfg.token_server = value.chars().take(200).collect(),
                "preview_camera" => {
                    cfg.preview_camera = matches!(value.to_ascii_lowercase().as_str(), "1" | "on" | "yes" | "true")
                }
                "preview_cam_hash" => {
                    let digits = value.trim_start_matches("0x").trim_start_matches("0X");
                    cfg.preview_cam_hash = u32::from_str_radix(digits, 16).unwrap_or(0);
                }
                "nitro" => cfg.nitro = on(value),
                // Not E: at the wheel E is the places' key (and the game's way out of the car).
                "nitro_key" => {
                    cfg.nitro_key = match value.to_ascii_lowercase() {
                        k if k == "e" => "lshift".into(),
                        k => k,
                    }
                }
                "nitro_hud" => {
                    cfg.nitro_hud = match value.trim().to_ascii_lowercase().as_str() {
                        "2" | "right" => 2,
                        v if on(v) => 1,
                        _ => 0,
                    }
                }
                "nitro_fx" => cfg.nitro_fx = on(value),
                "nitro_native" => cfg.nitro_native = on(value),
                "siren_key" => cfg.siren_key = value.to_ascii_lowercase(),
                "garage_plate" => cfg.garage_plate = on(value),
                "spot_key" => cfg.spot_key = value.to_ascii_lowercase(),
                "tablet_key" => cfg.tablet_key = value.to_ascii_lowercase(),
                "aid_key" => cfg.aid_key = value.trim().to_ascii_lowercase(),
                "cuff_key" => cfg.cuff_key = value.to_ascii_lowercase(),
                "cuff_task" => cfg.cuff_task = on(value),
                "game_siren" => cfg.game_siren = on(value),
                "blips_move" => cfg.blips_move = on(value),
                "lead_task" => cfg.lead_task = on(value),
                "use_key" => cfg.use_key = value.to_ascii_lowercase(),
                "emote_key" => cfg.emote_key = value.trim().to_ascii_lowercase(),
                "dance_key" => cfg.dance_key = value.trim().to_ascii_lowercase(),
                "emote_back" => cfg.emote_back = value.trim().to_ascii_lowercase(),
                "emote_on" => cfg.emote_on = value.trim().to_ascii_lowercase(),
                "emote_pad" => cfg.emote_pad = value.trim().to_ascii_uppercase(),
                "dance_pad" => cfg.dance_pad = value.trim().to_ascii_uppercase(),
                "legs_test" => {
                    if let Ok(n) = value.parse::<u8>() {
                        cfg.legs_test = n.min(2);
                    }
                }
                "car_state" => cfg.car_state = on(value),
                "car_presets" => cfg.car_presets = on(value),
                "car_wreck" => cfg.car_wreck = on(value),
                "siren_native" => cfg.siren_native = native_id(value).map(|id| format!("0x{id:016X}")).unwrap_or_default(),
                "wanted_sync" => cfg.wanted_sync = on(value),
                "host_wanted" => cfg.host_wanted = on(value),
                "police_sync" | "police" => cfg.police_sync = on(value),
                "police_radius" => {
                    if let Ok(n) = value.parse::<f32>() {
                        cfg.police_radius = n.clamp(20.0, 300.0);
                    }
                }
                "police_most" => {
                    if let Ok(n) = value.parse::<u32>() {
                        cfg.police_most = n.clamp(1, 16);
                    }
                }
                "police_groups" => cfg.police_groups = value.to_ascii_uppercase(),
                "reload_sync" => cfg.reload_sync = on(value),
                "explosions" => cfg.explosions = on(value),
                "perks" => cfg.perks = on(value),
                "money_sync" => cfg.money_sync = on(value),
                "story_debug" => cfg.story_debug = on(value),
                "explosion_type" => {
                    if let Ok(n) = value.parse::<i32>() {
                        cfg.explosion_type = n.clamp(-1, 200);
                    }
                }
                _ => {}
            }
        }
        cfg
    }

    /// The file written on first run, with every setting and what it does.
    pub fn default_text() -> String {
        Config::default().to_text()
    }

    /// This configuration, written the way the file reads: every setting, with
    /// what it does.  The menu saves through this, so the file it leaves behind
    /// is the same one the mod documents.
    pub fn to_text(&self) -> String {
        let c = self;
        format!(
            "# Kerosene Multi - settings.  LinkoArts' F10 menu (Linkomods > Party)\n\
             # and LinkoArts Launcher edit the switch and the lobby live; the rest\n\
             # are read when the game starts.\n\
             \n\
             # Off until you turn it on: F10 > Linkomods > Party, or the launcher's\n\
             # Mods page.  0: nothing is sent and no ped is drawn.\n\
             enabled={}\n\
             # Where the node list comes from (no account needed: players without\n\
             # one are placed in the `crack` lobby, which is what this mod uses).\n\
             nodes_url={}\n\
             # The product the nodes must accept.\n\
             game_id={}\n\
             # A private lobby's 6-character code.  Leave it empty to create one:\n\
             # the code is then shown on screen and in ViceHook.log.\n\
             lobby_code={}\n\
             # Create a public lobby (listed for everyone, no code) instead of\n\
             # a private one.  Set by F10 when it creates one.\n\
             lobby_public={}\n\
             # A public lobby to join, by the id the lobby list shows, and the\n\
             # node that hosts it.  Empty: none.  Set by F10 when it joins one.\n\
             lobby_room={}\n\
             lobby_node={}\n\
             # Shown to the other players (2-20 characters, A-Z a-z 0-9 _ . -).\n\
             # Empty: the node picks a name.\n\
             name={}\n\
             # Room size asked for when creating a lobby (1-64).\n\
             max_players={}\n\
             # Use this node id instead of the quietest node that lists the\n\
             # game by name.\n\
             node_id=\n\
             # Position updates per second (1-30).\n\
             sync_hz={}\n\
             # The ped remote players are drawn with (a model name or a 0x key).\n\
             # The default is the protagonist, so a remote player looks like Jason\n\
             # or Lucia; any name from Kerosene's ped list works too.\n\
             ped_model={}\n\
             # The status line at the top of the screen (F8 hides/shows it).\n\
             hud={}\n\
             # The key held down to show the player list: alt, tab, shift,\n\
             # ctrl, f1-f12, a letter, a digit, or 0x.. for any other virtual\n\
             # key.  Let go and it goes away.  0: no key.\n\
             players_key={}\n\
             # The key that hides and shows the status line (f1-f12, a letter, 0x..).\n\
             hud_key={}\n\
             # Each player's name above their head (1) or none (0).\n\
             names={}\n\
             # Replicate the host's pedestrians and vehicles: the host reads what\n\
             # is around it and the clients spawn puppets for them.  0: only the\n\
             # players and the world state cross over.\n\
             entities={}\n\
             # How far around the host that neighbourhood is, in metres (20-300).\n\
             ent_radius={}\n\
             # Neighbourhood packets per second (1-10).\n\
             ent_hz={}\n\
             # A client's own pedestrians and traffic: 1 keeps its own city (so\n\
             # the host's entities can be seen twice), 0 empties it while the\n\
             # host's world is coming in, so the street is the host's.\n\
             local_population={}\n\
             # Replicated pedestrians walk on their own legs and every\n\
             # replicated car gets a driver who drives it, instead of both being\n\
             # carried from packet to packet.  0: carried, no tasks.\n\
             peds_walk={}\n\
             drivers={}\n\
             # A remote player's legs.  0: the double is carried and slides.\n\
             # 1: it is given a long walk task and placed without losing it.\n\
             # 2: the same, with the locomotion state forced too.  3: the\n\
             # forced state alone.  4: the walk task alone, put back when it\n\
             # strays.  5: as 1, without the push.  6: as 1, with the street\n\
             # walk's own task cells.  7: as 1, with the first patches' cells.\n\
             # 8: it follows a hidden guide that goes ahead of it, on the order\n\
             # Kerosene's bodyguards follow you on, and is held on its path.\n\
             # 9: the same on its own legs, put back when it strays.  10: it is\n\
             # in the hidden guide's ped group, on its own legs.  11: automatic:\n\
             # 1, or where the game refuses its walk order the first of 15, 13, 3,\n\
             # 12 and 9 that shows a walk (0 if none does).  12: as 9, pushed\n\
             # onto its path instead of put back.  13: the forced state, pushed\n\
             # onto its path instead of held on it.  14: as 12, nudged only\n\
             # once its legs are up to its peer's speed.  15: as 14, on one\n\
             # order at a sprint: its guide's distance sets its gait.  16: as\n\
             # 15, put into its run or sprint once as it sets off.\n\
             gait={}\n\
             # A player off the ground (flying in Kerosene's noclip, on a\n\
             # ladder, swimming) has its double placed where it is on every\n\
             # frame, and back on its legs when it lands.  0: it is walked\n\
             # after in the air too, as before.\n\
             in_air={}\n\
             # LinkoArts: 1 sends your look to the lobby (clothes, body sliders,\n\
             # size, the face's bones) and gives the other players' doubles\n\
             # theirs.  0: everyone is drawn as the game makes them.\n\
             outfit_sync={}\n\
             # LinkoArts: 1 lets players hurt each other: what your gun, fists or\n\
             # car take off another player's double is taken off that player.\n\
             # 0: nobody is hurt by another player.\n\
             pvp={}\n\
             # The legs test, for one player and no lobby: 1 first tries a few\n\
             # movement orders on two doubles of the mod's own (and one on a\n\
             # pedestrian), then makes them walk, run and sprint in front of\n\
             # you while gaits 16, 15, 14 and 11 are tried in turn, and writes\n\
             # what the engine makes of each to Multi\\legs-test.log.  2 adds\n\
             # gaits 12, 13, 3, 9, 0, 8, 10 and walk orders 1, 4, 5, 2, 6 after\n\
             # them.  Read when the game starts.\n\
             legs_test={}\n\
             \n\
             # LinkoArts: the world the same on every screen.\n\
             # A driver's car goes out with its open and torn-off doors, broken\n\
             # windows, body and engine health and siren, and the copies of the\n\
             # others' cars are given theirs.  0: a car is its model alone.\n\
             car_state={}\n\
             # A car's version (a police, taxi or paint preset of its kit) goes\n\
             # out, so a police car is one on every screen.  0: plain copies.\n\
             car_presets={}\n\
             # A car wrecked in its driver's game is blown up on the others' too.\n\
             car_wreck={}\n\
             # The id (0x..) of a native (vehicle, on) that turns a siren on.  This\n\
             # build names none: empty until one is found in game.\n\
             siren_native={}\n\
             # Each player's stars go out and show by their name and in the list.\n\
             wanted_sync={}\n\
             # 1: the host's stars are forced on every client, as before 1.1.2.\n\
             host_wanted={}\n\
             # A player with stars sends the police around them (the nearest\n\
             # police_most within police_radius metres), and the others draw it\n\
             # there.  police_groups: the game's relationship groups of its police.\n\
             police_sync={}\n\
             police_radius={}\n\
             police_most={}\n\
             police_groups={}\n\
             # A player's reload is played on their double.\n\
             reload_sync={}\n\
             # A grenade going off in its thrower's game goes off in yours, of\n\
             # this explosion type.\n\
             explosions={}\n\
             explosion_type={}\n\
             # The Home menu's purchases (a car, a teleport) are carried out\n\
             # here; 0: none can be bought from this game.  The list: perks.ini.\n\
             perks={}\n\
             # On a server with accounts the game's money is the server's $\n\
             # (single player's does not come online).\n\
             money_sync={}\n\
             # LinkoArts: the sign-in to a LinkoArts server that keeps accounts.\n\
             # LinkoArts Launcher writes MurCHAT's one-time token here (and the\n\
             # server it is for); the mod spends it and keeps the 30-day token\n\
             # the server gives back.  Do not share this file.\n\
             mur_token={}\n\
             mur_token_server={}\n\
             token={}\n\
             token_server={}\n\
             # LinkoArts: while a new look is previewed (F10 > Сервер > Редактор\n\
             # персонажа), 1 points a camera of the mod's at you from the front: Z / X\n\
             # turn it, C goes close on the face.  0: Modmee's own camera only.\n\
             preview_camera={}\n\
             # The camera type for it (hex); 0: the one Kerosene's freecam uses.\n\
             preview_cam_hash=0x{:08X}\n\
             # LinkoArts: a car's nitro: 1 on (single player and a lobby: any car, level 2;\n\
             # an RP server: only a car tuned at a workshop, levels 1-3), 0 off.\n\
             nitro={}\n\
             # Its key, held at the wheel: lshift, x, a letter, 0x.. (not e: e is the\n\
             # places' key).  0: none.\n\
             nitro_key={}\n\
             # Its gauge: 1 over the minimap (bottom left), 2 bottom right, 0 none.\n\
             nitro_hud={}\n\
             # The camera's kick and shake; the game's own nitrous kept to the tank (its\n\
             # gauge and flame).  1 on, 0 off.\n\
             nitro_fx={}\n\
             nitro_native={}\n\
             \n\
             # LinkoArts: on an RP server, a service on duty at the wheel: the light bar\n\
             # (the lights alone, with the siren, off) and the spotlight, which lights\n\
             # what the camera looks at; and the police's tablet (F10).  0: none.\n\
             siren_key={}\n\
             spot_key={}\n\
             tablet_key={}\n\
             # LinkoArts: an RP garage's car gets its plate (written into the game's memory).\n\
             # 0 off (the default), 1 on.\n\
             garage_plate={}\n\
             # First aid and the medics' one key on an RP server, held (empty: the\n\
             # server's, Y). Not E (a place's key, getting in a car) nor H (headlights).\n\
             aid_key={}\n\
             # Held close to a player and facing them: handcuffs on or off (the police on duty).\n\
             cuff_key={}\n\
             cuff_task={}\n\
             # 1: a service car's own lights and siren, not the mod's lamps (a car that has\n\
             # none keeps the lamps).  0: the lamps on every car.\n\
             game_siren={}\n\
             # 1: colleagues and calls on the map move, and flash.  0: they are put anew.\n\
             blips_move={}\n\
             # 1: led by a policeman, you walk by the game's own task, not moved by the\n\
             # mod.  0: moved by the mod.\n\
             lead_task={}\n\
             # The key held at a guide, an employer, a desk or any other RP place.\n\
             use_key={}\n\
             # Held: the emote wheel on an RP server; by a dancer: dance along, or yes to a pair.\n\
             emote_key={}\n\
             dance_key={}\n\
             # The wheel's pages, back and on, while it is open.\n\
             emote_back={}\n\
             emote_on={}\n\
             # The same on a pad: one of the game's own actions (INPUT_...), held; empty: none.\n\
             emote_pad={}\n\
             dance_pad={}\n\
",
            if c.enabled { 1 } else { 0 },
            c.nodes_url,
            c.game_id,
            c.lobby_code,
            if c.lobby_public { 1 } else { 0 },
            c.lobby_room,
            c.lobby_node,
            c.name,
            c.max_players,
            c.sync_hz,
            c.ped_model,
            if c.hud { 1 } else { 0 },
            c.players_key,
            c.hud_key,
            if c.names { 1 } else { 0 },
            if c.entities { 1 } else { 0 },
            c.ent_radius,
            c.ent_hz,
            if c.local_population { 1 } else { 0 },
            if c.peds_walk { 1 } else { 0 },
            if c.drivers { 1 } else { 0 },
            c.gait,
            if c.in_air { 1 } else { 0 },
            if c.outfit_sync { 1 } else { 0 },
            if c.pvp { 1 } else { 0 },
            c.legs_test,
            if c.car_state { 1 } else { 0 },
            if c.car_presets { 1 } else { 0 },
            if c.car_wreck { 1 } else { 0 },
            c.siren_native,
            if c.wanted_sync { 1 } else { 0 },
            if c.host_wanted { 1 } else { 0 },
            if c.police_sync { 1 } else { 0 },
            c.police_radius,
            c.police_most,
            c.police_groups,
            if c.reload_sync { 1 } else { 0 },
            if c.explosions { 1 } else { 0 },
            c.explosion_type,
            if c.perks { 1 } else { 0 },
            if c.money_sync { 1 } else { 0 },
            c.mur_token,
            c.mur_token_server,
            c.token,
            c.token_server,
            if c.preview_camera { 1 } else { 0 },
            c.preview_cam_hash,
            if c.nitro { 1 } else { 0 },
            c.nitro_key,
            c.nitro_hud,
            if c.nitro_fx { 1 } else { 0 },
            if c.nitro_native { 1 } else { 0 },
            c.siren_key,
            c.spot_key,
            c.tablet_key,
            if c.garage_plate { 1 } else { 0 },
            c.aid_key,
            c.cuff_key,
            if c.cuff_task { 1 } else { 0 },
            if c.game_siren { 1 } else { 0 },
            if c.blips_move { 1 } else { 0 },
            if c.lead_task { 1 } else { 0 },
            c.use_key,
            c.emote_key,
            c.dance_key,
            c.emote_back,
            c.emote_on,
            c.emote_pad,
            c.dance_pad,
        )
    }
}

/// A switch's value: anything but `0`, `off`, `no` or `false` is on.
fn on(value: &str) -> bool {
    !matches!(value.to_ascii_lowercase().as_str(), "0" | "off" | "no" | "false")
}

/// A native's id written as `0x…` (or bare hex); `None` for an empty or unreadable one.
pub fn native_id(value: &str) -> Option<u64> {
    let v = value.trim();
    let digits = v.strip_prefix("0x").or_else(|| v.strip_prefix("0X")).unwrap_or(v);
    u64::from_str_radix(digits, 16).ok().filter(|id| *id != 0)
}

impl Config {
    /// LinkoArts: the police relationship groups, as the game's name hashes.
    pub fn police_group_hashes(&self) -> Vec<u32> {
        self.police_groups
            .split(',')
            .map(str::trim)
            .filter(|g| !g.is_empty())
            .map(crate::model::joaat)
            .collect()
    }
}

/// The virtual-key code of a key name, for the keys a setting may name:
/// `alt`, `tab`, `shift`, `ctrl`, `f1`..`f24`, the arrows, a single letter or
/// digit, or `0x..` for any other key.  `0` means no key at all.
pub fn key_code(name: &str) -> u32 {
    let name = name.trim().to_ascii_lowercase();
    let named = match name.as_str() {
        "alt" | "menu" => 0x12,
        "shift" => 0x10,
        "lshift" | "leftshift" => 0xA0,
        "rshift" | "rightshift" => 0xA1,
        "lctrl" | "leftctrl" => 0xA2,
        "rctrl" | "rightctrl" => 0xA3,
        "ctrl" | "control" => 0x11,
        "tab" => 0x09,
        "space" => 0x20,
        "enter" | "return" => 0x0D,
        "backspace" => 0x08,
        "esc" | "escape" => 0x1B,
        "capslock" | "caps" => 0x14,
        "insert" | "ins" => 0x2D,
        "delete" | "del" => 0x2E,
        "home" => 0x24,
        "end" => 0x23,
        "pageup" | "pgup" => 0x21,
        "pagedown" | "pgdn" => 0x22,
        "up" => 0x26,
        "down" => 0x28,
        "left" => 0x25,
        "right" => 0x27,
        "pause" => 0x13,
        "numlock" => 0x90,
        "[" => 0xDB,
        "]" => 0xDD,
        _ => 0,
    };
    if named != 0 {
        return named;
    }
    let mut chars = name.chars();
    if let (Some(c), None) = (chars.next(), chars.next()) {
        if c.is_ascii_alphabetic() {
            return c.to_ascii_uppercase() as u32;
        }
        if c.is_ascii_digit() && c != '0' {
            return c as u32;
        }
    }
    if let Some(function) = name.strip_prefix('f')
        && let Ok(n) = function.parse::<u32>()
        && (1..=24).contains(&n)
    {
        return 0x70 + n - 1;
    }
    if let Some(hex) = name.strip_prefix("0x")
        && let Ok(code) = u32::from_str_radix(hex, 16)
        && (1..=0xFF).contains(&code)
    {
        return code;
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_defaults_are_the_game_and_the_service() {
        let c = Config::default();
        assert_eq!(c.game_id, "america");
        assert_eq!(c.nodes_url, "https://online-services.rocknite-studio.com/nodes.json");
        assert_eq!(c.sync_hz, 20);
    }

    #[test]
    fn the_polices_new_calls_are_on_and_each_is_turned_off_in_settings_ini() {
        let c = Config::default();
        assert!(c.game_siren && c.blips_move && c.lead_task);
        for (key, off) in [("game_siren", 0), ("blips_move", 1), ("lead_task", 2)] {
            let c = Config::parse(&Config::default().to_text().replace(&format!("\n{key}=1"), &format!("\n{key}=0")));
            let on = [c.game_siren, c.blips_move, c.lead_task];
            assert!(on.iter().enumerate().all(|(i, v)| *v == (i != off)), "{key}: {on:?}");
            assert_eq!(Config::parse(&c.to_text()), c, "{key} is kept");
        }
        // A settings.ini of a mod before them has none of the three: on.
        let old: String = Config::default().to_text().lines().filter(|l| !["game_siren", "blips_move", "lead_task"].iter().any(|k| l.starts_with(k))).map(|l| format!("{l}\n")).collect();
        assert!(!old.contains("\ngame_siren=") && Config::parse(&old) == Config::default());
    }

    #[test]
    fn values_are_read_and_clamped() {
        let c = Config::parse(
            "[multi]\nnodes_url=https://example.test/nodes.json\ngame_id=america\nlobby_code=abc234\n\
             max_players=999\nsync_hz=0\nped_model=0x6B13B6B43F959856\nhud=off\nname=VeryLongName0123456789\n\
             lobby_public=1\nlobby_room=public::abc\nlobby_node=rs-eu-fr-one\n",
        );
        assert_eq!(c.nodes_url, "https://example.test/nodes.json");
        assert_eq!(c.lobby_code, "ABC234");
        assert_eq!(c.max_players, 64);
        assert_eq!(c.sync_hz, 1);
        assert_eq!(c.ped_model, "0x6B13B6B43F959856");
        assert!(!c.hud);
        assert!(!c.enabled); // no line for it: off
        assert_eq!(c.name.chars().count(), 20);
        assert!(c.lobby_public);
        assert_eq!(c.lobby_room, "public::abc");
        assert_eq!(c.lobby_node, "rs-eu-fr-one");
        assert!(!Config::parse("lobby_public=off\n").lobby_public);
    }

    #[test]
    fn the_multiplayer_tab_can_turn_the_mod_off() {
        assert!(!Config::parse("enabled=0\n").enabled);
        assert!(!Config::parse("enabled=off\n").enabled);
        assert!(Config::parse("enabled=1\n").enabled);
    }

    #[test]
    fn the_neighbourhood_is_read_and_clamped() {
        let c = Config::parse("entities=0\nent_radius=9999\nent_hz=0\n");
        assert!(!c.entities);
        assert_eq!(c.ent_radius, 300.0);
        assert_eq!(c.ent_hz, 1);
        let c = Config::parse("ent_radius=5\nent_hz=99\n");
        assert_eq!(c.ent_radius, 20.0);
        assert_eq!(c.ent_hz, 10);
        assert!(Config::default().entities);
        assert!(!Config::default().local_population); // the host's city, not two
        assert!(Config::parse("local_population=1\n").local_population);
        assert!(!Config::parse("local_population=off\n").local_population);
    }

    #[test]
    fn the_puppets_move_themselves_unless_told_otherwise() {
        let c = Config::default();
        assert!(c.peds_walk);
        assert!(c.drivers);
        let c = Config::parse("peds_walk=0\ndrivers=off\n");
        assert!(!c.peds_walk);
        assert!(!c.drivers);
        assert!(Config::parse("walk=1\ndriver=1\n").peds_walk);
        // A double placed for a player in the air: on unless switched off,
        // and kept as set when the settings are written again.
        assert!(Config::default().in_air);
        assert!(!Config::parse("in_air=0\n").in_air);
        assert!(!Config::parse("aloft=off\n").in_air);
        // LinkoArts: clothes go out only when asked for, and the setting survives a write.
        assert!(!Config::default().outfit_sync);
        assert!(Config::parse("outfit_sync=1\n").outfit_sync);
        assert!(Config::parse(&Config::parse("outfit_sync=1\n").to_text()).outfit_sync);
        // Players hurt each other unless the file says not.
        assert!(Config::default().pvp);
        assert!(!Config::parse("pvp=0\n").pvp);
        assert!(!Config::parse(&Config::parse("damage=off\n").to_text()).pvp);
        assert!(Config::parse(&Config::default().to_text()).pvp);
        assert!(Config::parse("in_air=1\n").in_air);
        assert!(!Config::parse(&Config::parse("in_air=0\n").to_text()).in_air);
        assert!(Config::parse(&Config::default().to_text()).in_air);
        // A double is given legs the automatic way unless the file says otherwise.
        assert_eq!(Config::default().gait, crate::legs::AUTO);
        assert_eq!(Config::parse("gait=0\n").gait, 0);
        assert_eq!(Config::parse("gait=2\n").gait, 2);
        assert_eq!(Config::parse("puppet_gait=9\n").gait, 9);
        assert_eq!(Config::parse("gait=10\n").gait, 10);
        assert_eq!(Config::parse("gait=11\n").gait, 11);
        assert_eq!(Config::parse("gait=12\n").gait, 12);
        assert_eq!(Config::parse("gait=13\n").gait, 13);
        assert_eq!(Config::parse("gait=14\n").gait, 14);
        assert_eq!(Config::parse("gait=15\n").gait, 15);
        assert_eq!(Config::parse("gait=16\n").gait, 16);
        assert_eq!(Config::parse("gait=17\n").gait, 11);
        assert_eq!(Config::parse("gait=99\n").gait, 11);
        // The legs test is off unless the file turns it on.
        assert_eq!(Config::default().legs_test, 0);
        assert_eq!(Config::parse("legs_test=1\n").legs_test, 1);
        assert_eq!(Config::parse("legs_test=7\n").legs_test, 2);
        assert_eq!(Config::parse("legs_test=0\n").legs_test, 0);
        // What the Addons page writes back keeps both.
        let kept = Config::parse(&Config::parse("gait=4\nlegs_test=2\n").to_text());
        assert_eq!((kept.gait, kept.legs_test), (4, 2));
        assert_eq!(Config::parse("gait=walk\n").gait, crate::legs::AUTO);
    }

    #[test]
    fn a_key_name_becomes_a_virtual_key() {
        assert_eq!(key_code("alt"), 0x12);
        assert_eq!(key_code(" ALT "), 0x12);
        assert_eq!(key_code("menu"), 0x12);
        assert_eq!(key_code("tab"), 0x09);
        assert_eq!(key_code("f8"), 0x77);
        // The emote wheel's pages and its key by default (`crate::emotes`).
        assert_eq!((key_code("["), key_code("]"), key_code("5")), (0xDB, 0xDD, 0x35));
        assert_eq!(key_code("f12"), 0x7B);
        assert_eq!(key_code("p"), 0x50);
        assert_eq!(key_code("7"), 0x37);
        assert_eq!(key_code("0x4B"), 0x4B);
        assert_eq!(key_code("nonesuch"), 0);
        assert_eq!(key_code(""), 0);
        assert_eq!(Config::default().players_key, "alt");
        assert_eq!(Config::parse("players_key=TAB\n").players_key, "tab");
        assert_eq!(Config::default().hud_key, "f8");
        assert_eq!(Config::parse("hud_key=F3\n").hud_key, "f3");
        assert!(Config::default().names);
        assert!(!Config::parse("names=0\n").names);
        assert!(Config::parse(&Config::default().to_text()).names);
    }

    #[test]
    fn the_written_file_reads_back_as_the_defaults() {
        assert_eq!(Config::parse(&Config::default_text()), Config::default());
    }

    #[test]
    fn a_saved_file_keeps_the_switch_the_name_and_the_public_room() {
        let cfg = Config {
            enabled: true,
            name: "moi".into(),
            lobby_public: true,
            lobby_room: "public::x".into(),
            lobby_node: "n1".into(),
            ..Config::default()
        };
        assert_eq!(Config::parse(&cfg.to_text()), cfg);
    }

    #[test]
    fn the_world_sync_settings_are_read_clamped_and_kept() {
        let c = Config::default();
        assert!(c.car_state && c.car_presets && c.car_wreck && c.wanted_sync && c.police_sync);
        assert!(c.reload_sync && c.explosions && c.perks);
        assert!(!Config::parse("perks=0\n").perks);
        assert!(c.money_sync && !Config::parse("money_sync=0\n").money_sync);
        assert!(!c.host_wanted); // each player's own stars, not the host's
        assert!(c.siren_native.is_empty());
        assert_eq!((c.police_radius, c.police_most), (120.0, 8));
        assert_eq!(c.police_group_hashes(), vec![crate::model::joaat("COP")]);
        let c = Config::parse(
            "car_state=0\ncar_presets=off\ncar_wreck=no\nwanted_sync=0\nhost_wanted=1\npolice=0\n\
             police_radius=9999\npolice_most=0\npolice_groups=cop, swat\nreload_sync=0\nexplosions=0\n\
             explosion_type=5\nsiren_native=4691430de010f97c\n",
        );
        assert!(!c.car_state && !c.car_presets && !c.car_wreck && !c.wanted_sync && !c.police_sync);
        assert!(!c.reload_sync && !c.explosions);
        assert!(c.host_wanted);
        assert_eq!((c.police_radius, c.police_most, c.explosion_type), (300.0, 1, 5));
        assert_eq!(c.police_group_hashes().len(), 2);
        assert_eq!(c.siren_native, "0x4691430DE010F97C");
        assert_eq!(native_id(&c.siren_native), Some(0x4691_430D_E010_F97C));
        assert_eq!(native_id(""), None);
        assert_eq!(native_id("nonsense"), None);
        // What F10 and the launcher write back keeps every one of them.
        assert_eq!(Config::parse(&c.to_text()), c);
    }

    #[test]
    fn a_save_keeps_the_sign_in_the_launcher_wrote() {
        let cfg = Config::parse("enabled=1\nmur_token = abc.def\nmur_token_server=linkoarst-murchat.ru\ntoken=t-30\ntoken_server=95.1.2.3:7790\n");
        assert_eq!(cfg.token_server, "95.1.2.3:7790");
        assert_eq!((cfg.mur_token.as_str(), cfg.mur_token_server.as_str(), cfg.token.as_str()), ("abc.def", "linkoarst-murchat.ru", "t-30"));
        assert_eq!(Config::parse(&cfg.to_text()), cfg);
    }

    #[test]
    fn nitro_is_on_by_default_its_key_is_left_shift_and_never_e() {
        let c = Config::default();
        assert!(c.nitro && c.nitro_hud == 1 && c.nitro_fx && c.nitro_native);
        assert_eq!(c.nitro_key, "lshift");
        assert_eq!(Config::parse("nitro_key=E\n").nitro_key, "lshift", "E is the places' key");
        assert_eq!(Config::parse("nitro_key=X\n").nitro_key, "x");
        let off = Config::parse("nitro=0\nnitro_hud=off\nnitro_fx=0\nnitro_native=no\n");
        assert!(!off.nitro && off.nitro_hud == 0 && !off.nitro_fx && !off.nitro_native);
        assert_eq!(Config::parse("nitro_hud=2\n").nitro_hud, 2);
        assert_eq!(Config::parse(&off.to_text()), off);
    }

    #[test]
    fn a_garage_cars_plate_is_off_unless_said() {
        assert!(!Config::default().garage_plate);
        let on = Config::parse("garage_plate=1\n");
        assert!(on.garage_plate);
        assert_eq!(Config::parse(&on.to_text()), on);
    }
}
