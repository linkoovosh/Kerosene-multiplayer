//! LinkoArts: the RP server's knockout, hospital and admin jail in the game (`crate::rp`).
//!
//! * The game's death is not let through: the player is raised where they fell the moment the
//!   game says they are dead (`RESURRECT_PED`: in place, no «Wasted», no hospital of the game's;
//!   checked in game 14.12), and laid down (`Ground Passedout`), frozen, unhurt and with empty
//!   hands until the server raises them (a medic) or sends them to a hospital.
//! * The admin jail (the owner, 14.12: «переносим его в реальную тюрьму и отключаем ему прыжок и
//!   перелезание»): taken into it at once (the ground found there, hands emptied), held in its
//!   circle and on its ground (a roof, a fall out of the world: back to the middle), no jump,
//!   climb, vault or getting into a vehicle; let out at the pack's exit point.
//!   The game's controls are turned off by name (`INPUT_JUMP`, …, RAGE's hashes: to check in
//!   game); whatever gets through (a jump, a climb, a vault, a seat) is cut short at once.

use super::*;

const RESURRECT_PED: u64 = 0x7463_9FCA_8E43_717C;
const GET_PED_MAX_HEALTH: u64 = 0x17CD_B10C_B8FF_5BE9;
const TASK_START_SCENARIO_IN_PLACE_HASH: u64 = 0xEDD6_EAB0_ADB4_ABC9;
/// The game's own knockout: (ped, for how long in ms, for good).
const TASK_KNOCKED_OUT: u64 = 0xF5B6_A5D7_06FB_D80F;
/// The ways to lay a ped down ([`crate::downed::Lay`]: the next one when the body stands). The
/// scenarios are Kerosene's list `Lying Down`, without their way in from standing (`true`: with it).
enum Lie {
    Scenario(u64, bool),
    KnockedOut,
}
const LIE_WAYS: [(&str, Lie); 5] = [
    ("passed out on the ground", Lie::Scenario(0x25AB_A0AF, false)),
    ("the game's knockout", Lie::KnockedOut),
    ("asleep face down", Lie::Scenario(0xCCB8_0502, false)),
    ("passed out, from standing", Lie::Scenario(0x25AB_A0AF, true)),
    ("lying face up", Lie::Scenario(0xB884_3E57, false)),
];
/// The way that worked last: the next body starts with it.
static LIE_FIRST: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
/// The empty hands (`weapons.txt`).
const UNARMED: u64 = 0x5595_784F;
/// How often a lying player is checked for having got up (a key leaves a scenario).
const LIE_EVERY: Duration = Duration::from_secs(2);
/// How often the game's death is answered at most (a raise that did not take is tried again).
const RAISE_EVERY: Duration = Duration::from_millis(500);
const JAIL_EVERY: Duration = Duration::from_millis(500);
/// Above or below the jail's ground by more than this: on a roof or out of the world.
const JAIL_HEIGHT: f32 = 4.0;
const DISABLE_CONTROL_ACTION: u64 = 0xF863_0943_0166_4992;
const IS_PED_JUMPING: u64 = 0xFF5F_4068_3125_43A6;
const IS_PED_CLIMBING: u64 = 0xB740_19DC_AC17_34B0;
const IS_PED_VAULTING: u64 = 0x0A8C_F4A1_EE83_8F2E;
/// The controls a jailed player has not (RAGE's input names; the ones this game lacks do nothing).
const JAIL_CONTROLS: [&str; 8] = [
    "INPUT_JUMP",
    "INPUT_ENTER",
    "INPUT_VEH_ENTER",
    "INPUT_CLIMB",
    "INPUT_VAULT",
    "INPUT_DIVE",
    "INPUT_ROLL",
    "INPUT_PARKOUR",
];
/// A medic's patient gets up with this much of their health.
const REVIVED_SHARE: f32 = 0.6;
/// A job's point on the map (server-core `jobs.rs`): the game's blip natives as Kerosene uses
/// them (`engine_vicehook.cpp` `blips`): added at a place with a style seen drawing in game, taken
/// away by a pointer to a cell holding the blip (as GTA V and RDR2 take it).
const BLIP_ADD_FOR_COORDS: u64 = 0x0969_2FFD_AAB2_62AC;
const REMOVE_BLIP: u64 = 0xB855_5AB5_0D3C_3625;
const DOES_BLIP_EXIST: u64 = 0xBF7F_4C4E_327D_05E8;
/// A mark's style and icon by its kind (`crate::rp::marks`, `crate::places::map_kind`): styles and
/// icons Kerosene saw drawing in game (`visuals.cpp`, `kBlipStyles`, `kBlipIcons`).
// LinkoArts, 21.12: the game's own map icons picked from its icon table (blip_data.zmt, 1608 icons,
// read with vicerpf) by the owner's sheet; unnamed ones by their hash (`0x...`), each seen on the map
// in the paged grid (session 5's notes: «сессия5-значки-мест-на-карте.md», the number by the hash).
const ICON_PILL: &str = "0x1282BBB9"; // #114 a capsule: hospital
const ICON_HOUSE: &str = "blip_house"; // #911
const ICON_HOTEL: &str = "0x3BF445DC"; // #363 a building
const ICON_SHIRT: &str = "0x3B82B0C7"; // #362 a T-shirt
const ICON_FUEL: &str = "0x6A226E4E"; // #643 a fuel pump
const ICON_SERVICE: &str = "0x3FB9206D"; // #391 a car in a gear
const ICON_BANK: &str = "0x0EEF0C3D"; // #96 a dollar
const ICON_ATM: &str = "0xAA308ADC"; // #1063 a cash machine
const ICON_ANCHOR: &str = "0xB3C891A9"; // #1129 an anchor
const ICON_BUS: &str = "0xAE62CE46"; // #1083 a bus
const ICON_TRUCK: &str = "0x40C7146F"; // #401 a lorry
const ICON_BIN: &str = "0x1524541F"; // #132 a bin (22.12: #448 is a basket, seen on the sheet again)
const ICON_BOLT: &str = "0x48DB649C"; // #450 a lightning bolt
const ICON_BADGE: &str = "0x0E11EFFD"; // #91 a badge with a star
const ICON_FIRE: &str = "0x8EEA1532"; // #882 a flame
const ICON_SCALES: &str = "0x71C91CF5"; // #694 scales
const ICON_SCALES_2: &str = "0xBB44DA16"; // #1169 scales, the other
const ICON_CAR_SHOP: &str = "0x3F9D5AD1"; // #389 a car in a pin
const ICON_RING: &str = "0x93C19E21"; // #913 a ring
const ICON_BOOK: &str = "0x057447B2"; // #32 a book
const ICON_SCISSORS: &str = "0xB1CD1764"; // #1112 scissors
const ICON_COCKTAIL: &str = "0x41F21DCF"; // #410 a cocktail
const ICON_DUMBBELL: &str = "0x656468A7"; // #611 a dumbbell
const ICON_BURGER: &str = "0x68084FDE"; // #629 a burger
const ICON_HANGER: &str = "0x0985827F"; // #61 a hanger
const ICON_TRAIN: &str = "0xE0093574"; // #1383 a train
const ICON_CAMERA: &str = "0x051E9235"; // #29 a camera
const ICON_BASKET: &str = "0x0D8F6F38"; // #87 a shopping basket
const ICON_GUN: &str = "0x73336D9C"; // #703 a gun
// 22.12: no kind is left with its style's own icon («Цель»); from the same sheets.
const ICON_HAMMER: &str = "0x0F770740"; // #98 a hammer
const ICON_HOOK: &str = "0xF7AC85C4"; // #1547 a hook
const ICON_PALM: &str = "0x954FC241"; // #931 palms
const ICON_PLANT: &str = "0x8BF3433F"; // #867 a plant in a pot
const ICON_STAR: &str = "0x67FA19AC"; // #627 a star in a pin
const ICON_MOUNTAIN: &str = "0x08B0A495"; // #55 mountains
const ICON_BUOY: &str = "0x06809527"; // #43 a lifebuoy
const ICON_LETTER: &str = "0x6EC3629F"; // #674 an envelope
const ICON_WALLET: &str = "0x967C10FA"; // #942 a wallet
const ICON_AIRPORT: &str = "0xF7F6F08E"; // #1550 a plane in a terminal
const ICON_WARNING: &str = "0x3CA5909F"; // #367 a warning triangle
const ICON_POINT: &str = "0x607AB926"; // #584 a pin
const ICON_INFO: &str = "0x6ABCD0C2"; // #652 an «i» in a pin

fn mark_style(kind: &str) -> (&'static str, Option<&'static str>) {
    // One's own job or service (`crate::places::map_marks`): its icon in the objective's colour.
    if let Some(own) = kind.strip_prefix("my_") {
        return ("blip_style_objective", mark_style(own).1);
    }
    match kind {
        // The jobs in the activity's lavender, each by the game's icon nearest to its work.
        "courier" | "supply" => ("blip_style_activity", Some("blip_van")),
        "trucker" => ("blip_style_activity", Some(ICON_TRUCK)),
        "bus" => ("blip_style_activity", Some(ICON_BUS)),
        "garbage" => ("blip_style_activity", Some(ICON_BIN)),
        "electrician" => ("blip_style_activity", Some(ICON_BOLT)),
        "mechanic" => ("blip_style_activity", Some(ICON_SERVICE)),
        "fisher" => ("blip_style_activity", Some(ICON_HOOK)),
        "pilot" => ("blip_style_activity", Some("blip_plane")),
        "collector" => ("blip_style_activity", Some("blip_cash")),
        "builder" => ("blip_style_activity", Some(ICON_HAMMER)),
        "lumberjack" => ("blip_style_activity", Some(ICON_PALM)),
        "farmer" => ("blip_style_activity", Some(ICON_PLANT)),
        "spawn" => ("blip_style_activity", Some(ICON_AIRPORT)),
        "event" => ("blip_style_objective", Some(ICON_STAR)),
        "hospital" | "ems" => ("blip_style_activity", Some(ICON_PILL)),
        // 21.12: no style of the game's own systems for a place (safehouse, heat, companion): the
        // autosave failed with the marks of c071218 and not before (Start RP's runs).
        "hotel" => ("blip_style_store", Some(ICON_HOTEL)),
        "atm" => ("blip_style_store", Some(ICON_ATM)),
        "bank" => ("blip_style_store", Some(ICON_BANK)),
        "dealer" => ("blip_style_store", Some(ICON_CAR_SHOP)),
        "license" => ("blip_style_store", Some(ICON_WALLET)),
        "exam" => ("blip_style_store", Some(ICON_BOOK)),
        "business" | "shop" => ("blip_style_store", Some(ICON_SHIRT)),
        "food" => ("blip_style_store", Some(ICON_BURGER)),
        "barber" => ("blip_style_store", Some(ICON_SCISSORS)),
        "bar" | "club" => ("blip_style_store", Some(ICON_COCKTAIL)),
        "gym" => ("blip_style_store", Some(ICON_DUMBBELL)),
        "store" => ("blip_style_store", Some(ICON_BASKET)),
        "gunshop" => ("blip_style_store", Some(ICON_GUN)),
        "clothes" => ("blip_style_store", Some(ICON_HANGER)),
        "station" => ("blip_style_activity", Some(ICON_TRAIN)),
        "studio" | "news" => ("blip_style_activity", Some(ICON_CAMERA)),
        "fuel" => ("blip_style_store", Some(ICON_FUEL)),
        // The fire service in the mission's red (not the heat's: the wanted level's own style).
        "fire_station" | "fire" => ("blip_style_activity", Some(ICON_FIRE)),
        "marina" => ("blip_style_activity", Some(ICON_BUOY)),
        "police_parking" => ("blip_style_activity", Some("blip_parking")),
        "police_dock" => ("blip_style_activity", Some(ICON_ANCHOR)),
        "ranger_station" | "park" | "ranger" => ("blip_style_activity", Some(ICON_MOUNTAIN)),
        "lawyer" => ("blip_style_activity", Some(ICON_SCALES_2)),
        "court" => ("blip_style_activity", Some(ICON_SCALES_2)),
        "courthouse" => ("blip_style_activity", Some(ICON_SCALES)),
        "apply" => ("blip_style_activity", Some(ICON_LETTER)),
        "job" => ("blip_style_objective", Some(ICON_POINT)),
        "taxi" | "taxi_call" => ("blip_style_activity", Some("blip_taxi")),
        "police" => ("blip_style_activity", Some(ICON_BADGE)),
        "colleague" => ("blip_style_cop_persistent", Some("blip_npc")),
        "jail" => ("blip_style_activity", Some("blip_lock")),
        "call" => ("blip_style_objective", Some(ICON_WARNING)),
        "home" => ("blip_style_safehouse", Some(ICON_HOUSE)),
        "rent" => ("blip_style_store", Some(ICON_HOUSE)),
        "property" => ("blip_style_store", Some("blip_penthouse")),
        "garage" => ("blip_style_personal_vehicle", Some("blip_garage")),
        "place" => ("blip_style_activity", Some(ICON_INFO)),
        // The criminal world in the mission's style with the banner's skull, its money and its raids.
        "crime" => ("blip_style_activity", Some("blip_emoji_skull")),
        "crime_money" => ("blip_style_mission", Some("blip_cash")),
        "heist" => ("blip_style_activity", Some("blip_weapon_pistol")),
        // The start: the guide as a person, a trailer as a home, a pawn shop by a ring.
        "guide" => ("blip_style_activity", Some("blip_npc")),
        "shack" => ("blip_style_activity", Some(ICON_HOUSE)),
        "pawn" => ("blip_style_store", Some(ICON_RING)),
        _ => ("blip_style_waypoint", None),
    }
}

/// An icon by its name (joaat) or, for the many the game's table does not name, by its hash (`0x...`).
fn icon_hash(icon: &str) -> u32 {
    icon.strip_prefix("0x").and_then(|h| u32::from_str_radix(h, 16).ok()).unwrap_or_else(|| crate::model::joaat(icon))
}
/// A blip's icon in place of its style's own (Kerosene's `blips::setIcon`).
const SET_BLIP_SPRITE: u64 = 0xF812_ADA3_8B08_B2CD;
// LinkoArts, 21.12: no name is given to the blips. `MAP::_BLIP_SET_TEXT` 0x6D506409F43F5177
// (VISE's guess, `(i32, const char*)`) faults in 1.0.2.1 (0xC0000005, every mark) and the faults
// stop the mod's scripts: the world never loads. Never call it again without proof in game.
/// An area on the map (the police's search circle, `crate::rppanel`): (style, packed position,
/// radius, flag), VISE's notes (`cam-hud-streaming-1.0.2.1.md`).
const BLIP_ADD_FOR_RADIUS: u64 = 0x15C3_45EF_BC2E_D6F4;
/// `(i32 blip, Vector3) -> bool` (VISE's `BlipTracker` moves its marks with it).
const SET_BLIP_COORDS: u64 = 0x1DC2_B631_B009_8B0A;
/// The game draws the marks near the player in the world too: a small sign at the mark's own height
/// (seen 22.12 by the feet, beside our badge). While the map is closed the near ones lie this deep.
const SUNK: f32 = -500.0;
/// Metres: a mark nearer than this is sunk, and up again beyond the second.
const SINK_WITHIN: (f32, f32) = (120.0, 150.0);
const SINK_EVERY: Duration = Duration::from_millis(250);

/// Whether a mark `far` metres from the player lies deep; on the game's map every one is in its place.
fn sinks(far: f32, sunk: bool, map_open: bool) -> bool {
    !map_open && far < if sunk { SINK_WITHIN.1 } else { SINK_WITHIN.0 }
}

const MARKS_EVERY: Duration = Duration::from_millis(500);
/// LinkoArts: the marks are first put this long after the player is in an RP world (marks put the
/// moment the script thread first ran, before the game had put the player back, were said
/// «shown» and never seen on the map, 15.12), and looked for every [`BLIPS_CHECK`]: one the game
/// took away is put again.
const MARKS_AFTER: Duration = Duration::from_secs(5);
const BLIPS_CHECK: Duration = Duration::from_secs(5);
/// The game's own arrest («Задержан»: the player taken to a station) is not the RP server's (the
/// owner, 15.12: «делаем полностью своё»): the law may not arrest this player (`LAW::
/// _SET_CAN_LAW_ARREST_PED`, a ped's flag the game's scripts may set back, so set again every
/// [`LAW_EVERY`]), and an arrest under way all the same is reset at once (`PLAYER::
/// IS_PLAYER_BEING_ARRESTED`, `RESET_PLAYER_ARREST_STATE`; both take the ped on 1.0.2.1, VISE's
/// notes). The stars stay; the server is told them ([`STARS_EVERY`]).
const SET_CAN_LAW_ARREST_PED: u64 = 0x3F4D_07D3_293F_5738;
const IS_PLAYER_BEING_ARRESTED: u64 = 0x9C3A_7C8B_37E7_C516;
const RESET_PLAYER_ARREST_STATE: u64 = 0x3CE0_E8AF_ED6E_86CE;
const LAW_EVERY: Duration = Duration::from_secs(2);
/// The game's wanted level off and on (`crate::lawpass`), as `story_debug`'s «neverwanted» tried in the game.
const GET_MAX_WANTED_LEVEL: u64 = 0x1D48_67B5_2FB3_052E;
const SET_MAX_WANTED_LEVEL: u64 = 0x11DC_91E6_D75B_42D3;
const SET_DISABLE_PLAYER_WANTED_LEVEL: u64 = 0xC6E0_04E4_798B_2EC7;
const SET_POLICE_IGNORE_PLAYER: u64 = 0x3CDC_5451_252F_7504;
const SET_EVERYONE_IGNORE_PLAYER: u64 = 0x76DA_47AD_CB9C_F589;
const IS_PED_IN_MELEE_COMBAT: u64 = 0xE152_AEA6_B1DF_64D3;
const STARS_EVERY: Duration = Duration::from_millis(500);
/// In handcuffs (`crate::rpcity`): the game's own cuffs flag, and no car, no weapon, no fight.
const CUFF_PED: u64 = 0x6918_2E8B_867E_FC85;
const UNCUFF_PED: u64 = 0x7078_03B0_98BF_90D3;
const SET_ENABLE_HANDCUFFS: u64 = 0x2A9A_BD05_20E5_074A;
const CUFF_CONTROLS: [&str; 6] = ["INPUT_ENTER", "INPUT_VEH_ENTER", "INPUT_ATTACK", "INPUT_AIM", "INPUT_MELEE_ATTACK", "INPUT_JUMP"];

#[derive(Default)]
pub(super) struct RpAct {
    /// This player is laid down (and frozen, unhurt), and when it is next checked.
    lying: Option<Instant>,
    /// LinkoArts: whether the body lies, by its head, and how it was laid down.
    lay: Option<crate::downed::Lay>,
    /// LinkoArts: where the body lies, held there; when the log next says it had gone.
    spot: crate::downed::Spot,
    spot_said: Option<Instant>,
    /// LinkoArts: coming to rest before being frozen, and just stood up again (`crate::downed`).
    settle: Option<crate::downed::Settle>,
    stood: Option<crate::downed::Stood>,
    raised_at: Option<Instant>,
    /// A hospital still to be taken to (something else was moving the player).
    hospital: Option<[f32; 3]>,
    next_jail: Option<Instant>,
    /// The jail this player is in (to see one begin and end), and its ground once stood on.
    jailed: Option<crate::rp::Jail>,
    jail_floor: Option<f32>,
    jail_moved: bool,
    controls: Vec<u64>,
    /// The labels' file has an RP server's words in it (`GAME_WORDS`).
    words_ours: bool,
    /// What is marked on the map (`crate::rp::marks`), each with its blip, and when it is next looked at.
    marks: Vec<((&'static str, [f32; 2], String), u32)>,
    /// The marks' blips now lying deep ([`SUNK`]).
    sunk: Vec<u32>,
    next_sink: Option<Instant>,
    /// The areas on the map (`crate::rppanel`), each with its blip.
    areas: Vec<(crate::rppanel::Mark, u32)>,
    /// Research only (`try_on`): the try icons laid out once in rows east of the player.
    tried_grid: bool,
    /// Research only: where the grid starts, its blips now, the page on the map, when the next comes.
    grid_origin: Option<[f32; 2]>,
    grid_blips: Vec<u32>,
    grid_page: usize,
    grid_next: Option<Instant>,
    /// Research only (`name_try_after`): when to try naming the grid's first blip, and that blip.
    name_try: Option<(Instant, u32)>,
    next_marks: Option<Instant>,
    /// Marks moved in place of put anew (`blips_move`), and the calls' new ones that flash.
    mover: colleagues_act::Mover,
    flashing: Vec<(u32, Instant)>,
    red: bool,
    /// LinkoArts: since when this player is in an RP world, and when the marks are next looked for.
    rp_since: Option<Instant>,
    next_blips_check: Option<Instant>,
    /// The law's arrest turned off (and when it is set again), an arrest reset (logged once a
    /// second at most), and the stars the server was last told.
    next_law: Option<Instant>,
    law_off: bool,
    reset_logged: Option<Instant>,
    next_stars: Option<Instant>,
    stars_told: Option<i32>,
    /// The game's wanted level (`crate::lawpass`): what is decided, why it is off now, the most it was, when it is set again.
    law_watch: crate::lawpass::Watch,
    law_shield: Option<String>,
    law_most: i32,
    next_shield: Option<Instant>,
    /// The body it was set for.
    shield_on: Entity,
    shield_logged: Option<Instant>,
    /// Stars being taken off (the server is not told of them), when next.
    law_clears: bool,
    /// A prisoner who walks.
    walks: bool,
    /// The server's stars, tried next.
    next_want: Option<Instant>,
    next_clear: Option<Instant>,
    /// In handcuffs: the game's flag is set; the controls cut off.
    cuffed: bool,
    cuff_controls: Vec<u64>,
}

/// LinkoArts: one mark put on the map (its style, its icon); the blip, 0 when the game has none.
/// LinkoArts: research only (`LINKOARTS_BLIP_TRY=1` in the game's environment, never set for
/// players): the hospitals, hotels and police stations each get one of these names as their icon
/// in turn, said in the log, so the map shows which of the game's icon names are real (20.12:
/// no icon of a cross, a bed or a shield is known to draw yet).
const TRY_ICONS: [(&str, &[&str]); 3] = [
    ("ems", &["blip_hospital", "blip_health", "blip_medic", "blip_medical", "blip_heart", "blip_cross", "blip_first_aid", "blip_pill"]),
    ("rent", &["blip_hotel", "blip_motel", "blip_bed", "blip_sleep", "blip_house", "blip_home", "blip_property", "blip_safehouse"]),
    ("police", &["blip_police", "blip_badge", "blip_shield", "blip_cop", "blip_police_station", "blip_wanted_star"]),
];

/// Research only: `LINKOARTS_BLIP_TRY=1` in the game's environment.
fn try_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("LINKOARTS_BLIP_TRY").is_ok_and(|v| v == "1"))
}

/// Research grid: marks a row, metres apart, east and south of the player.
const GRID_ROW: usize = 16;
const GRID_STEP: f32 = 40.0;

/// Research only: what the grid lays, in order. `LINKOARTS_BLIP_GRID` names a text file, one icon a
/// line: a name (`blip_pill`, hashed by joaat) or the hash itself (`0x1234abcd`, from the game's
/// icon table); `#` starts a comment. With no file, the try names above.
fn grid_icons() -> Vec<(String, u32)> {
    let from_file = std::env::var("LINKOARTS_BLIP_GRID").ok().and_then(|p| std::fs::read_to_string(p).ok());
    match from_file {
        Some(text) => grid_parse(&text),
        None => TRY_ICONS.iter().flat_map(|(_, l)| l.iter()).map(|n| (n.to_string(), crate::model::joaat(n))).collect(),
    }
}

/// Where a page's icon goes: column by column east, row by row south, the page centred on `origin`.
fn grid_at(origin: [f32; 2], cols: usize, rows: usize, row: usize, col: usize) -> [f32; 3] {
    let x = origin[0] + GRID_STEP * (col as f32 - (cols as f32 - 1.0) / 2.0);
    let y = origin[1] + GRID_STEP * ((rows as f32 - 1.0) / 2.0 - row as f32);
    [x, y, 0.0]
}

fn grid_env(key: &str) -> Option<usize> {
    std::env::var(key).ok()?.trim().parse().ok()
}

fn grid_parse(text: &str) -> Vec<(String, u32)> {
    text.lines()
        .map(|l| l.split('#').next().unwrap_or("").trim())
        .filter(|l| !l.is_empty())
        .map(|l| {
            let hex = l.strip_prefix("0x").or_else(|| l.strip_prefix("0X"));
            match hex.and_then(|h| u32::from_str_radix(h, 16).ok()) {
                Some(h) => (format!("{h:08x}"), h),
                None => (l.to_string(), crate::model::joaat(l)),
            }
        })
        .collect()
}

/// Research only, 21.12: `_BLIP_SET_TEXT_BY_HASH` (i32 blip, u32 text label hash), unproven like
/// the `_BLIP_SET_TEXT` that faulted. `LINKOARTS_BLIP_NAME_TRY=<seconds>`: tried once, on the grid's
/// first blip, that long after the grid is laid (the end of a research run: a fault stops the
/// mod's scripts). Never for players.
const BLIP_SET_TEXT_BY_HASH: u64 = 0xDDBB_343E_2839_E45E;
/// A text label the game has: a wardrobe item's name («Leonida Cocktail T-Shirt (Light Blue)»).
const NAME_TRY_LABEL: u64 = 0x0023_3EB5;

fn name_try_after() -> Option<Duration> {
    std::env::var("LINKOARTS_BLIP_NAME_TRY").ok()?.trim().parse::<u64>().ok().map(Duration::from_secs)
}

/// LinkoArts, 21.12: the marks' Russian names through the build. The game names a blip by a text
/// label's hash (`BLIP_SET_TEXT_BY_HASH`, proven on 0.49.7); the build gives the game our words for
/// our hashes (its text label hook, session 1). The mod writes `Multi\text_labels.txt`, a line a
/// name: `HHHHHHHH=words` (the hash in hex, UTF-8 words), and names a blip only when the build
/// says its hook is in (`LARP_TEXT_LABELS=1` in the game's environment): without it the game
/// would show an empty name.
const LABELS_FILE: &str = "text_labels.txt";

/// Our own label hash for a mark's words: joaat of `la_mark_` and the words (never a game label).
fn label_hash(words: &str) -> u32 {
    crate::model::joaat(&format!("la_mark_{words}"))
}

/// The file's text: one line a distinct name, sorted by hash; no line breaks inside a name.
fn labels_text<'a>(names: impl IntoIterator<Item = &'a str>) -> String {
    let mut lines: Vec<(u32, String)> = names
        .into_iter()
        .map(|n| n.replace(['\r', '\n', '\0'], " ").trim().to_string())
        .filter(|n| !n.is_empty())
        .map(|n| (label_hash(&n), n))
        .collect();
    lines.sort();
    lines.dedup();
    lines.iter().map(|(h, n)| format!("{h:08X}={n}\n")).collect()
}

/// Words other marks name their blips by (`la_mark_` + words, as the places'): written into
/// `text_labels.txt` with the places' names so the build has them too.
const EXTRA_LABELS: [&str; 2] = [super::taxi_act::MARK_NAME, colleagues_act::MARK_NAME];

/// The game's own labels an RP player reads other words for, by the game's hash. Only while on an RP
/// server: the file is written without them off one and at every start, so the game's own mode
/// keeps its words. (Words of one space hide a line; the build passes over empty ones.)
const GAME_WORDS: &[(u32, &str)] = &[];

/// The file's text on an RP server: the marks' names and the game's lines changed there.
fn rp_labels(names: &[String], game: &[(u32, &str)]) -> String {
    let mut text = labels_text(names.iter().map(String::as_str).chain(EXTRA_LABELS.iter().copied()));
    for (hash, words) in game {
        text.push_str(&format!("{hash:08X}={words}\n"));
    }
    text
}

/// Off an RP server, and at the start (the last game may have ended on one).
pub(super) fn game_words_back() -> std::io::Result<()> {
    write_labels(&labels_text(EXTRA_LABELS))
}

/// The places' marks on the map: on unless `LINKOARTS_PLACE_BLIPS=0` (a bisect switch, 21.12).
pub(super) fn place_blips_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("LINKOARTS_PLACE_BLIPS").map_or(true, |v| v.trim() != "0"))
}

/// The build's text label hook is in. Read when the marks are named, in the world: the build sets
/// the flag after the mods are loaded (session 1, 0.49.9), so an early "no" is never kept.
fn labels_on() -> bool {
    use std::sync::atomic::{AtomicBool, Ordering};
    static ON: AtomicBool = AtomicBool::new(false);
    if ON.load(Ordering::Relaxed) {
        return true;
    }
    let on = std::env::var("LARP_TEXT_LABELS").is_ok_and(|v| v.trim() == "1");
    if on {
        ON.store(true, Ordering::Relaxed);
    }
    on
}

/// Writes the names for the build, whole (a temporary file, then put in place).
fn write_labels(text: &str) -> std::io::Result<()> {
    let Some(dir) = super::story_debug::DIR.get() else { return Ok(()) };
    let tmp = dir.join(format!("{LABELS_FILE}.tmp"));
    std::fs::write(&tmp, text)?;
    std::fs::rename(&tmp, dir.join(LABELS_FILE))
}

fn try_icon(kind: &str) -> Option<&'static str> {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static N: [AtomicUsize; 3] = [AtomicUsize::new(0), AtomicUsize::new(0), AtomicUsize::new(0)];
    if !try_on() {
        return None;
    }
    let at = TRY_ICONS.iter().position(|(k, _)| *k == kind)?;
    let list = TRY_ICONS[at].1;
    Some(list[N[at].fetch_add(1, Ordering::Relaxed) % list.len()])
}

/// LinkoArts: a mark's name on the map: the place's own (the server's), or the kind's in Russian
/// when the place has none.
fn mark_name(m: &(&'static str, [f32; 2], String)) -> String {
    let own = m.2.trim();
    if !own.is_empty() {
        return own.to_string();
    }
    crate::places::title_of(m.0.strip_prefix("my_").unwrap_or(m.0)).to_string()
}

/// It is said in the log this often at most.
const SHIELD_LOGGED: Duration = Duration::from_secs(10);

/// Why the wanted level kept off is to be set off again now: the game's script set its most back, or
/// the player has another body.
fn undone(cap: i32, same_body: bool) -> Option<&'static str> {
    if cap != 0 {
        Some("the game set the wanted level back")
    } else if !same_body {
        Some("another body")
    } else {
        None
    }
}

/// A new call's mark flashes this long (`blips_move`).
const CALL_FLASH: Duration = Duration::from_secs(60);

/// Which of the marks left over `m` is, moved: a call's or a police mark of the same words.
fn moved_from(old: &[((&'static str, [f32; 2], String), u32)], m: &(&'static str, [f32; 2], String)) -> Option<usize> {
    if !matches!(m.0, "call" | "police" | "taxi_call") || m.2.is_empty() {
        return None;
    }
    old.iter().position(|((kind, _, name), blip)| *blip != 0 && *kind == m.0 && *name == m.2)
}

pub(super) unsafe fn put_mark(hook: &Hook, m: &(&'static str, [f32; 2], String)) -> u32 {
    let [xy, z] = pack([m.1[0], m.1[1], 0.0]);
    let (style, mut icon) = mark_style(m.0);
    if let Some(t) = try_icon(m.0) {
        log_line(hook, &format!("rp: icon try {t} at {} ({:.0} {:.0})", m.2, m.1[0], m.1[1]));
        icon = Some(t);
    }
    let style = u64::from(crate::model::joaat(style));
    let blip = unsafe { cell(hook, BLIP_ADD_FOR_COORDS, &[style, xy, z]) } as u32;
    let there = blip != 0 && unsafe { cell(hook, DOES_BLIP_EXIST, &[u64::from(blip)]) } & 0xFF != 0;
    if !there {
        log_line(hook, &format!("rp: not marked on the map: {} {} ({:.0} {:.0})", m.0, mark_name(m), m.1[0], m.1[1]));
        return 0;
    }
    if let Some(icon) = icon {
        unsafe { call(hook, SET_BLIP_SPRITE, &[u64::from(blip), u64::from(icon_hash(icon)), 0]) };
    }
    // After the icon (an icon may bring its own name).
    if labels_on() {
        unsafe { call(hook, BLIP_SET_TEXT_BY_HASH, &[u64::from(blip), u64::from(label_hash(mark_name(m).trim()))]) };
    }
    blip
}

/// Lays a ped down where it is, let go and with empty hands: the way that worked last.
pub(super) unsafe fn lie_down(hook: &Hook, ped: Entity, now: Instant) -> crate::downed::Lay {
    let way = LIE_FIRST.load(std::sync::atomic::Ordering::Relaxed);
    unsafe { lie_so(hook, ped, way) };
    crate::downed::Lay::new(way, now)
}

unsafe fn lie_so(hook: &Hook, ped: Entity, way: usize) {
    let [a, b] = ped.cells();
    unsafe {
        freeze(hook, ped, false);
        call(hook, id::SET_CURRENT_PED_WEAPON, &[a, b, UNARMED, 1, 0, 0, 0, 0]);
        match LIE_WAYS[way].1 {
            Lie::Scenario(which, from_standing) => {
                call(hook, TASK_START_SCENARIO_IN_PLACE_HASH, &[a, b, which, (-1i64) as u64, u64::from(from_standing), 0, u64::from((-1.0f32).to_bits()), 0])
            }
            Lie::KnockedOut => call(hook, TASK_KNOCKED_OUT, &[a, b, 3_600_000, 0]),
        };
    }
}

/// Looks whether `who`'s body lies and lays it down another way when it stands. True: just laid down.
pub(super) unsafe fn see_lying(hook: &Hook, ped: Entity, lay: &mut crate::downed::Lay, who: &str, now: Instant) -> bool {
    use crate::downed::Seen;
    if !lay.due(now) {
        return false;
    }
    let head = unsafe { tags_act::head_height(hook, ped) };
    let was = lay.way();
    let said = head.map_or("unknown".into(), |h| format!("{h:.2} m"));
    match lay.look(head, LIE_WAYS.len(), now) {
        Seen::Same => {}
        Seen::Lies => {
            LIE_FIRST.store(was, std::sync::atomic::Ordering::Relaxed);
            log_line(hook, &format!("rp: {who} lies ({}; the head {said} over the middle)", LIE_WAYS[was].0));
        }
        Seen::Down(way) => {
            log_line(hook, &format!("rp: {who} stands after «{}» (the head {said} over the middle): now «{}»", LIE_WAYS[was].0, LIE_WAYS[way].0));
            unsafe {
                get_up(hook, ped);
                lie_so(hook, ped, way);
            }
            return true;
        }
        Seen::Stands => log_line(hook, &format!("rp: {who} cannot be laid down: every way was tried, the head {said} over the middle")),
    }
    false
}

/// LinkoArts: a test's order (`lie <n>`): the way the next body is laid down first.
pub(super) fn lie_first(way: usize) -> &'static str {
    let way = way.min(LIE_WAYS.len() - 1);
    LIE_FIRST.store(way, std::sync::atomic::Ordering::Relaxed);
    LIE_WAYS[way].0
}

/// Back on its feet.
pub(super) unsafe fn get_up(hook: &Hook, ped: Entity) {
    let [a, b] = ped.cells();
    unsafe { call(hook, id::CLEAR_PED_TASKS_IMMEDIATELY, &[a, b, 0, 0]) };
}

impl RpAct {
    /// The marks on the map (`crate::rp::marks`): when they change, the old taken away and the new put.
    unsafe fn mark(&mut self, hook: &Hook, cfg: &Config, now: Instant) {
        if self.next_marks.is_some_and(|at| now < at) {
            return;
        }
        self.next_marks = Some(now + MARKS_EVERY);
        let since = *self.rp_since.get_or_insert(now);
        if now < since + MARKS_AFTER {
            return;
        }
        unsafe { self.grid(hook, now) };
        // LinkoArts: and this officer's department's polygons, dotted along their edges (`crate::depts`).
        let areas: Vec<_> = crate::rppanel::marks().into_iter().filter(|m| m.radius.is_some()).chain(crate::depts::zone_marks()).collect();
        if areas.len() != self.areas.len() || areas.iter().zip(&self.areas).any(|(w, (m, _))| w != m) {
            unsafe { self.unarea(hook) };
            for a in areas {
                let [xy, z] = pack([a.at[0], a.at[1], 0.0]);
                let style = u64::from(crate::model::joaat(mark_style(crate::places::map_kind(&a.kind)).0));
                let r = u64::from(a.radius.unwrap_or(50.0).to_bits());
                let blip = unsafe { cell(hook, BLIP_ADD_FOR_RADIUS, &[style, xy, z, r, 0]) } as u32;
                let there = blip != 0 && unsafe { cell(hook, DOES_BLIP_EXIST, &[u64::from(blip)]) } & 0xFF != 0;
                log_line(hook, &format!("rp: an area on the map: {} {} r {:.0}: {}", a.kind, a.name, a.radius.unwrap_or(0.0), if there { "shown" } else { "not shown" }));
                self.areas.push((a, if there { blip } else { 0 }));
            }
        }
        // LINKOARTS_PLACE_BLIPS=0: no place on the map at all (the autosave's bisect, 21.12).
        if !place_blips_on() {
            if !self.marks.is_empty() {
                unsafe { self.unmark(hook) };
                log_line(hook, "rp: the places' marks are off (LINKOARTS_PLACE_BLIPS=0)");
            }
            return;
        }
        let want = crate::rp::marks(now);
        unsafe { self.flash(hook, now) };
        if want.len() == self.marks.len() && want.iter().zip(&self.marks).all(|(w, (m, _))| w == m) {
            // LinkoArts: the same marks: the ones the game took away are put again.
            if self.next_blips_check.is_none_or(|t| now >= t) {
                self.next_blips_check = Some(now + BLIPS_CHECK);
                let mut again = 0;
                for (m, blip) in self.marks.iter_mut() {
                    if *blip != 0 && unsafe { cell(hook, DOES_BLIP_EXIST, &[u64::from(*blip)]) } & 0xFF != 0 {
                        continue;
                    }
                    *blip = unsafe { put_mark(hook, m) };
                    again += 1;
                }
                if again > 0 {
                    log_line(hook, &format!("rp: {again} of {} marks were gone from the map: put again", self.marks.len()));
                }
            }
            if let Some((at, blip)) = self.name_try
                && now >= at
            {
                self.name_try = None;
                log_line(hook, &format!("rp: name try: _BLIP_SET_TEXT_BY_HASH on grid blip {blip}, label {NAME_TRY_LABEL:08x}: calling"));
                unsafe { call(hook, BLIP_SET_TEXT_BY_HASH, &[u64::from(blip), NAME_TRY_LABEL]) };
                log_line(hook, "rp: name try: returned (look at the grid's first mark on the map)");
            }
            return;
        }
        // Only what changed (21.12: the nearest ATMs change as the player goes): the marks still
        // wanted keep their blips, the new ones are put, the gone ones taken off.
        let mut old = std::mem::take(&mut self.marks);
        let (mut kept, mut put) = (0, 0);
        let mut new = Vec::new();
        for m in want {
            if let Some(i) = old.iter().position(|(o, _)| *o == m) {
                self.marks.push(old.swap_remove(i));
                kept += 1;
            } else {
                new.push(m);
            }
        }
        let mut moved = 0;
        for m in new {
            // The same call, its caller gone on: its mark moved, where the game does so.
            if self.mover.works(cfg)
                && let Some(i) = moved_from(&old, &m)
                && unsafe { self.mover.to(hook, old[i].1, m.1) }
            {
                let blip = old.swap_remove(i).1;
                // Moved to the ground's height: under it again by `sink`, at once.
                self.sunk.retain(|b| *b != blip);
                self.next_sink = None;
                self.marks.push((m, blip));
                moved += 1;
                continue;
            }
            let blip = unsafe { put_mark(hook, &m) };
            put += usize::from(blip != 0);
            if blip != 0 && m.0 == "call" && self.mover.works(cfg) {
                self.flashing.push((blip, now));
            }
            self.marks.push((m, blip));
        }
        if moved > 0 && old.is_empty() && put == 0 {
            return;
        }
        let gone = old.len();
        for (_, blip) in old {
            if blip != 0 {
                let held: [u64; 2] = [u64::from(blip), 0];
                unsafe { call(hook, REMOVE_BLIP, &[held.as_ptr() as u64]) };
            }
        }
        let shown = self.marks.iter().filter(|(_, b)| *b != 0).count();
        self.next_blips_check = Some(now + BLIPS_CHECK);
        log_line(hook, &format!("rp: marked on the map: {shown} of {} places ({kept} kept, {put} put, {gone} taken off)", self.marks.len()));
        let names: Vec<String> = self.marks.iter().map(|(m, _)| mark_name(m)).collect();
        // And the other marks' own words named by hash (the taxi's waiting passenger, 21.12).
        let text = rp_labels(&names, GAME_WORDS);
        self.words_ours = true;
        match write_labels(&text) {
            Ok(()) => log_line(hook, &format!("rp: {} mark names written for the build ({})", text.lines().count(), if labels_on() { "named on the map" } else { "the build's text hook is off: not named" })),
            Err(e) => log_line(hook, &format!("rp: the mark names not written: {e}")),
        }
    }

    /// Research only (`LINKOARTS_BLIP_TRY=1`): the grid of icons, 16 a row, 40 m apart, east and
    /// south of where the player first stood; a page at a time (`LINKOARTS_BLIP_GRID_PAGE`, all when
    /// unset), the next laid every `LINKOARTS_BLIP_GRID_EVERY` seconds in place of the last, so all
    /// the game's 1608 icons are seen in one run (21.12). Each icon logged with its number.
    unsafe fn grid(&mut self, hook: &Hook, now: Instant) {
        if !try_on() {
            return;
        }
        let first = !self.tried_grid;
        if !first && self.grid_next.is_none_or(|t| now < t) {
            return;
        }
        let Some(origin) = self.grid_origin.or_else(|| crate::places::me().map(|m| [m[0], m[1]])) else { return };
        self.grid_origin = Some(origin);
        let icons = grid_icons();
        let per = grid_env("LINKOARTS_BLIP_GRID_PAGE").filter(|&n| n > 0).unwrap_or(icons.len().max(1));
        let pages = icons.len().div_ceil(per).max(1);
        if !first {
            self.grid_page += 1;
        }
        if self.grid_page >= pages {
            // Round again from the first: a page missed on the map comes back (21.12).
            self.grid_page = 0;
            log_line(hook, "rp: icon grid: every page shown, from the first again");
        }
        self.tried_grid = true;
        for blip in self.grid_blips.drain(..) {
            let held: [u64; 2] = [u64::from(blip), 0];
            unsafe { call(hook, REMOVE_BLIP, &[held.as_ptr() as u64]) };
        }
        // `LINKOARTS_BLIP_GRID_COLS` a row, the page centred on where the player stood (it falls
        // between four icons): the whole page in one look at the map as it opens.
        let cols = grid_env("LINKOARTS_BLIP_GRID_COLS").filter(|&c| c > 0).unwrap_or(GRID_ROW);
        let rows = per.div_ceil(cols).max(1);
        let from = self.grid_page * per;
        let to = (from + per).min(icons.len());
        log_line(hook, &format!("rp: icon grid page {} of {pages}: #{}..#{}", self.grid_page + 1, from + 1, to));
        // The places' own style: drawn on the pause map far off (friendly is not, 21.12).
        let style = u64::from(crate::model::joaat(mark_style("business").0));
        for (k, (name, hash)) in icons[from..to].iter().enumerate() {
            let n = from + k;
            let (row, col) = (k / cols, k % cols);
            let at = grid_at(origin, cols, rows, row, col);
            let [xy, z] = pack(at);
            let blip = unsafe { cell(hook, BLIP_ADD_FOR_COORDS, &[style, xy, z]) } as u32;
            if blip != 0 {
                unsafe { call(hook, SET_BLIP_SPRITE, &[u64::from(blip), u64::from(*hash), 0]) };
                self.grid_blips.push(blip);
                if n == 0
                    && let Some(after) = name_try_after()
                {
                    self.name_try = Some((now + after, blip));
                }
            }
            log_line(hook, &format!("rp: icon grid #{} {name} {hash:08x} row {} col {} at {:.0} {:.0} blip {blip}", n + 1, row + 1, col + 1, at[0], at[1]));
        }
        self.grid_next = grid_env("LINKOARTS_BLIP_GRID_EVERY").filter(|&s| s > 0).map(|s| now + Duration::from_secs(s as u64));
    }

    unsafe fn unarea(&mut self, hook: &Hook) {
        for (_, blip) in self.areas.drain(..) {
            if blip != 0 {
                let held: [u64; 2] = [u64::from(blip), 0];
                unsafe { call(hook, REMOVE_BLIP, &[held.as_ptr() as u64]) };
            }
        }
    }

    unsafe fn sink(&mut self, hook: &Hook, ped: Entity, now: Instant) {
        let map_open = crate::cover::bits() & crate::cover::MAP != 0;
        // The map opened: up at once.
        if self.next_sink.is_some_and(|at| now < at) && !(map_open && !self.sunk.is_empty()) {
            return;
        }
        self.next_sink = Some(now + SINK_EVERY);
        let me = unsafe { coords(hook, ped) };
        let mut sunk = Vec::new();
        for (m, blip) in self.marks.iter().filter(|(_, b)| *b != 0) {
            let was = self.sunk.contains(blip);
            let deep = sinks((m.1[0] - me[0]).hypot(m.1[1] - me[1]), was, map_open);
            if deep != was {
                let [xy, z] = pack([m.1[0], m.1[1], if deep { SUNK } else { 0.0 }]);
                unsafe { call(hook, SET_BLIP_COORDS, &[u64::from(*blip), xy, z]) };
            }
            if deep {
                sunk.push(*blip);
            }
        }
        self.sunk = sunk;
    }

    /// The new calls' marks red and blue in turn, for [`CALL_FLASH`].
    unsafe fn flash(&mut self, hook: &Hook, now: Instant) {
        if self.flashing.is_empty() {
            return;
        }
        self.red = !self.red;
        let (marks, red) = (&self.marks, self.red);
        self.flashing.retain(|(blip, since)| {
            if !marks.iter().any(|(_, b)| b == blip) {
                return false;
            }
            let on = now.duration_since(*since) < CALL_FLASH;
            unsafe { colleagues_act::colour(hook, *blip, on.then_some(red)) };
            on
        });
    }

    unsafe fn unmark(&mut self, hook: &Hook) {
        self.sunk.clear();
        for (_, blip) in self.marks.drain(..) {
            if blip != 0 {
                let held: [u64; 2] = [u64::from(blip), 0];
                unsafe { call(hook, REMOVE_BLIP, &[held.as_ptr() as u64]) };
            }
        }
    }

    /// Handcuffs (`crate::rpcity`): put on and taken off with the game's own flag; while on, no car
    /// (taken out of one), no weapon in hand, no attack, aim or jump.
    unsafe fn cuffs(&mut self, hook: &Hook, ped: Entity) {
        let on = crate::rpcity::is_cuffed() && crate::rp::is_rp();
        let [a, b] = ped.cells();
        if on != self.cuffed {
            self.cuffed = on;
            unsafe {
                call(hook, if on { CUFF_PED } else { UNCUFF_PED }, &[a, b]);
                call(hook, SET_ENABLE_HANDCUFFS, &[a, b, u64::from(on), 0]);
            }
            log_line(hook, &format!("rp: handcuffs {}", if on { "on" } else { "off" }));
        }
        if !on {
            return;
        }
        if self.cuff_controls.is_empty() {
            self.cuff_controls = CUFF_CONTROLS.iter().map(|n| u64::from(crate::model::joaat(n))).collect();
        }
        for &c in &self.cuff_controls {
            unsafe { call(hook, DISABLE_CONTROL_ACTION, &[0, c, 1]) };
        }
        unsafe { call(hook, id::SET_CURRENT_PED_WEAPON, &[a, b, UNARMED, 1, 0, 0, 0, 0]) };
        // Seated by the police (`crate::rp::seated`): the car is where a cuffed one is taken.
        if !crate::rp::seated() && unsafe { vehicle_in(hook, ped) }.is_some() {
            unsafe { get_up(hook, ped) };
        }
    }

    /// No «Задержан» of the game's on an RP server; the stars told to the server when they change.
    unsafe fn no_busted(&mut self, hook: &Hook, ped: Entity, now: Instant) {
        let [a, b] = ped.cells();
        if self.next_law.is_none_or(|t| now >= t) {
            self.next_law = Some(now + LAW_EVERY);
            unsafe { call(hook, SET_CAN_LAW_ARREST_PED, &[a, b, 0]) };
            if !self.law_off {
                self.law_off = true;
                log_line(hook, "rp: the game's arrest is off (the server's police arrest)");
            }
        }
        if unsafe { cell(hook, IS_PLAYER_BEING_ARRESTED, &[a, b, 1]) } & 0xFF != 0 {
            unsafe { call(hook, RESET_PLAYER_ARREST_STATE, &[a, b]) };
            if self.reset_logged.is_none_or(|t| now >= t + Duration::from_secs(1)) {
                self.reset_logged = Some(now);
                log_line(hook, "rp: the game began an arrest: reset");
            }
        }
        if self.next_stars.is_none_or(|t| now >= t) {
            self.next_stars = Some(now + STARS_EVERY);
            let n = unsafe { stars(hook) };
            if n > 0 && self.law_clears {
                return;
            }
            if self.stars_told != Some(n) {
                self.stars_told = Some(n);
                crate::rp::stars_changed(n);
                let [x, y, z] = unsafe { coords(hook, ped) };
                log_line(hook, &format!("rp: wanted {n} at {x:.1} {y:.1} {z:.1}"));
            }
        }
    }

    /// The game's own closed areas (`crate::lawpass`): the wanted level off before a star could come, for
    /// the held and in the prison for who may be there; stars a hangar or a station gave taken off.
    /// Before [`Self::no_busted`]: the server is not told of those.
    unsafe fn law(&mut self, hook: &Hook, ped: Entity, now: Instant) {
        let [a, b] = ped.cells();
        let yes = |n: u64| (unsafe { cell(hook, n, &[a, b]) } & 0xFF) != 0;
        let held = crate::rpcity::is_cuffed()
            || crate::rp::jail_now(now).is_some()
            || crate::rppanel::key("arrest").as_deref() == Some("jailed");
        let see = crate::lawpass::See {
            stars: unsafe { stars(hook) },
            violent: yes(id::IS_PED_SHOOTING) || yes(IS_PED_IN_MELEE_COMBAT),
            held,
            zone: crate::lawpass::zone_at(unsafe { coords(hook, ped) }),
        };
        let what = self.law_watch.step(&see, now);
        let why = what.shield.clone().or_else(|| see.zone.as_ref().map(|z| z.why.clone())).unwrap_or_default();
        unsafe { self.shield(hook, ped, what.shield, now) };
        self.law_clears = what.clear;
        if what.clear && self.next_clear.is_none_or(|t| now >= t) {
            self.next_clear = Some(now + STARS_EVERY);
            unsafe { call(hook, id::CLEAR_PLAYER_WANTED_LEVEL, &[a, b]) };
            if unsafe { stars(hook) } > 0 {
                // Read by the player's index (`stars`): cleared by it too.
                let index = unsafe { cell(hook, id::GET_PLAYER_INDEX, &[]) } as u32;
                unsafe { call(hook, id::CLEAR_PLAYER_WANTED_LEVEL, &[u64::from(index)]) };
            }
            log_line(hook, &format!("rp: law pass ({why}): the game's stars {} -> {}", see.stars, unsafe { stars(hook) }));
        }
        // The server's own: a kill of an officer, an escape (`crate::lawpass::want`).
        if self.next_want.is_none_or(|t| now >= t) {
            self.next_want = Some(now + STARS_EVERY);
            if let Some(n) = crate::lawpass::want_step(see.stars, self.law_shield.is_some(), now) {
                if n > 0 {
                    unsafe { call(hook, id::VI_RAISE_PLAYER_WANTED_LEVEL, &[a, b, n as u64]) };
                } else {
                    unsafe { call(hook, id::CLEAR_PLAYER_WANTED_LEVEL, &[a, b]) };
                }
                log_line(hook, &format!("rp: the server's stars: {} -> {} (asked {n})", see.stars, unsafe { stars(hook) }));
            }
        }
    }

    /// The wanted level off (`why`), or the game's own again.
    unsafe fn shield(&mut self, hook: &Hook, ped: Entity, why: Option<String>, now: Instant) {
        let [a, b] = ped.cells();
        let on = why.is_some();
        if why != self.law_shield {
            if on && self.law_shield.is_none() {
                self.law_most = unsafe { cell(hook, GET_MAX_WANTED_LEVEL, &[]) } as u32 as i32;
            }
            log_line(hook, &format!("rp: law pass: the game's wanted level {}", why.as_deref().map_or("on".into(), |w| format!("off ({w})"))));
            self.next_shield = None;
        } else if !on {
            return;
        } else {
            // Looked at every pass and set again at once: a star comes in less than [`LAW_EVERY`].
            let cap = unsafe { cell(hook, GET_MAX_WANTED_LEVEL, &[]) } as u32 as i32;
            match undone(cap, ped == self.shield_on) {
                Some(what) => {
                    if (1..=5).contains(&cap) {
                        self.law_most = cap;
                    }
                    if self.shield_logged.is_none_or(|t| now >= t) {
                        self.shield_logged = Some(now + SHIELD_LOGGED);
                        log_line(hook, &format!("rp: law pass: {what} (the most stars {cap}): off again at once"));
                    }
                }
                None if self.next_shield.is_some_and(|t| now < t) => return,
                None => {}
            }
        }
        self.law_shield = why;
        self.shield_on = ped;
        self.next_shield = Some(now + LAW_EVERY);
        // Never below five: a cap of nought left by a game that ended while shielded.
        let most = if on { 0 } else if (1..=5).contains(&self.law_most) { self.law_most as u64 } else { 5 };
        unsafe {
            call(hook, SET_MAX_WANTED_LEVEL, &[most]);
            call(hook, SET_DISABLE_PLAYER_WANTED_LEVEL, &[a, b, u64::from(on)]);
            call(hook, SET_POLICE_IGNORE_PLAYER, &[a, b, u64::from(on)]);
            call(hook, SET_EVERYONE_IGNORE_PLAYER, &[a, b, u64::from(on)]);
        }
    }

    pub(super) unsafe fn tick(&mut self, hook: &Hook, cfg: &Config, perks: &mut perks_act::PerksAct, ped: Entity, now: Instant) {
        if !ped.valid() {
            return;
        }
        if !crate::rp::is_rp() {
            // Off an RP server (or it went away): nothing held.
            if self.lying.is_some() {
                unsafe { self.stand(hook, ped, None) };
            }
            self.hospital = None;
            if std::mem::take(&mut self.words_ours) {
                match game_words_back() {
                    Ok(()) => log_line(hook, "rp: the game's own words are the game's again"),
                    Err(e) => log_line(hook, &format!("rp: the game's own words not given back: {e}")),
                }
            }
            unsafe { self.unmark(hook) };
            unsafe { self.unarea(hook) };
            self.rp_since = None;
            // The game's arrest back as the game has it.
            if self.law_off {
                let [a, b] = ped.cells();
                unsafe { call(hook, SET_CAN_LAW_ARREST_PED, &[a, b, 1]) };
                self.law_off = false;
                self.next_law = None;
                log_line(hook, "rp: the game's arrest is the game's again");
            }
            self.stars_told = None;
            unsafe { self.shield(hook, ped, None, now) };
            self.law_watch = Default::default();
            if self.cuffed {
                unsafe { self.cuffs(hook, ped) };
            }
            return;
        }
        // The game's lines first: another player's sums are never shown, marks or no marks yet.
        if !GAME_WORDS.is_empty() && !self.words_ours {
            self.words_ours = true;
            if let Err(e) = write_labels(&rp_labels(&[], GAME_WORDS)) {
                log_line(hook, &format!("rp: the game's lines not changed: {e}"));
            }
        }
        unsafe {
            self.mark(hook, cfg, now);
            self.sink(hook, ped, now);
        }
        unsafe { self.cuffs(hook, ped) };
        unsafe { self.law(hook, ped, now) };
        unsafe { self.no_busted(hook, ped, now) };
        // The game's death: a knockout instead.
        if unsafe { dead_or_dying(hook, ped) } && self.raised_at.is_none_or(|at| now >= at + RAISE_EVERY) && crate::rp::fell(now) {
            self.raised_at = Some(now);
            let [a, b] = ped.cells();
            unsafe { call(hook, RESURRECT_PED, &[a, b]) };
            self.lying = None;
            log_line(hook, &format!("rp: knocked out (raised in place: dead {})", unsafe { dead_or_dying(hook, ped) }));
        }
        // A hospital's care (server-core's `heal {}`): the health whole again.
        if crate::rp::take_heal() {
            unsafe { heal(hook, ped, 1.0) };
            log_line(hook, "rp: healed at a hospital");
        }
        if crate::rp::take_raise() {
            unsafe { self.stand(hook, ped, Some(REVIVED_SHARE)) };
            log_line(hook, "rp: revived");
        }
        if let Some(p) = crate::rp::take_hospital() {
            self.hospital = Some(p);
        }
        if let Some(p) = self.hospital {
            if self.lying.is_some() {
                unsafe { self.stand(hook, ped, Some(1.0)) };
            }
            self.stood = None;
            if unsafe { perks.restore_place(hook, ped, p, false, None, now) } {
                self.hospital = None;
                unsafe { heal(hook, ped, 1.0) };
                log_line(hook, "rp: taken to a hospital");
            }
            return;
        }
        if crate::rp::is_down() {
            // Where it lies it stays, whatever became of laying it down (`crate::downed::Spot`).
            if self.lying.is_some() {
                let at = unsafe { coords(hook, ped) };
                let rests = self.settle.as_mut().is_none_or(|s| s.rests(at, now));
                let (by, seat) = crate::rp::convoy();
                let moved = by.is_some() || seat.is_some() || perks.busy() || unsafe { vehicle_in(hook, ped) }.is_some();
                if let Some(p) = self.spot.back(at, rests, self.lay.is_some_and(|l| l.done()), moved, now) {
                    unsafe { place_walking(hook, ped, p) };
                    if self.spot_said.is_none_or(|t| now >= t) {
                        self.spot_said = Some(now + Duration::from_secs(10));
                        let off = distance(at, p);
                        log_line(hook, &format!("rp: this player's body had gone {off:.1} m: back at {:.1} {:.1} {:.1}", p[0], p[1], p[2]));
                    }
                }
            }
            match self.lying {
                None => {
                    let [a, b] = ped.cells();
                    unsafe {
                        get_up(hook, ped);
                        call(hook, id::SET_ENTITY_INVINCIBLE, &[a, b, 1]);
                        self.lay = Some(lie_down(hook, ped, now));
                    }
                    // LinkoArts: frozen once at rest, not in the air (`crate::downed`).
                    self.settle = Some(crate::downed::Settle::new(unsafe { coords(hook, ped) }, now));
                    self.spot = Default::default();
                    self.stood = None;
                    self.lying = Some(now + LIE_EVERY);
                }
                Some(_) if self.settle.is_some() && !crate::rp::seated() => {
                    let at = unsafe { coords(hook, ped) };
                    let lay = self.lay.get_or_insert_with(|| crate::downed::Lay::new(0, now));
                    if unsafe { see_lying(hook, ped, lay, "this player", now) } {
                        self.settle = Some(crate::downed::Settle::new(at, now));
                    }
                    // (Frozen on its feet it would stay on them.)
                    if self.settle.as_mut().is_some_and(|s| s.rests(at, now)) && lay.done() {
                        self.settle = None;
                        if lay.may_freeze() {
                            unsafe { freeze(hook, ped, true) };
                        }
                        self.lying = Some(now + LIE_EVERY);
                        log_line(hook, &format!("rp: lying at {:.1} {:.1} {:.1}", at[0], at[1], at[2]));
                    }
                }
                Some(at) if now >= at => {
                    let [a, b] = ped.cells();
                    // LinkoArts: in a medic's car (`crate::rpems`, `seat {ems}`): seated, not laid down again.
                    if crate::rp::seated() {
                        unsafe { call(hook, id::FREEZE_ENTITY_POSITION, &[a, b, 0]) };
                    } else {
                        let lay = self.lay.get_or_insert_with(|| crate::downed::Lay::new(0, now));
                        if unsafe { see_lying(hook, ped, lay, "this player", now) } {
                            self.settle = Some(crate::downed::Settle::new(unsafe { coords(hook, ped) }, now));
                        }
                    }
                    self.lying = Some(now + LIE_EVERY);
                }
                Some(_) => {}
            }
            return;
        }
        if self.lying.is_some() {
            unsafe { self.stand(hook, ped, None) };
        }
        // LinkoArts: up where they lay (`crate::downed`).
        if let Some(stood) = self.stood {
            if let Some(p) = stood.back(unsafe { coords(hook, ped) }, now) {
                unsafe { place(hook, ped, p) };
                log_line(hook, "rp: getting up had moved this player: back where they lay");
            }
            if stood.over(now) {
                self.stood = None;
            }
        }
        unsafe { self.jail(hook, perks, ped, now) };
    }

    /// Up again; `heal`: with that share of the full health.
    unsafe fn stand(&mut self, hook: &Hook, ped: Entity, heal_to: Option<f32>) {
        let [a, b] = ped.cells();
        self.settle = None;
        self.lay = None;
        if self.lying.is_some() && unsafe { vehicle_in(hook, ped) }.is_none() {
            self.stood = Some(crate::downed::Stood::new(unsafe { coords(hook, ped) }, Instant::now()));
        }
        unsafe {
            call(hook, id::FREEZE_ENTITY_POSITION, &[a, b, 0]);
            call(hook, id::SET_ENTITY_INVINCIBLE, &[a, b, 0]);
            get_up(hook, ped);
        }
        if let Some(share) = heal_to {
            unsafe { heal(hook, ped, share) };
        }
        self.lying = None;
    }

    /// The admin jail: in at once, held in its circle and on its ground, let out at its exit.
    unsafe fn jail(&mut self, hook: &Hook, perks: &mut perks_act::PerksAct, ped: Entity, now: Instant) {
        let jail = crate::rp::jail_now(now);
        // Every frame while jailed: no jump, climb or getting into a car.
        if jail.as_ref().is_some_and(|j| !j.walk) {
            unsafe { self.hold(hook, ped) };
        }
        // The police's prisoner walks: the walls keep them, the server moves them (`police/prisoner.rs`).
        if let Some(j) = jail.as_ref().filter(|j| j.walk) {
            if !std::mem::replace(&mut self.walks, true) {
                let [a, b] = ped.cells();
                unsafe { call(hook, id::SET_CURRENT_PED_WEAPON, &[a, b, UNARMED, 1, 0, 0, 0, 0]) };
                log_line(hook, &format!("rp: a prisoner of the police's ({:.0} m round)", j.r));
            }
            self.jailed = None;
            return;
        }
        self.walks = false;
        // Let out: to the pack's exit point (none: where they are, inside).
        if jail.is_none() {
            if let Some(was) = self.jailed.take() {
                self.jail_floor = None;
                match was.exit {
                    Some(exit) => {
                        let _ = unsafe { perks.restore_place(hook, ped, exit, false, None, now) };
                        log_line(hook, "rp: out of the jail, at its exit");
                    }
                    // No exit point: the server's spawn, never left in the yard.
                    None => match crate::progress::spawn() {
                        Some(spawn) => {
                            let p = [spawn.center[0], spawn.center[1], spawn.z.unwrap_or(0.0)];
                            let _ = unsafe { perks.restore_place(hook, ped, p, false, None, now) };
                            log_line(hook, "rp: out of the jail, at the spawn (no exit point)");
                        }
                        None => log_line(hook, "rp: out of the jail (no exit point, no spawn)"),
                    },
                }
            }
            return;
        }
        let Some(jail) = jail else { return };
        // A new jail (or another place): in at once, hands empty.
        if self.jailed.as_ref().is_none_or(|j| j.p != jail.p) {
            let [a, b] = ped.cells();
            unsafe { call(hook, id::SET_CURRENT_PED_WEAPON, &[a, b, UNARMED, 1, 0, 0, 0, 0]) };
            self.jail_floor = None;
            self.jail_moved = unsafe { perks.restore_place(hook, ped, jail.p, false, None, now) };
            log_line(hook, &format!("rp: into the jail ({:.0} m round)", jail.r));
            self.jailed = Some(jail);
            self.next_jail = Some(now + Duration::from_secs(3));
            return;
        }
        if self.next_jail.is_some_and(|at| now < at) {
            return;
        }
        self.next_jail = Some(now + JAIL_EVERY);
        if !self.jail_moved {
            // Something else was moving the player: in now.
            self.jail_moved = unsafe { perks.restore_place(hook, ped, jail.p, false, None, now) };
            return;
        }
        if perks.busy() {
            return;
        }
        let at = unsafe { coords(hook, ped) };
        // The jail's ground: where the player first stood in it.
        let floor = *self.jail_floor.get_or_insert(at[2]);
        let d = ((at[0] - jail.p[0]).powi(2) + (at[1] - jail.p[1]).powi(2)).sqrt();
        let off = (at[2] - floor).abs() > JAIL_HEIGHT;
        if (d > jail.r || off) && unsafe { perks.restore_place(hook, ped, jail.p, false, None, now) } {
            self.jail_floor = None;
            log_line(hook, &format!("rp: back into the jail ({d:.0} m from its middle, {:.1} m off its ground)", at[2] - floor));
        }
    }

    /// Jailed, this frame: the controls off, and a jump, a climb, a vault or a seat cut short.
    unsafe fn hold(&mut self, hook: &Hook, ped: Entity) {
        if self.controls.is_empty() {
            self.controls = JAIL_CONTROLS.iter().map(|n| u64::from(crate::model::joaat(n))).collect();
        }
        for &c in &self.controls {
            unsafe { call(hook, DISABLE_CONTROL_ACTION, &[0, c, 1]) };
        }
        let [a, b] = ped.cells();
        let doing = |n: u64| (unsafe { cell(hook, n, &[a, b]) } & 0xFF) != 0;
        if doing(IS_PED_JUMPING) || doing(IS_PED_CLIMBING) || doing(IS_PED_VAULTING) || unsafe { vehicle_in(hook, ped) }.is_some() {
            unsafe { get_up(hook, ped) };
        }
    }
}

unsafe fn heal(hook: &Hook, ped: Entity, share: f32) {
    let [a, b] = ped.cells();
    let max = unsafe { cell(hook, GET_PED_MAX_HEALTH, &[a, b]) } as u32 as i32;
    let max = if max > 0 { max } else { 200 };
    unsafe { set_health(hook, ped, ((max as f32) * share).round() as i32) };
    crate::rpems::health_given();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_near_marks_lie_deep_while_the_map_is_closed() {
        assert!(sinks(5.0, false, false));
        assert!(!sinks(5.0, true, true), "on the map each mark is in its place");
        // Not to and fro at the edge.
        assert!(!sinks(130.0, false, false) && sinks(130.0, true, false) && !sinks(160.0, true, false));
    }

    /// 21.12, 0.49.7: `_BLIP_SET_TEXT` faulted on every mark and the world never loaded. No mark
    /// may call it (nor any guessed naming native) again.
    #[test]
    fn no_mark_calls_the_naming_native_that_faulted() {
        let src = include_str!("rp_act.rs");
        let code = src.lines().filter(|l| !l.trim_start().starts_with("//")).collect::<String>().to_uppercase();
        let named = ["BLIP_SET", "_TEXT"].concat();
        for faulted in [["F43F", "_5177"].concat(), ["F43F", "5177"].concat(), format!("{named}:"), format!("{named},")] {
            assert!(!code.contains(&faulted), "the faulting naming native is called again ({faulted})");
        }
    }

    /// 21.12: the autosave failed with c071218's marks: no place takes a style the game's own
    /// systems watch (the heat's, a companion's, a safehouse other than a home or a trailer).
    #[test]
    fn no_place_takes_a_style_of_the_games_own_systems() {
        let kinds = [
            "courier", "trucker", "supply", "bus", "garbage", "builder", "electrician", "fisher", "lumberjack", "farmer", "pilot",
            "collector", "mechanic", "event", "hospital", "hotel", "atm", "dealer", "license", "exam", "business", "fire_station",
            "marina", "police_parking", "police_dock", "ranger_station", "park", "lawyer", "court", "apply", "job", "taxi", "police",
            "jail", "ems", "fire", "ranger", "rent", "property", "garage", "bank", "shop", "place", "crime", "guide", "pawn",
        ];
        for k in kinds {
            let style = mark_style(k).0;
            assert!(!["blip_style_heat_vehicle", "blip_style_companion", "blip_style_safehouse"].contains(&style), "{k}: {style}");
        }
        assert!(place_blips_on(), "on unless the switch says 0");
    }

    /// 22.12, the owner: every place on the map by its own name and a fitting icon, no «Цель». The
    /// server's whole list: a kind without an icon (its style's default) or two kinds looking the
    /// same fail here.
    #[test]
    fn every_place_of_the_server_has_an_icon_that_is_no_default() {
        let mut looks = HashMap::<(&str, &str), &str>::new();
        // Kinds that are one thing to the player may look the same.
        let same = |a: &str, b: &str| [["courier", "supply"], ["bar", "club"], ["news", "studio"]].iter().any(|s| s.contains(&a) && s.contains(&b));
        let mut kind_is = |kind: &'static str| {
            let (style, icon) = mark_style(kind);
            assert_ne!(style, "blip_style_waypoint", "{kind}: the fallback");
            let icon = icon.unwrap_or_else(|| panic!("{kind}: its style's default icon"));
            let first = *looks.entry((style, icon)).or_insert(kind);
            assert!(first == kind || same(first, kind), "{kind} looks as {first}");
            assert_ne!(crate::places::title_of(kind), "Место", "{kind}");
        };
        for k in crate::places::tests::SERVER_KINDS {
            kind_is(crate::places::mark_kind(k));
        }
        let mut table = String::from("id\tвид\tназвание\tстиль\tзначок\n");
        for p in crate::places::tests::server_list() {
            if p.kind == "fleet" {
                continue;
            }
            let kind = crate::places::business_kind(&p.kind, &p.btype).unwrap_or_else(|| crate::places::mark_kind(&p.kind));
            assert!(p.kind != "business" || kind != "business", "{}: a business of an unknown type {}", p.id, p.btype);
            kind_is(kind);
            let (style, icon) = mark_style(kind);
            table += &format!("{}\t{kind}\t{}\t{style}\t{}\n", p.id, mark_name(&(kind, p.at, p.name.clone())), icon.unwrap());
        }
        // The list itself, when asked for.
        if let Ok(to) = std::env::var("LINKOARTS_PLACES_TABLE") {
            std::fs::write(to, table).unwrap();
        }
        // 23.12: some fifteen clung to the minimap's edge in pink, the police's stars and the lifebuoys
        // among them. Of the game's styles only these two are not seen from any distance (blip_data.zmt's
        // field 0x9D96955B is true for the others). One's own home and an event may be.
        for k in crate::places::tests::SERVER_KINDS.into_iter().filter(|k| !["home", "event"].contains(k)) {
            let style = mark_style(crate::places::mark_kind(k)).0;
            assert!(["blip_style_activity", "blip_style_store"].contains(&style), "{k}: {style}");
        }
        // One's own: the same icon, the objective's colour.
        assert_eq!(mark_style("my_courier"), ("blip_style_objective", mark_style("courier").1));
        assert_eq!(mark_name(&("my_police", [0.0; 2], String::new())), "Полиция");
    }

    /// The names file the build reads: `HHHHHHHH=words`, a line a distinct name, our own hashes.
    #[test]
    fn mark_names_go_to_the_build_as_hash_and_words() {
        let text = labels_text(["Больница", "Отель", "Больница", "", " Курьерская служба\n"]);
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 3, "{text}");
        for l in &lines {
            let (h, w) = l.split_once('=').unwrap();
            assert_eq!(h.len(), 8);
            assert_eq!(u32::from_str_radix(h, 16).unwrap(), label_hash(w));
        }
        assert!(text.contains("=Курьерская служба\n"));
        // The taxi's waiting passenger is named the same way (its hash as taxi_act asks for).
        let with = labels_text(["Больница"].into_iter().chain(EXTRA_LABELS.iter().copied()));
        assert!(with.contains(&format!("{:08X}=Пассажир\n", label_hash("Пассажир"))), "{with}");
        assert_ne!(label_hash("Больница"), crate::model::joaat("Больница"), "never a game label's own hash");
        // The game's own lines: changed on an RP server only, a space hides one.
        let names = vec!["Больница".to_string()];
        let on = rp_labels(&names, &[(0x0000_00AB, "Персонаж"), (0x1234_5678, " ")]);
        assert!(on.contains("000000AB=Персонаж\n") && on.contains("12345678= \n") && on.contains("=Больница\n"), "{on}");
        assert!(!labels_text(EXTRA_LABELS).contains("Персонаж"));
        assert!(!labels_on(), "names on the map only when the build says its hook is in");
    }

    /// A page of the grid is centred on the player: 20 columns by 12 rows, first top-left, last
    /// bottom-right, nobody under the player.
    #[test]
    fn the_icon_grid_page_is_centred_on_the_player() {
        let o = [100.0, 200.0];
        let first = grid_at(o, 20, 12, 0, 0);
        let last = grid_at(o, 20, 12, 11, 19);
        assert_eq!([first[0], first[1]], [100.0 - 9.5 * GRID_STEP, 200.0 + 5.5 * GRID_STEP]);
        assert_eq!([last[0], last[1]], [100.0 + 9.5 * GRID_STEP, 200.0 - 5.5 * GRID_STEP]);
        assert_eq!(first[0] + last[0], 2.0 * o[0]);
    }

    /// The research grid's list: names hashed, hashes taken as they are, comments and blanks left out.
    #[test]
    fn the_icon_grid_reads_names_and_hashes() {
        let got = grid_parse("# hospital?\nblip_pill\n\n0x9A7FB0BF  # debug pink\n  blip_house \n");
        assert_eq!(got.len(), 3);
        assert_eq!(got[0], ("blip_pill".to_string(), crate::model::joaat("blip_pill")));
        assert_eq!(got[1], ("9a7fb0bf".to_string(), 0x9A7F_B0BF));
        assert_eq!(got[2].0, "blip_house");
    }

    /// The owner, 20.12: every place on the map by its own icon and its own Russian name, never the
    /// style's «Цель» or the waypoint's fallback.
    #[test]
    fn every_place_kind_has_a_look_and_a_russian_name_of_its_own() {
        let kinds = [
            "courier", "trucker", "supply", "bus", "garbage", "builder", "electrician", "fisher", "lumberjack", "farmer", "pilot",
            "collector", "mechanic", "event", "hospital", "ems", "hotel", "home", "atm", "bank", "dealer", "garage", "license",
            "exam", "business", "shop", "fire_station", "marina", "police", "police_parking", "police_dock", "jail", "ranger_station",
            "park", "lawyer", "court", "apply", "taxi", "guide", "shack", "trailer", "pawn", "gang", "market", "heist",
            "barber", "bar", "club", "gym", "food", "fuel", "clothes", "station", "studio", "news", "store", "gunshop",
        ];
        // A business by its type (the server's `btype`).
        assert_eq!(crate::places::business_kind("business", "fuel"), Some("fuel"));
        assert_eq!(crate::places::business_kind("business", "bar"), Some("bar"));
        assert_eq!(crate::places::business_kind("business", "workshop"), Some("mechanic"));
        assert_eq!(crate::places::business_kind("business", "unknown"), None);
        assert_eq!(crate::places::business_kind("shop", "fuel"), None);
        assert_eq!(mark_style("fuel").1, Some(ICON_FUEL));
        for kind in kinds {
            let mark = crate::places::mark_kind(kind);
            assert_ne!(mark_style(mark).0, "blip_style_waypoint", "{kind} has no look of its own");
            let name = mark_name(&(mark, [0.0, 0.0], String::new()));
            assert!(name != "Место" && name.chars().any(|c| ('а'..='я').contains(&c.to_lowercase().next().unwrap())), "{kind}: {name}");
        }
        // The jobs apart by their work; the place's own name first.
        assert_eq!(mark_style(crate::places::mark_kind("fisher")).1, Some(ICON_HOOK));
        // The owner's sheet (21.12): a hospital by a capsule, a hotel by a building, an ATM by a cash
        // machine, a shop by a T-shirt; an unnamed icon by its hash.
        assert_eq!(mark_style("hospital").1, Some(ICON_PILL));
        assert_eq!(mark_style("atm").1, Some(ICON_ATM));
        assert_eq!(icon_hash(ICON_PILL), 0x1282_BBB9);
        assert_eq!(icon_hash("blip_house"), 0x9386_A142, "blip_data.zmt's own blip_house");
        assert_eq!(mark_style(crate::places::mark_kind("pilot")).1, Some("blip_plane"));
        assert_eq!(mark_style(crate::places::mark_kind("courier")).1, Some("blip_van"));
        assert_eq!(mark_name(&("hospital", [0.0, 0.0], " Больница Порт-Гелленс ".into())), "Больница Порт-Гелленс");
    }

    #[test]
    fn the_wanted_level_kept_off_is_set_again_when_the_game_or_a_new_body_undid_it() {
        assert_eq!(undone(0, true), None);
        assert!(undone(5, true).is_some() && undone(0, false).is_some());
    }

    #[test]
    fn a_call_whose_caller_walks_is_the_same_mark_and_a_cash_machine_is_not() {
        let mark = |kind: &'static str, x: f32, name: &str| (kind, [x, 0.0], name.to_string());
        let old = [(mark("atm", 1.0, "Банкомат"), 3), (mark("call", 1.0, "Вызов: Анна"), 0), (mark("call", 2.0, "Вызов: Пётр"), 7)];
        assert_eq!(moved_from(&old, &mark("call", 9.0, "Вызов: Пётр")), Some(2));
        assert_eq!(moved_from(&old, &mark("call", 9.0, "Вызов: Анна")), None, "never on the map");
        assert_eq!(moved_from(&old, &mark("call", 9.0, "Вызов: Ольга")), None);
        assert_eq!(moved_from(&old, &mark("atm", 9.0, "Банкомат")), None);
    }
}
