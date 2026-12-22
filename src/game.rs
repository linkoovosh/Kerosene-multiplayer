//! The game half: ViceHook's exports, the script fiber, the local ped and the
//! puppets of the other players.
//!
//! Nothing here allocates a hook of its own: ViceHook already runs script
//! fibers, spawns peds and draws an overlay, so the mod calls its exports and
//! stays a guest. Everything the fiber reads goes to [`crate::share`]; the net
//! thread never calls a native.

use std::collections::HashMap;
use std::ffi::{CString, c_void};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use crate::config::Config;
use crate::glide::{CarAt, Drawn, Drive, Move, Playback, shortest_angle};
use crate::entities;
use crate::legs::{self, Pace, Pacer};
use crate::live::Live;
use crate::model;
use crate::net;
use crate::proto::{Gun, Ride, Shot, World};
use crate::share::{Local, Peer, Shared, Status};

// LinkoArts: cars, stars, police and grenades the same on every screen.
mod world_sync;
mod perks_act;
mod pockets_act;
mod progress_act;
mod wallet;
mod story_debug;
mod story_off;
mod rp_act;
mod garage_act;
mod nitro_act;
mod police_act;
mod cuffs_act;
mod colleagues_act;
mod crime_act;
mod jobcar_act;
mod taxi_act;
mod badge_act;
mod pad;
mod places_act;
mod ranks_act;
mod tags_act;
mod convoy_act;
mod fire_act;
mod ems_act;
mod look_act;
mod hook_keys;
mod biz_act;
mod npc_act;
// LinkoArts: the car's radio as it was across a character swap (`crate::radio`).
mod radio_act;
mod enter_act;
mod halls_act;
mod veil_act;
mod street_act;
mod voice_act;
// LinkoArts: the RP places measured in the game (a research build only: `--features audit`).
#[cfg(feature = "audit")]
mod audit_act;
mod traffic_act;
mod emote_act;

// ---- Win32 -----------------------------------------------------------------

type Module = *mut c_void;

/// `MEMORY_BASIC_INFORMATION`, for the reads the create path makes into the
/// game's own structures. Only `state` and `protect` are read here; the rest is
/// what `VirtualQuery` fills.
#[repr(C)]
#[allow(dead_code)]
struct MemoryBasicInformation {
    base: *mut c_void,
    allocation_base: *mut c_void,
    allocation_protect: u32,
    partition_id: u16,
    region_size: usize,
    state: u32,
    protect: u32,
    kind: u32,
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetModuleHandleW(name: *const u16) -> Module;
    fn GetProcAddress(module: Module, name: *const u8) -> *mut c_void;
    fn GetModuleFileNameW(module: Module, out: *mut u16, size: u32) -> u32;
    fn VirtualQuery(address: *const c_void, out: *mut MemoryBasicInformation, size: usize) -> usize;
    fn GetLocalTime(out: *mut LocalTime);
    fn K32QueryWorkingSetEx(process: *mut c_void, out: *mut c_void, size: u32) -> i32;
}

/// `PSAPI_WORKING_SET_EX_INFORMATION`: a page asked about, and what `QueryWorkingSetEx` says of it.
#[repr(C)]
#[derive(Clone, Copy)]
struct PageAsked {
    page: u64,
    attributes: u64,
}

/// `SYSTEMTIME`, for the clock the legs test's own log is stamped with.
#[repr(C)]
#[derive(Default)]
#[allow(dead_code)]
struct LocalTime {
    year: u16,
    month: u16,
    day_of_week: u16,
    day: u16,
    hour: u16,
    minute: u16,
    second: u16,
    millis: u16,
}

/// LinkoArts: under the system's own name, so that whatever asks for a key here, a new part too, asks
/// `crate::keys`: only with the game's window in front, or by a test order.
#[allow(non_snake_case)]
unsafe fn GetAsyncKeyState(key: i32) -> i16 {
    crate::keys::state(key)
}

// ---- ViceHook's exports ----------------------------------------------------

type ScriptMain = unsafe extern "system" fn();
type FnScriptRegister = unsafe extern "system" fn(Module, ScriptMain);
type FnScriptUnregister = unsafe extern "system" fn(Module);
type FnScriptWait = unsafe extern "system" fn(u32);
type FnNativeInit = unsafe extern "system" fn(u64);
type FnNativePush = unsafe extern "system" fn(u64);
type FnNativeCall = unsafe extern "system" fn() -> *mut u64;
type FnDrawText = unsafe extern "system" fn(*const u8, f32, f32, f32, u32, i32);
type FnDrawRect = unsafe extern "system" fn(f32, f32, f32, f32, u32);
type FnCreateTexture = unsafe extern "system" fn(*const u8) -> i32;
type FnDrawImage = unsafe extern "system" fn(i32, f32, f32, f32, f32, f32);
type FnNotify = unsafe extern "system" fn(*const u8);
type FnLog = unsafe extern "system" fn(*const u8);
type FnSpawnPed = unsafe extern "system" fn(u64, Vec3, f32, *mut Entity) -> i32;
type FnKeyboard = unsafe extern "system" fn(u32, u16, u8, i32, i32, i32, i32);
type FnKeyboardRegister = unsafe extern "system" fn(FnKeyboard);

struct Hook {
    script_register: FnScriptRegister,
    script_unregister: Option<FnScriptUnregister>,
    script_wait: FnScriptWait,
    native_init: FnNativeInit,
    native_push: FnNativePush,
    native_call: FnNativeCall,
    spawn_ped: FnSpawnPed,
    draw_text: FnDrawText,
    draw_rect: Option<FnDrawRect>,
    create_texture: Option<FnCreateTexture>,
    draw_image: Option<FnDrawImage>,
    notify: Option<FnNotify>,
    log: Option<FnLog>,
    keyboard_register: Option<FnKeyboardRegister>,
}

impl Hook {
    /// Finds ViceHook in this process and takes the exports we need. `None`
    /// when the DLL is not loaded or is older than the SDK.
    unsafe fn resolve() -> Option<Hook> {
        let name: Vec<u16> = "ViceHook.dll".encode_utf16().chain(Some(0)).collect();
        let module = unsafe { GetModuleHandleW(name.as_ptr()) };
        if module.is_null() {
            return None;
        }
        unsafe fn symbol<T>(module: Module, name: &str) -> Option<T> {
            let name = CString::new(name).ok()?;
            let found = unsafe { GetProcAddress(module, name.as_ptr() as *const u8) };
            if found.is_null() {
                None
            } else {
                Some(unsafe { std::mem::transmute_copy(&found) })
            }
        }
        Some(Hook {
            script_register: unsafe { symbol(module, "scriptRegister") }?,
            script_unregister: unsafe { symbol(module, "scriptUnregister") },
            script_wait: unsafe { symbol(module, "scriptWait") }?,
            native_init: unsafe { symbol(module, "nativeInit") }?,
            native_push: unsafe { symbol(module, "nativePush64") }?,
            native_call: unsafe { symbol(module, "nativeCall") }?,
            spawn_ped: unsafe { symbol(module, "spawnPed") }?,
            draw_text: unsafe { symbol(module, "drawText") }?,
            draw_rect: unsafe { symbol(module, "drawRect") },
            create_texture: unsafe { symbol(module, "createTexture") },
            draw_image: unsafe { symbol(module, "drawImage") },
            notify: unsafe { symbol(module, "showNotification") },
            log: unsafe { symbol(module, "logLine") },
            keyboard_register: unsafe { symbol(module, "keyboardHandlerRegister") },
        })
    }
}

// ---- Value types and natives ----------------------------------------------

#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct Vec3 {
    x: f32,
    y: f32,
    z: f32,
    w: f32,
}

impl Vec3 {
    fn at(p: [f32; 3]) -> Vec3 {
        Vec3 { x: p[0], y: p[1], z: p[2], w: 0.0 }
    }
}

/// A script entity reference: two cells, all zero when there is none.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Entity {
    a: u64,
    b: u64,
}

impl Entity {
    fn valid(&self) -> bool {
        self.a != 0 || self.b != 0
    }

    fn cells(&self) -> [u64; 2] {
        [self.a, self.b]
    }
}

mod id {
    pub const PLAYER_PED_ID: u64 = 0x6471_F11F_F69D_8A77;
    pub const GET_ENTITY_COORDS: u64 = 0x6C66_0BB2_5792_A0F9;
    pub const GET_ENTITY_HEADING: u64 = 0x91D0_AAF8_3DCF_226A;
    pub const GET_ENTITY_HEALTH: u64 = 0x158C_3F08_7DC9_7878;
    pub const IS_PED_DEAD_OR_DYING: u64 = 0x7736_AFC7_CCE8_2124;
    /// Places the entity's own origin, not its centre: `SET_ENTITY_COORDS`
    /// lifts a ped by its size, which is what made the puppets hover.
    pub const SET_ENTITY_COORDS_NO_OFFSET: u64 = 0x53E2_5C7A_DC65_CCAE;
    pub const SET_ENTITY_VELOCITY: u64 = 0x9169_2E90_E366_4484;
    /// How fast the engine itself has the entity moving: the number its gait is
    /// blended from.
    pub const SET_ENTITY_HEADING: u64 = 0xBA3B_9AE4_30D4_63F9;
    pub const DOES_ENTITY_EXIST: u64 = 0xD1F0_E988_2BD4_2914;
    pub const SET_ENTITY_VISIBLE: u64 = 0x37B2_7ED0_E86B_4B03;
    pub const SET_ENTITY_INVINCIBLE: u64 = 0x3BD9_0347_5A3C_78C9;
    pub const DELETE_ENTITY: u64 = 0x42E6_5B68_B32C_7387;
    pub const DELETE_PED: u64 = 0x066C_9A3A_33F1_0EBF;
    pub const DELETE_VEHICLE: u64 = 0x73B5_8F07_1DF5_6F62;
    pub const IS_ENTITY_A_PED: u64 = 0xD225_B15A_307E_896E;
    pub const IS_ENTITY_A_VEHICLE: u64 = 0xA033_13B3_3C26_950B;
    pub const IS_PED_A_PLAYER: u64 = 0x7393_4974_EDAC_B3CB;
    pub const GET_ENTITY_MODEL: u64 = 0x6DEF_2C9A_2589_560C;
    /// The game's own list of what is around a ped: they write a pointer to
    /// their managed array into the buffer, not the list itself.
    pub const GET_PED_NEARBY_PEDS: u64 = 0x8173_B594_DC07_0A03;
    pub const GET_PED_NEARBY_VEHICLES: u64 = 0x05DE_F27D_3007_9634;
    /// The nearest ped or vehicle around a point: the fallback when the game's
    /// own list cannot be read.
    pub const GET_CLOSEST_PED: u64 = 0x5880_7E9B_3CC5_4789;
    pub const GET_CLOSEST_VEHICLE: u64 = 0xC9BA_E7E4_AD0B_A2FC;
    // Per-frame density multipliers: stop calling them and the city comes back.
    pub const SET_PED_DENSITY_MULTIPLIER_THIS_FRAME: u64 = 0x20E1_0293_D13A_DD21;
    pub const SET_SCENARIO_PED_DENSITY_MULTIPLIER_THIS_FRAME: u64 = 0x5E3F_C767_85AA_9EBC;
    pub const SET_VEHICLE_DENSITY_MULTIPLIER_THIS_FRAME: u64 = 0x03D8_4ECC_9F9C_8B14;
    pub const SET_RANDOM_VEHICLE_DENSITY_MULTIPLIER_THIS_FRAME: u64 = 0x6F1E_15F3_E06E_2BBB;
    pub const SET_ENTITY_AS_MISSION_ENTITY: u64 = 0xF7D1_A791_23E6_3D77;
    // Making a puppet *do* something: the engine only animates what it moves
    // itself, so a replicated ped is tasked to walk and a car is driven.
    pub const TASK_GO_STRAIGHT_TO_COORD: u64 = 0xB0E1_9074_2894_A84B;
    // A double's gait: the walk task again, this time left alive between two
    // placements, and what the engine says the ped is doing with it.
    pub const CLEAR_PED_TASKS: u64 = 0xE950_0D32_1E10_C3ED;
    pub const SET_PED_KEEP_TASK: u64 = 0xF043_FD10_68E2_C789;
    pub const GET_ENTITY_SPEED: u64 = 0x5ACC_207E_0494_5AEF;
    pub const IS_PED_WALKING: u64 = 0xD464_F8E5_21B3_E7B4;
    pub const IS_PED_RUNNING: u64 = 0xE890_D75D_3AD7_9003;
    pub const IS_PED_SPRINTING: u64 = 0xD3F0_3E97_A81B_A832;
    pub const GET_PED_DESIRED_MOVE_BLEND_RATIO: u64 = 0x357A_EC12_7AE8_2B59;
    pub const GET_SCRIPT_TASK_STATUS: u64 = 0x79CD_772A_880E_4147;
    /// `joaat("SCRIPT_TASK_GO_STRAIGHT_TO_COORD")`: the earlier engines name a
    /// script task with the `SCRIPT_` prefix when its status is asked for, and
    /// answer `7` for a name the ped has no task under.  The status asked with
    /// `joaat("TASK_GO_STRAIGHT_TO_COORD")` was therefore `7` whatever the ped
    /// was doing.
    pub const SCRIPT_TASK_WALK_NAME: u64 = 0x7D8F_4411;
    /// `joaat("TASK_GO_STRAIGHT_TO_COORD")`, the name the first measurement
    /// asked by: logged beside the other, so the log settles which one counts.
    pub const TASK_WALK_NAME: u64 = 0x80A9_E7A7;
    /// Forces the locomotion clip itself (`gait=2` and `3`), by the names the
    /// earlier engines use: `joaat("motionstate_walk")` and its siblings.
    /// Unchecked on this build.
    pub const FORCE_PED_MOTION_STATE: u64 = 0xB0A8_F235_0D76_9A2F;
    /// The ground under a point: Kerosene's `groundZ` (teleports, bodyguards,
    /// parked cars).  The legs test lays its lines only on flat ground.
    pub const GET_GROUND_Z_AND_NORMAL_FOR_3D_COORD: u64 = 0x9CE6_1954_D5D6_3565;
    pub const MOTION_WALK: u64 = 0xD827_C3DB;
    pub const MOTION_RUN: u64 = 0xFFF7_E7A4;
    pub const MOTION_SPRINT: u64 = 0xBD88_17DB;
    pub const MOTION_IDLE: u64 = 0x9072_A713;
    // The legs test's probe and the guided ways (`gait=8`, `9`, `10`): the
    // movement orders Kerosene gives in game, with its own arguments, and the
    // ped groups its bodyguards walk in.
    pub const CLEAR_PED_TASKS_IMMEDIATELY: u64 = 0x834C_DF67_555C_B075;
    pub const TASK_GO_TO_COORD_ANY_MEANS: u64 = 0x8705_C177_A43B_B734;
    pub const TASK_WANDER_STANDARD: u64 = 0xD8B0_95E4_4463_1F88;
    pub const TASK_FOLLOW_TO_OFFSET_OF_ENTITY: u64 = 0xCA84_7381_CFB5_1BD1;
    pub const CREATE_GROUP: u64 = 0xF011_E5C2_6FC8_F141;
    pub const REMOVE_GROUP: u64 = 0x8950_8FAC_714D_096F;
    pub const SET_PED_AS_GROUP_LEADER: u64 = 0xAB9A_0431_D587_E69F;
    pub const SET_PED_AS_GROUP_MEMBER: u64 = 0x9A24_CE4A_60CB_7F01;
    pub const REMOVE_PED_FROM_GROUP: u64 = 0x04EB_943D_128B_FF80;
    pub const IS_PED_GROUP_MEMBER: u64 = 0xCB98_EE6E_644F_E1C7;
    pub const SET_PED_CAN_TELEPORT_TO_GROUP_LEADER: u64 = 0x4C0D_B9B8_D1D0_BDBF;
    pub const GET_PED_GROUP_INDEX: u64 = 0x4B18_598A_0E9D_1ECC;
    pub const FREEZE_ENTITY_POSITION: u64 = 0x294E_68AB_8261_0485;
    // What a ped is, for the probe's log: who owns it and what it is doing.
    pub const IS_ENTITY_A_MISSION_ENTITY: u64 = 0xB24B_442E_EC7E_6F09;
    pub const GET_ENTITY_POPULATION_TYPE: u64 = 0x4928_47A4_521D_779D;
    pub const IS_PED_FLEEING: u64 = 0xC7E0_7B7D_4433_1FF4;
    pub const IS_PED_RAGDOLL: u64 = 0xA7E3_A4AA_B81B_1688;
    pub const IS_PED_IN_COMBAT: u64 = 0x9959_D871_B7A6_0E03;
    pub const IS_PED_USING_ANY_SCENARIO: u64 = 0x7F07_AEBC_A854_B5CF;
    pub const IS_PED_HUMAN: u64 = 0x566D_8862_467F_F9E2;
    pub const IS_ENTITY_IN_AIR: u64 = 0xB68D_FF49_7791_C813;
    /// The other orders' status names, both ways, as for the walk order:
    /// `joaat("SCRIPT_TASK_…")` and `joaat("TASK_…")`.
    pub const SCRIPT_TASK_ANY_MEANS_NAME: u64 = 0x9339_9E79;
    pub const TASK_ANY_MEANS_NAME: u64 = 0xF91D_F93B;
    // The push (`gait=12`, `13`): Kerosene's Run Speed force, and what it
    // checks before it pushes (never in the air, where a push adds up).
    pub const APPLY_FORCE_TO_ENTITY: u64 = 0xCCC0_F63B_0EA1_70A2;
    pub const IS_PED_ON_FOOT: u64 = 0x4C80_A64D_FE01_1982;
    pub const IS_PED_FALLING: u64 = 0x0E3B_205C_046D_5EFD;
    pub const IS_PED_JUMPING: u64 = 0xFF5F_4068_3125_43A6;
    pub const IS_PED_CLIMBING: u64 = 0xB740_19DC_AC17_34B0;
    pub const IS_PED_VAULTING: u64 = 0x0A8C_F4A1_EE83_8F2E;
    pub const SCRIPT_TASK_WANDER_NAME: u64 = 0xBBA3_B7CA;
    pub const TASK_WANDER_NAME: u64 = 0xAF59_151A;
    pub const SCRIPT_TASK_FOLLOW_NAME: u64 = 0x3EF8_67F4;
    pub const TASK_FOLLOW_NAME: u64 = 0x2DF5_A6AC;
    pub const TASK_VEHICLE_DRIVE_TO_COORD: u64 = 0x9A62_8858_1D5D_55D0;
    pub const SET_PED_INTO_VEHICLE: u64 = 0x61E3_F9C2_08A4_F29D;
    pub const SET_BLOCKING_OF_NON_TEMPORARY_EVENTS: u64 = 0x9268_240B_6075_56B2;
    pub const SET_PED_CAN_PLAY_AMBIENT_ANIMS: u64 = 0x66DA_58F1_9C8C_2ECB;
    pub const SET_ENTITY_COLLISION: u64 = 0xF6BA_C473_0990_7DF6;
    pub const SET_VEHICLE_ENGINE_ON: u64 = 0x3465_D187_49B3_05EB;
    pub const IS_PED_IN_ANY_VEHICLE: u64 = 0xE2DA_35F4_6685_4298;
    /// The vehicle a ped is sitting in (`0` when it is on foot).
    pub const GET_VEHICLE_PED_IS_USING: u64 = 0xE5D1_5782_9F6B_52FE;
    /// LinkoArts: a seat in another player's car (Kerosene's SDK names, this build's hashes):
    /// the car a ped is getting into and the seat it aims for, who sits in a seat, whether a
    /// seat is free, how many passengers a car takes, and the walk-up-and-get-in task.
    pub const GET_VEHICLE_PED_IS_ENTERING: u64 = 0x27C8_5A03_06D9_6E51;
    pub const GET_SEAT_PED_IS_TRYING_TO_ENTER: u64 = 0x29BE_432D_90B3_7A53;
    pub const GET_PED_IN_VEHICLE_SEAT: u64 = 0x8F49_AC99_44BF_22DD;
    pub const IS_VEHICLE_SEAT_FREE: u64 = 0x355B_131B_1FAD_3E4E;
    pub const GET_VEHICLE_MAX_NUMBER_OF_PASSENGERS: u64 = 0xEA19_D1F9_563A_A0E3;
    pub const TASK_ENTER_VEHICLE: u64 = 0xB92F_6357_3DF1_AF55;
    pub const REQUEST_MODEL: u64 = 0x9DB9_03CF_05D7_01C5;
    pub const IS_MODEL_VALID: u64 = 0xF848_F103_C6D3_7271;
    pub const HAS_MODEL_LOADED: u64 = 0x622A_2E49_ED7C_4747;
    // Guns: what is in a hand, where a shot goes, and who it hurts.  Each of
    // these is a native Kerosene calls in game (see its `weapons.cpp`).
    /// Writes the weapon in the ped's hands, as a hash, into the pointer given.
    pub const GET_CURRENT_PED_WEAPON: u64 = 0x465F_E2AB_C578_1BB4;
    /// TRUE while the ped is firing: the edge of it is what one round is.
    pub const IS_PED_SHOOTING: u64 = 0x32F8_0E5E_CB9E_97D7;
    /// The weapon's group, as `joaat("GROUP_…")`: which kind of gun it is.
    pub const GET_WEAPONTYPE_GROUP: u64 = 0xAE66_00DA_1235_EB35;
    /// The way the ped is facing: the line its shot goes down.
    pub const GET_ENTITY_FORWARD_VECTOR: u64 = 0xA44F_6468_DBED_263F;
    /// A synchronous line probe through the world: where a shot would land.
    pub const START_SHAPE_TEST_LOS: u64 = 0x5CE1_AA79_C886_F927;
    pub const GET_SHAPE_TEST_RESULT: u64 = 0xAEF7_04E2_1217_5383;
    /// One round, fired by this game, between two points and ignoring two
    /// entities the round must not count as a hit.
    pub const SHOOT_BULLET: u64 = 0xF485_D074_1C58_8BD1;
    pub const SET_ENTITY_HEALTH: u64 = 0x7420_54EA_53D8_9812;
    // LinkoArts: players hurting each other (`crate::fight`).
    pub const HAS_ENTITY_BEEN_DAMAGED_BY_ENTITY: u64 = 0xEEBC_5379_8491_8413;
    pub const CLEAR_ENTITY_LAST_DAMAGE_ENTITY: u64 = 0xB231_02F0_44E6_5382;
    pub const SET_PED_MAX_HEALTH: u64 = 0xB0CB_E62C_0A09_C873;
    pub const SET_PED_CAN_RAGDOLL: u64 = 0xA95A_B1D5_4ED7_C88F;
    /// Puts a weapon the ped has just been given into its hands.
    pub const SET_CURRENT_PED_WEAPON: u64 = 0xAB68_83F3_5209_6D4D;
    /// The ammo a weapon of this kind feeds on, and filling it.
    pub const GET_PED_AMMO_TYPE: u64 = 0xCD94_608B_8015_2C74;
    pub const SET_PED_AMMO: u64 = 0xEE18_9281_A02E_1E0F;
    /// A weapon as an inventory item: what gives a puppet its gun.
    pub const GIVE_ITEM_TO_PED: u64 = 0xF6B9_0B9A_3B4F_8493;
    // The world one player owns: the clock, the sky and the police.
    pub const GET_CLOCK_HOURS: u64 = 0x3D4E_6E66_37D3_0DF7;
    pub const GET_CLOCK_MINUTES: u64 = 0x47DC_2440_B1E9_DDCE;
    pub const SET_CLOCK_TIME: u64 = 0x04D2_1127_C5AD_3A60;
    pub const GET_NEXT_WEATHER_TYPE_HASH_NAME: u64 = 0x09D5_557C_AEFD_E2C9;
    pub const SET_WEATHER_TYPE: u64 = 0x01F6_A4A5_A6E8_B0E5;
    pub const GET_PLAYER_WANTED_LEVEL: u64 = 0xF674_0262_543A_CD06;
    /// LinkoArts: the local player's index: what `GET_PLAYER_WANTED_LEVEL` takes (Kerosene's
    /// `world::wantedLevel`). Given the ped it answered 0 with 3 stars on the HUD (14.12, in game).
    pub const GET_PLAYER_INDEX: u64 = 0x26A8_372B_B81C_7A4F;
    pub const CLEAR_PLAYER_WANTED_LEVEL: u64 = 0x6D73_8559_B1B4_6693;
    /// Raises only: the wanted level is cleared before it is set again.
    pub const VI_RAISE_PLAYER_WANTED_LEVEL: u64 = 0x88C9_7E5E_37D8_2C5F;
    /// LinkoArts: a point of the world on the screen (0..1 each way), as Kerosene's marker
    /// draws it.
    pub const GET_SCREEN_COORD_FROM_WORLD_COORD: u64 = 0x3374_F139_34AF_2850;
    /// LinkoArts: the outfit commands (`crate::outfit`): what a ped wears as a script array;
    /// an outfit made, released, given a ped's own body, an item added, an item's slot; the
    /// request's id, whether it is in, and the outfit put on a ped. Found by vimp and VI:MP.
    pub const OUTFIT_WORN: u64 = 0x2165_7BA9_5369_3A3B;
    pub const OUTFIT_CREATE: u64 = 0xF3C8_7E2F_9F2F_F6B1;
    pub const OUTFIT_RELEASE: u64 = 0x8D7F_C247_5110_7432;
    pub const OUTFIT_BODY: u64 = 0xC4A6_6B60_B1AB_2291;
    pub const OUTFIT_ADD: u64 = 0x7022_29C7_0178_11F7;
    pub const OUTFIT_SLOT: u64 = 0xDD88_0D8F_2B94_52E2;
    pub const OUTFIT_REQUEST_ID: u64 = 0xAFA0_9F8B_EEEE_7FB7;
    pub const OUTFIT_LOADED: u64 = 0xFCB8_DFE9_6657_55DB;
    pub const OUTFIT_APPLY: u64 = 0x33E8_0177_B03D_A5B6;
}

unsafe fn call(hook: &Hook, native: u64, cells: &[u64]) -> *mut u64 {
    unsafe {
        (hook.native_init)(native);
        for cell in cells {
            (hook.native_push)(*cell);
        }
        (hook.native_call)()
    }
}

unsafe fn cell(hook: &Hook, native: u64, cells: &[u64]) -> u64 {
    let ret = unsafe { call(hook, native, cells) };
    if ret.is_null() {
        0
    } else {
        unsafe { *ret }
    }
}

unsafe fn entity_of(hook: &Hook, native: u64, args: &[u64]) -> Entity {
    let ret = unsafe { call(hook, native, args) };
    if ret.is_null() {
        Entity::default()
    } else {
        unsafe { Entity { a: *ret, b: *ret.add(1) } }
    }
}

unsafe fn coords(hook: &Hook, e: Entity) -> [f32; 3] {
    let [a, b] = e.cells();
    let ret = unsafe { call(hook, id::GET_ENTITY_COORDS, &[a, b, 0]) };
    if ret.is_null() {
        return [0.0; 3];
    }
    unsafe {
        let xy = *ret;
        let z = *ret.add(1);
        [
            f32::from_bits(xy as u32),
            f32::from_bits((xy >> 32) as u32),
            f32::from_bits(z as u32),
        ]
    }
}

unsafe fn heading(hook: &Hook, e: Entity) -> f32 {
    let [a, b] = e.cells();
    let bits = unsafe { cell(hook, id::GET_ENTITY_HEADING, &[a, b]) } as u32;
    f32::from_bits(bits)
}

unsafe fn health(hook: &Hook, e: Entity) -> i32 {
    let [a, b] = e.cells();
    unsafe { cell(hook, id::GET_ENTITY_HEALTH, &[a, b]) as u32 as i32 }
}

unsafe fn dead_or_dying(hook: &Hook, e: Entity) -> bool {
    let [a, b] = e.cells();
    unsafe { cell(hook, id::IS_PED_DEAD_OR_DYING, &[a, b, 0]) & 0xFF != 0 }
}

unsafe fn exists(hook: &Hook, e: Entity) -> bool {
    let [a, b] = e.cells();
    unsafe { cell(hook, id::DOES_ENTITY_EXIST, &[a, b]) & 0xFF != 0 }
}

/// Puts a ped exactly where the packet says it is.  `NO_OFFSET` is the native
/// that places the entity's own origin (a ped's feet) instead of its centre,
/// and the velocity is zeroed so gravity and momentum do not fight the packet:
/// with the offset native the ped sat its own height above the ground for ever.
unsafe fn place(hook: &Hook, e: Entity, p: [f32; 3]) {
    let [a, b] = e.cells();
    let xy = (p[0].to_bits() as u64) | ((p[1].to_bits() as u64) << 32);
    let zw = p[2].to_bits() as u64;
    unsafe {
        call(
            hook,
            id::SET_ENTITY_COORDS_NO_OFFSET,
            &[a, b, xy, zw, 0, 0, 0, NO_RADIUS],
        );
        // `SET_ENTITY_VELOCITY` takes a whole vector, which is two cells (x
        // and y in the first, z in the second, as `pack` lays them out): with
        // the z cell missing the engine read whatever the previous native had
        // left and launched the ped, and a third cell is one too many.
        call(hook, id::SET_ENTITY_VELOCITY, &[a, b, 0, 0]);
    }
}

/// Puts a ped on the spot it is drawn at *and* gives it the velocity that spot
/// implies.  A ped placed with its velocity zeroed is a ped the engine reads as
/// standing, so it plays its idle clip while it slides along; the walk task is
/// not enough on its own, because the engine blends the gait from the movement
/// it sees.  Between two placements the engine then moves the ped by that same
/// velocity, which is the motion the following placement repeats.
unsafe fn carry(hook: &Hook, e: Entity, p: [f32; 3], v: [f32; 3]) {
    let [a, b] = e.cells();
    let xy = (p[0].to_bits() as u64) | ((p[1].to_bits() as u64) << 32);
    let zw = p[2].to_bits() as u64;
    let vxy = (v[0].to_bits() as u64) | ((v[1].to_bits() as u64) << 32);
    unsafe {
        call(hook, id::SET_ENTITY_COORDS_NO_OFFSET, &[a, b, xy, zw, 0, 0, 0, NO_RADIUS]);
        call(hook, id::SET_ENTITY_VELOCITY, &[a, b, vxy, v[2].to_bits() as u64]);
    }
}

/// The last cell of `SET_ENTITY_COORDS_NO_OFFSET`: the native takes three flags
/// *and a float* after the position (`Entity, Vector3, BOOL, BOOL, BOOL,
/// float` in ViceHook's `natives.h`), and Kerosene passes `-1.0` there in every
/// call it makes.  With the cell missing the engine read whatever the previous
/// native had pushed.
const NO_RADIUS: u64 = (-1.0f32).to_bits() as u64;

/// [`carry`] for a ped that is walking on a task: the same placement, with the
/// native's first two flags set.  They are the engine's "keep the tasks" and
/// "keep the IK" (the order the earlier engines have, and the values Kerosene's
/// own per-frame placement of a running ped uses: `TRUE, TRUE, FALSE, -1.0`).
/// With them at `0` every placement throws the ped's tasks away, which is why a
/// double that was given a walk *and* placed once per frame never took a step.
unsafe fn carry_walking(hook: &Hook, e: Entity, p: [f32; 3], v: [f32; 3]) {
    let [a, b] = e.cells();
    let xy = (p[0].to_bits() as u64) | ((p[1].to_bits() as u64) << 32);
    let zw = p[2].to_bits() as u64;
    let vxy = (v[0].to_bits() as u64) | ((v[1].to_bits() as u64) << 32);
    unsafe {
        call(hook, id::SET_ENTITY_COORDS_NO_OFFSET, &[a, b, xy, zw, 1, 1, 0, NO_RADIUS]);
        call(hook, id::SET_ENTITY_VELOCITY, &[a, b, vxy, v[2].to_bits() as u64]);
    }
}

/// LinkoArts: a velocity alone, no placement: the engine moves the entity by it, so a car's
/// wheels turn and its springs work, as they do not for a car placed each frame.
unsafe fn push(hook: &Hook, e: Entity, v: [f32; 3]) {
    let [a, b] = e.cells();
    let vxy = (v[0].to_bits() as u64) | ((v[1].to_bits() as u64) << 32);
    unsafe {
        call(hook, id::SET_ENTITY_VELOCITY, &[a, b, vxy, v[2].to_bits() as u64]);
    }
}

/// [`carry_walking`] without the velocity: the placement alone (`gait=5`), for
/// a ped whose own task is what moves it between two frames.
unsafe fn place_walking(hook: &Hook, e: Entity, p: [f32; 3]) {
    let [a, b] = e.cells();
    let xy = (p[0].to_bits() as u64) | ((p[1].to_bits() as u64) << 32);
    let zw = p[2].to_bits() as u64;
    unsafe {
        call(hook, id::SET_ENTITY_COORDS_NO_OFFSET, &[a, b, xy, zw, 1, 1, 0, NO_RADIUS]);
    }
}

/// LinkoArts: held where it is, or let go.
unsafe fn freeze(hook: &Hook, e: Entity, on: bool) {
    let [a, b] = e.cells();
    unsafe { call(hook, id::FREEZE_ENTITY_POSITION, &[a, b, u64::from(on)]) };
}

/// Ends the ped's tasks, so a peer who stopped is left standing.
unsafe fn clear_tasks(hook: &Hook, ped: Entity) {
    let [a, b] = ped.cells();
    unsafe { call(hook, id::CLEAR_PED_TASKS, &[a, b, 0, 0]) };
}

/// Lets a double keep the task it is given: nothing in the street may replace
/// it, and the engine does not drop it when the script that gave it moves on.
unsafe fn keep_task(hook: &Hook, ped: Entity) {
    let [a, b] = ped.cells();
    unsafe { call(hook, id::SET_PED_KEEP_TASK, &[a, b, 1]) };
}

/// The last two cells of a walk task and its time limit, as each way of giving
/// legs passes them.  The game's own name for the last float is not known; it
/// is the one Kerosene's lab passes `0.0` in and this mod's own street walk
/// (`task_walk`, the walk that plays on the host's pedestrians) `0.5`.  With
/// `0.0` (`gait=7`, the first patches) the task was never seen running on a
/// double in one game: status 7 from the first frame, blend ratio `0.00`.
#[derive(Debug, Clone, Copy, PartialEq)]
struct WalkCells {
    time: u64,
    last: f32,
}

/// The walk order with no time limit (`-1`, never warp), for the probe.
const FOREVER: WalkCells = WalkCells { time: 0xFFFF_FFFF, last: 0.5 };

/// What each `gait` passes: `6` is exactly the street walk's own cells.
fn walk_cells(mode: u8) -> WalkCells {
    match mode {
        6 => WalkCells { time: 3_000, last: 0.5 },
        7 => WalkCells { time: 20_000, last: 0.0 },
        _ => WalkCells { time: 20_000, last: 0.5 },
    }
}

/// The walk a double is given: `TASK_GO_STRAIGHT_TO_COORD`, the move-blend
/// ratio itself (1 walks, 2 runs, 3 sprints), the time limit and the last cell
/// of [`walk_cells`], the rest as both Kerosene's lab and the street walk pass
/// them.
unsafe fn task_stride(hook: &Hook, ped: Entity, to: [f32; 3], blend: f32, cells: WalkCells) {
    let [a, b] = ped.cells();
    unsafe {
        call(
            hook,
            id::TASK_GO_STRAIGHT_TO_COORD,
            &[
                a,
                b,
                u64::from(to[0].to_bits()),
                u64::from(to[1].to_bits()),
                u64::from(to[2].to_bits()),
                u64::from(blend.to_bits()),
                cells.time,
                0,
                0,
                u64::from(0.5f32.to_bits()),
                u64::from(cells.last.to_bits()),
                0,
            ],
        );
    }
}

/// The walk task's status on `ped` right now, under the name the engine files
/// script tasks by: `0` or `1` is a walk that runs, `7` none.
unsafe fn walk_status(hook: &Hook, ped: Entity) -> u32 {
    let [a, b] = ped.cells();
    unsafe { cell(hook, id::GET_SCRIPT_TASK_STATUS, &[a, b, id::SCRIPT_TASK_WALK_NAME, 0]) as u32 }
}

/// Forces the ped's locomotion state, for `gait=2` and `3`.
unsafe fn force_motion(hook: &Hook, ped: Entity, state: u64) {
    let [a, b] = ped.cells();
    unsafe { call(hook, id::FORCE_PED_MOTION_STATE, &[a, b, state, 0, 0, 0]) };
}

/// What the engine says a double is doing, for the log: its own speed, whether
/// it calls that walking or running, the blend ratio it wants, and the status
/// of the order it is on under the two names an order may be filed by.
unsafe fn gait_report(hook: &Hook, ped: Entity, names: (u64, u64)) -> String {
    let [a, b] = ped.cells();
    unsafe {
        let (speed, mbr, walk, run, sprint) = gait_now(hook, ped);
        let task = cell(hook, id::GET_SCRIPT_TASK_STATUS, &[a, b, names.0, 0]) as u32;
        let plain = cell(hook, id::GET_SCRIPT_TASK_STATUS, &[a, b, names.1, 0]) as u32;
        format!(
            "engine {speed:.2} m/s walk={} run={} sprint={} mbr={mbr:.2} task={task} (plain name {plain})",
            u8::from(walk),
            u8::from(run),
            u8::from(sprint)
        )
    }
}

/// The engine's own speed of a ped, the move-blend ratio it wants, and whether
/// it calls that walking, running or sprinting.
unsafe fn gait_now(hook: &Hook, ped: Entity) -> (f32, f32, bool, bool, bool) {
    let [a, b] = ped.cells();
    unsafe {
        (
            f32::from_bits(cell(hook, id::GET_ENTITY_SPEED, &[a, b]) as u32),
            f32::from_bits(cell(hook, id::GET_PED_DESIRED_MOVE_BLEND_RATIO, &[a, b]) as u32),
            cell(hook, id::IS_PED_WALKING, &[a, b]) & 0xFF != 0,
            cell(hook, id::IS_PED_RUNNING, &[a, b]) & 0xFF != 0,
            cell(hook, id::IS_PED_SPRINTING, &[a, b]) & 0xFF != 0,
        )
    }
}

/// The status of an order on `ped` under its two names.
unsafe fn status_of(hook: &Hook, ped: Entity, names: (u64, u64)) -> (u32, u32) {
    let [a, b] = ped.cells();
    unsafe {
        (
            cell(hook, id::GET_SCRIPT_TASK_STATUS, &[a, b, names.0, 0]) as u32,
            cell(hook, id::GET_SCRIPT_TASK_STATUS, &[a, b, names.1, 0]) as u32,
        )
    }
}

/// The names the order a `gait` gives is filed by: the follow order for the
/// guided ways, the walk order for the rest.
fn status_names(mode: u8) -> (u64, u64) {
    if legs::guided(mode) {
        (id::SCRIPT_TASK_FOLLOW_NAME, id::TASK_FOLLOW_NAME)
    } else {
        (id::SCRIPT_TASK_WALK_NAME, id::TASK_WALK_NAME)
    }
}

/// The names the order a trial of the probe gives is filed by.
fn trial_names(trial: legs::Trial) -> (u64, u64) {
    match trial {
        legs::Trial::Straight
        | legs::Trial::ClearedStraight
        | legs::Trial::StraightForever
        | legs::Trial::Street => {
            (id::SCRIPT_TASK_WALK_NAME, id::TASK_WALK_NAME)
        }
        legs::Trial::AnyMeans => (id::SCRIPT_TASK_ANY_MEANS_NAME, id::TASK_ANY_MEANS_NAME),
        legs::Trial::Wander => (id::SCRIPT_TASK_WANDER_NAME, id::TASK_WANDER_NAME),
        legs::Trial::FollowPlayer => (id::SCRIPT_TASK_FOLLOW_NAME, id::TASK_FOLLOW_NAME),
    }
}

/// Ends every task a ped has at once: what Kerosene does to each bodyguard it
/// spawns before it gives it anything ("a ped created into gunfire is already
/// fleeing by the time we get the handle").
unsafe fn clear_now(hook: &Hook, ped: Entity) {
    let [a, b] = ped.cells();
    unsafe { call(hook, id::CLEAR_PED_TASKS_IMMEDIATELY, &[a, b, 0, 0]) };
}

/// `TASK_GO_TO_COORD_ANY_MEANS`, with the arguments Kerosene's lab gives it
/// (`goto`): no vehicle, no flags, `-1.0` last.
unsafe fn task_any_means(hook: &Hook, ped: Entity, to: [f32; 3], blend: f32) {
    let [a, b] = ped.cells();
    let [xy, z] = pack(to);
    unsafe {
        call(
            hook,
            id::TASK_GO_TO_COORD_ANY_MEANS,
            &[a, b, xy, z, u64::from(blend.to_bits()), 0, 0, 0, 0, u64::from((-1.0f32).to_bits())],
        );
    }
}

/// `TASK_WANDER_STANDARD`, with the arguments Kerosene's lab gives it.
unsafe fn task_wander(hook: &Hook, ped: Entity) {
    let [a, b] = ped.cells();
    unsafe { call(hook, id::TASK_WANDER_STANDARD, &[a, b, u64::from(10.0f32.to_bits()), 10]) };
}

/// `TASK_FOLLOW_TO_OFFSET_OF_ENTITY`, with the arguments Kerosene gives its
/// bodyguards (`engine_vicehook.cpp`, `ped::follow`): `offset` from `leader`
/// in its own frame, at the move-blend ratio `blend`, for as long as it takes
/// (`-1`), stopping within 0.75 m, and following on after it has arrived.
unsafe fn task_follow(hook: &Hook, ped: Entity, leader: Entity, offset: [f32; 3], blend: f32) {
    let [a, b] = ped.cells();
    let [la, lb] = leader.cells();
    let [xy, z] = pack(offset);
    unsafe {
        call(
            hook,
            id::TASK_FOLLOW_TO_OFFSET_OF_ENTITY,
            &[
                a,
                b,
                la,
                lb,
                xy,
                z,
                u64::from(blend.to_bits()),
                u64::from((-1i32) as u32),
                u64::from(0.75f32.to_bits()),
                1,
                0,
                0,
                0,
                0,
            ],
        );
    }
}

/// What a ped is, in a few words, for the probe's log: whether it is a
/// mission entity, its population type, and anything the engine says it is
/// busy with that would come before an order.
unsafe fn ped_state(hook: &Hook, ped: Entity) -> String {
    let [a, b] = ped.cells();
    let flag = |native: u64, rest: &[u64]| -> u8 {
        let mut cells = vec![a, b];
        cells.extend_from_slice(rest);
        u8::from(unsafe { cell(hook, native, &cells) } & 0xFF != 0)
    };
    let pop = unsafe { cell(hook, id::GET_ENTITY_POPULATION_TYPE, &[a, b]) } as u32;
    format!(
        "mission entity={} population 0x{pop:08X} fleeing={} ragdoll={} in combat={} in a scenario={} in the air={} human={}",
        flag(id::IS_ENTITY_A_MISSION_ENTITY, &[]),
        flag(id::IS_PED_FLEEING, &[]),
        flag(id::IS_PED_RAGDOLL, &[]),
        flag(id::IS_PED_IN_COMBAT, &[0, 0]),
        flag(id::IS_PED_USING_ANY_SCENARIO, &[0]),
        flag(id::IS_ENTITY_IN_AIR, &[]),
        flag(id::IS_PED_HUMAN, &[]),
    )
}

// ---- The hidden guide (`gait=8`, `9`, `10`) ----------------------------------
//
// Kerosene's bodyguards walk under larp, where the walk order is refused: they
// are given its follow order after the player and are members of the player's
// ped group.  A double has no player to follow, so it is given one: a ped of
// its own, hidden, frozen and without collision, put a couple of metres ahead
// of where the double is drawn, every frame.  The double follows it on the
// same order (`8`, `9`), or as the leader of a ped group of their own (`10`).

/// The model a guide is made of: a street model, as Kerosene's bodyguards are.
/// Nobody sees it.
const GUIDE_MODEL: &str = "g_m_m_guardia_00";

/// A double's hidden guide.
struct Guide {
    ped: Entity,
    /// The ped group the double is in behind it (`gait=10`).
    group: Option<Entity>,
    /// Where it was last put.
    put: [f32; 3],
    /// The pace the double was last ordered after it at (`8`, `9`), and when.
    pace: Option<Pace>,
    at: Instant,
    /// When the order is next checked to still be on (see [`GUIDE_CHECK`]),
    /// and since when the peer has been moving without a stop.
    check: Instant,
    moving: Option<Instant>,
    /// `gait=12`: how far ahead it goes at each pace (it adapts, see
    /// `legs::lead_step`), the last frame it was led, and since when the
    /// double has stood short of its standing peer's spot.
    leads: [f32; 3],
    last: Option<Instant>,
    still: Option<Instant>,
    /// `gait=14`: the pace the peer was last seen at, and since when.
    steady: Option<(Pace, Instant)>,
    /// `gait=16`: the run or sprint the double was last started into.
    started: Option<Pace>,
}

/// How often a double following its guide is checked to still be walking,
/// while its peer moves: an order the game has dropped is given again.  A peer
/// that has just set off is not checked: its double has not stepped yet.
const GUIDE_CHECK: Duration = Duration::from_secs(3);
const GUIDE_SET_OFF: Duration = Duration::from_secs(1);

/// What makes a guide invisible and keeps it out of the world's way: Kerosene's
/// own way of hiding a ped (`game.cpp`, `hide`), and nothing it could react to.
unsafe fn hide_guide(hook: &Hook, ped: Entity) {
    let [a, b] = ped.cells();
    unsafe {
        call(hook, id::SET_ENTITY_AS_MISSION_ENTITY, &[a, b, 1, 1]);
        call(hook, id::SET_ENTITY_VISIBLE, &[a, b, 0]);
        call(hook, id::SET_ENTITY_COLLISION, &[a, b, 0, 0, 0]);
        call(hook, id::FREEZE_ENTITY_POSITION, &[a, b, 1]);
        call(hook, id::SET_ENTITY_INVINCIBLE, &[a, b, 1]);
        call(hook, id::SET_BLOCKING_OF_NON_TEMPORARY_EVENTS, &[a, b, 1]);
    }
}

/// Puts the guide at `p`, facing `h`.  It is frozen, so nothing but this
/// moves it.
unsafe fn put_guide(hook: &Hook, ped: Entity, p: [f32; 3], h: f32) {
    let [a, b] = ped.cells();
    let [xy, z] = pack(p);
    unsafe {
        call(hook, id::SET_ENTITY_COORDS_NO_OFFSET, &[a, b, xy, z, 0, 0, 0, NO_RADIUS]);
        call(hook, id::SET_ENTITY_HEADING, &[a, b, u64::from(h.to_bits())]);
    }
}

/// A ped group led by `leader` with `member` in it, the way Kerosene's
/// bodyguards join the player's: no teleporting to the leader (the pop that
/// looks like a respawn).  `None` when the game gives no group.
unsafe fn make_group(hook: &Hook, leader: Entity, member: Entity) -> Option<Entity> {
    let group = unsafe { entity_of(hook, id::CREATE_GROUP, &[0]) };
    if !group.valid() {
        return None;
    }
    let [la, lb] = leader.cells();
    let [ma, mb] = member.cells();
    let [ga, gb] = group.cells();
    unsafe {
        call(hook, id::SET_PED_AS_GROUP_LEADER, &[la, lb, ga, gb, 0]);
        call(hook, id::SET_PED_AS_GROUP_MEMBER, &[ma, mb, ga, gb]);
        call(hook, id::SET_PED_CAN_TELEPORT_TO_GROUP_LEADER, &[ma, mb, ga, gb, 0]);
    }
    Some(group)
}

/// Whether `ped` is a member of `group`.
unsafe fn in_group(hook: &Hook, ped: Entity, group: Entity) -> bool {
    let [a, b] = ped.cells();
    let [ga, gb] = group.cells();
    unsafe { cell(hook, id::IS_PED_GROUP_MEMBER, &[a, b, ga, gb, 0]) & 0xFF != 0 }
}

/// How long a double has stood short of its standing peer's spot before it is
/// put on it (`gait=12`).
const STAND_SETTLE: Duration = Duration::from_secs(1);
/// How far a pushed double (`gait=13`) may face away from its way before it is
/// turned: a turn every frame would be a placement every frame.
const HEADING_SLACK: f32 = 0.25;

/// Pushes a double on its own legs towards its spot (`gait=12`, `13`) the way
/// Kerosene's Run Speed pushes the player (`player.cpp`, `runBoost`): a force
/// of type 1 in the ped's own frame, only while it is on foot and on the
/// ground (in the air a push adds up frame after frame: Kerosene saw one fling
/// the player 230 m), and not while it falls, jumps, climbs, vaults or lies in
/// a ragdoll; with `legs`, only while the engine says it walks, runs or
/// sprints, so that a double with no legs is not slid along.  Returns the
/// extra velocity it was given.
unsafe fn push_double(
    hook: &Hook,
    ped: Entity,
    goal: [f32; 3],
    legs: bool,
    way: Option<[f32; 3]>,
    most: f32,
) -> Option<[f32; 2]> {
    let [a, b] = ped.cells();
    let yes = |native: u64| (unsafe { cell(hook, native, &[a, b]) }) & 0xFF != 0;
    if legs && !(yes(id::IS_PED_WALKING) || yes(id::IS_PED_RUNNING) || yes(id::IS_PED_SPRINTING)) {
        return None;
    }
    if !yes(id::IS_PED_ON_FOOT)
        || yes(id::IS_ENTITY_IN_AIR)
        || yes(id::IS_PED_FALLING)
        || yes(id::IS_PED_JUMPING)
        || yes(id::IS_PED_RAGDOLL)
        || yes(id::IS_PED_CLIMBING)
        || yes(id::IS_PED_VAULTING)
    {
        return None;
    }
    let here = unsafe { coords(hook, ped) };
    let h = unsafe { heading(hook, ped) };
    // With the velocity of its spot given, a double not yet up to that speed
    // (a forced gait takes a moment to set off) is pushed up to it as well.
    let (force, dv) = match way {
        Some(v) => {
            let speed = f32::from_bits(unsafe { cell(hook, id::GET_ENTITY_SPEED, &[a, b]) } as u32);
            legs::push_with(here, goal, h, legs::feed(v, speed), most)?
        }
        None => legs::push_with(here, goal, h, [0.0; 2], most)?,
    };
    let [xy, z] = pack([force[0], force[1], 0.0]);
    // Kerosene's call: type 1, no offset, bone 0, direction and force in the
    // ped's own frame, the up vector ignored.
    unsafe { call(hook, id::APPLY_FORCE_TO_ENTITY, &[a, b, 1, xy, z, 0, 0, 0, 1, 1, 1, 0, 1]) };
    Some(dv)
}

/// What one frame asks of a guided double: the way (`gait`), the peer's pace
/// (`None` while it stands), where the double is drawn and which way it
/// faces, the velocity of the path it is drawn on, the push its spot implies
/// this frame (none when the spot held still), and whether that spot moved or
/// the double must be put on it anyway.
#[derive(Debug, Clone, Copy)]
struct Order {
    mode: u8,
    going: Option<Pace>,
    goal: [f32; 3],
    goal_h: f32,
    velocity: [f32; 3],
    push: [f32; 3],
    moved: bool,
    settle: bool,
}

/// One frame of a double walked after a hidden guide (`gait=8`, `9`, `10`):
/// the guide is made when there is none and put ahead of the double, and the
/// double is ordered after it (`8`, `9`) or is in its group (`10`), then held
/// on its path (`8`) or put back when it strays (`9`, `10`).
#[allow(clippy::too_many_arguments)]
unsafe fn guided_frame(
    hook: &Hook,
    spawner: &mut create::Spawner,
    stream: &mut Stream,
    puppet: &mut Puppet,
    name: &str,
    order: Order,
    note: bool,
    now: Instant,
) {
    let Order { mode, going, goal, goal_h, velocity, push, moved, settle } = order;
    let say = |line: &str| if note { legs_note(hook, line) } else { log_line(hook, line) };
    if puppet.guide.is_none() {
        // LinkoArts: the create runs over the next passes, as the double's own. Waited for in this one
        // it held the whole mod for 16-29 s in a crowded street, and again 3 s later (the medics'
        // run, 22.12): hints, plates and a knockout stood still.
        let mut made = None;
        if let Some(mut coming) = puppet.guide_coming.take() {
            made = spawner.poll(&mut coming);
            if made.is_none() {
                puppet.guide_coming = Some(coming);
            }
        } else if now >= puppet.guide_retry {
            let key = model::key_of(GUIDE_MODEL).unwrap_or(0);
            if unsafe { stream.ready(hook, key, now) } {
                puppet.guide_retry = now + Duration::from_secs(3);
                match spawner.start_ped(hook, key, goal, goal_h) {
                    Ok(coming) => puppet.guide_coming = Some(coming),
                    Err(why) => made = Some(Err(why)),
                }
            }
        }
        if let Some(made) = made {
            match made {
                Ok(ped) => {
                    unsafe { hide_guide(hook, ped) };
                    let group = if mode == 10 { unsafe { make_group(hook, ped, puppet.entity) } } else { None };
                    say(&match (mode, group) {
                        (10, Some(group)) => format!(
                            "guide for {name}: made and hidden; its group 0x{:X}:{:X} has the double in it: {}",
                            group.a,
                            group.b,
                            u8::from(unsafe { in_group(hook, puppet.entity, group) })
                        ),
                        (10, None) => format!("guide for {name}: made and hidden, but the game gave no group to put the double in"),
                        _ => format!("guide for {name}: made and hidden (frozen, no collision)"),
                    });
                    puppet.guide = Some(Guide {
                        ped,
                        group,
                        put: goal,
                        pace: None,
                        at: now,
                        check: now,
                        moving: None,
                        leads: if matches!(mode, 15 | 16) { legs::LEAD_START_ONE } else { legs::LEAD_START },
                        last: None,
                        still: None,
                        steady: None,
                        started: None,
                    });
                }
                Err(why) => say(&format!("no guide for {name}: {why}")),
            }
        }
    }
    let Some(guide) = puppet.guide.as_mut() else {
        // Until there is a guide the double is carried, as with no legs.
        if settle || moved {
            unsafe {
                carry(hook, puppet.entity, goal, push);
                set_heading(hook, puppet.entity, goal_h);
            }
        }
        puppet.p = goal;
        puppet.h = goal_h;
        return;
    };
    // Aimed along the path, not this frame's push: a frame on which the drawn
    // spot holds still between two packets must not pull the guide back onto
    // the double, or the double arrives and stops mid-stride.
    let spot = match going {
        Some(pace) if matches!(mode, 12 | 14..=16) => {
            legs::guide_spot_at(goal, velocity, true, guide.leads[legs::pace_index(pace)])
        }
        _ => legs::guide_spot(goal, velocity, going.is_some()),
    };
    if settle || flat(spot, guide.put) > 0.02 || (spot[2] - guide.put[2]).abs() > 0.05 {
        unsafe { put_guide(hook, guide.ped, spot, goal_h) };
        guide.put = spot;
    }
    // The follow order: given when the peer first moves, and again when its
    // pace changes.  It is never taken back while the way lasts: a peer who
    // stops has its guide on its spot, and the double stops beside it.  Every
    // few seconds of walking the engine is asked whether the double still
    // walks; one that shows nothing at all has had its order dropped.
    let mut again = false;
    guide.moving = if going.is_some() { Some(guide.moving.unwrap_or(now)) } else { None };
    if mode != 10
        && guide.pace.is_some()
        && guide.moving.is_some_and(|since| {
            // On one order the double is a second or two getting into a run.
            now >= since + if matches!(mode, 15 | 16) { GUIDE_SET_OFF * 3 } else { GUIDE_SET_OFF }
        })
        && now >= guide.at + GUIDE_CHECK
        && now >= guide.check
    {
        guide.check = now + GUIDE_CHECK;
        let (speed, mbr, walk, run, sprint) = unsafe { gait_now(hook, puppet.entity) };
        // Not the speed: a double held on its path is pushed along it, and
        // reads as moving whether or not its legs do.
        again = !(walk || run || sprint) && mbr < 0.1;
        if again {
            say(&format!("order to {name} gait={mode} again: the engine reports no walk ({speed:.2} m/s, move blend {mbr:.2})"));
        }
    }
    // `14`: a peer setting off is seen walking, then running, then sprinting
    // within half a second, and an order for each would start the double
    // three times over; its pace is waited on until it has held a moment.
    let steady = match (mode, going) {
        (14, Some(pace)) => {
            let since = match guide.steady {
                Some((seen, since)) if seen == pace => since,
                _ => now,
            };
            guide.steady = Some((pace, since));
            again || now >= since + Duration::from_secs_f32(legs::STEADY)
        }
        (14, None) => {
            guide.steady = None;
            true
        }
        _ => true,
    };
    if mode != 10
        && steady
        && let Some(pace) = going
        // `15`: one order for good, at a sprint; how far ahead its guide goes
        // sets the double's gait, and no change of pace starts it again.
        && (again || if matches!(mode, 15 | 16) { guide.pace.is_none() } else { guide.pace != Some(pace) })
        && now >= guide.at + STRIDE_PAUSE
    {
        unsafe {
            if guide.pace.is_none() {
                keep_task(hook, puppet.entity);
            }
            task_follow(
                hook,
                puppet.entity,
                guide.ped,
                [0.0; 3],
                if matches!(mode, 15 | 16) { Pace::Sprint.blend() } else { pace.blend() },
            );
        }
        if note {
            let (script, plain) = unsafe { status_of(hook, puppet.entity, status_names(mode)) };
            legs_note(
                hook,
                &format!("order to {name} gait={mode} {pace:?} (follow its guide): status {script}/{plain} at once"),
            );
        }
        guide.pace = Some(pace);
        guide.at = now;
    }
    // A double in a group follows its leader with no order; one whose group
    // the game would not make is carried, as with no legs.
    let following = guide.group.is_some() || guide.pace.is_some();
    unsafe {
        if !following {
            // Not ordered yet (the peer has not moved): carried, as with no legs.
            if settle || moved {
                carry(hook, puppet.entity, goal, push);
                set_heading(hook, puppet.entity, goal_h);
            }
        } else if mode == 8 {
            // Held on its path every frame, its order kept: the order plays
            // the gait, the placement keeps the spot.
            carry_walking(hook, puppet.entity, goal, push);
            set_heading(hook, puppet.entity, goal_h);
        } else if matches!(mode, 12 | 14..=16) {
            // On its own legs and never put on its spot while it walks (that
            // stops them): pushed towards it instead, and its guide's lead
            // grows while it keeps needing a push forwards.
            let dt = guide.last.map_or(0.0, |last| now.saturating_duration_since(last).as_secs_f32());
            guide.last = Some(now);
            let here = coords(hook, puppet.entity);
            let off = apart(here, goal);
            puppet.pushed = None;
            let (far, stand_gap) = if matches!(mode, 14..=16) {
                (legs::PUSH_FAR_LOOSE, legs::STAND_GAP_LOOSE)
            } else {
                (legs::PUSH_FAR, legs::STAND_GAP)
            };
            if going.is_none() || going == Some(Pace::Walk) {
                guide.started = None;
            }
            if settle || off > far {
                carry_walking(hook, puppet.entity, goal, push);
                set_heading(hook, puppet.entity, goal_h);
                guide.still = None;
            } else if let Some(pace) = going {
                guide.still = None;
                // `14`: pushed only once its legs have brought it most of
                // the way up to its peer's speed, and never by more than a
                // share of its own speed: a harder push is a slide.
                let own = f32::from_bits(cell(hook, id::GET_ENTITY_SPEED, &puppet.entity.cells()) as u32);
                let pace_of_spot = (velocity[0] * velocity[0] + velocity[1] * velocity[1]).sqrt();
                if matches!(mode, 14..=16) {
                    // `16`: put into its run or sprint once as it sets off,
                    // where the order alone takes a second or two; its legs
                    // carry it from there, and nothing pushes it.
                    if mode == 16
                        && pace != Pace::Walk
                        && guide.started != Some(pace)
                        && guide.pace.is_some()
                    {
                        if own < legs::GENTLE_FROM * pace_of_spot {
                            force_motion(hook, puppet.entity, motion_of(pace));
                        }
                        guide.started = Some(pace);
                    }
                    if let Some(most) = legs::gentle(own, pace_of_spot) {
                        puppet.pushed = push_double(hook, puppet.entity, goal, true, None, most);
                    }
                    if let Some(dv) = puppet.pushed {
                        let i = legs::pace_index(pace);
                        guide.leads[i] = legs::lead_step(guide.leads[i], dv, velocity, dt);
                    }
                } else if let Some(dv) = push_double(hook, puppet.entity, goal, true, None, legs::PUSH_MAX) {
                    let i = legs::pace_index(pace);
                    guide.leads[i] = legs::lead_step(guide.leads[i], dv, velocity, dt);
                    puppet.pushed = Some(dv);
                }
            } else {
                // The peer stands, and its guide stands on its spot: the
                // double walks there and stops.  One that has stopped short
                // of it is put on it (nothing moves to be stopped).
                let speed = f32::from_bits(cell(hook, id::GET_ENTITY_SPEED, &puppet.entity.cells()) as u32);
                if off > stand_gap && speed < 0.2 {
                    let since = *guide.still.get_or_insert(now);
                    if now.duration_since(since) >= STAND_SETTLE {
                        carry(hook, puppet.entity, goal, [0.0; 3]);
                        set_heading(hook, puppet.entity, goal_h);
                        guide.still = None;
                    }
                } else {
                    guide.still = None;
                }
            }
        } else if settle || apart(coords(hook, puppet.entity), goal) > legs::GUIDE_GAP {
            carry_walking(hook, puppet.entity, goal, push);
            set_heading(hook, puppet.entity, goal_h);
        }
    }
    puppet.p = goal;
    puppet.h = goal_h;
}

/// The measurement, in the legs test's log once a second while a peer moves:
/// `walk=1` (or `run=1`, `sprint=1`) is a double on its own legs, `walk=0
/// run=0 sprint=0` one that is only carried; `off` is how far the ped is from
/// where it is drawn, and a guided double says how far it is from its guide.
#[allow(clippy::too_many_arguments)]
unsafe fn gait_note(
    hook: &Hook,
    puppet: &mut Puppet,
    name: &str,
    asked: u8,
    mode: u8,
    going: Option<Pace>,
    goal: [f32; 3],
    cfg: &Config,
    now: Instant,
) {
    if cfg.legs_test == 0 || now < puppet.note_at {
        return;
    }
    let Some(pace) = going else { return };
    puppet.note_at = now + Duration::from_secs(1);
    let here = unsafe { coords(hook, puppet.entity) };
    let report = unsafe { gait_report(hook, puppet.entity, status_names(mode)) };
    let guide = match &puppet.guide {
        _ if !legs::guided(mode) => String::new(),
        None => ", no guide yet".to_string(),
        Some(guide) => match guide.group {
            Some(group) => format!(
                ", {:.1} m from its guide, in its group: {}",
                flat(here, guide.put),
                u8::from(unsafe { in_group(hook, puppet.entity, group) })
            ),
            None => format!(", {:.1} m from its guide", flat(here, guide.put)),
        },
    };
    // A pushed double says its guide's lead at this pace and its push.
    let lead = match &puppet.guide {
        Some(guide) if matches!(mode, 12 | 14..=16) => format!(", lead {:.1} m", guide.leads[legs::pace_index(pace)]),
        _ => String::new(),
    };
    let pushed = match puppet.pushed {
        _ if !legs::pushed(mode) => String::new(),
        Some(dv) => format!(", pushed {:.2} m/s", (dv[0] * dv[0] + dv[1] * dv[1]).sqrt()),
        None => ", not pushed".to_string(),
    };
    // The automatic way says which way it has the double on: `11>8`.
    let gait = if asked == legs::AUTO { format!("{asked}>{mode}") } else { mode.to_string() };
    legs_note(
        hook,
        &format!(
            "double {name} gait={gait} {pace:?} peer {:.2} m/s, {:.2} m off{guide}{lead}{pushed}: {report}",
            puppet.pacer.speed(),
            apart(here, goal)
        ),
    );
}

/// How often a peer is looked at for being off the ground, and how often the
/// local player's ground is read while that reading is being checked.
const ALOFT_EVERY: Duration = Duration::from_millis(100);
const GAUGE_EVERY: Duration = Duration::from_millis(500);
/// How many times in how long the log is told that one peer left the ground
/// or landed: a flight is two lines, a peer hopping from roof to roof for
/// minutes is not a line for every hop.
const ALOFT_LINES: u8 = 6;
const ALOFT_WINDOW: Duration = Duration::from_secs(10);

/// The watch on whether a double's peer, last heard at `at`, is on the ground
/// (see `legs::Aloft`): whether it is off it, and whether it landed on this
/// frame.  A peer that leaves the ground takes its double off its legs: the
/// order the double was on goes, and what its way kept of that order, so the
/// way starts afresh when the peer lands.
#[allow(clippy::too_many_arguments)]
unsafe fn aloft_frame(
    hook: &Hook,
    puppet: &mut Puppet,
    name: &str,
    at: [f32; 3],
    mode: u8,
    going: Option<Pace>,
    checked: bool,
    now: Instant,
) -> (bool, bool) {
    if now < puppet.aloft_at {
        return (puppet.aloft.up(), false);
    }
    puppet.aloft_at = now + ALOFT_EVERY;
    let gap = unsafe { over_ground(hook, at, checked) };
    // A peer whose packets no longer move it stands, however fast it went.
    let speed = if going.is_some() { puppet.pacer.speed() } else { 0.0 };
    let Some(up) = puppet.aloft.look(gap, speed, at[2], now) else {
        return (puppet.aloft.up(), false);
    };
    if up {
        unsafe {
            clear_tasks(hook, puppet.entity);
            if matches!(mode, 2 | 3 | 13 | 16) {
                force_motion(hook, puppet.entity, id::MOTION_IDLE);
            }
        }
        puppet.stride = None;
        puppet.pushed = None;
        if let Some(guide) = puppet.guide.as_mut() {
            guide.pace = None;
            guide.moving = None;
            guide.steady = None;
            guide.started = None;
            guide.still = None;
            guide.last = None;
        }
    }
    if now >= puppet.aloft_said + ALOFT_WINDOW {
        puppet.aloft_said = now;
        puppet.aloft_lines = 0;
    }
    if puppet.aloft_lines < ALOFT_LINES {
        let reading = match gap {
            Some(gap) if gap.is_finite() => format!("{gap:.1} m over the ground"),
            Some(_) => "no floor under it".to_string(),
            None => "no ground known under it".to_string(),
        };
        let unsaid = match puppet.aloft_unsaid {
            0 => String::new(),
            n => format!(" ({n} changes were not said)"),
        };
        log_line(
            hook,
            &if up {
                format!("{name} is off the ground ({reading}, {speed:.1} m/s): its double is placed where it is{unsaid}")
            } else {
                format!("{name} is back on the ground ({reading}, {speed:.1} m/s): its double is on its legs again{unsaid}")
            },
        );
        puppet.aloft_lines += 1;
        puppet.aloft_unsaid = 0;
    } else {
        puppet.aloft_unsaid += 1;
    }
    (up, !up)
}

/// The rung of the automatic way's ladder the last double had to go down
/// to: where a new double starts, since a way this game refused once it
/// refuses again.
static AUTO_RUNG: AtomicUsize = AtomicUsize::new(0);

/// The automatic way's watch over one double (`gait=11`): whether the way it
/// is on shows a walk while its peer moves, and the next way down when it
/// does not (see `legs::Auto`).
unsafe fn auto_frame(hook: &Hook, puppet: &mut Puppet, name: &str, mode: u8, going: Option<Pace>, note: bool, now: Instant) {
    if puppet.auto.settled() {
        return;
    }
    // A double in the air or off its feet shows no walk whatever it was
    // ordered, which says nothing about the way it is on.
    let [a, b] = puppet.entity.cells();
    let afoot = unsafe { cell(hook, id::IS_PED_ON_FOOT, &[a, b]) } & 0xFF != 0
        && unsafe { cell(hook, id::IS_ENTITY_IN_AIR, &[a, b]) } & 0xFF == 0;
    if !afoot {
        puppet.auto.pause(now);
        return;
    }
    let ordered = if legs::guided(mode) {
        puppet.guide.as_ref().is_some_and(|guide| guide.group.is_some() || guide.pace.is_some())
    } else {
        puppet.stride.is_some()
    };
    // What the engine reports is read only while it can decide something.
    let legs_now = ordered && going.is_some() && {
        let (_, mbr, walk, run, sprint) = unsafe { gait_now(hook, puppet.entity) };
        walk || run || sprint || mbr >= 0.5
    };
    let say = |line: &str| if note { legs_note(hook, line) } else { log_line(hook, line) };
    match puppet.auto.judge(ordered, going.is_some(), legs_now, now) {
        legs::Turn::Wait => {}
        legs::Turn::Keep(kept) => say(&format!(
            "automatic: gait={kept} gives {name} legs here, and is kept ({})",
            legs::way_name(kept)
        )),
        legs::Turn::Next { from, to } => {
            AUTO_RUNG.fetch_max(puppet.auto.rung(), Ordering::Relaxed);
            say(&format!(
                "automatic: gait={from} gave {name} no legs in {:.1} s of walking; now gait={to} ({})",
                legs::JUDGE,
                legs::way_name(to)
            ));
        }
    }
}

/// Takes a double's guide away, and the group they were in.
unsafe fn drop_guide(hook: &Hook, double: Entity, guide: Option<Guide>) {
    let Some(guide) = guide else { return };
    unsafe {
        if let Some(group) = guide.group {
            if double.valid() {
                call(hook, id::REMOVE_PED_FROM_GROUP, &double.cells());
            }
            call(hook, id::REMOVE_GROUP, &group.cells());
        }
        delete(hook, guide.ped);
    }
}

/// LinkoArts: a double no longer in need of a guide: the one it has goes, the one being made as soon as it is.
unsafe fn leave_guide(hook: &Hook, double: Entity, puppet: &mut Puppet) {
    unsafe { drop_guide(hook, double, puppet.guide.take()) };
    if let Some(coming) = puppet.guide_coming.take() {
        leave_create(coming);
    }
}

unsafe fn set_heading(hook: &Hook, e: Entity, h: f32) {
    let [a, b] = e.cells();
    unsafe { call(hook, id::SET_ENTITY_HEADING, &[a, b, h.to_bits() as u64]) };
}

unsafe fn show_ped(hook: &Hook, e: Entity) {
    let [a, b] = e.cells();
    unsafe {
        // The game's own async create leaves a new ped invisible, and a
        // mission entity is not cleared away by the world's cleanup.
        call(hook, id::SET_ENTITY_AS_MISSION_ENTITY, &[a, b, 1, 1]);
        call(hook, id::SET_ENTITY_VISIBLE, &[a, b, 1]);
        call(hook, id::SET_ENTITY_INVINCIBLE, &[a, b, 1]);
    }
}

/// A ped that walks and a car that drives need the world to hold them: a
/// mission entity with no collision walks through the pavement, and one that
/// nothing is allowed to interrupt stands in the road instead of getting out
/// of a car's way.
unsafe fn give_body(hook: &Hook, e: Entity) {
    let [a, b] = e.cells();
    unsafe {
        call(hook, id::SET_ENTITY_COLLISION, &[a, b, 1, 1, 1]);
        call(hook, id::SET_BLOCKING_OF_NON_TEMPORARY_EVENTS, &[a, b, 1]);
    }
}

/// Lets a replicated ped play the game's own idle and walk animations on top
/// of the task it is given, so it does not stand there like a mannequin.
unsafe fn give_gait(hook: &Hook, ped: Entity) {
    let [a, b] = ped.cells();
    unsafe { call(hook, id::SET_PED_CAN_PLAY_AMBIENT_ANIMS, &[a, b, 1]) };
}

/// Whether `ped` is riding in something.  The host's car carries its own
/// driver, so its passengers must not also be drawn standing in the road.
unsafe fn riding(hook: &Hook, e: Entity) -> bool {
    let [a, b] = e.cells();
    // The native takes three flags after the ped; passing two left the third
    // reading whatever the previous call had pushed.
    unsafe { cell(hook, id::IS_PED_IN_ANY_VEHICLE, &[a, b, 0, 0, 0]) & 0xFF != 0 }
}

/// Puts `ped` in `seat` of `car`; `-1` is the driver's.
unsafe fn sit_in(hook: &Hook, ped: Entity, car: Entity, seat: i32) {
    let [a, b] = ped.cells();
    let [v, w] = car.cells();
    unsafe { call(hook, id::SET_PED_INTO_VEHICLE, &[a, b, v, w, seat as u64]) };
}

// ---- LinkoArts: riding in another player's car ------------------------------
//
// A player who gets into the copy of a friend's car (F, as into any car) is put in a passenger
// seat of it, not the driver's: the copy's driver is the friend's double, and the game would
// pull it out. The passenger then sends whose car and which seat ([`Seat`]) instead of a car of
// their own, and every other game sits its copy of the passenger in that seat: of its own car,
// for the driver; of its copy of the driver's car, for the others.

/// How long a ped sent to a passenger seat may take to sit in it before it is put there.
const BOARDING_WAIT: Duration = Duration::from_secs(5);

/// The local player on the way to a seat of another player's car: which car, which seat, since.
static BOARDING: Mutex<Option<(Entity, i32, Instant)>> = Mutex::new(None);

/// The seat `ped` sits in in `car` (`-1` the driver's), if it sits in it.
unsafe fn seat_of(hook: &Hook, ped: Entity, car: Entity) -> Option<i32> {
    let [v, w] = car.cells();
    let most = unsafe { cell(hook, id::GET_VEHICLE_MAX_NUMBER_OF_PASSENGERS, &[v, w]) } as u32 as i32;
    (-1..most.clamp(0, 15)).find(|&seat| {
        let there = unsafe { entity_of(hook, id::GET_PED_IN_VEHICLE_SEAT, &[v, w, seat as u64]) };
        there.valid() && there == ped
    })
}

/// Whether `seat` of `car` is free.
unsafe fn seat_free(hook: &Hook, car: Entity, seat: i32) -> bool {
    let [v, w] = car.cells();
    unsafe { cell(hook, id::IS_VEHICLE_SEAT_FREE, &[v, w, seat as u64]) & 0xFF != 0 }
}

/// The first free passenger seat of `car`, `wanted` first when it is one.
unsafe fn free_passenger_seat(hook: &Hook, car: Entity, wanted: Option<i32>) -> Option<i32> {
    let [v, w] = car.cells();
    let most = unsafe { cell(hook, id::GET_VEHICLE_MAX_NUMBER_OF_PASSENGERS, &[v, w]) } as u32 as i32;
    let most = most.clamp(0, 15);
    wanted
        .filter(|&s| (0..most).contains(&s))
        .into_iter()
        .chain(0..most)
        .find(|&seat| unsafe { seat_free(hook, car, seat) })
}

/// Sends `ped` to get into `seat` of `car` on its own legs (the door, the climb in).
unsafe fn enter_seat(hook: &Hook, ped: Entity, car: Entity, seat: i32) {
    let [a, b] = ped.cells();
    let [v, w] = car.cells();
    unsafe {
        call(
            hook,
            id::TASK_ENTER_VEHICLE,
            &[a, b, v, w, 10_000, seat as u64, u64::from(1.0f32.to_bits()), 1],
        )
    };
}

/// The local player, on foot, getting into the copy of another player's car: the driver's door
/// is turned into a passenger seat; one not seated in time is put in it.
unsafe fn board(hook: &Hook, ped: Entity, rides: &[Entity], now: Instant) {
    let mut boarding = BOARDING.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((car, seat, since)) = *boarding {
        if unsafe { !exists(hook, car) } || unsafe { seat_of(hook, ped, car) }.is_some() {
            *boarding = None;
        } else if now.duration_since(since) > BOARDING_WAIT {
            *boarding = None;
            if unsafe { seat_free(hook, car, seat) } {
                unsafe { sit_in(hook, ped, car, seat) };
                log_line(hook, "passenger: not in the seat in time; put in it");
            }
        }
        return;
    }
    if rides.is_empty() {
        return;
    }
    let [a, b] = ped.cells();
    let car = unsafe { entity_of(hook, id::GET_VEHICLE_PED_IS_ENTERING, &[a, b, 0]) };
    if !car.valid() || !rides.contains(&car) {
        return;
    }
    let aimed = unsafe { cell(hook, id::GET_SEAT_PED_IS_TRYING_TO_ENTER, &[a, b]) } as u32 as i32;
    if aimed >= 0 {
        // A passenger door already: the game does it, and the seat is sent once taken.
        return;
    }
    unsafe { clear_tasks(hook, ped) };
    match unsafe { free_passenger_seat(hook, car, None) } {
        Some(seat) => {
            unsafe { enter_seat(hook, ped, car, seat) };
            *boarding = Some((car, seat, now));
            log_line(hook, &format!("passenger: getting into another player's car, seat {seat}"));
        }
        None => log_line(hook, "passenger: that car has no free seat"),
    }
}

/// The car `ped` is sitting in, if it is sitting in one.
unsafe fn vehicle_in(hook: &Hook, ped: Entity) -> Option<Entity> {
    if !unsafe { riding(hook, ped) } {
        return None;
    }
    let [a, b] = ped.cells();
    let car = unsafe { entity_of(hook, id::GET_VEHICLE_PED_IS_USING, &[a, b, 0]) };
    (car.valid() && car != ped).then_some(car)
}

/// The car this player is sitting in, as it goes on the wire.
unsafe fn ride_of(hook: &Hook, ped: Entity) -> Option<Ride> {
    let car = unsafe { vehicle_in(hook, ped) }?;
    let m = unsafe { cell(hook, id::GET_ENTITY_MODEL, &car.cells()) };
    if m == 0 {
        return None;
    }
    // LinkoArts: with its pitch and roll (a hill, a bank, a jump).
    let rt = unsafe { tilt_of(hook, car) }.map(|t| t.map(|x| (x * 1000.0).round() as i16));
    Some(Ride { rt, ..Ride::at(m, unsafe { coords(hook, car) }, unsafe { heading(hook, car) }) })
}

/// LinkoArts: `GET_ENTITY_ROTATION` and `SET_ENTITY_ROTATION` (order 2: pitch, roll, yaw).
const GET_ENTITY_ROTATION: u64 = 0x3CD3_4B70_1F63_5079;
const SET_ENTITY_ROTATION: u64 = 0x0121_BBE1_6337_CEB2;
/// Whether this game's rotations are what they are taken for ([`crate::sync::Turns`]).
static TURNS: Mutex<crate::sync::Turns> = Mutex::new(crate::sync::Turns::new());

/// A car's pitch and roll, radians, once its rotations have been seen to agree with its heading.
unsafe fn tilt_of(hook: &Hook, car: Entity) -> Option<[f32; 2]> {
    let [a, b] = car.cells();
    let h = unsafe { heading(hook, car) };
    let ret = unsafe { call(hook, GET_ENTITY_ROTATION, &[a, b, 2]) };
    if ret.is_null() {
        return None;
    }
    let r = unsafe { unpack([*ret, *ret.add(1)]) };
    TURNS.lock().ok()?.seen(r, h)
}

/// Turns a car the way `d` faces, with its pitch and roll when both games know them; left alone
/// when it is that way already.
unsafe fn turn_car(hook: &Hook, car: Entity, d: &Drawn) {
    let off = shortest_angle(d.h - unsafe { heading(hook, car) }).abs();
    if let Some([pitch, roll]) = d.tilt
        && let Some(own) = unsafe { tilt_of(hook, car) }
    {
        if off > 0.01 || (pitch - own[0]).abs() > 0.02 || (roll - own[1]).abs() > 0.02 {
            let [a, b] = car.cells();
            let [xy, z] = pack([pitch, roll, shortest_angle(d.h)]);
            unsafe { call(hook, SET_ENTITY_ROTATION, &[a, b, xy, z, 2, 1]) };
        }
        return;
    }
    if off > 0.01 {
        unsafe { set_heading(hook, car, d.h) };
    }
}

/// Turns a replicated car's engine over, so it idles, revs and sounds like the
/// car it is instead of a parked shape.
unsafe fn start_engine(hook: &Hook, car: Entity) {
    let [v, w] = car.cells();
    unsafe { call(hook, id::SET_VEHICLE_ENGINE_ON, &[v, w, 1, 1, 0]) };
}

/// `TASK_GO_STRAIGHT_TO_COORD`: the ped walks to the packet's position on its
/// own legs, so its locomotion plays.  The speed is a move-blend ratio, not
/// metres per second: 1 is a walk, 2 a jog, 3 a run.
unsafe fn task_walk(hook: &Hook, ped: Entity, to: [f32; 3], speed: f32) {
    let [a, b] = ped.cells();
    let blend = (speed / 1.4).clamp(0.5, 3.0);
    unsafe {
        call(
            hook,
            id::TASK_GO_STRAIGHT_TO_COORD,
            &[
                a,
                b,
                u64::from(to[0].to_bits()),
                u64::from(to[1].to_bits()),
                u64::from(to[2].to_bits()),
                u64::from(blend.to_bits()),
                3_000, // how long the walk may take, in game time
                0,
                0,
                u64::from(0.5f32.to_bits()),
                u64::from(0.5f32.to_bits()),
                0,
            ],
        );
    }
}

/// What the game's own traffic drives like (`786603`: normal, no shortcuts
/// through walls, obeying the road).
const DRIVING_STYLE: u64 = 786_603;

/// `TASK_VEHICLE_DRIVE_TO_COORD`: the seated driver drives the car to the
/// packet's position, so the wheels, the engine and the suspension are the
/// game's rather than a shape sliding over the tarmac.
unsafe fn task_drive(hook: &Hook, driver: Entity, car: Entity, to: [f32; 3], speed: f32) {
    let [a, b] = driver.cells();
    let [v, w] = car.cells();
    let xy = (to[0].to_bits() as u64) | ((to[1].to_bits() as u64) << 32);
    let zw = u64::from(to[2].to_bits());
    unsafe {
        call(
            hook,
            id::TASK_VEHICLE_DRIVE_TO_COORD,
            &[
                a,
                b,
                v,
                w,
                xy,
                zw,
                u64::from(speed.clamp(1.0, 30.0).to_bits()),
                0,
                0, // this vehicle's own model
                DRIVING_STYLE,
                u64::from(3.0f32.to_bits()), // how close it stops
                u64::from(0.0f32.to_bits()), // no straight-line shortcut
            ],
        );
    }
}

/// Deletes any entity: a ped, a vehicle, what this mod made.
unsafe fn delete(hook: &Hook, e: Entity) {
    if !e.valid() {
        return;
    }
    let mut reference = e;
    unsafe {
        call(hook, id::DELETE_ENTITY, &[&mut reference as *mut Entity as u64]);
    }
}

// ---- Reading the world around us -------------------------------------------
//
// `GET_PED_NEARBY_PEDS` / `_VEHICLES` do not fill the buffer they are given:
// they write a pointer to the game's own managed array in its first cell.
// Kerosene read that layout in game on 2026-12-02 — element count at qword 2,
// then 16-byte entity references from qword 5 — and every reference is checked
// with `DOES_ENTITY_EXIST` before it is used.
unsafe fn scan_managed(hook: &Hook, native: u64, who: Entity, third: Option<u64>) -> Option<Vec<Entity>> {
    /// The game writes this buffer 16 bytes at a time.
    #[repr(align(16))]
    struct Aligned([u64; 8]);
    let mut buf = Aligned([0u64; 8]);
    let at = buf.0.as_mut_ptr() as u64;
    let [a, b] = who.cells();
    let mut cells = vec![a, b, at];
    if let Some(arg) = third {
        cells.push(arg);
    }
    unsafe { call(hook, native, &cells) };
    let array = buf.0[0];
    if array == 0 || !unsafe { readable(array, 0x30) } {
        return None;
    }
    // LinkoArts: the header and the list are each checked once, then read plainly: `rd64` asked
    // the system again for every cell, two calls per ped or car of the street.
    let count = unsafe { ((array + 16) as *const u64).read_unaligned() };
    if count > 512 {
        return None;
    }
    if count == 0 {
        return Some(Vec::new());
    }
    if !unsafe { readable(array + 0x28, count as usize * 16) } {
        return None;
    }
    let mut out = Vec::new();
    for i in 0..count {
        let a = unsafe { ((array + 0x28 + i * 16) as *const u64).read_unaligned() };
        let b = unsafe { ((array + 0x28 + i * 16 + 8) as *const u64).read_unaligned() };
        let e = Entity { a, b };
        if e.valid() {
            out.push(e);
        }
    }
    Some(out)
}

/// The nearest peds the game knows around `at`, sampled on a ring: what the
/// scan falls back to when the managed list cannot be read at all.  An empty
/// list is an answer; a list that is not there is not, which is the difference
/// this exists for.
unsafe fn closest_peds(hook: &Hook, at: [f32; 3], radius: f32, out: &mut Vec<Entity>) {
    let r = radius * 0.6;
    for i in -1..8 {
        let mut p = at;
        if i >= 0 {
            let a = i as f32 * 0.785_398_2;
            p[0] += r * a.cos();
            p[1] += r * a.sin();
        }
        let [xy, z] = pack(p);
        let mut found = [0u64; 2];
        let ok = unsafe {
            cell(
                hook,
                id::GET_CLOSEST_PED,
                &[
                    xy,
                    z,
                    u64::from((radius * 0.5).to_bits()),
                    1,
                    1,
                    found.as_mut_ptr() as u64,
                    0,
                    0,
                    0,
                    0,
                ],
            )
        };
        let e = Entity { a: found[0], b: found[1] };
        if ok & 0xFF != 0 && e.valid() && !out.contains(&e) {
            out.push(e);
        }
    }
}

/// The nearest vehicles around `at`, the same way.
unsafe fn closest_vehicles(hook: &Hook, at: [f32; 3], radius: f32, out: &mut Vec<Entity>) {
    let r = radius * 0.6;
    for i in -1..8 {
        let mut p = at;
        if i >= 0 {
            let a = i as f32 * 0.785_398_2;
            p[0] += r * a.cos();
            p[1] += r * a.sin();
        }
        let [xy, z] = pack(p);
        // 70: the flags ViceMenu passes, the only ones checked in game.
        let car = unsafe {
            entity_of(
                hook,
                id::GET_CLOSEST_VEHICLE,
                &[xy, z, u64::from((radius * 0.5).to_bits()), 0, 70],
            )
        };
        if car.valid() && !out.contains(&car) {
            out.push(car);
        }
    }
}

/// What one entity is, as it goes on the wire: its model, where it is, what it
/// has in its hands and how much health it has left.  A vehicle has neither of
/// the last two.
unsafe fn seen_of(hook: &Hook, e: Entity) -> entities::Seen {
    let model = unsafe { cell(hook, id::GET_ENTITY_MODEL, &e.cells()) };
    let vehicle = unsafe { cell(hook, id::IS_ENTITY_A_VEHICLE, &e.cells()) } & 0xFF != 0;
    let (w, hp) = if vehicle {
        (0, 0)
    } else {
        (unsafe { weapon_of(hook, e) }, unsafe { health(hook, e) })
    };
    entities::Seen {
        m: model,
        p: unsafe { coords(hook, e) },
        h: unsafe { heading(hook, e) },
        k: if vehicle { entities::VEHICLE } else { entities::PED },
        w,
        hp,
        ..entities::Seen::default()
    }
}

/// The peds and vehicles around `ped`, nearest first, within `cfg.ent_radius`.
/// Other players' peds are left out: they are drawn as their own puppets, and
/// so is the car the local player is in -- it is not the world's to hand out.
unsafe fn nearby(hook: &Hook, ped: Entity, cfg: &Config, skip: &[Entity]) -> Vec<entities::Seen> {
    let mut out: Vec<entities::Seen> = Vec::new();
    let here = unsafe { coords(hook, ped) };
    let own = unsafe { vehicle_in(hook, ped) };
    let radius = cfg.ent_radius.clamp(20.0, 300.0);
    let mut found: Vec<Entity> = Vec::new();
    for (native, third) in [
        (id::GET_PED_NEARBY_PEDS, Some((-1i64) as u64)),
        (id::GET_PED_NEARBY_VEHICLES, None),
    ] {
        match unsafe { scan_managed(hook, native, ped, third) } {
            Some(list) => found.extend(list),
            None if native == id::GET_PED_NEARBY_PEDS => {
                unsafe { closest_peds(hook, here, radius, &mut found) }
            }
            None => unsafe { closest_vehicles(hook, here, radius, &mut found) },
        }
    }
    let mut taken: Vec<Entity> = Vec::new();
    for e in found {
        if out.len() >= MAX_REMOTE {
            break;
        }
        if e == ped || Some(e) == own || taken.contains(&e) || !unsafe { exists(hook, e) } {
            continue;
        }
        // What this mod made for the other players is not this world's:
        // sending a puppet back would draw a second copy of it over there.
        if skip.contains(&e) {
            continue;
        }
        let a_ped = unsafe { cell(hook, id::IS_ENTITY_A_PED, &e.cells()) } & 0xFF != 0;
        let a_vehicle = unsafe { cell(hook, id::IS_ENTITY_A_VEHICLE, &e.cells()) } & 0xFF != 0;
        if !a_ped && !a_vehicle {
            continue;
        }
        if a_ped && unsafe { cell(hook, id::IS_PED_A_PLAYER, &e.cells()) } & 0xFF != 0 {
            continue;
        }
        // A ped the host's world is driving is drawn by the car around it,
        // not on its own: the car brings its own driver with it.
        if a_ped && unsafe { riding(hook, e) } {
            continue;
        }
        let seen = unsafe { seen_of(hook, e) };
        if seen.m == 0 || apart(here, seen.p) > radius {
            continue;
        }
        taken.push(e);
        out.push(seen);
    }
    out.sort_by(|a, b| {
        apart(here, a.p).total_cmp(&apart(here, b.p))
    });
    out.truncate(MAX_REMOTE);
    out
}

/// The most entities one neighbourhood can carry: the packet has to stay
/// small, and a client has to be able to draw them.
const MAX_REMOTE: usize = 24;

/// How often a client's own street is swept, and the most taken at once (a
/// deletion is not free, and a whole street at once is a hitch).
const SWEEP_EVERY: Duration = Duration::from_millis(500);
/// LinkoArts: 3, not 6: each one is a delete the game does in the pass (a pass of 170 ms was a stutter).
const SWEEP_MOST: usize = 3;
/// How often the log says what the sweeps found.
const SWEEP_NOTE: Duration = Duration::from_secs(10);
/// How many cars the player has driven are remembered as the player's own.
const MINE_MOST: usize = 8;
/// The host's street as drawn here reaches this far past the outermost thing
/// the host sent, and is never less than [`STREET_LEAST`] in radius, in metres.
const STREET_MARGIN: f32 = 15.0;
const STREET_LEAST: f32 = 40.0;

/// Where the host's street is drawn on a client: the circle (centre and
/// radius, on the ground plane) around what the host last sent.  Only there
/// is the client's own street taken away: anywhere else nothing of the host's
/// would stand in its place, and the client would be left an empty city.
fn host_street(spots: &[[f32; 3]]) -> Option<([f32; 2], f32)> {
    if spots.is_empty() || spots.iter().flatten().any(|v| !v.is_finite()) {
        return None;
    }
    let n = spots.len() as f32;
    let centre = [spots.iter().map(|p| p[0]).sum::<f32>() / n, spots.iter().map(|p| p[1]).sum::<f32>() / n];
    let reach = spots
        .iter()
        .map(|p| ((p[0] - centre[0]).powi(2) + (p[1] - centre[1]).powi(2)).sqrt())
        .fold(0.0f32, f32::max);
    Some((centre, (reach + STREET_MARGIN).max(STREET_LEAST)))
}

/// Whether `p` is on that street.
fn on_street(street: ([f32; 2], f32), p: [f32; 3]) -> bool {
    let (centre, radius) = street;
    ((p[0] - centre[0]).powi(2) + (p[1] - centre[1]).powi(2)).sqrt() <= radius
}

/// The engine's population types that are its own random street life: GTA V's
/// permanent, parked, patrol, scenario and ambient kinds.  7 is a mission's
/// own, which is also what anything a script made reads as: this mod's
/// puppets, Kerosene's bodyguards and spawns, a story mission's cast.
const RANDOM_POPULATION: std::ops::RangeInclusive<u32> = 1..=5;

/// Takes the game's own pedestrians and traffic off a client's street, a few
/// at a time: the per-frame density natives of [`quiet_city`] only hold on the
/// frames the mod runs on, which under larp and VIctory is not all of them, so
/// the client's city kept filling in beside the host's and it drew both.
/// Only the engine's random population goes, and only on `street`, where the
/// host's is drawn in its place (see [`host_street`]); `keep` (what this mod
/// made, and the cars the player has driven), the player, the car the player
/// is in, whoever rides in a car that stays, other players, and anything a
/// script or a mission owns are left alone.  Returns how many it took, and
/// the census by population type of what is around the player.
unsafe fn sweep_city(
    hook: &Hook,
    ped: Entity,
    radius: f32,
    keep: &[Entity],
    street: ([f32; 2], f32),
) -> (usize, [u16; 9]) {
    let mut census = [0u16; 9];
    if !ped.valid() {
        return (0, census);
    }
    let here = unsafe { coords(hook, ped) };
    let own = unsafe { vehicle_in(hook, ped) };
    let mut found: Vec<Entity> = Vec::new();
    for (native, third) in [
        (id::GET_PED_NEARBY_PEDS, Some((-1i64) as u64)),
        (id::GET_PED_NEARBY_VEHICLES, None),
    ] {
        match unsafe { scan_managed(hook, native, ped, third) } {
            Some(list) => found.extend(list),
            None if native == id::GET_PED_NEARBY_PEDS => unsafe { closest_peds(hook, here, radius, &mut found) },
            None => unsafe { closest_vehicles(hook, here, radius, &mut found) },
        }
    }
    let mut taken = 0;
    let mut seen: Vec<Entity> = Vec::new();
    for e in found {
        if e == ped || Some(e) == own || keep.contains(&e) || seen.contains(&e) || !unsafe { exists(hook, e) } {
            continue;
        }
        seen.push(e);
        let cells = e.cells();
        let a_ped = unsafe { cell(hook, id::IS_ENTITY_A_PED, &cells) } & 0xFF != 0;
        let a_vehicle = unsafe { cell(hook, id::IS_ENTITY_A_VEHICLE, &cells) } & 0xFF != 0;
        if !a_ped && !a_vehicle {
            continue;
        }
        if a_ped && unsafe { cell(hook, id::IS_PED_A_PLAYER, &cells) } & 0xFF != 0 {
            continue;
        }
        // Whoever rides with the player stays, and so does whoever rides in
        // a car that is kept.
        if a_ped
            && let Some(car) = unsafe { vehicle_in(hook, e) }
            && (Some(car) == own || keep.contains(&car))
        {
            continue;
        }
        let at = unsafe { coords(hook, e) };
        if apart(here, at) > radius {
            continue;
        }
        let kind = unsafe { cell(hook, id::GET_ENTITY_POPULATION_TYPE, &cells) } as u32;
        census[(kind as usize).min(8)] += 1;
        if !RANDOM_POPULATION.contains(&kind) || !on_street(street, at) || taken >= SWEEP_MOST {
            continue;
        }
        // As Kerosene deletes one (tested there): ours first, then gone by
        // its own native, and by the generic one if that left it standing.
        let mut reference = e;
        unsafe {
            call(hook, id::SET_ENTITY_AS_MISSION_ENTITY, &[cells[0], cells[1], 1, 1]);
            let native = if a_ped { id::DELETE_PED } else { id::DELETE_VEHICLE };
            call(hook, native, &[&mut reference as *mut Entity as u64]);
            if exists(hook, e) {
                delete(hook, e);
            }
        }
        taken += 1;
    }
    (taken, census)
}

/// Holds the game's own pedestrians and traffic at zero for this frame, so a
/// client draws the host's street instead of a second copy of its own.  The
/// natives are per-frame: stop calling them and the city comes back on its own.
unsafe fn quiet_city(hook: &Hook) {
    let zero = u64::from(0.0f32.to_bits());
    unsafe {
        call(hook, id::SET_PED_DENSITY_MULTIPLIER_THIS_FRAME, &[zero]);
        call(hook, id::SET_SCENARIO_PED_DENSITY_MULTIPLIER_THIS_FRAME, &[zero]);
        call(hook, id::SET_VEHICLE_DENSITY_MULTIPLIER_THIS_FRAME, &[zero]);
        call(hook, id::SET_RANDOM_VEHICLE_DENSITY_MULTIPLIER_THIS_FRAME, &[zero]);
    }
}

fn apart(a: [f32; 3], b: [f32; 3]) -> f32 {
    let (dx, dy, dz) = (a[0] - b[0], a[1] - b[1], a[2] - b[2]);
    (dx * dx + dy * dy + dz * dz).sqrt()
}

// ---- The game's own ped create ---------------------------------------------
//
// ViceHook's `spawnPed` finds the calling script program through the game's TLS
// block at gs:[0x58][16]. On this build the game keeps it on another slot, so
// the call comes back FALSE every time (Kerosene ran into the same wall and
// wrote the sequence itself, `src/spawn.cpp`). This is that sequence, for the
// one build ViceHook supports: find the program on any TLS slot, take the ped
// create-task token of its type table, call the game's async create native,
// hold the task, wait for status 5, read the entity out of it and let go.
// Nothing is hooked and nothing is allocated: the mod stays a guest.
mod create {
    use super::*;

    /// The game's PE timestamp: the only build ViceHook supports (1.0.2.1).
    const BUILD: u32 = 1_794_606_036;
    /// The engine's strong-handle helpers (Kerosene's numbers, build 1.0.2.1).
    const PIN_RVA: u64 = 0x381_A110;
    const UNPIN_RVA: u64 = 0x205_D410;
    /// The ped and vehicle create-task types, and the game's async create
    /// natives (Kerosene's `spawn.cpp`, read off build 1.0.2.1).
    const PED_TASK: u64 = 0x50C4_00F3_3D4A_0D55;
    const VEHICLE_TASK: u64 = 0xB160_382E_3F59_FF92;
    const CREATE_PED: u64 = 0x84FA_C91E_D5FE_7B56;
    const CREATE_VEHICLE: u64 = 0xE964_9529_58DE_F7B3;
    /// A create still running after this is left held, never released.
    const MAX_FRAMES: u32 = 300;
    /// LinkoArts: and one looked at once a pass, after this long: while the world was still coming
    /// off a slow disk a double took minutes, and giving up after 300 passes began another beside
    /// it (22.12).
    const LONGEST: Duration = Duration::from_secs(90);

    type FnStrong = unsafe extern "system" fn(*mut u64, *mut c_void);
    type FnGameBase = unsafe extern "system" fn() -> *mut c_void;

    /// The game's image base, through ViceHook's own `getGameBase`: the game is
    /// not this process's main module, so the module list cannot find it.
    /// 0 when the export is not there.
    pub(super) unsafe fn game_base() -> u64 {
        let name: Vec<u16> = "ViceHook.dll".encode_utf16().chain(Some(0)).collect();
        let module = unsafe { GetModuleHandleW(name.as_ptr()) };
        if module.is_null() {
            return 0;
        }
        let Ok(symbol) = CString::new("getGameBase") else {
            return 0;
        };
        let found = unsafe { GetProcAddress(module, symbol.as_ptr() as *const u8) };
        if found.is_null() {
            return 0;
        }
        let ask: FnGameBase = unsafe { std::mem::transmute(found) };
        (unsafe { ask() }) as u64
    }

    /// Where the game image is, which TLS slot its script program lives on and
    /// the create-task token: learned once, then reused for every spawn.
    pub struct Spawner {
        image: Option<(u64, u64)>,
        slot: i32,
        token: Option<(u64, u32)>,
        vehicle_token: Option<(u64, u32)>,
        /// LinkoArts: what this pass of the fiber has created ([`Spawner::room`]).
        this_pass: u32,
    }

    /// LinkoArts: the most copies of the host's street a pass creates. A create costs the
    /// game a few milliseconds; a street that came in at once (16 peds in one packet) made
    /// one pass take 170 ms, a stutter every second or so on a client (`load: ... the
    /// longest 170 ms`). The rest come on the next passes, a frame or two later.
    pub const STREET_SPAWNS_A_PASS: u32 = 2;

    /// LinkoArts: a create under way (the game's task held), or one already done.
    pub enum Pending {
        Task { holder: [u64; 4], handle: u32, since: Instant },
        Ready(Entity),
    }

    impl Default for Spawner {
        fn default() -> Spawner {
            Spawner::new()
        }
    }

    impl Spawner {
        pub fn new() -> Spawner {
            Spawner { image: None, slot: -1, token: None, vehicle_token: None, this_pass: 0 }
        }

        /// LinkoArts: a new pass of the fiber: nothing created in it yet.
        pub fn new_pass(&mut self) {
            self.this_pass = 0;
        }

        /// LinkoArts: whether this pass may still create a copy of the host's street.
        pub fn room(&self) -> bool {
            self.this_pass < STREET_SPAWNS_A_PASS
        }

        /// A ped of `key` at `p`: the game's own create path, else ViceHook's.
        pub fn ped(&mut self, hook: &Hook, key: u64, p: [f32; 3], heading: f32) -> Result<Entity, String> {
            self.this_pass += 1;
            match unsafe { self.create(hook, key, p, heading) } {
                Ok(entity) => Ok(entity),
                Err(why) => {
                    let mut entity = Entity::default();
                    let ok = unsafe { (hook.spawn_ped)(key, Vec3::at(p), heading, &mut entity) };
                    if ok != 0 && entity.valid() {
                        Ok(entity)
                    } else {
                        Err(why)
                    }
                }
            }
        }

        unsafe fn create(&mut self, hook: &Hook, key: u64, p: [f32; 3], heading: f32) -> Result<Entity, String> {
            let task = unsafe { self.launch_ped(hook, key, p, heading) }?;
            unsafe { self.finish(hook, task) }
        }

        /// LinkoArts: a ped's create started and left to run: [`Spawner::poll`] it once a pass.
        /// A pass that waited for it frame by frame (`finish`) lasted 200-800 ms on a client
        /// copying a host's street (`load: ... street in 829.7 ms`).
        pub fn start_ped(&mut self, hook: &Hook, key: u64, p: [f32; 3], heading: f32) -> Result<Pending, String> {
            self.this_pass += 1;
            match unsafe { self.launch_ped(hook, key, p, heading) }.and_then(|task| unsafe { self.hold(task) }) {
                Ok(pending) => Ok(pending),
                Err(why) => {
                    let mut entity = Entity::default();
                    let ok = unsafe { (hook.spawn_ped)(key, Vec3::at(p), heading, &mut entity) };
                    if ok != 0 && entity.valid() { Ok(Pending::Ready(entity)) } else { Err(why) }
                }
            }
        }

        /// LinkoArts: a vehicle's create started and left to run, as [`Spawner::start_ped`].
        pub fn start_vehicle(&mut self, hook: &Hook, key: u64, p: [f32; 3], heading: f32) -> Result<Pending, String> {
            self.this_pass += 1;
            let task = unsafe { self.launch_vehicle(hook, key, p, heading) }?;
            unsafe { self.hold(task) }
        }

        /// LinkoArts: a started create looked at once, however long it has run: `None` while it does.
        pub fn look(&mut self, pending: &mut Pending) -> Option<Result<Entity, String>> {
            match pending {
                Pending::Ready(entity) => Some(Ok(*entity)),
                Pending::Task { .. } => unsafe { self.check(pending) },
            }
        }

        /// LinkoArts: a started create looked at once: `None` while it runs.
        pub fn poll(&mut self, pending: &mut Pending) -> Option<Result<Entity, String>> {
            match pending {
                Pending::Ready(entity) => Some(Ok(*entity)),
                Pending::Task { since, .. } if since.elapsed() >= LONGEST => {
                    // Releasing a running task corrupted the heap in ViceHook's tests: left held.
                    Some(Err(format!("not done after {} s", LONGEST.as_secs())))
                }
                Pending::Task { .. } => unsafe { self.check(pending) },
            }
        }

        unsafe fn launch_ped(&mut self, hook: &Hook, key: u64, p: [f32; 3], heading: f32) -> Result<u64, String> {
            let Some((lo, _)) = (unsafe { self.image() }) else {
                return Err("the game image was not found".into());
            };
            let pe = unsafe { rd32(lo + 0x3C) } as u64;
            let build = unsafe { rd32(lo + pe + 8) };
            if build != BUILD {
                return Err(format!("build {build} has no create table"));
            }
            let program = unsafe { self.program() };
            if program == 0 {
                return Err("no script program on any TLS slot".into());
            }
            let token = unsafe { self.token(program) };
            if token == 0 {
                return Err("this script program has no ped task type".into());
            }
            // The cells the game's own scripts pass (Kerosene's spawn.cpp):
            // model, position (two cells), heading, three flags, -15793149 as a
            // u32, two zero cells, then the type token.
            let mut cells = [0u64; 14];
            cells[0] = key;
            cells[1] = u64::from(p[0].to_bits()) | (u64::from(p[1].to_bits()) << 32);
            cells[2] = u64::from(p[2].to_bits());
            cells[3] = u64::from(heading.to_bits());
            cells[4] = 1;
            cells[6] = 1;
            cells[9] = u64::from((-15_793_149i32) as u32);
            cells[10] = 1;
            cells[13] = u64::from(token);
            unsafe { (hook.native_init)(CREATE_PED) };
            for cell in cells {
                unsafe { (hook.native_push)(cell) };
            }
            let ret = unsafe { (hook.native_call)() };
            Ok(if ret.is_null() { 0 } else { unsafe { *ret } })
        }

        /// Holds the task, waits for it to finish and takes the entity out.
        unsafe fn finish(&mut self, hook: &Hook, task: u64) -> Result<Entity, String> {
            let mut pending = unsafe { self.hold(task) }?;
            for _ in 0..MAX_FRAMES {
                if let Some(done) = unsafe { self.check(&mut pending) } {
                    return done;
                }
                unsafe { (hook.script_wait)(0) };
            }
            // Releasing a running task corrupted the heap in ViceHook's tests:
            // leave it held.
            Err(format!("not done after {MAX_FRAMES} frames"))
        }

        /// The task held (a strong handle), to be looked at until it is done.
        unsafe fn hold(&mut self, task: u64) -> Result<Pending, String> {
            if task == 0 || !unsafe { readable(task, 0x40) } {
                return Err("the create native returned no task".into());
            }
            let Some((lo, _)) = (unsafe { self.image() }) else {
                return Err("the game image was not found".into());
            };
            let pin: FnStrong = unsafe { std::mem::transmute(lo + PIN_RVA) };
            let mut holder = [0u64; 4];
            unsafe { pin(holder.as_mut_ptr(), task as *mut c_void) };
            let handle = holder[0] as u32;
            if handle == 0 {
                return Err("the task could not be held".into());
            }
            Ok(Pending::Task { holder, handle, since: Instant::now() })
        }

        /// The held task looked at once: its entity (and the task let go) when it is done.
        unsafe fn check(&mut self, pending: &mut Pending) -> Option<Result<Entity, String>> {
            let Pending::Task { holder, handle, .. } = pending else {
                return None;
            };
            let (lo, _) = (unsafe { self.image() })?;
            let at = unsafe { self.resolve(*handle) };
            if at == 0 || !unsafe { readable(at, 0x40) } || (unsafe { rd64(at + 16) } >> 16) & 0xFF != 5 {
                return None;
            }
            let unpin: FnStrong = unsafe { std::mem::transmute(lo + UNPIN_RVA) };
            let error = unsafe { rd64(at + 32) };
            let entity = Entity { a: unsafe { rd64(at + 40) }, b: unsafe { rd64(at + 48) } };
            unsafe { unpin(holder.as_mut_ptr(), std::ptr::null_mut()) };
            *pending = Pending::Ready(Entity::default());
            Some(if error != 0 {
                Err("the game refused it".into())
            } else if entity.valid() {
                Ok(entity)
            } else {
                Err("the task finished with no entity".into())
            })
        }

        /// Where the task's object is now: a strong handle moves with the GC.
        unsafe fn resolve(&mut self, handle: u32) -> u64 {
            if self.slot < 0 {
                return 0;
            }
            let block = unsafe { rd64(teb() + u64::from(self.slot as u32) * 8) };
            if block == 0 {
                return 0;
            }
            let heap = unsafe { rd64(block + 0x1470) };
            if heap == 0 {
                return 0;
            }
            let slots = unsafe { rd64(heap + 0x1610) };
            let stride = unsafe { rd32(heap + 0x161C) } as u64;
            if slots == 0 || stride == 0 {
                return 0;
            }
            let found = unsafe { rd64(slots + u64::from((handle >> 4) & 0xFF_FFFF) * stride) };
            found & 0x00FF_FFFF_FFFF_FFFF
        }

        /// The script program of the calling fiber, on whichever TLS slot it is.
        unsafe fn program(&mut self) -> u64 {
            if self.slot >= 0
                && let Some(program) = unsafe { self.program_via(self.slot) }
            {
                return program;
            }
            for slot in 0..128 {
                if let Some(program) = unsafe { self.program_via(slot) } {
                    self.slot = slot;
                    return program;
                }
            }
            0
        }

        unsafe fn program_via(&mut self, slot: i32) -> Option<u64> {
            let (lo, hi) = (unsafe { self.image() })?;
            let block = unsafe { rd64(teb() + u64::from(slot as u32) * 8) };
            let context = if block == 0 { 0 } else { unsafe { rd64(block + 0x1478) } };
            let vtable = if context == 0 { 0 } else { unsafe { rd64(context) } };
            if vtable < lo || vtable >= hi {
                return None;
            }
            let fourth = unsafe { rd64(vtable + 0x20) };
            if fourth < lo || fourth >= hi {
                return None;
            }
            let ask: unsafe extern "system" fn(u64) -> u64 = unsafe { std::mem::transmute(fourth) };
            let program = unsafe { ask(context) };
            if program == 0 {
                return None;
            }
            let count = unsafe { rd32(program + 0x144) };
            if count == 0 || count > 64 || !unsafe { readable(rd64(program + 0x148), 24) } {
                return None;
            }
            Some(program)
        }

        /// The ped create-task token, cached per program: the table is big.
        unsafe fn token(&mut self, program: u64) -> u32 {
            if let Some((cached, token)) = self.token
                && cached == program
            {
                return token;
            }
            let token = unsafe { token_of(program, PED_TASK) };
            if token != 0 {
                self.token = Some((program, token));
            }
            token
        }

        /// Where the game image is, read from its PE header.  The base is
        /// ViceHook's: this process's main module is the hook host
        /// (`victory.exe`), whose PE stamp is not the game's, so asking the
        /// module list what the main module is points at the wrong image and
        /// every RVA below (and the build gate) would be read there.
        unsafe fn image(&mut self) -> Option<(u64, u64)> {
            if let Some(range) = self.image {
                return Some(range);
            }
            let base = unsafe { game_base() };
            if base == 0 {
                return None;
            }
            let pe = unsafe { rd32(base + 0x3C) } as u64;
            if pe == 0 {
                return None;
            }
            let size = unsafe { rd32(base + pe + 0x18 + 0x38) } as u64;
            if size == 0 {
                return None;
            }
            let range = (base, base + size);
            self.image = Some(range);
            Some(range)
        }

        /// A vehicle of `key` at `p`, through the game's own async create.
        pub fn vehicle(&mut self, hook: &Hook, key: u64, p: [f32; 3], heading: f32) -> Result<Entity, String> {
            self.this_pass += 1;
            unsafe { self.new_vehicle(hook, key, p, heading) }
        }

        unsafe fn new_vehicle(&mut self, hook: &Hook, key: u64, p: [f32; 3], heading: f32) -> Result<Entity, String> {
            let task = unsafe { self.launch_vehicle(hook, key, p, heading) }?;
            unsafe { self.finish(hook, task) }
        }

        unsafe fn launch_vehicle(&mut self, hook: &Hook, key: u64, p: [f32; 3], heading: f32) -> Result<u64, String> {
            let Some((lo, _)) = (unsafe { self.image() }) else {
                return Err("the game image was not found".into());
            };
            let pe = unsafe { rd32(lo + 0x3C) } as u64;
            let stamp = unsafe { rd32(lo + pe + 8) };
            if stamp != BUILD {
                return Err(format!("this build has no create table ({stamp:08X})"));
            }
            let program = unsafe { self.program() };
            if program == 0 {
                return Err("no script program on any TLS slot".into());
            }
            let token = unsafe { self.token_for(program, VEHICLE_TASK) };
            if token == 0 {
                return Err("this script program has no vehicle task type".into());
            }
            // Kerosene's cells for a vehicle (spawn.cpp): model, two zeros, -1
            // in the high half, position, heading, 0x10100, two zeros, -1.0f
            // in the high half, two zeros, then the type token.
            let mut cells = [0u64; 14];
            cells[0] = key;
            cells[3] = 0xFFFF_FFFF_0000_0000;
            cells[4] = u64::from(p[0].to_bits()) | (u64::from(p[1].to_bits()) << 32);
            cells[5] = u64::from(p[2].to_bits());
            cells[6] = u64::from(heading.to_bits());
            cells[7] = 0x0100_0100;
            cells[10] = 0xBF80_0000_0000_0000;
            cells[13] = u64::from(token);
            unsafe { (hook.native_init)(CREATE_VEHICLE) };
            for cell in cells {
                unsafe { (hook.native_push)(cell) };
            }
            let ret = unsafe { (hook.native_call)() };
            Ok(if ret.is_null() { 0 } else { unsafe { *ret } })
        }

        /// The vehicle create-task token, cached per program like the ped one.
        unsafe fn token_for(&mut self, program: u64, hash: u64) -> u32 {
            if hash == PED_TASK {
                return unsafe { self.token(program) };
            }
            if let Some((cached, token)) = self.vehicle_token
                && cached == program
            {
                return token;
            }
            let token = unsafe { token_of(program, hash) };
            if token != 0 {
                self.vehicle_token = Some((program, token));
            }
            token
        }

        /// Puts `item` (a weapon's hash) in `ped`'s inventory: the game's own
        /// item give, which is the one that reaches a story character's ped.
        /// The block and the cells are Kerosene's `giveItemRaw`, and the last
        /// cell is landing 0 -- equip it if there is room on the body.
        pub fn give(&mut self, hook: &Hook, ped: Entity, item: u32) -> Result<(), String> {
            if item == 0 {
                return Err("no weapon to give".into());
            }
            let program = unsafe { self.program() };
            if program == 0 {
                return Err("no script program on any TLS slot".into());
            }
            let token = unsafe { self.token_for(program, VEHICLE_TASK) };
            if token == 0 {
                return Err("this script program has no task type".into());
            }
            let [a, b] = ped.cells();
            // Kerosene's cells, in its order: the two zero qwords at the head
            // of the block, the item, its count (1, `-1` in the high half), the
            // reason the game's scripts use, then the landing.
            let cells = [
                a,
                b,
                0,
                0,
                u64::from(item),
                1 | (0xFFFF_FFFFu64 << 32),
                0xE4DF_46D5u64 << 32,
                1,
                0,
                u64::from(token),
            ];
            unsafe { (hook.native_init)(id::GIVE_ITEM_TO_PED) };
            for cell in cells {
                unsafe { (hook.native_push)(cell) };
            }
            let ret = unsafe { (hook.native_call)() };
            let task = if ret.is_null() { 0 } else { unsafe { *ret } };
            unsafe { self.settle(hook, task, "item give") }
        }

        /// Holds a task, waits for the game to have finished it, and lets it go:
        /// the same dance as a create, without an entity to read out.
        unsafe fn settle(&mut self, hook: &Hook, task: u64, what: &str) -> Result<(), String> {
            if task == 0 || !unsafe { readable(task, 0x40) } {
                return Err(format!("the {what} returned no task"));
            }
            let Some((lo, _)) = (unsafe { self.image() }) else {
                return Err("the game image was not found".into());
            };
            let pin: FnStrong = unsafe { std::mem::transmute(lo + PIN_RVA) };
            let unpin: FnStrong = unsafe { std::mem::transmute(lo + UNPIN_RVA) };
            let mut holder = [0u64; 4];
            unsafe { pin(holder.as_mut_ptr(), task as *mut c_void) };
            let handle = holder[0] as u32;
            if handle == 0 {
                return Err(format!("the {what} could not be held"));
            }
            for _ in 0..MAX_FRAMES {
                let at = unsafe { self.resolve(handle) };
                if at != 0 && unsafe { readable(at, 0x40) } {
                    let status = (unsafe { rd64(at + 16) } >> 16) & 0xFF;
                    if status >= 5 {
                        unsafe { unpin(holder.as_mut_ptr(), std::ptr::null_mut()) };
                        return if status == 5 {
                            Ok(())
                        } else {
                            Err(format!("the {what} failed (status {status})"))
                        };
                    }
                }
                unsafe { (hook.script_wait)(0) };
            }
            Err(format!("the {what} was still running"))
        }
    }

    /// The create-task token of `hash` in the script program's type table.
    unsafe fn token_of(program: u64, hash: u64) -> u32 {
        let table = unsafe { rd64(program + 0x148) };
        let count = unsafe { rd32(program + 0x144) };
        for index in 0..count.min(64) {
            let entry = table + u64::from(index) * 24;
            if !unsafe { readable(entry, 24) } {
                break;
            }
            let records = unsafe { rd64(rd64(entry) + 0x30) };
            let first = unsafe { rd32(entry + 0x10) };
            let end = unsafe { rd32(entry + 0x14) };
            if records == 0 || end <= first || end - first > 200_000 {
                continue;
            }
            let mut at = first;
            while at < end {
                let n = (end - at).min(1024);
                let block = records + u64::from(at - first) * 136;
                if !unsafe { readable(block, n as usize * 136) } {
                    break;
                }
                for t in 0..n {
                    if unsafe { rd64(block + u64::from(t) * 136 + 0x10) } == hash {
                        return at + t;
                    }
                }
                at += n;
            }
        }
        0
    }

    /// The game's TLS block of this OS thread: fibers move between threads at
    /// WAIT, so it is read every time rather than kept.
    fn teb() -> u64 {
        let block: u64;
        unsafe {
            std::arch::asm!("mov {}, qword ptr gs:[0x58]", out(reg) block, options(nostack, readonly));
        }
        block
    }
}

/// Whether every page of `p..p+n` is committed and readable.
///
/// LinkoArts: asked of the working set (`QueryWorkingSetEx`, about a microsecond for up to
/// [`PAGES_ASKED`] pages), not of `VirtualQuery`: that one walks the page tables to the end of
/// the region to say its size, and in the game's region of gigabytes one call took 13 ms (2 GB)
/// to 45 ms (6 GB). The read of our own body made 15 of them once a second, 90-185 ms of the
/// script thread, a stutter every second online (the coordinator's analysis of 15.12). A page
/// not in the working set (paged out, or never there) is still asked of `VirtualQuery`.
unsafe fn readable(p: u64, n: usize) -> bool {
    if p < 0x1_0000 {
        return false;
    }
    let Some(end) = p.checked_add(n as u64) else {
        return false;
    };
    let mut page = p & !0xFFF;
    // A region `VirtualQuery` has said readable, to its end: the pages before it are not asked again.
    let mut known_to = 0u64;
    while page < end {
        let count = (end.saturating_sub(page).div_ceil(0x1000) as usize).min(PAGES_ASKED);
        let mut asked = [PageAsked { page: 0, attributes: 0 }; PAGES_ASKED];
        for (k, a) in asked.iter_mut().take(count).enumerate() {
            a.page = page + k as u64 * 0x1000;
        }
        let size = (count * std::mem::size_of::<PageAsked>()) as u32;
        if unsafe { K32QueryWorkingSetEx(GetCurrentProcess(), asked.as_mut_ptr().cast(), size) } == 0 {
            return unsafe { readable_by_regions(page, end) };
        }
        for a in &asked[..count] {
            if a.page < known_to {
                continue;
            }
            match page_readable(a.attributes) {
                Some(true) => {}
                Some(false) => return false,
                None => match unsafe { region_readable_to(a.page) } {
                    Some(to) => known_to = to,
                    None => return false,
                },
            }
        }
        page += count as u64 * 0x1000;
    }
    true
}

/// How many pages one `QueryWorkingSetEx` is asked about.
const PAGES_ASKED: usize = 64;

/// Every protection that allows a read, and those that forbid it whatever else is set.
const PAGE_READS: u32 = 0xEE;
const PAGE_GUARD_OR_NONE: u32 = 0x100 | 0x01;

/// The protection of every page of `p..p+n` as the working set says it (`QueryWorkingSetEx`, about a
/// microsecond); `None` when one is not in it or the range is long (then `VirtualQuery` is asked).
unsafe fn working_set_protect(p: u64, n: usize) -> Option<Vec<u32>> {
    let end = p.checked_add(n as u64)?;
    let first = p & !0xFFF;
    let count = end.saturating_sub(first).div_ceil(0x1000) as usize;
    if p < 0x1_0000 || count == 0 || count > PAGES_ASKED {
        return None;
    }
    let mut asked = [PageAsked { page: 0, attributes: 0 }; PAGES_ASKED];
    for (k, a) in asked.iter_mut().take(count).enumerate() {
        a.page = first + k as u64 * 0x1000;
    }
    let size = (count * std::mem::size_of::<PageAsked>()) as u32;
    if unsafe { K32QueryWorkingSetEx(GetCurrentProcess(), asked.as_mut_ptr().cast(), size) } == 0 {
        return None;
    }
    asked[..count].iter().map(|a| (a.attributes & 1 == 1).then_some(((a.attributes >> 4) & 0x7FF) as u32)).collect()
}

/// What the working set says of a page: readable or not when it is in it (`Valid`), `None` when it
/// is not (then it is asked of `VirtualQuery`).
fn page_readable(attributes: u64) -> Option<bool> {
    if attributes & 1 == 0 {
        return None;
    }
    let protect = ((attributes >> 4) & 0x7FF) as u32;
    Some(protect & PAGE_GUARD_OR_NONE == 0 && protect & PAGE_READS != 0)
}

/// The end of the readable, committed region `page` is in, from `VirtualQuery`; `None` when it is not.
unsafe fn region_readable_to(page: u64) -> Option<u64> {
    const MEM_COMMIT: u32 = 0x1000;
    let mut info = std::mem::MaybeUninit::<MemoryBasicInformation>::zeroed();
    let got = unsafe { VirtualQuery(page as *const c_void, info.as_mut_ptr(), std::mem::size_of::<MemoryBasicInformation>()) };
    let info = unsafe { info.assume_init() };
    if got == 0 || info.state != MEM_COMMIT || info.protect & PAGE_GUARD_OR_NONE != 0 || info.protect & PAGE_READS == 0 {
        return None;
    }
    let next = (info.base as u64).saturating_add(info.region_size as u64);
    Some(if next > page { next } else { page.saturating_add(0x1000) })
}

/// `p..end` asked of `VirtualQuery` alone, a region at a time.
unsafe fn readable_by_regions(p: u64, end: u64) -> bool {
    let mut page = p & !0xFFF;
    while page < end {
        match unsafe { region_readable_to(page) } {
            Some(next) => page = next,
            None => return false,
        }
    }
    true
}

unsafe fn rd64(p: u64) -> u64 {
    if unsafe { readable(p, 8) } {
        unsafe { (p as *const u64).read_unaligned() }
    } else {
        0
    }
}

unsafe fn rd32(p: u64) -> u32 {
    if unsafe { readable(p, 4) } {
        unsafe { (p as *const u32).read_unaligned() }
    } else {
        0
    }
}

// ---- Guns, rounds and what they take off -----------------------------------
//
// A shot is the one thing in this mod that cannot wait for the state packet: a
// burst is faster than ten packets a second, and a bullet that arrives with the
// next packet lands where the player was, not where they are.  So a round is an
// event of its own, sent the moment the trigger goes down, carrying the line the
// shooter's own game would trace -- muzzle, impact, weapon, damage.  Every other
// game fires that same round in its own world: the bullet, its flight, its
// impact and its damage are then the game's own, not a drawing of somebody
// else's, and they hit the copy of whatever the round went through.

/// The shortest gap between two rounds of one trigger hold: with `IS_PED_SHOOTING`
/// held down for a whole burst, this is what keeps one round from being sent
/// once a frame instead of once a shot.
const SHOT_GAP: Duration = Duration::from_millis(55);

/// How many of the other players' rounds are fired per pass, so a lobby whose
/// packets arrived all at once cannot stall the frame.
const MAX_REPLAY: usize = 24;

/// How fast a replicated round flies, in metres per second.  The game's own
/// bullets are faster than a frame, and this is the speed its scripts pass.
const BULLET_SPEED: f32 = 300.0;

/// What one round takes off when the game says nothing about its group.
const DEFAULT_DAMAGE: i32 = 22;

/// One round's damage, by the group the game itself puts the weapon in
/// (`GET_WEAPONTYPE_GROUP` answers `joaat("GROUP_…")`, Kerosene checked it in
/// game).  A shotgun is on the high side because one event is one blast; the
/// melee groups fire nothing at all.
const WEAPON_GROUPS: [(&str, i32); 11] = [
    ("GROUP_PISTOL", 18),
    ("GROUP_REVOLVER", 32),
    ("GROUP_SMG", 14),
    ("GROUP_RIFLE", 24),
    ("GROUP_REPEATER", 34),
    ("GROUP_MG", 20),
    ("GROUP_SHOTGUN", 55),
    ("GROUP_SNIPER", 80),
    ("GROUP_HEAVY", 90),
    ("GROUP_THROWN", 60),
    ("GROUP_MELEE", 0),
];

/// The game's 32-bit name hash: what a weapon's group is stored as.
fn joaat(name: &str) -> u32 {
    let mut hash = 0u32;
    for byte in name.bytes() {
        hash = hash.wrapping_add(u32::from(byte.to_ascii_lowercase()));
        hash = hash.wrapping_add(hash << 10);
        hash ^= hash >> 6;
    }
    hash = hash.wrapping_add(hash << 3);
    hash ^= hash >> 11;
    hash.wrapping_add(hash << 15)
}

/// A Vector3 as the natives take it: x and y in one cell, z in the next.
fn pack(p: [f32; 3]) -> [u64; 2] {
    [
        u64::from(p[0].to_bits()) | (u64::from(p[1].to_bits()) << 32),
        u64::from(p[2].to_bits()),
    ]
}

fn unpack(cells: [u64; 2]) -> [f32; 3] {
    [
        f32::from_bits(cells[0] as u32),
        f32::from_bits((cells[0] >> 32) as u32),
        f32::from_bits(cells[1] as u32),
    ]
}

/// The weapon in a ped's hands, as a hash (`0` when bare-handed).
unsafe fn weapon_of(hook: &Hook, ped: Entity) -> u32 {
    let [a, b] = ped.cells();
    let mut out = [0u64; 2];
    let at = out.as_mut_ptr() as u64;
    unsafe { call(hook, id::GET_CURRENT_PED_WEAPON, &[a, b, at, 0, 0]) };
    (out[0] & 0xFFFF_FFFF) as u32
}

/// The gun a player has in hand and whether they are firing it, as the state
/// packet carries them.
unsafe fn gun_of(hook: &Hook, ped: Entity) -> Gun {
    let [a, b] = ped.cells();
    let shooting = unsafe { cell(hook, id::IS_PED_SHOOTING, &[a, b]) } & 0xFF != 0;
    Gun { w: unsafe { weapon_of(hook, ped) }, sg: shooting, ..Gun::default() }
}

/// The way an entity is facing: the line its shot goes down.
unsafe fn forward(hook: &Hook, e: Entity) -> [f32; 3] {
    let [a, b] = e.cells();
    let ret = unsafe { call(hook, id::GET_ENTITY_FORWARD_VECTOR, &[a, b]) };
    if ret.is_null() {
        return [1.0, 0.0, 0.0];
    }
    unsafe { unpack([*ret, *ret.add(1)]) }
}

/// Where a line from `from` to `to` first hits something, ignoring `ignore`.
unsafe fn probe(hook: &Hook, from: [f32; 3], to: [f32; 3], ignore: Entity) -> Option<[f32; 3]> {
    unsafe { probe_what(hook, from, to, ignore) }.map(|(p, _)| p)
}

/// [`probe`], and what was hit: no entity for the map.
unsafe fn probe_what(hook: &Hook, from: [f32; 3], to: [f32; 3], ignore: Entity) -> Option<([f32; 3], Entity)> {
    let [fxy, fz] = pack(from);
    let [txy, tz] = pack(to);
    let [ia, ib] = ignore.cells();
    let handle = unsafe {
        cell(
            hook,
            id::START_SHAPE_TEST_LOS,
            &[fxy, fz, txy, tz, (-1i64) as u64, ia, ib, 7],
        )
    };
    if handle == 0 {
        return None;
    }
    let mut hit = [0u64; 2];
    let mut end = [0u64; 2];
    let mut normal = [0u64; 2];
    let mut entity = [0u64; 2];
    let status = unsafe {
        cell(
            hook,
            id::GET_SHAPE_TEST_RESULT,
            &[
                handle,
                hit.as_mut_ptr() as u64,
                end.as_mut_ptr() as u64,
                normal.as_mut_ptr() as u64,
                entity.as_mut_ptr() as u64,
                0,
            ],
        )
    };
    // 2 is "complete": 0 is still running, 1 is nothing in the way.
    if status != 2 || hit[0] & 0xFF == 0 {
        return None;
    }
    Some((unpack(end), Entity { a: entity[0], b: entity[1] }))
}

/// What one round of `weapon` takes off, from the game's own weapon group.
unsafe fn damage_of(hook: &Hook, weapon: u32) -> i32 {
    if weapon == 0 {
        return 0;
    }
    let group = unsafe { cell(hook, id::GET_WEAPONTYPE_GROUP, &[u64::from(weapon)]) } as u32;
    damage_in_group(group)
}

/// One round's damage for a weapon group hash.
fn damage_in_group(group: u32) -> i32 {
    for (name, damage) in WEAPON_GROUPS {
        if joaat(name) == group {
            return damage;
        }
    }
    DEFAULT_DAMAGE
}

/// The round this game would fire right now: from the chest, down the way the
/// player is facing, to whatever the game's own line probe finds there.
unsafe fn aimed_shot(hook: &Hook, ped: Entity, gun: Gun) -> Shot {
    let at = unsafe { coords(hook, ped) };
    let f = unsafe { forward(hook, ped) };
    let muzzle = [at[0] + f[0] * 0.6, at[1] + f[1] * 0.6, at[2] + 1.15];
    let far = [
        muzzle[0] + f[0] * 120.0,
        muzzle[1] + f[1] * 120.0,
        muzzle[2] + f[2] * 120.0,
    ];
    let end = unsafe { probe(hook, muzzle, far, ped) }.unwrap_or(far);
    Shot::new(gun.w, muzzle, end, unsafe { damage_of(hook, gun.w) })
}

/// Fires one round of another player's in this world, ignoring the puppet that
/// stands for them (a bullet must not be stopped by the sender's own double).
unsafe fn shoot_bullet(hook: &Hook, shot: Shot, ignore: Entity) {
    let [oxy, oz] = pack(shot.o);
    let [pxy, pz] = pack(shot.p);
    let [ia, ib] = ignore.cells();
    unsafe {
        call(
            hook,
            id::SHOOT_BULLET,
            &[
                oxy,
                oz,
                pxy,
                pz,
                u64::from(shot.dm as u32),
                0,
                u64::from(shot.w),
                0,
                0,
                1,
                u64::from(BULLET_SPEED.to_bits()),
                1,
                ia,
                ib,
                0,
                0,
            ],
        );
    }
}

/// Fires the rounds the other players fired, here.  A round whose weapon this
/// game does not know, or that takes nothing off, is dropped: a bullet is the
/// game's, and a hash it cannot fire is not one.
unsafe fn replay_shots(hook: &Hook, shared: &Shared, puppets: &HashMap<String, Puppet>, me: Entity) {
    let feet = if me.valid() { Some(unsafe { coords(hook, me) }) } else { None };
    let explosions = CONFIG.get().is_some_and(|c| c.explosions);
    for (from, mut shot) in shared.take_shots().into_iter().take(MAX_REPLAY) {
        // LinkoArts: a grenade that went off in its thrower's game goes off here; its throw,
        // which an older mod fires as a round, is left to that.
        if explosions && shot.ex.is_some() {
            unsafe { world_sync::explode(hook, &shot, feet) };
            continue;
        }
        if explosions && shot.th {
            continue;
        }
        if shot.w == 0 || shot.dm <= 0 {
            continue;
        }
        // LinkoArts: a round passing by us takes nothing off here: the shooter's game says what
        // it took (`crate::fight`), so nobody is hurt twice.
        if feet.is_some_and(|f| crate::fight::passes_by(f, shot.o, shot.p)) {
            shot.dm = 0;
        }
        let ignore = puppets
            .get(&from)
            .map(|puppet| puppet.entity)
            .unwrap_or_default();
        unsafe { shoot_bullet(hook, shot, ignore) };
    }
}

// ---- LinkoArts: players hurting each other (`crate::fight`) ---------------------------------

static FIGHT: Mutex<Option<Fight>> = Mutex::new(None);
/// LinkoArts: the RP places in the world (`places_act`).
static PLACES: Mutex<Option<places_act::PlacesAct>> = Mutex::new(None);
/// LinkoArts: the players' names over their heads (`tags_act`).
static TAGS: Mutex<Option<tags_act::TagsAct>> = Mutex::new(None);
/// LinkoArts: RP ranks seen in the world: over cars, and the service cars' look (`ranks_act`).
static RANKS: Mutex<Option<ranks_act::RanksAct>> = Mutex::new(None);
/// LinkoArts: the RP convoy, led and seated by the police (`convoy_act`).
static CONVOY: Mutex<Option<convoy_act::ConvoyAct>> = Mutex::new(None);
/// LinkoArts: a car's nitro (`nitro_act`).
static NITRO: Mutex<Option<nitro_act::NitroAct>> = Mutex::new(None);
/// LinkoArts: the RP's public buildings (`halls_act`).
static HALLS: Mutex<Option<halls_act::HallsAct>> = Mutex::new(None);
/// LinkoArts: a garage's car, its look and place (`garage_act`).
static GARAGE: Mutex<Option<garage_act::GarageAct>> = Mutex::new(None);
/// LinkoArts: the police's tools: the kit, a service car's light bar and spotlight (`police_act`).
static POLICE: Mutex<Option<police_act::PoliceAct>> = Mutex::new(None);
/// LinkoArts: handcuffs by hand (`cuffs_act`).
static CUFFS: Mutex<Option<cuffs_act::CuffsAct>> = Mutex::new(None);
/// LinkoArts: the police on duty on the map (`colleagues_act`).
static COLLEAGUES: Mutex<Option<colleagues_act::ColleaguesAct>> = Mutex::new(None);
/// LinkoArts: the RP's emotes (`emote_act`).
static EMOTES: Mutex<Option<emote_act::EmoteAct>> = Mutex::new(None);
/// LinkoArts: the RP server's fires, burning for real (`fire_act`).
static FIRES: Mutex<Option<fire_act::FireAct>> = Mutex::new(None);
/// LinkoArts: EMS deeper: hurts told, injuries shown (`ems_act`).
static EMS: Mutex<Option<ems_act::EmsAct>> = Mutex::new(None);
/// LinkoArts: the black market's weapons on an RP server (`crime_act`).
static CRIME: Mutex<Option<crime_act::CrimeAct>> = Mutex::new(None);
/// LinkoArts: who stands at RP places (the arrival guide).
static NPCS: Mutex<Option<npc_act::NpcAct>> = Mutex::new(None);
/// LinkoArts: a civil job's work vehicle and repairs (`jobcar_act`).
static JOBCAR: Mutex<Option<jobcar_act::JobCarAct>> = Mutex::new(None);
/// LinkoArts: the city's taxi passenger (`taxi_act`).
static TAXI: Mutex<Option<taxi_act::TaxiAct>> = Mutex::new(None);
/// LinkoArts: the RP voice's places, its line and a call (`voice_act`).
static VOICE: Mutex<Option<voice_act::VoiceAct>> = Mutex::new(None);

/// The copies made hurtable, the last hit on us (who, when), whether we were dead.
#[derive(Default)]
struct Fight {
    armed: HashMap<String, Entity>,
    last_hit: Option<(String, Instant)>,
    dead: bool,
    told: u32,
}

/// Shows a line in the game's corner.
unsafe fn tell(hook: &Hook, line: &str) {
    if let Some(notify) = hook.notify
        && let Ok(text) = CString::new(line.replace('\0', ""))
    {
        unsafe { notify(text.as_ptr() as *const u8) };
    }
}

impl Fight {
    #[allow(clippy::too_many_arguments)]
    unsafe fn tick(
        &mut self,
        hook: &Hook,
        shared: &Shared,
        cfg: &Config,
        me: Entity,
        puppets: &mut HashMap<String, Puppet>,
        peers: &[(String, crate::share::Peer)],
        now: Instant,
    ) {
        use crate::fight::{COPY_HEALTH, KILL_WINDOW_SECS, hit_size, kill_line};
        self.armed.retain(|uid, _| puppets.contains_key(uid));
        let my_car = if me.valid() { unsafe { vehicle_in(hook, me) } } else { None };
        let weapon = if me.valid() { unsafe { weapon_of(hook, me) } } else { 0 };
        for (uid, peer) in peers {
            let Some(puppet) = puppets.get_mut(uid) else { continue };
            let e = puppet.entity;
            if !e.valid() || puppet.ride.is_some() {
                continue;
            }
            let [a, b] = e.cells();
            // A copy just made: hurtable, with health to spare, not thrown about by hits.
            if self.armed.get(uid) != Some(&e) {
                self.armed.insert(uid.clone(), e);
                unsafe {
                    call(hook, id::SET_ENTITY_INVINCIBLE, &[a, b, 0]);
                    call(hook, id::SET_PED_MAX_HEALTH, &[a, b, COPY_HEALTH as u64]);
                    call(hook, id::SET_ENTITY_HEALTH, &[a, b, COPY_HEALTH as u64, 0, 0, 0, 0]);
                    call(hook, id::SET_PED_CAN_RAGDOLL, &[a, b, 0]);
                    call(hook, id::CLEAR_ENTITY_LAST_DAMAGE_ENTITY, &[a, b]);
                }
                continue;
            }
            let down = unsafe { dead_or_dying(hook, e) };
            // The player died in their game: their copy falls here; back on their feet, a new copy.
            if !peer.alive {
                if !down {
                    unsafe { call(hook, id::SET_ENTITY_HEALTH, &[a, b, 0, 0, 0, 0, 0]) };
                }
                continue;
            }
            if down {
                unsafe { delete(hook, e) };
                puppet.entity = Entity::default();
                puppet.retry = now;
                self.armed.remove(uid);
                continue;
            }
            let hp = unsafe { health(hook, e) };
            if hp >= COPY_HEALTH {
                continue;
            }
            // What this copy lost, and whether this player did it (a gun, fists, a car).
            let [ma, mb] = me.cells();
            let damaged_by = |by: [u64; 2]| unsafe { cell(hook, id::HAS_ENTITY_BEEN_DAMAGED_BY_ENTITY, &[a, b, by[0], by[1], 1, 1]) } & 0xFF != 0;
            let by_me = me.valid() && damaged_by([ma, mb]) || my_car.is_some_and(|car| damaged_by(car.cells()));
            unsafe {
                call(hook, id::SET_ENTITY_HEALTH, &[a, b, COPY_HEALTH as u64, 0, 0, 0, 0]);
                call(hook, id::CLEAR_ENTITY_LAST_DAMAGE_ENTITY, &[a, b]);
            }
            let lost = COPY_HEALTH - hp.max(0);
            if self.told < 20 {
                self.told += 1;
                log_line(hook, &format!("fight: {}'s copy lost {lost}, by us: {by_me}", peer.name));
            }
            if cfg.pvp
                && by_me
                && let Some(dm) = hit_size(lost)
            {
                shared.hit(uid, dm, weapon);
            }
        }
        // Hits on us from the other players' games.
        let alive_now = me.valid() && !unsafe { dead_or_dying(hook, me) };
        for (from, dm, _weapon) in shared.take_hurts() {
            if !cfg.pvp || !alive_now {
                continue;
            }
            let hp = unsafe { health(hook, me) };
            let by = puppets.get(&from).map(|p| p.entity).unwrap_or_default();
            let [ma, mb] = me.cells();
            let [ba, bb] = by.cells();
            unsafe { call(hook, id::SET_ENTITY_HEALTH, &[ma, mb, (hp - dm).max(0) as u64, ba, bb, 0, 0]) };
            self.last_hit = Some((from, now));
        }
        // Our death: put down to whoever hit us last, and told to everyone.
        let dead = me.valid() && !alive_now;
        if dead && !self.dead
            && let Some((by, at)) = self.last_hit.take()
            && now.duration_since(at) <= Duration::from_secs(KILL_WINDOW_SECS)
        {
            shared.killed_by(&by);
            let name = peers.iter().find(|(u, _)| *u == by).map(|(_, p)| p.name.clone()).unwrap_or(by);
            unsafe { tell(hook, &kill_line(&name, "", false, true)) };
        }
        self.dead = dead;
        // Kills elsewhere in the lobby.
        let mine = shared.self_uid();
        for (by, victim) in shared.take_kill_feed() {
            if victim == mine {
                continue; // already told
            }
            let name_of = |uid: &str| peers.iter().find(|(u, _)| u == uid).map(|(_, p)| p.name.clone()).unwrap_or_else(|| "?".into());
            unsafe { tell(hook, &kill_line(&name_of(&by), &name_of(&victim), by == mine, false)) };
        }
    }
}

/// Gives a puppet the weapon the player it stands for is carrying, and puts it
/// in its hands.  `true` once the game has taken it.
unsafe fn arm_puppet(hook: &Hook, spawner: &mut create::Spawner, ped: Entity, weapon: u32) -> bool {
    if weapon == 0 || !ped.valid() {
        return false;
    }
    if spawner.give(hook, ped, weapon).is_err() {
        return false;
    }
    let [a, b] = ped.cells();
    let ammo = unsafe { cell(hook, id::GET_PED_AMMO_TYPE, &[a, b, u64::from(weapon)]) } as u32;
    if ammo != 0 {
        unsafe { call(hook, id::SET_PED_AMMO, &[a, b, u64::from(ammo), 999, 0]) };
    }
    unsafe { call(hook, id::SET_CURRENT_PED_WEAPON, &[a, b, u64::from(weapon), 1, 0, 0, 0, 0]) };
    true
}

/// Puts a ped's health where the host's game says it is: what makes a copy of
/// the host's ped fall over when the host's does.
unsafe fn set_health(hook: &Hook, e: Entity, hp: i32) {
    let [a, b] = e.cells();
    unsafe {
        call(
            hook,
            id::SET_ENTITY_HEALTH,
            &[a, b, u64::from(hp.max(0) as u32), 0, 0, 0, 0],
        )
    };
}

/// Lets a ped take damage: a copy of the host's ped is not the invincible
/// mission entity a player's puppet is.
unsafe fn damageable(hook: &Hook, e: Entity) {
    let [a, b] = e.cells();
    unsafe { call(hook, id::SET_ENTITY_INVINCIBLE, &[a, b, 0]) };
}

/// What this game fires while the trigger is held.
#[derive(Debug)]
struct Gunplay {
    /// When the last round was sent, so a held trigger is not one round a frame.
    last: Instant,
}

impl Gunplay {
    fn new() -> Gunplay {
        Gunplay { last: Instant::now() - SHOT_GAP }
    }

    /// Sends this game's round when the trigger is down, and nothing while it
    /// is not: `IS_PED_SHOOTING` is a state, the round is the edge of it.
    unsafe fn fire(&mut self, hook: &Hook, shared: &Shared, ped: Entity, gun: Gun, now: Instant) {
        if gun.w == 0 || !gun.sg || now.duration_since(self.last) < SHOT_GAP {
            return;
        }
        let status = shared.status();
        if !status.enabled || !status.connected {
            return;
        }
        self.last = now;
        let mut shot = unsafe { aimed_shot(hook, ped, gun) };
        // LinkoArts: a grenade's own explosion follows (`world_sync`): a mod that draws it
        // fires nothing for the throw.
        shot.th = CONFIG.get().is_some_and(|c| c.explosions) && unsafe { world_sync::thrown(hook, gun.w) };
        shared.fire(shot);
    }
}

// ---- The mod's own state ---------------------------------------------------

static HOOK: OnceLock<Hook> = OnceLock::new();
/// LinkoArts: this copy's module, for the fiber a hot reload gives it ([`let_go_of_world`]).
static MODULE: AtomicUsize = AtomicUsize::new(0);
/// LinkoArts: what this copy has in the world (the other players' doubles and their cars, the
/// copies of their spawns and of the host's street), as of the fiber's last frame: what
/// [`let_go_of_world`] removes when a newer copy takes over.
static OURS: Mutex<Vec<Entity>> = Mutex::new(Vec::new());
/// LinkoArts: the veil over a fresh place (`crate::veil`).
static VEIL: Mutex<Option<veil_act::VeilAct>> = Mutex::new(None);
static SHARED: OnceLock<Arc<Shared>> = OnceLock::new();
static CONFIG: OnceLock<Config> = OnceLock::new();
static LIVE: OnceLock<Arc<Live>> = OnceLock::new();
static HUD: AtomicBool = AtomicBool::new(true);
/// LinkoArts: the same on an RP server, where the line is hidden till its key is pressed (the owner, 22.12).
static HUD_RP: AtomicBool = AtomicBool::new(false);

/// The status line's switch here.
fn hud_switch() -> &'static AtomicBool {
    if crate::rp::is_rp() { &HUD_RP } else { &HUD }
}
/// LinkoArts: draw each player's name above their head (`names` in settings.ini, read again
/// whenever the file changes).
static NAMES: AtomicBool = AtomicBool::new(true);

/// The key held down to show the player list, as a virtual-key code (`0`: no
/// key).  Set from `players_key` when the mod boots.
static LIST_KEY: AtomicU32 = AtomicU32::new(0);
/// The key that hides and shows the status line (`hud_key`, F8 by default).
static HUD_KEY: AtomicU32 = AtomicU32::new(0x77);
static LAST_NOTE: Mutex<String> = Mutex::new(String::new());
static LAST_SPAWN: Mutex<String> = Mutex::new(String::new());

// ---- Making a puppet move itself ------------------------------------------
//
// A puppet that is only placed every packet slides: the model has no gait.  The
// engine animates what it moves itself, so a replicated ped is given a walk task
// to the packet's position and a replicated car is given a driver and a drive
// task -- the packets steer instead of carrying.  Placement is what is left for
// what the game cannot walk its way out of: a teleport, a ped stuck behind a
// wall, a car that ended up where a driver cannot get out of.

/// How far a walking puppet may be from the packet's position before it is put
/// there: past this, walking the error away would take longer than hiding it.
const WALK_RESYNC: f32 = 8.0;
/// How far a packet must have moved before the ped is tasked again: one task per
/// packet restarts the gait ten times a second, which reads as a stutter.
const WALK_STEP: f32 = 1.5;
/// The shortest time between two walk tasks.
const WALK_COMMAND: Duration = Duration::from_millis(500);
/// How far past the peer a double's walk is aimed: it must never arrive, or it
/// stands at the end of a finished task.  Long, too, because a walk of a metre
/// is one the engine does not start.
const STRIDE_AHEAD: f32 = 60.0;
/// A walk is given again when less than this is left of it: a double that
/// reaches the far point stands there with its task finished.
const STRIDE_LEFT: f32 = 24.0;
/// The shortest time between two walk tasks: a task given again restarts the
/// gait, so a double is never re-aimed more often than this.
const STRIDE_PAUSE: Duration = Duration::from_millis(300);
/// A peer who has turned this far (radians) is walking somewhere else.
const STRIDE_TURN: f32 = 0.45;
/// A walk in a straight line is given again well before the task's own time
/// limit (`20_000` ms, the time the earlier engines warp a ped to its target
/// after).
const STRIDE_RENEW: Duration = Duration::from_secs(8);
/// `gait=4`: how far a double on its own legs may stray before it is put back.
const LOOSE_GAP: f32 = 1.0;

/// The locomotion state `gait=2` and `3` force for a pace.
fn motion_of(pace: Pace) -> u64 {
    match pace {
        Pace::Walk => id::MOTION_WALK,
        Pace::Run => id::MOTION_RUN,
        Pace::Sprint => id::MOTION_SPRINT,
    }
}

/// The walk a double was last given: its gait, the way it goes (the angle of
/// its velocity on the ground) and when, so it is given again only for cause.
struct Stride {
    pace: Pace,
    way: f32,
    at: Instant,
    /// The far point it is aimed at.
    to: [f32; 3],
}

// ---- The legs test ---------------------------------------------------------
//
// `legs_test=1`: a double of our own, with no lobby and nothing dialled, that
// walks, runs and sprints a line in front of the player while the mod goes
// through every way of giving a double legs (`legs::TOUR`), one lap each.  The
// screen says which way is on; `ViceHook.log` says what the engine made of it.

/// How far the player may go from the line before it is laid again (where they
/// next stand still).
const LEGS_REACH: f32 = 12.0;
/// How far the ground under the lines may be from the ground under the player:
/// the copies are drawn at the player's height, so past it they float (off a
/// deck) or sink (up a slope).
const LEGS_FLAT: f32 = 0.6;
/// How often the ground along the lines is sampled, in metres.
const LEGS_SAMPLE: f32 = 2.0;
/// The far copy's model: a gang member's, the one Kerosene's own bodyguards
/// are made of -- and they follow the player on a movement task.  Beside the
/// near copy (the model other players are drawn with), it tells a model that
/// will not walk from a way of walking it that does not work.
const LEGS_STREET_MODEL: &str = "g_m_m_guardia_00";
/// How long the player must have stood still for a line to be laid, and how
/// many steps they must have taken before the first one.
const LEGS_REST: Duration = Duration::from_millis(1500);
const LEGS_STEPS: u32 = 4;

struct LegsTest {
    line: Option<legs::Anchor>,
    /// The second line, a little further out, for the far copy.
    far: Option<legs::Anchor>,
    /// The probe of the line in use, and when the tour began after it: until
    /// then the copies stand at the ends of their lines.
    probe: Probe,
    tour_from: Option<Instant>,
    /// How many lines have been laid: part of the double's id, so a new line
    /// is a new double and not the old one dragged across the map.
    laid: u32,
    /// When the line in use was laid: the test starts again with each line.
    began: Instant,
    /// Where the player last stood, and since when: a line is laid in front of
    /// a player who is standing, not one running or driving past.
    rest: Option<[f32; 3]>,
    rest_since: Instant,
    /// How many steps the player has been seen to take on foot.  A line waits
    /// for a few: a ped that has only ever stood still is a loading screen.
    steps: u32,
    /// The lap last written to the log.
    lap: Option<u32>,
    /// Why the last spot was refused, while the player still stands on it.
    refused: Option<String>,
}

impl LegsTest {
    fn new(now: Instant) -> LegsTest {
        LegsTest {
            line: None,
            far: None,
            probe: Probe::new(0, now, &legs::SHORT_TRIALS),
            tour_from: None,
            laid: 0,
            began: now,
            rest: None,
            rest_since: now,
            steps: 0,
            lap: None,
            refused: None,
        }
    }

    /// The ids the two test doubles go by among the peers.
    fn uid(&self) -> String {
        format!("legs-test-{}", self.laid)
    }

    fn uid_far(&self) -> String {
        format!("legs-test-{}-b", self.laid)
    }

    /// Where each copy stands while the probe runs (the first packet of its
    /// line), and where its trials send it: `(uid, start, heading, point)`.
    fn copies(&self) -> Vec<(String, [f32; 3], f32, [f32; 3])> {
        let mut out = Vec::new();
        for (uid, anchor, mirror) in [(self.uid(), self.line, false), (self.uid_far(), self.far, true)] {
            let Some(anchor) = anchor else { continue };
            let (start, h, _) = anchor.packet_on(0.0, mirror);
            let s = if mirror { legs::LINE } else { 0.0 };
            let (point, _) = anchor.pose(legs::trial_reach(s), 1.0);
            out.push((uid, start, h, point));
        }
        out
    }
}

// ---- The probe ---------------------------------------------------------------
//
// Before the tour, each of the probe's trials is given to the two copies (the last
// to a pedestrian of the street), which stand at the ends of their lines and
// are not placed while it runs; what the engine made of each is written to the
// legs test's log, one line per ped, and the copies are put back on their
// spots between two trials.

/// How long the probe waits for both copies before it runs with one.
const PROBE_WAIT: Duration = Duration::from_secs(8);
/// How long the copies stand before the first order: a ped is not given an
/// order in the frames it is being made in.
const PROBE_SETTLE: Duration = Duration::from_secs(1);
/// How long it waits for any copy before it gives up and lets the tour run.
const PROBE_GIVE_UP: Duration = Duration::from_secs(25);
/// Where the probe looks for a pedestrian of the street, around the player.
const STREET_REACH: f32 = 60.0;
/// The follow trial's offsets from the player (right, forward), near copy and
/// far copy: behind them, one on each side, as Kerosene lays out its guards.
const FOLLOW_OFFSETS: [[f32; 2]; 2] = [[-1.2, -1.5], [1.2, -1.5]];

/// One ped in a trial.
struct Trialled {
    /// The copy's id among the peers; empty for the street's pedestrian.
    uid: String,
    name: &'static str,
    ped: Entity,
    tally: legs::Tally,
}

struct Probe {
    /// The line it is for (`LegsTest::laid`), and the trials it gives.
    laid: u32,
    trials: &'static [legs::Trial],
    /// When it began waiting for the copies, when they were all there (or
    /// the wait for the second one ran out), and when it began giving orders.
    since: Instant,
    ready: Option<Instant>,
    began: Option<Instant>,
    /// The trial on, by index, and the peds in it.
    on: Option<usize>,
    peds: Vec<Trialled>,
    /// Whether this trial's statuses a second in have been read.
    later: bool,
    done: bool,
}

impl Probe {
    fn new(laid: u32, now: Instant, trials: &'static [legs::Trial]) -> Probe {
        Probe {
            laid,
            trials,
            since: now,
            ready: None,
            began: None,
            on: None,
            peds: Vec::new(),
            later: false,
            done: false,
        }
    }

    /// The trial on and how far into it, for the screen.
    fn showing(&self, now: Instant) -> Option<(usize, f32)> {
        let began = self.began?;
        if self.done {
            return None;
        }
        legs::trial_at(now.duration_since(began).as_secs_f32(), self.trials.len())
    }
}

/// A pedestrian of the street near `p` to give the walk order to: on foot,
/// alive, not a player, not a mission entity (Kerosene's bodyguards and this
/// mod's doubles are), and with flat, open ground [`legs::TRIAL_REACH`] metres
/// away from it in some direction.  The point is the one in front of it if it
/// stands, behind it if it is walking: a walk that turns back is not its own.
unsafe fn street_ped(hook: &Hook, player: Entity, p: [f32; 3], skip: &[Entity]) -> Option<(Entity, [f32; 3])> {
    let mut found = Vec::new();
    match unsafe { scan_managed(hook, id::GET_PED_NEARBY_PEDS, player, Some((-1i64) as u64)) } {
        Some(list) => found.extend(list),
        None => unsafe { closest_peds(hook, p, STREET_REACH, &mut found) },
    }
    let mut best: Option<(f32, Entity, [f32; 3])> = None;
    for e in found {
        if e == player || skip.contains(&e) || !unsafe { exists(hook, e) } {
            continue;
        }
        let cells = e.cells();
        let yes = |native: u64, rest: &[u64]| {
            let mut all = cells.to_vec();
            all.extend_from_slice(rest);
            (unsafe { cell(hook, native, &all) }) & 0xFF != 0
        };
        if !yes(id::IS_ENTITY_A_PED, &[])
            || yes(id::IS_PED_A_PLAYER, &[])
            || !yes(id::IS_PED_HUMAN, &[])
            || yes(id::IS_ENTITY_A_MISSION_ENTITY, &[])
            || unsafe { riding(hook, e) || dead_or_dying(hook, e) }
        {
            continue;
        }
        let at = unsafe { coords(hook, e) };
        let d = flat(at, p);
        if d > STREET_REACH || best.as_ref().is_some_and(|(nearest, _, _)| *nearest <= d) {
            continue;
        }
        let h = unsafe { heading(hook, e) };
        let walking = unsafe { gait_now(hook, e) }.0 > 0.5;
        let Some(under) = (unsafe { ground_z(hook, at) }) else { continue };
        // Back first for a walker, ahead first for one standing; then the sides.
        let ways: [[f32; 2]; 4] = if walking {
            [[0.0, -1.0], [0.0, 1.0], [1.0, 0.0], [-1.0, 0.0]]
        } else {
            [[0.0, 1.0], [0.0, -1.0], [1.0, 0.0], [-1.0, 0.0]]
        };
        for way in ways {
            let to = legs::offset_from(at, h, [way[0] * legs::TRIAL_REACH, way[1] * legs::TRIAL_REACH]);
            let flat_there = unsafe { ground_z(hook, to) }.is_some_and(|z| (z - under).abs() <= LEGS_FLAT);
            if flat_there && unsafe { probe(hook, at, to, e) }.is_none() {
                best = Some((d, e, [to[0], to[1], at[2]]));
                break;
            }
        }
    }
    best.map(|(_, e, to)| (e, to))
}

/// Gives trial `i` to the copies standing at `spots` (uid, ped, start, point)
/// and, for the last, to a pedestrian of the street; returns who is in it.
unsafe fn start_trial(
    hook: &Hook,
    trial: legs::Trial,
    spots: &[(String, Entity, [f32; 3], [f32; 3])],
    player: Entity,
    me: Option<([f32; 3], f32)>,
) -> Vec<Trialled> {
    let names = trial_names(trial);
    let mut peds = Vec::new();
    if trial == legs::Trial::Street {
        let Some((p, _)) = me else { return peds };
        let skip: Vec<Entity> = spots.iter().map(|(_, e, _, _)| *e).collect();
        let Some((ped, to)) = (unsafe { street_ped(hook, player, p, &skip) }) else {
            return peds;
        };
        let start = unsafe { coords(hook, ped) };
        unsafe { task_stride(hook, ped, to, 1.0, FOREVER) };
        let now = unsafe { status_of(hook, ped, names) };
        let state = unsafe { ped_state(hook, ped) };
        peds.push(Trialled {
            uid: String::new(),
            name: "the pedestrian",
            ped,
            tally: legs::Tally::new(start, Some(to), now),
        });
        legs_note(
            hook,
            &format!(
                "probe: the pedestrian is {:.1} m from you and is sent {:.0} m to {:.1},{:.1}: {state}",
                flat(start, p),
                legs::TRIAL_REACH,
                to[0],
                to[1]
            ),
        );
        return peds;
    }
    for (n, (uid, ped, start, point)) in spots.iter().enumerate() {
        let target = match trial {
            legs::Trial::Wander => None,
            legs::Trial::FollowPlayer => me.map(|(p, h)| legs::offset_from(p, h, FOLLOW_OFFSETS[n.min(1)])),
            _ => Some(*point),
        };
        unsafe {
            match trial {
                legs::Trial::Straight => task_stride(hook, *ped, *point, 1.0, walk_cells(1)),
                legs::Trial::ClearedStraight => {
                    clear_now(hook, *ped);
                    task_stride(hook, *ped, *point, 1.0, walk_cells(1));
                }
                legs::Trial::StraightForever => task_stride(hook, *ped, *point, 1.0, FOREVER),
                legs::Trial::AnyMeans => task_any_means(hook, *ped, *point, 1.0),
                legs::Trial::Wander => task_wander(hook, *ped),
                legs::Trial::FollowPlayer => {
                    let o = FOLLOW_OFFSETS[n.min(1)];
                    task_follow(hook, *ped, player, [o[0], o[1], 0.0], 1.0);
                }
                legs::Trial::Street => {}
            }
        }
        let now = unsafe { status_of(hook, *ped, names) };
        peds.push(Trialled {
            uid: uid.clone(),
            name: if is_far_copy(uid) { "the far copy" } else { "the near copy" },
            ped: *ped,
            tally: legs::Tally::new(*start, target, now),
        });
    }
    peds
}

/// Writes down what each ped did in trial `i`, and takes the order back: the
/// copies are put on their spots again, the pedestrian left to the street.
unsafe fn end_trial(
    hook: &Hook,
    (i, of, trial): (usize, usize, legs::Trial),
    peds: &mut Vec<Trialled>,
    spots: &[(String, Entity, [f32; 3], [f32; 3])],
    headings: &[(String, f32)],
) {
    if peds.is_empty() {
        let why = if trial == legs::Trial::Street {
            "no pedestrian of the street near enough, with flat, open ground beside it"
        } else {
            "no copy to give it to"
        };
        legs_note(hook, &format!("probe {} of {of} ({}): skipped, {why}", i + 1, trial.name()));
        return;
    }
    for one in peds.drain(..) {
        legs_note(
            hook,
            &format!(
                "probe {} of {of} ({}), {}: {}",
                i + 1,
                trial.name(),
                one.name,
                one.tally.describe()
            ),
        );
        unsafe {
            clear_tasks(hook, one.ped);
            if one.uid.is_empty() {
                continue;
            }
            if let Some((_, _, start, _)) = spots.iter().find(|(uid, _, _, _)| *uid == one.uid) {
                place(hook, one.ped, *start);
                if let Some((_, h)) = headings.iter().find(|(uid, _)| *uid == one.uid) {
                    set_heading(hook, one.ped, *h);
                }
            }
        }
    }
}

/// One frame of the probe: waits for the copies, gives each trial its turn,
/// samples what the engine reports every frame, and lets the tour begin when
/// the last trial is over (or when the copies never came).
unsafe fn probe_frame(
    hook: &Hook,
    test: &mut LegsTest,
    puppets: &HashMap<String, Puppet>,
    (player, me): (Entity, Option<([f32; 3], f32)>),
    trials: &'static [legs::Trial],
    now: Instant,
) {
    if test.line.is_none() || test.tour_from.is_some() {
        return;
    }
    if test.probe.laid != test.laid || test.probe.trials != trials {
        test.probe = Probe::new(test.laid, now, trials);
    }
    let copies = test.copies();
    let spots: Vec<(String, Entity, [f32; 3], [f32; 3])> = copies
        .iter()
        .filter_map(|(uid, start, _, point)| {
            let ped = puppets.get(uid).map(|puppet| puppet.entity).filter(Entity::valid)?;
            Some((uid.clone(), ped, *start, *point))
        })
        .collect();
    let headings: Vec<(String, f32)> = copies.iter().map(|(uid, _, h, _)| (uid.clone(), *h)).collect();
    let probe = &mut test.probe;
    let Some(began) = probe.began else {
        let waited = now.duration_since(probe.since);
        if probe.ready.is_none() && (spots.len() >= copies.len() || (!spots.is_empty() && waited >= PROBE_WAIT)) {
            probe.ready = Some(now);
        }
        if probe.ready.is_some_and(|ready| now.duration_since(ready) >= PROBE_SETTLE) {
            probe.began = Some(now);
            legs_note(
                hook,
                &format!(
                    "probe begins: {} orders, {:.0} s each, on {} cop{} standing still{}",
                    probe.trials.len(),
                    legs::TRIAL_SECONDS,
                    spots.len(),
                    if spots.len() == 1 { "y" } else { "ies" },
                    if spots.len() < copies.len() { " (the other never came)" } else { "" }
                ),
            );
            let group = unsafe { entity_of(hook, id::GET_PED_GROUP_INDEX, &player.cells()) };
            legs_note(
                hook,
                &format!(
                    "probe: your ped group (Kerosene's bodyguards walk in it): {}",
                    if group.valid() { format!("0x{:X}:{:X}", group.a, group.b) } else { "none".to_string() }
                ),
            );
            for (uid, ped, _, _) in &spots {
                unsafe { keep_task(hook, *ped) };
                let state = unsafe { ped_state(hook, *ped) };
                legs_note(hook, &format!("probe: {} as made: {state}", if is_far_copy(uid) { "the far copy" } else { "the near copy" }));
            }
        } else if probe.ready.is_none() && waited >= PROBE_GIVE_UP {
            legs_note(hook, "probe: no copy came to give the orders to; the tour runs without it");
            probe.done = true;
            test.tour_from = Some(now);
        }
        return;
    };
    let of = probe.trials.len();
    let at = legs::trial_at(now.duration_since(began).as_secs_f32(), of);
    if probe.on != at.map(|(i, _)| i) {
        if let Some(i) = probe.on {
            unsafe { end_trial(hook, (i, of, probe.trials[i]), &mut probe.peds, &spots, &headings) };
        }
        probe.on = at.map(|(i, _)| i);
        probe.later = false;
        match at {
            Some((i, _)) => {
                probe.peds = unsafe { start_trial(hook, probe.trials[i], &spots, player, me) };
            }
            None => {
                legs_note(hook, "probe done: the tour begins");
                probe.done = true;
                test.tour_from = Some(now);
            }
        }
        return;
    }
    let Some((i, t)) = at else { return };
    let names = trial_names(probe.trials[i]);
    let later = !probe.later && t >= 1.0;
    probe.later |= later;
    for one in &mut probe.peds {
        if !unsafe { exists(hook, one.ped) } {
            continue;
        }
        let here = unsafe { coords(hook, one.ped) };
        let (speed, mbr, walk, run, sprint) = unsafe { gait_now(hook, one.ped) };
        one.tally.sample(here, speed, mbr, walk || run || sprint);
        if later {
            one.tally.status_later = Some(unsafe { status_of(hook, one.ped, names) });
        }
    }
}

/// Whether `uid` is the legs test's far copy, made of [`LEGS_STREET_MODEL`].
fn is_far_copy(uid: &str) -> bool {
    uid.starts_with("legs-test-") && uid.ends_with("-b")
}

/// The distance between two points on the ground, heights aside.
fn flat(a: [f32; 3], b: [f32; 3]) -> f32 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)).sqrt()
}

/// The ground under `at`, from just above it: the first surface below (a
/// floor, a deck, the street), not a roof or a tree over it.
unsafe fn ground_z(hook: &Hook, at: [f32; 3]) -> Option<f32> {
    unsafe { ground_from(hook, at, at[2] + HEAD_ROOM) }
}

/// How far over a ped's position the ground under it is asked for from: over
/// its head, under the ceiling of a room.
const HEAD_ROOM: f32 = 1.5;
/// The height Kerosene asks for the ground from (`game.cpp`, `groundZ`, the
/// call it checked in game): over everything, so the answer is the topmost
/// surface of the place.
const SKY: f32 = 1000.0;

/// The first surface under the point `from` metres up over `at`.  The cell is
/// handed over holding no number, so one the game says it filled and did not
/// is no ground either.
unsafe fn ground_from(hook: &Hook, at: [f32; 3], from: f32) -> Option<f32> {
    #[repr(C, align(16))]
    struct Cells([f32; 4]);
    let mut found = Cells([f32::NAN, 0.0, 0.0, 0.0]);
    let mut normal = Cells([0.0; 4]);
    let [xy, z] = pack([at[0], at[1], from]);
    let ok = unsafe {
        cell(
            hook,
            id::GET_GROUND_Z_AND_NORMAL_FOR_3D_COORD,
            &[xy, z, &mut found as *mut Cells as u64, &mut normal as *mut Cells as u64],
        )
    } & 0xFF
        != 0;
    (ok && found.0[0].is_finite()).then_some(found.0[0])
}

/// How far over the ground a peer at `at` is, as far as this game knows: `None`
/// where it has no ground (too far from the player for the street to be
/// there).  Asked from the sky first, as Kerosene asks: with nothing over the
/// peer that is the ground under it.  Under a roof, a bridge or the ground
/// itself the floor is asked for from over the peer's head instead, a reading
/// used only once `checked` (see `legs::Gauge`); with something over a peer
/// and nothing under it there is no floor to walk on, which is as good as
/// the air.
unsafe fn over_ground(hook: &Hook, at: [f32; 3], checked: bool) -> Option<f32> {
    let top = unsafe { ground_from(hook, at, SKY) }?;
    if top <= at[2] + HEAD_ROOM {
        return Some(at[2] - top);
    }
    if !checked {
        return None;
    }
    Some(match unsafe { ground_z(hook, at) } {
        Some(floor) => at[2] - floor,
        None => f32::INFINITY,
    })
}

/// Whether `ped` stands or walks on the ground: on foot, and not in the air,
/// falling, jumping, climbing or lying in a ragdoll.
unsafe fn standing(hook: &Hook, ped: Entity) -> bool {
    let [a, b] = ped.cells();
    let yes = |native: u64| (unsafe { cell(hook, native, &[a, b]) }) & 0xFF != 0;
    yes(id::IS_PED_ON_FOOT)
        && !(yes(id::IS_ENTITY_IN_AIR)
            || yes(id::IS_PED_FALLING)
            || yes(id::IS_PED_JUMPING)
            || yes(id::IS_PED_RAGDOLL)
            || yes(id::IS_PED_CLIMBING))
}

/// Why `lines` are no place for the copies, if they are not: ground that is not
/// within [`LEGS_FLAT`] of the ground under the player at `p`, or something
/// across the way the copies would walk (a wall, a railing, a car), found with
/// the synchronous line probe Kerosene checked in game.  A probe that fails
/// finds nothing, so it can only miss a wall, never refuse open ground.
unsafe fn no_room(hook: &Hook, p: [f32; 3], lines: &[legs::Anchor], me: Entity) -> Option<String> {
    let Some(under) = (unsafe { ground_z(hook, p) }) else {
        return Some("no ground found under you".to_string());
    };
    for line in lines {
        let mut s = 0.0;
        while s <= legs::LINE + 0.01 {
            let (at, _) = line.pose(s, 1.0);
            match unsafe { ground_z(hook, at) } {
                None => return Some("no ground where the copies would walk".to_string()),
                Some(z) if (z - under).abs() > LEGS_FLAT => {
                    return Some(format!(
                        "the ground where the copies would walk is {:.1} m {} you",
                        (z - under).abs(),
                        if z < under { "below" } else { "above" }
                    ));
                }
                Some(_) => {}
            }
            s += LEGS_SAMPLE;
        }
    }
    for line in lines {
        let (from, _) = line.pose(0.0, 1.0);
        let (to, _) = line.pose(legs::LINE, 1.0);
        if unsafe { probe(hook, from, to, me) }.is_some() {
            return Some("something is in the copies' way (a wall, a railing, a car)".to_string());
        }
    }
    None
}

/// The legs test's own log, beside the settings: `ViceHook.log` starts over
/// whenever anything loads ViceHook again (a launcher's check after the game
/// closes does), so what the test measured is kept here as well.
static LEGS_LOG: OnceLock<PathBuf> = OnceLock::new();

/// A line for the legs test: in `ViceHook.log`, and appended to its own log.
fn legs_note(hook: &Hook, line: &str) {
    log_line(hook, line);
    let Some(path) = LEGS_LOG.get() else { return };
    let mut t = LocalTime::default();
    unsafe { GetLocalTime(&mut t) };
    if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        use std::io::Write;
        let _ = writeln!(
            file,
            "[{:02}:{:02}:{:02}.{:03}] {line}",
            t.hour, t.minute, t.second, t.millis
        );
    }
}

/// One frame of the legs test: lays the line when the player has stood still
/// away from it, puts the test double among `peers`, and says where the test
/// is.  `me` is the local player on foot (position, heading), when there is
/// one.  `None`: no line yet.
#[allow(clippy::too_many_arguments)]
fn legs_step(
    hook: &Hook,
    test: &mut LegsTest,
    ways: &[u8],
    me: Option<([f32; 3], f32)>,
    player: Entity,
    peers: &mut Vec<(String, Peer)>,
    now: Instant,
) -> Option<legs::Step> {
    if let Some((p, h)) = me {
        match test.rest {
            Some(rest) if flat(p, rest) <= 0.75 => {}
            was => {
                // A step is a little way on foot; further in one frame is the
                // game putting the player somewhere, which is not walking.
                if was.is_some_and(|rest| flat(p, rest) < 5.0) {
                    test.steps += 1;
                }
                test.rest = Some(p);
                test.rest_since = now;
            }
        }
        if now.duration_since(test.rest_since) < LEGS_REST {
            // Moving again: a refusal was for the spot just left.
            test.refused = None;
        }
        let away = test.line.as_ref().is_none_or(|line| flat(line.centre(), p) > LEGS_REACH);
        let waiting = test.refused.is_none();
        if away && waiting && test.steps >= LEGS_STEPS && now.duration_since(test.rest_since) >= LEGS_REST {
            let near = legs::Anchor::facing(p, h);
            let far = legs::Anchor::facing_at(p, h, legs::AHEAD + legs::FAR);
            if let Some(why) = unsafe { no_room(hook, p, &[near, far], player) } {
                // Not here: the copies stay where they were (if anywhere) and
                // the screen says why until the player moves on.
                legs_note(hook, &format!("legs test: not here: {why}"));
                test.refused = Some(why);
            } else {
                test.line = Some(near);
                test.far = Some(far);
                test.laid += 1;
                test.began = now;
                test.lap = None;
                // A new line, new copies: the probe runs again before the tour.
                test.probe = Probe::new(test.laid, now, test.probe.trials);
                test.tour_from = None;
                legs_note(
                    hook,
                    &format!(
                        "legs test: line {} laid {:.0} m in front of {:.1},{:.1},{:.1} (heading {:.2})",
                        test.laid,
                        legs::AHEAD,
                        p[0],
                        p[1],
                        p[2],
                        h
                    ),
                );
            }
        }
    }
    let line = test.line.as_ref()?;
    // Until the probe is over the copies stand on the tour's first packet,
    // at the ends of their lines; the tour's clock starts after it.
    let (elapsed, clock) = match test.tour_from {
        Some(from) => (now.duration_since(from).as_secs_f32(), from),
        None => (0.0, test.began),
    };
    let step = test.tour_from.map(|_| legs::tour(elapsed, ways));
    if let Some(step) = step
        && test.lap != Some(step.lap)
    {
        test.lap = Some(step.lap);
        legs_note(
            hook,
            &format!(
                "legs test: way {} of {} begins: gait={} ({})",
                step.way + 1,
                step.of,
                step.mode,
                legs::way_name(step.mode)
            ),
        );
    }
    let copies = [
        (test.uid(), "legs-test-near", Some(*line), false),
        (test.uid_far(), "legs-test-far", test.far, true),
    ];
    for (uid, name, anchor, mirror) in copies {
        let Some(anchor) = anchor else { continue };
        let (p, h, stamp) = anchor.packet_on(elapsed, mirror);
        peers.push((
            uid,
            Peer {
                name: name.to_string(),
                p,
                h,
                hp: 200,
                alive: true,
                seen: clock + Duration::from_secs_f32(stamp),
                vehicle: None,
                gun: Gun::default(),
                // (The legs test's copies are drawn with the usual model.)
                model: 0,
                seat: None,
            },
        ));
    }
    step
}

/// What the legs test shows: the tour's way, or the probe's trial, and
/// whether there is a line, copies on it, or a refusal to say why not.
struct Banner<'a> {
    step: Option<legs::Step>,
    trial: Option<(usize, f32)>,
    trials: &'static [legs::Trial],
    laid: bool,
    drawn: bool,
    refused: Option<&'a str>,
}

/// What the legs test says on screen, under the status pill: which way (or
/// which of the probe's orders) is on and for how long, or what it is waiting
/// for.
unsafe fn legs_banner(hook: &Hook, banner: &Banner) {
    let Banner { step, trial, trials, laid, drawn, refused } = *banner;
    let width = 0.52;
    let left = (1.0 - width) * 0.5;
    let top = 0.056;
    let height = 0.088;
    let head = match (step, trial) {
        (Some(step), _) => format!(
            "LEGS TEST   way {} of {}: {}",
            step.way + 1,
            step.of,
            legs::way_name(step.mode)
        ),
        (None, Some((i, _))) => format!(
            "LEGS TEST   order {} of {}: {}",
            i + 1,
            trials.len(),
            trials.get(i).map_or("", |trial| trial.name())
        ),
        (None, None) => "LEGS TEST".to_string(),
    };
    let middle = match (step, trial) {
        _ if !laid => "walk a few steps onto flat, open ground, then stand still for 2 seconds".to_string(),
        _ if !drawn => {
            "the copies are not here yet (Multi\\legs-test.log says why if they never come)".to_string()
        }
        (Some(step), _) => format!(
            "next way in {:.0} s   -   near copy: player model   -   far copy: bodyguard model",
            step.left.ceil()
        ),
        (None, Some((_, t))) => format!(
            "stand still: each copy gets one order - next in {:.0} s   -   then the walking starts",
            (legs::TRIAL_SECONDS - t).ceil().max(1.0)
        ),
        (None, None) => "getting the copies ready".to_string(),
    };
    let (foot, tint) = match refused {
        Some(why) => (format!("not here: {why} - try a flat, open spot"), ink::WARN),
        None if laid => (
            "to move the test: walk 12 m or more away, then stand still for 2 seconds".to_string(),
            ink::MUTED,
        ),
        None => (String::new(), ink::MUTED),
    };
    unsafe {
        rect(hook, left, top, width, height, ink::GLASS);
        rect(hook, left, top, 0.0032, height, ink::WARN);
        text(hook, &head, 0.5, top + 0.009, 0.0175, ink::TEXT, 1);
        text(hook, &middle, 0.5, top + 0.037, 0.0145, ink::DIM, 1);
        text(hook, &foot, 0.5, top + 0.061, 0.0140, tint, 1);
    }
}

/// How long a ped may make no progress before it is put where it should be.
const WALK_STUCK: Duration = Duration::from_millis(1600);
/// The same, for a car that is no longer on its way.
/// The driver's seat of a vehicle.
const DRIVER_SEAT: i32 = -1;
/// The ped a replicated car is driven by: an ambient one, so a street full of
/// the host's traffic does not fill up with protagonists.
const DRIVER_MODEL: &str = "a_m_y_skater_01";

/// Where a puppet was last told to go, and how that is going.
#[derive(Debug, Clone, Copy)]
struct Walk {
    /// The position of the last task.
    to: [f32; 3],
    /// When that task was given.
    at: Instant,
    /// The smallest gap seen since: a gap that stops shrinking is a ped behind
    /// a wall, or a car against a kerb.
    gap: f32,
    /// When that gap last got smaller.
    since: Instant,
}

impl Walk {
    fn new(p: [f32; 3], now: Instant) -> Walk {
        Walk { to: p, at: now, gap: f32::MAX, since: now }
    }

    /// A new start: the progress tracker begins again from here.
    fn commanded(&mut self, to: [f32; 3], gap: f32, now: Instant) {
        self.to = to;
        self.at = now;
        self.gap = gap;
        self.since = now;
    }
}

/// Walks a ped towards `to`, or puts it there when walking cannot close the gap.
unsafe fn walk_to(
    hook: &Hook,
    ped: Entity,
    to: [f32; 3],
    h: f32,
    walk: &mut Walk,
    speed: f32,
    now: Instant,
) {
    let here = unsafe { coords(hook, ped) };
    let gap = apart(here, to);
    let stuck = gap > 2.0 && now.duration_since(walk.since) > WALK_STUCK;
    if gap > WALK_RESYNC || stuck {
        unsafe {
            place(hook, ped, to);
            set_heading(hook, ped, h);
        }
        walk.commanded(to, gap, now);
        return;
    }
    if gap + 0.25 < walk.gap {
        walk.gap = gap;
        walk.since = now;
    }
    // Close enough to be standing in it: only the facing is left to copy.
    if gap < 1.0 {
        unsafe { set_heading(hook, ped, h) };
        return;
    }
    if apart(walk.to, to) > WALK_STEP && now.duration_since(walk.at) > WALK_COMMAND {
        unsafe { task_walk(hook, ped, to, speed) };
        // A moving target never makes the gap shrink: without this the "no
        // progress" check teleported a running player every WALK_STUCK.
        walk.commanded(to, gap, now);
    }
}

/// Seats a driver in a replicated car, once, and lets it drive; a car whose
/// model never streams in, or a lobby with `drivers=0`, keeps being carried.
unsafe fn seat_driver(
    hook: &Hook,
    stream: &mut Stream,
    spawner: &mut create::Spawner,
    remote: &mut Remote,
    cfg: &Config,
    now: Instant,
) {
    // LinkoArts: a driver's create under way, looked at once a pass.
    if let Some(mut pending) = remote.driver_pending.take() {
        match spawner.poll(&mut pending) {
            None => remote.driver_pending = Some(pending),
            Some(Ok(ped)) => unsafe { seat_made_driver(hook, remote, ped) },
            Some(Err(why)) => spawn_note(hook, &format!("driver {DRIVER_MODEL}: {why}")),
        }
        return;
    }
    if !cfg.drivers || remote.driver.is_some() || now < remote.driver_retry || !spawner.room() {
        return;
    }
    remote.driver_retry = now + Duration::from_secs(3);
    // LinkoArts: a police car is driven by the officer its sender's game had at the wheel.
    let key = match world_sync::driver_model(&mut remote.look, &remote.seen) {
        Some(officer) => officer,
        None => {
            let Ok(key) = model::key_of(DRIVER_MODEL) else { return };
            key
        }
    };
    if !unsafe { stream.ready(hook, key, now) } {
        return;
    }
    match spawner.start_ped(hook, key, remote.seen.p, remote.seen.h) {
        Ok(mut pending) => match spawner.poll(&mut pending) {
            None => remote.driver_pending = Some(pending),
            Some(Ok(ped)) => unsafe { seat_made_driver(hook, remote, ped) },
            Some(Err(why)) => spawn_note(hook, &format!("driver {DRIVER_MODEL}: {why}")),
        },
        Err(why) => spawn_note(hook, &format!("driver {DRIVER_MODEL}: {why}")),
    }
}

/// LinkoArts: a driver made for a replicated car, seated in it (or let go if the car went).
unsafe fn seat_made_driver(hook: &Hook, remote: &mut Remote, ped: Entity) {
    if !remote.entity.valid() {
        unsafe { delete(hook, ped) };
        return;
    }
    unsafe {
        show_ped(hook, ped);
        give_body(hook, ped);
        give_gait(hook, ped);
        sit_in(hook, ped, remote.entity, DRIVER_SEAT);
    }
    remote.driver = Some(ped);
    log_line(hook, &format!("driver {DRIVER_MODEL} seated in a copy of the host's car"));
}

/// LinkoArts: takes the copy of one of the host's cars (or of a player's spawned ones) along the
/// line its packets are played back on, as a player's car is. It was driven there by its driver's
/// task, to where the packet said, once a second: it braked at that spot, fell behind, and was put
/// 20 m on when it had fallen that far; its speed was read off the packets' arrivals too.
unsafe fn drive_copy(hook: &Hook, remote: &Remote) {
    let Some(d) = remote.play.car() else { return };
    let car = remote.entity;
    unsafe {
        match crate::glide::drive(coords(hook, car), &d) {
            Drive::Leave => {}
            Drive::Push(v) => {
                turn_car(hook, car, &d);
                push(hook, car, v);
            }
            Drive::Place => {
                place(hook, car, d.p);
                turn_car(hook, car, &d);
                push(hook, car, d.v);
            }
        }
    }
}

/// A peer in a car: makes the car once, sits the puppet in it, and drives the
/// car along the line its packets are played back on (`crate::glide`).
#[allow(clippy::too_many_arguments)]
unsafe fn ride_along(
    hook: &Hook,
    cfg: &Config,
    stream: &mut Stream,
    spawner: &mut create::Spawner,
    puppet: &mut Puppet,
    ride: Ride,
    now: Instant,
) -> bool {
    let drawn = puppet.play.car().unwrap_or(Drawn { p: ride.p, h: ride.h, cut: true, ..Drawn::default() });
    // FALSE while the car's model is not in memory: the caller then draws the
    // player on foot, because a double left frozen beside a car that never
    // streamed is worse than one walking where the packets put them.
    if puppet.ride_model != 0 && puppet.ride_model != ride.m {
        // Another car: the old one is not this player's any more.
        unsafe { out_of_ride(hook, puppet) };
    }
    puppet.ride_model = ride.m;
    // The game forgets what it streams out: a car that is gone is made again.
    if let Some(car) = puppet.ride
        && !unsafe { exists(hook, car) }
    {
        puppet.ride = None;
    }
    if puppet.ride.is_none() {
        if !unsafe { stream.ready(hook, ride.m, now) } {
            spawn_note(
                hook,
                &format!(
                    "peer's car 0x{:016X} is not streamed: drawing the player on foot",
                    ride.m
                ),
            );
            return false;
        }
        // LinkoArts: the create runs over the next passes: waited for in this one it held every
        // other player still for 7 s (`players 6908.6 ms`, in game 22.12).
        if puppet.ride_pending.as_ref().is_some_and(|(_, m, _)| *m != ride.m) {
            leave_ride(puppet);
        }
        let started = match puppet.ride_pending.take() {
            Some((mut pending, m, since)) => match spawner.poll(&mut pending) {
                None => {
                    puppet.ride_pending = Some((pending, m, since));
                    // On foot meanwhile, if it takes long.
                    return now.duration_since(since) < Duration::from_millis(1500);
                }
                Some(done) => done,
            },
            None => match spawner.start_vehicle(hook, ride.m, drawn.p, drawn.h) {
                Ok(mut pending) => match spawner.poll(&mut pending) {
                    None => {
                        puppet.ride_pending = Some((pending, ride.m, now));
                        return true;
                    }
                    Some(done) => done,
                },
                Err(why) => Err(why),
            },
        };
        match started {
            Ok(car) => {
                unsafe {
                    show_ped(hook, car);
                    give_body(hook, car);
                    start_engine(hook, car);
                    sit_in(hook, puppet.entity, car, DRIVER_SEAT);
                }
                puppet.ride = Some(car);
                puppet.slip = Default::default();
                // LinkoArts: a new copy is given all of what the car has.
                puppet.sync.look = crate::sync::CarLook::default();
                puppet.p = drawn.p;
                puppet.h = drawn.h;
                log_line(hook, &format!("peer's car 0x{:016X}", ride.m));
            }
            Err(why) => {
                spawn_note(hook, &format!("peer's car 0x{:016X}: {why}", ride.m));
                return false;
            }
        }
        return puppet.ride.is_some();
    }
    let Some(car) = puppet.ride else { return false };
    puppet.p = drawn.p;
    puppet.h = drawn.h;
    unsafe {
        // LinkoArts: the car is driven, not placed: its velocity takes it along its line, so the
        // engine turns its wheels; placed only when it is far off, and left alone when it stands
        // where it should.
        let at = coords(hook, car);
        let not_ours = || {
            let me = entity_of(hook, id::PLAYER_PED_ID, &[]);
            !me.valid() || vehicle_in(hook, me) == Some(car) || distance(coords(hook, me), at) > 8.0
        };
        if let Some(through) = puppet.slip.frame(at, &drawn, now, not_ours) {
            let [a, b] = car.cells();
            call(hook, id::SET_ENTITY_COLLISION, &[a, b, u64::from(!through), 1, 1]);
            if through {
                log_line(hook, &format!("play: {}'s car is held up {:.1} m off its line: let through", puppet.name, distance(at, drawn.p)));
            }
        }
        match crate::glide::drive(at, &drawn) {
            Drive::Leave => {}
            Drive::Push(v) => {
                turn_car(hook, car, &drawn);
                push(hook, car, v);
            }
            Drive::Place => {
                place(hook, car, drawn.p);
                turn_car(hook, car, &drawn);
                push(hook, car, drawn.v);
            }
        }
        // A crash can throw the driver out; put it back now and then, or the car
        // drives on with nobody in it.
        if now >= puppet.seat_at {
            puppet.seat_at = now + Duration::from_millis(500);
            if !riding(hook, puppet.entity) {
                sit_in(hook, puppet.entity, car, DRIVER_SEAT);
            }
        }
        // LinkoArts: its doors, windows, health, siren and version, as its driver's game has them.
        world_sync::dress_ride(hook, cfg, &mut puppet.sync, car, &ride);
        // LinkoArts: its light bar and spotlight (`crate::police`).
        police_act::heard(car, &ride);
        // LinkoArts: its nitro's flame (`crate::nitro`).
        nitro_act::heard(car, &ride);
        // LinkoArts: its garage's parts (`crate::garage`).
        garage_act::heard(hook, car, &ride);
    }
    true
}

/// LinkoArts: the copy of a player's car is taken away, their double out of it first: deleted with
/// the double in its seat, the car took it along, and whoever got out of a car vanished until
/// another double was made (`remote ped for ...` at every end of a drive, in game 22.12).
unsafe fn out_of_ride(hook: &Hook, puppet: &mut Puppet) {
    let Some(car) = puppet.ride.take() else { return };
    unsafe {
        if exists(hook, puppet.entity) && riding(hook, puppet.entity) {
            rp_act::get_up(hook, puppet.entity);
        }
        delete(hook, car);
    }
}

/// LinkoArts: the car being made for a player is not wanted any more: what comes of it is deleted.
fn leave_ride(puppet: &mut Puppet) {
    if let Some((pending, ..)) = puppet.ride_pending.take() {
        leave_create(pending);
    }
}

/// A remote player drawn in this world.
struct Puppet {
    entity: Entity,
    /// LinkoArts: the double's create under way (looked at once a pass), and the model it is of.
    pending: Option<(create::Pending, u64)>,
    /// LinkoArts: the name the player goes by in the lobby (whose car a passenger names).
    name: String,
    /// LinkoArts: whose car this double sits in as a passenger, when it does.
    passenger_of: Option<String>,
    p: [f32; 3],
    h: f32,
    retry: Instant,
    /// The weapon this puppet has been given, and when to try again if the
    /// game would not take it.
    gun: u32,
    gun_at: Instant,
    /// LinkoArts: their packets, played back: where the double and its car are drawn.
    play: Playback,
    /// LinkoArts: to be put on its spot this frame, moved or not (up from lying, out of a car).
    settle: bool,
    /// LinkoArts: their car's create under way, of which model and since when; the car last said
    /// in the log (it was said every frame while its model was not in memory).
    ride_pending: Option<(create::Pending, u64, Instant)>,
    ride_said: u64,
    /// LinkoArts: when the log next says how far behind they are drawn.
    play_said: Instant,
    measured: crate::glide::Measured,
    /// LinkoArts: the car's copy held up by something, let through it.
    slip: crate::glide::Slip,
    /// The walk this double is on, when `gait` asks for one.
    stride: Option<Stride>,
    /// How fast the peer is going and on which gait, read off every packet it
    /// sends, and the packet last read.
    pacer: Pacer,
    heard: Instant,
    /// The way of giving it legs (`gait`) that was last applied.
    mode: u8,
    /// When what the engine says the double is doing is next written down.
    note_at: Instant,
    /// The car this player is sitting in, when one was made for it.
    ride: Option<Entity>,
    /// The model that car was made of, so a different car replaces it.
    ride_model: u64,
    /// LinkoArts: the model the ped was made of.
    model: u64,
    /// When the puppet's entity is checked to still exist.
    checked: Instant,
    /// When the ped riding in a car is checked to still be in it.
    seat_at: Instant,
    /// The hidden guide it follows (`gait=8`, `9`, `10`), and when to try
    /// making one again if the game would not.
    guide: Option<Guide>,
    guide_retry: Instant,
    /// LinkoArts: the guide's create under way ([`create::Pending`]).
    guide_coming: Option<create::Pending>,
    /// Which way the automatic way (`gait=11`) has this double on.
    auto: legs::Auto,
    /// The extra velocity this frame's push gave it (`gait=12`, `13`).
    pushed: Option<[f32; 2]>,
    /// Whether its peer is off the ground (see `legs::Aloft`) and when that
    /// is next looked at; since when the log's lines about it are counted,
    /// how many it has had since, and how many changes it was not told of.
    aloft: legs::Aloft,
    aloft_at: Instant,
    aloft_said: Instant,
    aloft_lines: u8,
    aloft_unsaid: u32,
    /// LinkoArts: what the copy of this player's car and the double have been given (`world_sync`).
    sync: world_sync::PuppetSync,
}

/// A puppet drawn for one of the host's own peds or vehicles: what it looked
/// like in the last packet, and where it is drawn.
struct Remote {
    entity: Entity,
    seen: entities::Seen,
    retry: Instant,
    /// The weapon this copy has been given, when to try again, and the health
    /// of the host's own ped that was last put on it.
    gun: u32,
    gun_at: Instant,
    hp: i32,
    /// The walk or drive task in flight.
    walk: Walk,
    /// The ped seated in a replicated car, when one was made.
    driver: Option<Entity>,
    /// When to try seating a driver again.
    driver_retry: Instant,
    /// How fast the last packet says it was going, in metres per second.
    speed: f32,
    /// Whether a packet has changed this copy since it was last moved: the
    /// engine animates what it drives and walks, so a packet that repeats
    /// itself leaves the entity alone.
    fresh: bool,
    /// When the entity is looked at even without a new packet.
    next_check: Instant,
    /// LinkoArts: a police car's version and siren, as given to this copy (`world_sync`).
    look: world_sync::CopyLook,
    /// LinkoArts: the copy's create, and its driver's, under way ([`create::Pending`]); when the
    /// copy was made (one the game takes away soon after is not made again at once).
    pending: Option<create::Pending>,
    driver_pending: Option<create::Pending>,
    made_at: Instant,
    /// LinkoArts: a car's packets, played back (`crate::glide`).
    play: Playback,
}

/// LinkoArts: a street's car (or ped) as its packet has it, for [`Playback`].
fn copy_move(seen: &entities::Seen, ts: Option<u32>, at: Instant) -> Move {
    let car = (seen.k == entities::VEHICLE).then_some(CarAt { m: seen.m, p: seen.p, h: seen.h, tilt: None });
    Move { ts, at, p: seen.p, h: seen.h, car }
}

/// Takes a client's copy of one of the host's entities away: the car and the
/// ped sitting in it.
unsafe fn retire(hook: &Hook, remote: &mut Remote) {
    unsafe {
        delete(hook, remote.entity);
        if let Some(driver) = remote.driver.take() {
            delete(hook, driver);
        }
    }
    remote.entity = Entity::default();
    // LinkoArts: a create under way finishes in [`Neighbourhood::orphans`], and its entity goes.
    if let Some(pending) = remote.pending.take() {
        leave_create(pending);
    }
    if let Some(pending) = remote.driver_pending.take() {
        leave_create(pending);
    }
}

thread_local! {
    /// LinkoArts, research only: a test run (`LINKOARTS_TEST_ORDERS=1`).
    static TESTING: bool = crate::places::test_orders();
}

/// LinkoArts: creates whose copy went before they were done: looked at each pass, and what they
/// make deleted at once. The process's: the fiber comes back from WAIT on any of the game's threads.
static ORPHANS: Mutex<Vec<create::Pending>> = Mutex::new(Vec::new());

fn leave_create(pending: create::Pending) {
    ORPHANS.lock().unwrap_or_else(|e| e.into_inner()).push(pending);
}

/// LinkoArts: the creates left behind ([`ORPHANS`]) looked at once; what they made is deleted.
unsafe fn let_orphans_go(hook: &Hook, spawner: &mut create::Spawner) {
    ORPHANS.lock().unwrap_or_else(|e| e.into_inner()).retain_mut(|pending| match spawner.poll(pending) {
        None => true,
        Some(Ok(entity)) => {
            unsafe { delete(hook, entity) };
            false
        }
        Some(Err(_)) => false,
    });
}

/// LinkoArts: how far from this player a copy of another game's street (the host's peds and
/// cars, the players' spawns) is made, and how much farther one is kept before it is taken away.
/// The host's street came in 470 m away from a client, where the client's game has no world
/// loaded: each copy was taken away by the game soon after it was made and made again 2 s later,
/// a create (and a stutter) every few frames (`load: ... street in 829.7 ms`, 15.12).
const DRAW_REACH: f32 = 150.0;
const DRAW_SLACK: f32 = 30.0;
/// A copy the game took away within this of being made waits [`GONE_WAIT`] to be made again.
const GONE_SOON: Duration = Duration::from_secs(10);
const GONE_WAIT: Duration = Duration::from_secs(15);
/// At most this many creates under way at once for one street.
const PENDING_MOST: usize = 4;

fn flat_apart(a: [f32; 3], b: [f32; 3]) -> f32 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)).sqrt()
}

/// The models the puppets need in memory, asked for once a second until the
/// game reports them streamed in.
#[derive(Default)]
struct Stream {
    loaded: HashMap<u64, bool>,
    asked: HashMap<u64, Instant>,
}

impl Stream {
    /// Whether `key` is in memory, asking for it when it is not.
    unsafe fn ready(&mut self, hook: &Hook, key: u64, now: Instant) -> bool {
        if key == 0 {
            return false;
        }
        if self.loaded.get(&key).copied().unwrap_or(false) {
            return true;
        }
        let ask = self.asked.entry(key).or_insert(now);
        if now >= *ask {
            *ask = now + Duration::from_secs(1);
            unsafe { call(hook, id::REQUEST_MODEL, &[key, 0]) };
        }
        let loaded = unsafe { cell(hook, id::HAS_MODEL_LOADED, &[key]) } & 0xFF != 0;
        if loaded {
            self.loaded.insert(key, true);
        }
        loaded
    }
}

/// Why the host's neighbourhood stops being copied.
const HEARD_EVERY: Duration = Duration::from_secs(4);

/// The peds and vehicles of the lobby's world.  The host reads what is around
/// it and sends it; a client drops its own and rebuilds the host's.
struct Neighbourhood {
    tracker: entities::Tracker,
    puppets: HashMap<usize, Remote>,
    stream: Stream,
    /// When the host last said what it has.
    heard: Option<Instant>,
    /// Arrival time of the last host packet already applied to the tracker.
    last_packet: Option<Instant>,
    /// LinkoArts: and the sender's clock it said.
    last_ts: Option<u32>,
    /// When we last read our own neighbourhood.
    next_read: Instant,
    /// A client: when its own street is next swept; what the sweeps took and
    /// which population types they saw since the log last said so, when that
    /// was, and what it said.
    next_sweep: Instant,
    taken: usize,
    kinds: u16,
    noted: Instant,
    swept: String,
    /// The cars the local player has driven, newest last: the player's own,
    /// which no sweep takes.
    mine: Vec<Entity>,
    /// The check of the game's reading of the ground just under a ped (see
    /// `legs::Gauge`), and when the local player's ground is next read for it.
    gauge: legs::Gauge,
    gauge_at: Instant,
}

impl Neighbourhood {
    fn new() -> Neighbourhood {
        Neighbourhood {
            tracker: entities::Tracker::new(),
            puppets: HashMap::new(),
            stream: Stream::default(),
            heard: None,
            last_packet: None,
            last_ts: None,
            next_read: Instant::now(),
            next_sweep: Instant::now(),
            taken: 0,
            kinds: 0,
            noted: Instant::now(),
            swept: String::new(),
            mine: Vec::new(),
            gauge: legs::Gauge::new(),
            gauge_at: Instant::now(),
        }
    }

    /// The host's half: what is around us, for the clients.
    unsafe fn publish(&mut self, hook: &Hook, shared: &Shared, ped: Entity, cfg: &Config, now: Instant, skip: &[Entity]) {
        if !cfg.entities || now < self.next_read {
            return;
        }
        self.next_read = now + Duration::from_millis(1000 / cfg.ent_hz.clamp(1, 10) as u64);
        // LinkoArts: with one street for everyone it is not the lobby host's (`street_act`).
        let off = crate::street::role() == crate::street::Role::Off;
        if !off || shared.status().role != "host" || !ped.valid() {
            shared.set_local_remotes(None);
            return;
        }
        let list = unsafe { nearby(hook, ped, cfg, skip) };
        // One line, and only when the count changes: whether the host's own
        // street is being read at all is the first thing to look at in the log.
        let peds = list.iter().filter(|s| s.k == entities::PED).count();
        ent_line(
            hook,
            &format!(
                "entities: the host has {} ({} peds, {} cars)",
                list.len(),
                peds,
                list.len() - peds
            ),
        );
        shared.set_local_remotes(Some(list));
    }

    /// A client's own street, swept of the game's random peds and traffic
    /// while the host's is coming in (see [`sweep_city`]).
    unsafe fn sweep(&mut self, hook: &Hook, cfg: &Config, ped: Entity, made: &[Entity], now: Instant) {
        // A car the player has driven is the player's, in it or out of it,
        // in a lobby or before one: a stolen car is still the street's by its
        // population type, and would go the moment the player stepped out.
        if ped.valid()
            && let Some(car) = unsafe { vehicle_in(hook, ped) }
            && !self.mine.contains(&car)
        {
            self.mine.push(car);
            if self.mine.len() > MINE_MOST {
                self.mine.remove(0);
            }
        }
        let hearing = self.heard.map(|at| now.duration_since(at) < HEARD_EVERY).unwrap_or(false);
        if !cfg.entities || cfg.local_population || !hearing || now < self.next_sweep {
            return;
        }
        self.next_sweep = now + SWEEP_EVERY;
        self.mine.retain(|car| unsafe { exists(hook, *car) });
        // Only where the host's street is drawn in its place.
        let spots: Vec<[f32; 3]> = self.puppets.values().map(|remote| remote.seen.p).collect();
        let Some(street) = host_street(&spots) else {
            return;
        };
        // The host's street as drawn here is ours to keep too.
        let mut keep: Vec<Entity> = made.to_vec();
        keep.extend(self.mine.iter().copied());
        for remote in self.puppets.values() {
            keep.push(remote.entity);
            keep.extend(remote.driver);
        }
        let (taken, census) =
            unsafe { sweep_city(hook, ped, cfg.ent_radius.clamp(20.0, 300.0), &keep, street) };
        self.taken += taken;
        for (kind, n) in census.iter().enumerate() {
            if *n > 0 {
                self.kinds |= 1 << kind;
            }
        }
        // One line every ten seconds, and only when it says something new.
        if now.saturating_duration_since(self.noted) >= SWEEP_NOTE {
            let kinds: Vec<String> = (0..9).filter(|kind| self.kinds & (1 << kind) != 0).map(|kind| kind.to_string()).collect();
            let line = format!(
                "entities: own street, where the host's is drawn: {} of the game's own taken off in {} s; population types around the player: {}",
                self.taken,
                SWEEP_NOTE.as_secs(),
                if kinds.is_empty() { "none".to_string() } else { kinds.join(" ") }
            );
            if self.swept != line {
                log_line(hook, &line);
                self.swept = line;
            }
            self.taken = 0;
            self.kinds = 0;
            self.noted = now;
        }
    }

    /// The client's half: the host's peds and vehicles, spawned and moved.
    unsafe fn follow(
        &mut self,
        hook: &Hook,
        spawner: &mut create::Spawner,
        shared: &Shared,
        cfg: &Config,
        now: Instant,
    ) {
        let list = shared.remotes_stamped();
        let me = shared.local().map(|l| l.p);
        unsafe { self.follow_list(hook, spawner, cfg, list, !cfg.local_population, me, now) };
    }

    /// The puppets this copy has drawn: the peds, the cars and their drivers.
    fn made(&self) -> Vec<Entity> {
        self.puppets
            .values()
            .flat_map(|r| [r.entity, r.driver.unwrap_or_default()])
            .filter(Entity::valid)
            .collect()
    }

    /// Draws `list` (a world's entities with the instant their packet came, or `None` while
    /// nothing came) as puppets; `quiet`
    /// holds this game's own pedestrians and traffic at zero while a list is coming in.
    #[allow(clippy::too_many_arguments)]
    unsafe fn follow_list(
        &mut self,
        hook: &Hook,
        spawner: &mut create::Spawner,
        cfg: &Config,
        list: Option<crate::share::Street>,
        quiet: bool,
        me: Option<[f32; 3]>,
        now: Instant,
    ) {
        unsafe { let_orphans_go(hook, spawner) };
        if !cfg.entities {
            return;
        }
        // LinkoArts: within reach of this player (no player yet: everything).
        let near = |p: [f32; 3], reach: f32| me.is_none_or(|m| flat_apart(m, p) <= reach);
        // The client's own city goes quiet only while the host's world is
        // actually coming in: alone, or with the host gone, it is its own again.
        // LinkoArts: and only where the host's street is drawn, near this player: a host far
        // away left the client's own street empty.
        let hearing = self.heard.map(|at| now.duration_since(at) < HEARD_EVERY).unwrap_or(false);
        if quiet && hearing && self.puppets.values().any(|r| near(r.seen.p, DRAW_REACH)) {
            unsafe { quiet_city(hook) };
        }
        match list {
            Some(crate::share::Street { list, at: stamp, ts }) => {
                self.heard = Some(now);
                // `remotes()` returns the same list every frame: stepping the
                // tracker on it each frame marked every entity "fresh" each
                // frame, read every speed as 0 and counted misses in frames.
                // Step once per host packet.
                let fresh_packet = self.last_packet != Some(stamp);
                // LinkoArts: by the sender's clock when it is said: two packets that land together
                // are not one long stride.
                let packet_gap = match (self.last_ts, ts) {
                    (Some(was), Some(ts)) if fresh_packet => ts.wrapping_sub(was) as i32 as f32 / 1000.0,
                    _ => self.last_packet.map_or(0.0, |at| stamp.saturating_duration_since(at).as_secs_f32()),
                }
                .clamp(0.05, 1.0);
                self.last_ts = ts;
                self.last_packet = Some(stamp);
                let drawing = self.puppets.values().filter(|r| r.entity.valid()).count();
                ent_line(
                    hook,
                    &format!(
                        "entities: got {} from the host, {} drawn",
                        list.len(),
                        drawing
                    ),
                );
                let changes = if fresh_packet { self.tracker.step(&list) } else { Vec::new() };
                for change in changes {
                    match change {
                        entities::Change::Born(at) => {
                            let Some(slot) = self.tracker.slot(at) else { continue };
                            self.puppets.insert(
                                at,
                                Remote {
                                    entity: Entity::default(),
                                    seen: slot.seen,
                                    retry: now,
                                    gun: 0,
                                    gun_at: now,
                                    hp: 0,
                                    walk: Walk::new(slot.seen.p, now),
                                    driver: None,
                                    driver_retry: now,
                                    speed: 1.0,
                                    fresh: true,
                                    next_check: now,
                                    look: world_sync::CopyLook::default(),
                                    pending: None,
                                    driver_pending: None,
                                    made_at: now,
                                    play: Playback::new(now),
                                },
                            );
                            if let Some(remote) = self.puppets.get_mut(&at) {
                                remote.play.heard(&copy_move(&slot.seen, ts, stamp));
                            }
                        }
                        entities::Change::Moved(at) => {
                            let Some(slot) = self.tracker.slot(at) else { continue };
                            if let Some(remote) = self.puppets.get_mut(&at) {
                                // How fast the host's world has it going, from
                                // the distance between two packets.
                                let gone = apart(remote.seen.p, slot.seen.p);
                                remote.speed = (gone / packet_gap).clamp(1.0, 30.0);
                                remote.seen = slot.seen;
                                remote.fresh = true;
                                remote.play.heard(&copy_move(&slot.seen, ts, stamp));
                            }
                        }
                        entities::Change::Died(at) => {
                            if let Some(mut remote) = self.puppets.remove(&at) {
                                unsafe { retire(hook, &mut remote) };
                            }
                        }
                    }
                }
            }
            None => {
                // The host went quiet: take its traffic away rather than leave
                // it standing in our world.
                let stale = self.heard.map(|at| now.duration_since(at) > HEARD_EVERY).unwrap_or(false);
                if stale {
                    self.heard = None;
                    for change in self.tracker.clear() {
                        if let entities::Change::Died(at) = change
                            && let Some(mut remote) = self.puppets.remove(&at)
                        {
                            unsafe { retire(hook, &mut remote) };
                        }
                    }
                }
            }
        }
        // The two halves of this need different fields of `self`, and so does
        // the spawner: borrow them apart instead of through `self`.
        let stream = &mut self.stream;
        let puppets = &mut self.puppets;
        // One weapon given per pass: a give waits on the game for a few frames,
        // and a street of armed peds must not hold the fiber for seconds.
        let mut arming = 0u32;
        // LinkoArts: creates under way, and copies taken away this pass (a delete is not free).
        let mut under_way = puppets.values().filter(|r| r.pending.is_some()).count();
        let mut dropped = 0usize;
        for remote in puppets.values_mut() {
            // LinkoArts: a create started on an earlier pass, looked at once.
            let mut made = None;
            if let Some(mut pending) = remote.pending.take() {
                match spawner.poll(&mut pending) {
                    None => {
                        remote.pending = Some(pending);
                        continue;
                    }
                    Some(done) => made = Some(done),
                }
            }
            if made.is_none() && remote.entity.valid() && !near(remote.seen.p, DRAW_REACH + DRAW_SLACK) && dropped < 2 {
                // Gone out of reach: taken away, made again when it comes back.
                dropped += 1;
                unsafe { retire(hook, remote) };
                remote.retry = now;
                continue;
            }
            if made.is_none() && !remote.entity.valid() {
                if now < remote.retry || !spawner.room() || under_way >= PENDING_MOST || !near(remote.seen.p, DRAW_REACH) {
                    continue;
                }
                remote.retry = now + Duration::from_secs(2);
                let model = remote.seen.model();
                if !unsafe { stream.ready(hook, model, now) } {
                    continue;
                }
                let started = if remote.seen.k == entities::VEHICLE {
                    spawner.start_vehicle(hook, model, remote.seen.p, remote.seen.h)
                } else {
                    spawner.start_ped(hook, model, remote.seen.p, remote.seen.h)
                };
                match started {
                    Ok(mut pending) => match spawner.poll(&mut pending) {
                        None => {
                            under_way += 1;
                            remote.pending = Some(pending);
                            continue;
                        }
                        Some(done) => made = Some(done),
                    },
                    Err(why) => made = Some(Err(why)),
                }
            }
            if let Some(made) = made {
                let model = remote.seen.model();
                // Done after the copy went out of reach: not kept.
                if let Ok(entity) = &made
                    && !near(remote.seen.p, DRAW_REACH + DRAW_SLACK)
                {
                    unsafe { delete(hook, *entity) };
                    continue;
                }
                match made {
                    Ok(entity) => {
                        unsafe {
                            show_ped(hook, entity);
                            give_body(hook, entity);
                            if remote.seen.k == entities::VEHICLE {
                                start_engine(hook, entity);
                                // LinkoArts: a police car in its police version, its siren on.
                                remote.look = world_sync::CopyLook::default();
                                world_sync::dress_copy(hook, cfg, &mut remote.look, entity, &remote.seen);
                            } else {
                                give_gait(hook, entity);
                                // A copy of the host's ped is meant to be hurt
                                // and to fall where the host's does.
                                if remote.seen.hp > 0 {
                                    damageable(hook, entity);
                                    set_health(hook, entity, remote.seen.hp);
                                    remote.hp = remote.seen.hp;
                                }
                            }
                        }
                        remote.entity = entity;
                        remote.driver = None;
                        remote.walk = Walk::new(remote.seen.p, now);
                        remote.fresh = true;
                        remote.next_check = now;
                        remote.made_at = now;
                    }
                    Err(why) => spawn_note(hook, &format!("entity 0x{model:016X}: {why}")),
                }
                continue;
            }
            // LinkoArts: a car goes along its line every frame.
            if remote.seen.k == entities::VEHICLE {
                remote.play.frame(now);
                unsafe { drive_copy(hook, remote) };
            }
            // For the rest a packet is the only thing worth a native call: between two of
            // them the engine animates what it walks, so touching the entity every frame
            // only cost the fiber its rate.
            let fresh = std::mem::take(&mut remote.fresh);
            if !fresh && now < remote.next_check {
                continue;
            }
            remote.next_check = now + Duration::from_millis(500);
            if !unsafe { exists(hook, remote.entity) } {
                remote.entity = Entity::default();
                remote.driver = None;
                // LinkoArts: the game took it away soon after it was made: not again at once.
                if now.duration_since(remote.made_at) < GONE_SOON {
                    remote.retry = now + GONE_WAIT;
                }
                continue;
            }
            if remote.seen.k == entities::VEHICLE {
                unsafe { world_sync::dress_copy(hook, cfg, &mut remote.look, remote.entity, &remote.seen) };
                unsafe { seat_driver(hook, stream, spawner, remote, cfg, now) };
            } else {
                // What the host's ped has left, and what it is carrying: the
                // health is what makes a body fall here too, the weapon is
                // what is pointed at the street.
                if remote.seen.hp > 0 && remote.seen.hp != remote.hp {
                    remote.hp = remote.seen.hp;
                    unsafe { set_health(hook, remote.entity, remote.hp) };
                }
                if remote.seen.w != remote.gun && arming < 1 && now >= remote.gun_at {
                    arming += 1;
                    remote.gun_at = now + Duration::from_secs(6);
                    if unsafe { arm_puppet(hook, spawner, remote.entity, remote.seen.w) } {
                        remote.gun = remote.seen.w;
                    }
                }
                if fresh {
                    unsafe {
                        walk_to(
                            hook,
                            remote.entity,
                            remote.seen.p,
                            remote.seen.h,
                            &mut remote.walk,
                            remote.speed,
                            now,
                        )
                    };
                }
            }
        }
    }
}

// ---- LinkoArts: what the players' mods spawned ------------------------------
//
// The host's street reaches the clients, but what a client spawns from Kerosene's menu (a car,
// a crowd, bodyguards) stayed in the client's own game: the host's street does not have it, and
// a client sends no street. Kerosene tells this mod each ped and vehicle it creates
// (`crate::addon`); a client sends those that still exist on a packet of its own (`t` = "o"),
// and every other player draws them as puppets, one copy per player, the way a client draws the
// host's street. The host's own spawns already go in its street, so it sends none of these: a
// lobby with the author's version still sees the host's spawns as before.

/// The most own spawns one packet carries, nearest first.
const MAX_OWN_SPAWNS: usize = 16;
/// How far from the player an own spawn is still sent.
const OWN_SPAWN_RADIUS: f32 = 400.0;

struct Spawns {
    /// The puppets drawn for each other player's spawns, by player.
    crowds: HashMap<String, Neighbourhood>,
    next_read: Instant,
    /// What the log last said of Kerosene's spawn events.
    said: Option<bool>,
    /// LinkoArts: how many empty lists in a row have gone out.
    empties: u8,
}

impl Spawns {
    fn new() -> Spawns {
        Spawns { crowds: HashMap::new(), next_read: Instant::now(), said: None, empties: 0 }
    }

    /// This player's own spawns that still exist, for the others when this player is a client.
    /// Returns them all (with whether each is a vehicle), for the host's street to leave out
    /// nothing it did before.
    ///
    /// LinkoArts: `police` (the police around a player with stars, see `world_sync`) goes on the
    /// same packet, whatever this player's role: the host's street leaves it out.
    #[allow(clippy::too_many_arguments)]
    ///
    /// LinkoArts: `bought`, the last vehicle bought in the Home menu (`perks_act`) and a civil
    /// job's work vehicle (`jobcar_act`), are this player's own spawns as well: made by this mod,
    /// not Kerosene, so not in its list.
    unsafe fn publish(
        &mut self,
        hook: &Hook,
        shared: &Shared,
        ped: Entity,
        cfg: &Config,
        now: Instant,
        police: &[entities::Seen],
        bought: &[Entity],
    ) {
        let took = crate::addon::subscribed();
        if took.is_some() && took != self.said {
            self.said = took;
            log_line(
                hook,
                if took == Some(true) {
                    "spawns: Kerosene tells this mod what it spawns; a client sends them to the lobby"
                } else {
                    "spawns: this Kerosene has no spawn events (0.10 or newer has them); spawns stay local"
                },
            );
        }
        crate::addon::keep(|s| unsafe { exists(hook, Entity { a: s.entity[0], b: s.entity[1] }) });
        if !cfg.entities || now < self.next_read {
            return;
        }
        self.next_read = now + Duration::from_millis(1000 / cfg.ent_hz.clamp(1, 10) as u64);
        // The host's own spawns are in its street already; its police is not.
        // LinkoArts: with one street for everyone nobody's are in a street: they go here.
        let host = shared.status().role == "host" && crate::street::role() == crate::street::Role::Off;
        let mut mine = if host { Vec::new() } else { crate::addon::spawned() };
        for &car in bought {
            if !host && !mine.iter().any(|s| s.entity == [car.a, car.b]) && unsafe { exists(hook, car) } {
                let model = unsafe { cell(hook, id::GET_ENTITY_MODEL, &car.cells()) };
                mine.push(crate::addon::Spawned { entity: [car.a, car.b], model, vehicle: true });
            }
        }
        if !ped.valid() || (mine.is_empty() && police.is_empty() && shared.local_spawns().is_none()) {
            shared.set_local_spawns(None);
            return;
        }
        let here = unsafe { coords(hook, ped) };
        let own_car = unsafe { vehicle_in(hook, ped) };
        let mut list: Vec<entities::Seen> = Vec::new();
        for s in &mine {
            let e = Entity { a: s.entity[0], b: s.entity[1] };
            // The car the player sits in crosses over as the player's ride; a spawned ped in a
            // car is drawn by the car, which brings a driver of its own.
            if Some(e) == own_car || (!s.vehicle && unsafe { riding(hook, e) }) {
                continue;
            }
            let seen = unsafe { seen_of(hook, e) };
            if seen.m != 0 && apart(here, seen.p) <= OWN_SPAWN_RADIUS {
                list.push(seen);
            }
        }
        list.sort_by(|a, b| apart(here, a.p).total_cmp(&apart(here, b.p)));
        list.truncate(MAX_OWN_SPAWNS);
        list.extend(police.iter().copied());
        // An empty list goes out a few times, so the others take the last copies away at once,
        // and then nothing goes at all.
        if list.is_empty() {
            self.empties = self.empties.saturating_add(1);
            if self.empties > entities::MISSES {
                shared.set_local_spawns(None);
                return;
            }
        } else {
            self.empties = 0;
        }
        shared.set_local_spawns(Some(list));
    }

    /// The other players' spawns, drawn here.
    unsafe fn follow(
        &mut self,
        hook: &Hook,
        spawner: &mut create::Spawner,
        shared: &Shared,
        cfg: &Config,
        now: Instant,
    ) {
        let fresh = shared.peer_spawns();
        let me = shared.local().map(|l| l.p);
        for (uid, street) in &fresh {
            let crowd = self.crowds.entry(uid.clone()).or_insert_with(Neighbourhood::new);
            unsafe { crowd.follow_list(hook, spawner, cfg, Some(street.clone()), false, me, now) };
        }
        for (uid, crowd) in self.crowds.iter_mut() {
            if !fresh.iter().any(|(u, _)| u == uid) {
                // Gone quiet: the puppets stay a moment, then go (as the host's street does).
                unsafe { crowd.follow_list(hook, spawner, cfg, None, false, me, now) };
            }
        }
        self.crowds.retain(|_, crowd| crowd.heard.is_some() || !crowd.puppets.is_empty());
    }

    /// Every puppet drawn for the other players' spawns.
    fn made(&self) -> Vec<Entity> {
        self.crowds.values().flat_map(Neighbourhood::made).collect()
    }
}

/// The models the peers are drawn with: the configured one first, so a server
/// keeps the look it was given, then the game's protagonist (Jason or Lucia)
/// and an ambient ped, so a name the game never loads still leaves something on
/// screen.
/// The models a puppet may be made of, in the order they are tried: the
/// configured one, then two ambient pedestrians taken from Kerosene's own code
/// (so the build has them), then the protagonist, so a typo in `settings.ini`
/// still leaves the other players something to see.
fn model_names(configured: &str) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for name in [
        configured,
        "player_story000_00",
        "g_m_m_guardia_00",
        "a_m_y_beach_01",
    ] {
        if model::key_of(name).is_ok() && !names.iter().any(|n: &String| n == name) {
            names.push(name.to_string());
        }
    }
    names
}

fn model_candidates(configured: &str) -> Vec<u64> {
    model_names(configured)
        .iter()
        .filter_map(|name| model::key_of(name).ok())
        .collect()
}

/// The ped model, asked for once a second until the game reports it streamed
/// in. A name the game never loads is dropped for the next candidate, so a
/// typo in `settings.ini` does not leave the lobby pedless.
/// How long one model gets to stream in before the next candidate is tried: a
/// story character's model is heavy, so this is generous.
const WAIT_FOR_MODEL: Duration = Duration::from_secs(20);

struct Models {
    keys: Vec<u64>,
    names: Vec<String>,
    at: usize,
    ready: bool,
    next_request: Instant,
    next_switch: Instant,
}

impl Models {
    fn new(keys: Vec<u64>, names: Vec<String>, now: Instant) -> Models {
        Models {
            keys,
            names,
            at: 0,
            ready: false,
            next_request: now,
            next_switch: now + WAIT_FOR_MODEL,
        }
    }

    fn key(&self) -> u64 {
        self.keys.get(self.at).copied().unwrap_or(0)
    }

    /// The name of the candidate at `at`, for the log.
    fn name(&self) -> &str {
        self.names.get(self.at).map(String::as_str).unwrap_or("?")
    }

    fn ready(&self) -> bool {
        self.ready
    }

    /// TRUE once the model is streamed in; a note when that changes.
    unsafe fn poll(&mut self, hook: &Hook, now: Instant) -> Option<String> {
        if self.ready || self.keys.is_empty() {
            return None;
        }
        let key = self.key();
        if now >= self.next_request {
            self.next_request = now + Duration::from_secs(1);
            unsafe { call(hook, id::REQUEST_MODEL, &[key, 0]) };
        }
        let loaded = unsafe { cell(hook, id::HAS_MODEL_LOADED, &[key]) } & 0xFF != 0;
        if loaded {
            self.ready = true;
            return Some(format!("ped model {} (0x{key:016X}) ready", self.name()));
        }
        if now >= self.next_switch && self.at + 1 < self.keys.len() {
            let missed = self.name().to_string();
            self.at += 1;
            self.next_switch = now + WAIT_FOR_MODEL;
            self.next_request = now;
            return Some(format!(
                "model {missed} (0x{key:016X}) did not load; trying {} (0x{:016X})",
                self.name(),
                self.key()
            ));
        }
        None
    }

    /// Moves on to the next candidate after the game refused what we made of
    /// this one; a note when it did.
    fn refused(&mut self, now: Instant) -> Option<String> {
        if self.at + 1 >= self.keys.len() {
            return None;
        }
        let refused = self.key();
        let refused_name = self.name().to_string();
        self.at += 1;
        self.ready = false;
        self.next_request = now;
        self.next_switch = now + WAIT_FOR_MODEL;
        Some(format!(
            "model {refused_name} (0x{refused:016X}) was refused; trying {} (0x{:016X})",
            self.name(),
            self.key()
        ))
    }
}

/// One line per distinct state of the copied world, not one a second: the log
/// says how much the host hands out and how much arrives.
static LAST_ENT: Mutex<String> = Mutex::new(String::new());

fn ent_line(hook: &Hook, note: &str) {
    if let Ok(mut last) = LAST_ENT.lock() {
        if *last == note {
            return;
        }
        *last = note.to_string();
    }
    log_line(hook, note);
}

/// One line per distinct spawn failure, not one every retry.
fn spawn_note(hook: &Hook, note: &str) {
    if let Ok(mut last) = LAST_SPAWN.lock() {
        if *last == note {
            return;
        }
        *last = note.to_string();
    }
    log_line(hook, &format!("no ped: {note}"));
}

/// Called from `DllMain`: leaves the loader lock at once and sets the mod up
/// on a thread of its own.
pub fn start(module: Module) {
    // A raw handle is not `Send`; the integer is, and it is the same value.
    let handle = module as usize;
    let _ = std::thread::Builder::new()
        .name("multi-boot".into())
        .spawn(move || unsafe { boot(handle as Module) });
}

/// Called from `DllMain` on unload: stop the fiber before the code goes away.
pub fn stop(module: Module) {
    if let Some(hook) = HOOK.get() {
        if let Some(unregister) = hook.script_unregister {
            unsafe { unregister(module) };
        }
    }
}

/// LinkoArts: a hot reload put a newer copy of the mod in the game (`crate::unload`). ViceHook
/// has stopped this copy's fiber already, so a short one takes this copy's doubles and copies
/// out of the world (the newer copy draws its own) and ends; the pose step stops changing
/// faces and only hands each skeleton on.
fn let_go_of_world() {
    // Left as it is: a game thread may be reading it; this copy frees nothing any more.
    FACE_SETS.store(std::ptr::null_mut(), Ordering::Release);
    let module = MODULE.load(Ordering::Acquire);
    if let Some(hook) = HOOK.get()
        && module != 0
    {
        unsafe { (hook.script_register)(module as Module, let_go_main) };
    }
}

unsafe extern "system" fn let_go_main() {
    let Some(hook) = HOOK.get() else { return };
    let ours = OURS.lock().map(|mut ours| std::mem::take(&mut *ours)).unwrap_or_default();
    let mut gone = 0;
    for e in ours {
        if e.valid() && unsafe { exists(hook, e) } {
            unsafe { delete(hook, e) };
            gone += 1;
        }
    }
    log_line(
        hook,
        &format!("hot reload: copy {} let go: out of its lobby, {gone} of its entities removed", crate::unload::number()),
    );
    if let Some(unregister) = hook.script_unregister {
        unsafe { unregister(MODULE.load(Ordering::Acquire) as Module) };
    }
    // A script never returns; ViceHook drops this one before it is resumed again.
    loop {
        unsafe { (hook.script_wait)(1000) };
    }
}

unsafe fn boot(module: Module) {
    let Some(hook) = (unsafe { Hook::resolve() }) else { return };
    if HOOK.set(hook).is_err() {
        return;
    }
    let hook = HOOK.get().expect("set above");
    MODULE.store(module as usize, Ordering::Release);
    let cfg = load_config(module);
    HUD.store(cfg.hud, Ordering::Relaxed);
    NAMES.store(cfg.names, Ordering::Relaxed);
    LIST_KEY.store(crate::config::key_code(&cfg.players_key), Ordering::Relaxed);
    HUD_KEY.store(crate::config::key_code(&cfg.hud_key), Ordering::Relaxed);
    let _ = CONFIG.set(cfg.clone());

    log_line(
        hook,
        &format!("Kerosene Multi {} (LinkoArts release {}) on {}", crate::VERSION, crate::linkoarts_release(), cfg.game_id),
    );
    log_line(hook, &format!("settings: lobby_code={:?} sync_hz={} model={}", cfg.lobby_code, cfg.sync_hz, cfg.ped_model));
    log_line(hook, &format!("legs: gait={} legs_test={}", cfg.gait, cfg.legs_test));
    if cfg.legs_test != 0
        && let Some((settings, _)) = config_files(module)
        && let Some(folder) = settings.parent()
    {
        let _ = LEGS_LOG.set(folder.join("legs-test.log"));
        let mut t = LocalTime::default();
        unsafe { GetLocalTime(&mut t) };
        legs_note(
            hook,
            &format!(
                "---- legs test, {}-{:02}-{:02}: Kerosene Multi {}, gait={} legs_test={}",
                t.year,
                t.month,
                t.day,
                crate::VERSION,
                cfg.gait,
                cfg.legs_test
            ),
        );
    }

    // LinkoArts: what the Home menu sells (`crate::perks`), beside settings.ini.
    if let Some((settings, _)) = config_files(module)
        && let Some(folder) = settings.parent()
    {
        let _ = story_debug::DIR.set(folder.to_path_buf());
        if let Err(e) = rp_act::game_words_back() {
            log_line(hook, &format!("rp: the labels' file not begun again: {e}"));
        }
        crate::pack::set_dir(folder);
        crate::uniform::set_dir(folder);
        let (car, air, place) = crate::perks::load(folder);
        log_line(hook, &format!("perks: {car} vehicles, {air} aircraft, {place} places (perks.ini)"));
    }

    // LinkoArts: after a hot reload the copy this one replaced leaves its lobby first
    // (`crate::unload`); nothing of this copy reads or writes the files or dials before.
    let turn = crate::unload::wait_turn(Duration::from_secs(3));
    log_line(hook, &crate::unload::note(turn));
    if turn == crate::unload::Turn::Retired {
        return;
    }

    let shared = Arc::new(Shared::new());
    shared.update(|s| s.enabled = cfg.enabled);
    let _ = SHARED.set(Arc::clone(&shared));

    let log: net::Log = Arc::new(move |line: &str| {
        if let Some(hook) = HOOK.get() {
            log_line(hook, line);
        }
    });

    // The settings file is re-read while the game runs (LinkoArts Launcher and
    // a hand edit both change it), and what the mod does is written back once a
    // second for anything outside the game to read.  LinkoArts: the same thread
    // looks for an order from F10 (`Multi/command.ini`) four times a second,
    // and writes the status at once when it answered one.
    let live = Arc::new(match config_files(module) {
        Some((settings, status)) => Live::new(settings, status, cfg.clone()),
        // No folder to read or write: the settings stay the ones from startup.
        None => Live::new(PathBuf::new(), PathBuf::new(), cfg.clone()),
    });
    let _ = LIVE.set(Arc::clone(&live));
    let published = Arc::clone(&live);
    let watched = Arc::clone(&shared);
    let _ = std::thread::Builder::new()
        .name("multi-live".into())
        .spawn(move || {
            let mut commands = crate::control::Commands::new();
            let mut next = Instant::now();
            // LinkoArts: `hud` as the file last said it. A change of it (F10's "Status line")
            // shows or hides the status line at once; the hud key still flips it in between.
            let mut hud_setting = published.config().hud;
            loop {
                // LinkoArts: a newer copy of the mod took over (`crate::unload`): this one
                // leaves its lobby (the net thread sees the epoch move), takes its doubles out
                // of the world, and neither answers F10 nor writes the status any more.
                if crate::unload::retired() {
                    watched.bump_epoch();
                    let_go_of_world();
                    crate::unload::park();
                }
                let answered = commands.poll(&published, &watched);
                if answered || Instant::now() >= next {
                    if Instant::now() >= next {
                        if published.reload() {
                            NAMES.store(published.config().names, Ordering::Relaxed);
                            let hud = published.config().hud;
                            if hud != hud_setting {
                                hud_setting = hud;
                                HUD.store(hud, Ordering::Relaxed);
                            }
                        }
                        next = Instant::now() + Duration::from_millis(1000);
                    }
                    published.publish_with(
                        &watched.status(),
                        watched.peers().len(),
                        &watched.peer_ages(),
                        &watched.recent_left(),
                    );
                }
                std::thread::sleep(crate::control::POLL);
            }
        });

    let _ = std::thread::Builder::new()
        .name("multi-net".into())
        .spawn(move || net::run(shared, live, log));

    if let Some(register) = hook.keyboard_register {
        unsafe { register(on_key) };
    }
    unsafe { (hook.script_register)(module, script_main) };
}

fn log_line(hook: &Hook, line: &str) {
    if let Some(log) = hook.log {
        if let Ok(text) = CString::new(line.replace('\0', "")) {
            unsafe { log(text.as_ptr() as *const u8) };
        }
    }
}

/// Whether the player list's key is down right now.  Asked of the system once
/// a frame rather than through ViceHook's keyboard handler: the list has to go
/// away the moment the key is let go, and a release is exactly what a handler
/// that only reports key-downs never tells us.
fn list_held() -> bool {
    let key = LIST_KEY.load(Ordering::Relaxed);
    key != 0 && (unsafe { GetAsyncKeyState(key as i32) } as u16) & 0x8000 != 0
}

/// `hud_key` (F8 by default) shows and hides the status line.
unsafe extern "system" fn on_key(key: u32, _repeats: u16, _scan: u8, _extended: i32, _alt: i32, was_down: i32, up_now: i32) {
    let hud_key = HUD_KEY.load(Ordering::Relaxed);
    if hud_key != 0 && key == hud_key && was_down == 0 && up_now != 0 {
        hud_switch().fetch_xor(true, Ordering::Relaxed);
    }
}

/// How often a lobby's log says what the mod's own pass costs.
const LOAD_EVERY: Duration = Duration::from_secs(10);

/// LinkoArts: the parts of a pass, each one's longest since the last load line (ns), so the
/// line says which part a long pass spent its time in.
const PART_NAMES: [&str; 20] = [
    "own player", "world", "shots out", "street out", "street in", "spawns out", "spawns in", "sweep",
    "models", "players", "shots in", "fight", "names", "hud", "outfits", "shapes", "police out", "car state",
    "perks", "progress",
];
static PART_WORST: [AtomicU64; 20] = [const { AtomicU64::new(0) }; 20];

/// LinkoArts: the time since `*last` goes to part `i`'s longest; `*last` moves on.
fn part_done(i: usize, last: &mut Instant) {
    let now = Instant::now();
    PART_WORST[i].fetch_max(now.duration_since(*last).as_nanos() as u64, Ordering::Relaxed);
    *last = now;
}

/// LinkoArts: the three slowest parts since the last line, and a new start.
fn slowest_parts() -> String {
    let mut all: Vec<(u64, &str)> = PART_WORST.iter().zip(PART_NAMES).map(|(w, n)| (w.swap(0, Ordering::Relaxed), n)).collect();
    all.sort_by(|a, b| b.0.cmp(&a.0));
    // Only parts that took a measurable time (0.1 ms or more).
    all.iter()
        .take(3)
        .filter(|(ns, _)| *ns >= 100_000)
        .map(|(ns, n)| format!("{n} {:.1} ms", *ns as f64 / 1e6))
        .collect::<Vec<_>>()
        .join(", ")
}

/// What the mod's own pass costs the game: how many passes a second, how long
/// one takes and the longest of them.  A stutter that is the mod's shows here;
/// one that is the game's own (or the emulator's) does not.
struct Load {
    since: Instant,
    passes: u32,
    total: Duration,
    worst: Duration,
}

impl Load {
    fn new(now: Instant) -> Load {
        Load { since: now, passes: 0, total: Duration::ZERO, worst: Duration::ZERO }
    }

    /// Counts one pass that took `spent`; every [`LOAD_EVERY`] it returns the
    /// line for the log and starts over.
    fn add(&mut self, spent: Duration, now: Instant) -> Option<String> {
        self.passes += 1;
        self.total += spent;
        self.worst = self.worst.max(spent);
        let over = now.saturating_duration_since(self.since);
        if over < LOAD_EVERY {
            return None;
        }
        let mut line = format!(
            "load: {:.0} passes a second, {:.2} ms each, the longest {:.1} ms",
            self.passes as f32 / over.as_secs_f32(),
            self.total.as_secs_f32() * 1000.0 / self.passes as f32,
            self.worst.as_secs_f32() * 1000.0,
        );
        let parts = slowest_parts();
        if !parts.is_empty() {
            line.push_str("; the slowest parts: ");
            line.push_str(&parts);
        }
        *self = Load::new(now);
        Some(line)
    }
}

/// The script fiber: never returns, gives the frame back every pass.
unsafe extern "system" fn script_main() {
    let Some(hook) = HOOK.get() else { return };
    let Some(shared) = SHARED.get() else { return };
    let cfg = CONFIG.get().cloned().unwrap_or_default();
    let mut models = Models::new(
        model_candidates(&cfg.ped_model),
        model_names(&cfg.ped_model),
        Instant::now(),
    );
    let mut spawner = create::Spawner::new();
    log_line(
        hook,
        &format!("remote peds: {} (0x{:016X})", cfg.ped_model, models.key()),
    );

    let mut puppets: HashMap<String, Puppet> = HashMap::new();
    let mut applied = Applied::new();
    let mut neighbourhood = Neighbourhood::new();
    let mut spawns = Spawns::new();
    let mut combat = Gunplay::new();
    let mut legs_test = LegsTest::new(Instant::now());
    let mut dresser = Dresser::default();
    let mut load = Load::new(Instant::now());
    let mut sync = world_sync::WorldSync::new(Instant::now());
    let mut perks = perks_act::PerksAct::new(Instant::now());
    let mut progress = progress_act::ProgressAct::new(Instant::now());
    let mut rp = rp_act::RpAct::default();
    // LinkoArts: «Мои облики» through Modmee's look entry (`crate::lookbook`).
    let mut looks = look_act::LookAct::default();
    let mut radio = radio_act::RadioAct::default();
    #[cfg(feature = "audit")]
    let mut audit = audit_act::Audit::default();
    // LinkoArts: ViceHook's console and plugin reload, off on a server locked against menus.
    let mut hook_keys = unsafe { hook_keys::HookKeys::new(hook, story_debug::DIR.get().map(|p| p.as_path())) };
    let mut next_keys = Instant::now();
    loop {
        let now = Instant::now();
        spawner.new_pass();
        unsafe {
            tick(
                hook,
                shared,
                &cfg,
                &mut models,
                &mut spawner,
                &mut puppets,
                &mut applied,
                &mut neighbourhood,
                &mut spawns,
                &mut combat,
                &mut legs_test,
                &mut dresser,
                &mut sync,
                &mut perks,
                &mut progress,
                &mut rp,
                now,
            )
        };
        if !crate::saves::solo() {
            unsafe { looks.tick(hook, shared, now) };
        }
        // Every frame, solo and online: the swap is seen the frame it happens.
        unsafe { radio.tick(hook, now) };
        #[cfg(feature = "audit")]
        unsafe {
            audit.tick(hook, now)
        };
        if now >= next_keys {
            next_keys = now + Duration::from_millis(500);
            // From the greeting on (signing in, making an RP character), not only in a lobby.
            let status = shared.status();
            let locked = status.account.menu_locked();
            // The server's greeting waiting for its «Далее»: nothing of the mod's over it (`crate::cover`).
            crate::cover::set_greeting(status.account.welcome_pending && status.account.welcome.is_some(), status.in_world, now);
            unsafe { hook_keys.tick(hook, locked) };
        }
        // Said only in a lobby: alone there is nothing of ours to weigh (a single-player start's
        // light pass too, to see that it weighs nothing).
        if let Some(line) = load.add(now.elapsed(), Instant::now())
            && (crate::saves::solo() || shared.status().connected)
        {
            log_line(hook, &line);
        }
        unsafe { (hook.script_wait)(0) };
    }
}

/// LinkoArts: Jason or Lucia (`crate::lead`): who the player is, and a swap asked for, to Kerosene
/// (four times a second; the kept lead once the player is in the world, before they are put back).
unsafe fn lead_tick(hook: &Hook, shared: &Shared, ped: Entity, now: Instant) {
    thread_local! {
        static LEAD_NEXT: std::cell::Cell<Option<Instant>> = const { std::cell::Cell::new(None) };
    }
    if !ped.valid() || LEAD_NEXT.with(|n| n.get().is_some_and(|at| now < at)) {
        return;
    }
    LEAD_NEXT.with(|n| n.set(Some(now + Duration::from_millis(250))));
    let local = shared.local();
    let model = local.as_ref().map_or(0, |l| l.model);
    let in_vehicle = local.as_ref().is_some_and(|l| l.vehicle.is_some() || l.seat.is_some());
    let placed = shared.status().in_world && !crate::progress::restore_waiting();
    // The swap comes before the putting back, never during it (`progress::waits_for_lead`).
    let may_swap = shared.status().in_world && !crate::progress::moving();
    crate::lead::seen(crate::lead::Lead::of_model(model), in_vehicle || !may_swap, crate::addon::lead_supported());
    if let Some(to) = crate::lead::take_ask() {
        log_line(hook, &format!("lead: swapping into {} (Kerosene)", to.word()));
        if let Err(why) = crate::addon::switch_lead(to)
            && let Some(text) = crate::lead::done(false, why)
        {
            crate::chat::local("warn", "Персонаж", &text);
        }
    }
    // An RP character's base (`crate::rpstart`), once the player stands in the world.
    if placed
        && !in_vehicle
        && let Some((key, look)) = crate::rpstart::take_model()
    {
        log_line(hook, &format!("rp: the model {key:016X}, look {look} (Kerosene)"));
        if let Err(why) = crate::addon::wear_model(key, look) {
            crate::rpstart::model_done(false, why);
        }
    }
    // Its tattoos and hairstyle: one wardrobe piece a pass (Kerosene's `wear_item`).
    if placed
        && !in_vehicle
        && let Some((item, on)) = crate::rpstart::take_item()
    {
        log_line(hook, &format!("rp: the piece {item:08X} {} (Kerosene)", if on { "on" } else { "off" }));
        if let Err(why) = crate::addon::wear_item(item, on) {
            crate::rpstart::item_done(false, why);
        }
    } else if placed
        && !in_vehicle
        // The uniform goes on last: over the right hero, the base look and the clothes kept.
        && uniform_turn(shared, now)
        && let Some((item, on)) = crate::uniform::step_items(crate::lead::now(), crate::addon::items_supported())
    {
        // A uniform without Modmee: its wardrobe pieces, one a pass (`crate::uniform`).
        log_line(hook, &format!("uniform: the piece {item:08X} {} (Kerosene's wardrobe)", if on { "on" } else { "off" }));
        if let Err(why) = crate::addon::wear_uniform_piece(item, on) {
            crate::uniform::piece_done(false, why);
        }
    }
    if let Some(keys) = shared.restore_outfit().filter(|keys| !keys.is_empty()) {
        crate::uniform::going_on(&keys);
    }
    // The uniform is off: the player's own clothes (`Dresser` puts them on).
    if let Some(keys) = crate::uniform::take_own() {
        shared.set_restore_outfit(keys);
    }
}

/// LinkoArts: whether the shift's uniform may go on now (`crate::dressing`).
fn uniform_turn(shared: &Shared, now: Instant) -> bool {
    let busy = crate::dressing::base_going() || shared.restore_outfit().is_some_and(|keys| !keys.is_empty());
    crate::dressing::uniform_turn(shared.status().in_world, busy, now)
}

/// LinkoArts: a single-player start's pass: four times a second the player (its model and car, for
/// Jason or Lucia), whether it is in the world (`perks_act`) and Home's swap; nothing of the online.
unsafe fn solo_tick(hook: &Hook, shared: &Shared, cfg: &Config, spawner: &mut create::Spawner, perks: &mut perks_act::PerksAct, now: Instant) {
    thread_local! {
        static NEXT: std::cell::Cell<Option<Instant>> = const { std::cell::Cell::new(None) };
    }
    // LinkoArts: a car's nitro (`crate::nitro`): every frame, any car the player drives.
    if let Ok(mut nitro) = NITRO.lock() {
        let ped = unsafe { entity_of(hook, id::PLAYER_PED_ID, &[]) };
        unsafe { nitro.get_or_insert_with(Default::default).tick(hook, cfg, ped, None, now) };
    }
    if NEXT.with(|n| n.get().is_some_and(|at| now < at)) {
        return;
    }
    NEXT.with(|n| n.set(Some(now + Duration::from_millis(250))));
    let ped = unsafe { entity_of(hook, id::PLAYER_PED_ID, &[]) };
    if ped.valid() {
        let car_in = unsafe { vehicle_in(hook, ped) };
        let hp = unsafe { health(hook, ped) };
        shared.set_local(Some(Local {
            p: unsafe { coords(hook, ped) },
            h: unsafe { heading(hook, ped) },
            hp,
            alive: hp > 0 && !unsafe { dead_or_dying(hook, ped) },
            at: now,
            vehicle: if car_in.is_some() { unsafe { ride_of(hook, ped) } } else { None },
            gun: Gun::default(),
            model: unsafe { cell(hook, id::GET_ENTITY_MODEL, &ped.cells()) },
            seat: None,
        }));
    } else {
        shared.set_local(None);
    }
    unsafe { perks.watch_save(hook, ped) };
    unsafe { perks.tick(hook, cfg, spawner, ped, now) };
    unsafe { lead_tick(hook, shared, ped, now) };
}

#[allow(clippy::too_many_arguments)]
unsafe fn tick(
    hook: &Hook,
    shared: &Shared,
    cfg: &Config,
    models: &mut Models,
    spawner: &mut create::Spawner,
    puppets: &mut HashMap<String, Puppet>,
    applied: &mut Applied,
    neighbourhood: &mut Neighbourhood,
    spawns: &mut Spawns,
    combat: &mut Gunplay,
    legs_test: &mut LegsTest,
    dresser: &mut Dresser,
    sync: &mut world_sync::WorldSync,
    perks: &mut perks_act::PerksAct,
    progress: &mut progress_act::ProgressAct,
    rp: &mut rp_act::RpAct,
    now: Instant,
) {
    // LinkoArts: a single-player start (`crate::saves::solo`): Home's Jason or Lucia only.
    if crate::saves::solo() {
        unsafe { solo_tick(hook, shared, cfg, spawner, perks, now) };
        return;
    }
    // The local player, which only we are authoritative on.
    let mut part_at = Instant::now();
    let ped = unsafe { entity_of(hook, id::PLAYER_PED_ID, &[]) };
    let mut gun = Gun::default();
    // The same player, when alive and on foot: who the legs test is laid for.
    let mut on_foot = None;
    // LinkoArts: the car this player drives or sits in (not another player's copy): where the
    // others' passengers in it are seated.
    let mut own_car: Option<Entity> = None;
    // LinkoArts: this game's own stars (`wanted_sync`, `police_sync`).
    let mut wanted = 0;
    if ped.valid() {
        let p = unsafe { coords(hook, ped) };
        let h = unsafe { heading(hook, ped) };
        let hp = unsafe { health(hook, ped) };
        let dead = unsafe { dead_or_dying(hook, ped) };
        // A player in a car owns that car too: it crosses over with him, and
        // the other side drives it instead of watching a ped chase it.
        // LinkoArts: unless the car is the copy of another player's: then this player is
        // their passenger, and says whose car and which seat instead.
        let car_in = unsafe { vehicle_in(hook, ped) };
        let owner = car_in.and_then(|car| puppets.values().find(|p| p.ride == Some(car)).map(|p| (car, p.name.clone())));
        let (vehicle, seat) = match owner {
            Some((car, name)) => {
                let s = unsafe { seat_of(hook, ped, car) }.unwrap_or(0).max(0);
                (None, Some(crate::proto::Seat { o: name, s }))
            }
            None => (if car_in.is_some() { unsafe { ride_of(hook, ped) } } else { None }, None),
        };
        // LinkoArts: the car goes out with its doors, windows, health, siren and version.
        let car_at = Instant::now();
        let vehicle = vehicle.map(|ride| unsafe { sync.own_car(hook, cfg, car_in, ride, now) });
        // LinkoArts: and with a service car's light bar and spotlight (`crate::police`).
        let vehicle = vehicle.map(|ride| police_act::outgoing(car_in, ride));
        // And with its nitro's flame (`crate::nitro`).
        let vehicle = vehicle.map(nitro_act::outgoing);
        // And with its garage's id (`crate::garage`).
        let vehicle = vehicle.map(|ride| garage_act::outgoing(car_in, ride));
        PART_WORST[17].fetch_max(car_at.elapsed().as_nanos() as u64, Ordering::Relaxed);
        own_car = if seat.is_none() { car_in } else { None };
        if car_in.is_none() && !dead {
            let rides: Vec<Entity> = puppets.values().filter_map(|p| p.ride).collect();
            unsafe { board(hook, ped, &rides, now) };
        }
        gun = unsafe { gun_of(hook, ped) };
        // What this game has: the host sends it, the clients copy it.
        let world = unsafe { world_of(hook, ped) };
        wanted = world.wl;
        // LinkoArts: the player's own stars, and a reload, ride on the gun.
        if cfg.wanted_sync {
            gun.wl = world.wl.clamp(0, 5) as u8;
        }
        gun.rl = unsafe { world_sync::reloading(hook, cfg, ped) };
        if vehicle.is_none() && !dead {
            on_foot = Some((p, h));
        }
        shared.set_local(Some(Local {
            p,
            h,
            hp,
            alive: !dead && hp > 0,
            at: now,
            vehicle,
            gun,
            model: unsafe { cell(hook, id::GET_ENTITY_MODEL, &ped.cells()) },
            seat,
        }));
        shared.set_local_world(Some(world));
    } else {
        shared.set_local(None);
        shared.set_local_world(None);
    }
    part_done(0, &mut part_at);
    unsafe { follow(hook, shared, ped, applied, cfg.host_wanted, now) };
    part_done(1, &mut part_at);
    // The local player's round, and the other players' rounds fired here.
    if ped.valid() {
        unsafe { combat.fire(hook, shared, ped, gun, now) };
    }
    unsafe { sync.throws(hook, cfg, shared, ped, gun, now) };
    // The puppets this mod drew are ours, not the world's to read back.
    // So are the copies of the other players' spawns.
    let mut made: Vec<Entity> = puppets
        .values()
        .flat_map(|puppet| {
            [
                puppet.entity,
                puppet.ride.unwrap_or_default(),
                puppet.guide.as_ref().map(|guide| guide.ped).unwrap_or_default(),
            ]
        })
        .collect();
    made.extend(spawns.made());
    made.extend(street_act::copies());
    // LinkoArts: the garages' parked copies (`garage_act`): the mod's own, not the street's.
    made.extend(garage_act::entities());
    // LinkoArts: what a hot reload would leave behind ([`let_go_of_world`]).
    if let Ok(mut ours) = OURS.lock() {
        ours.clear();
        ours.extend(made.iter().copied().filter(Entity::valid));
        ours.extend(neighbourhood.made());
        ours.extend(street_act::made());
        if let Ok(npcs) = NPCS.lock() {
            ours.extend(npcs.iter().flat_map(|n| n.made()));
        }
    }
    part_done(2, &mut part_at);
    // LinkoArts: the police around this player while they have stars: on the packet of this
    // player's spawns, not in the host's street (whose copies would have no siren).
    unsafe { sync.police(hook, cfg, shared, ped, wanted, &made, now) };
    let players: Vec<Entity> = puppets.values().map(|p| p.entity).filter(Entity::valid).collect();
    unsafe { sync.cops(hook, cfg, ped, &players, now) };
    made.extend(sync.police_entities());
    part_done(16, &mut part_at);
    // LinkoArts: what the Home menu sold (`crate::perks`): a car, a teleport.
    unsafe { perks.watch_save(hook, ped) };
    unsafe { perks.tick(hook, cfg, spawner, ped, now) };
    part_done(18, &mut part_at);
    // LinkoArts: the progress kept on the server, and the player put back where they left.
    unsafe { progress.tick(hook, shared, spawner, perks, ped, now) };
    // LinkoArts: what a thing bought at an RP business does (`crate::rpbiz`): health, armour, a
    // repair, a weapon.
    unsafe { biz_act::tick(hook, spawner, perks, ped, now) };
    // LinkoArts: an RP server's knockout, hospital and jail (`crate::rp`).
    unsafe { rp.tick(hook, cfg, perks, ped, now) };
    // LinkoArts: a car's nitro (`crate::nitro`): in a lobby any car, on an RP server a tuned one.
    if let Ok(mut nitro) = NITRO.lock() {
        unsafe { nitro.get_or_insert_with(Default::default).tick(hook, cfg, ped, perks.bought(), now) };
    }
    // LinkoArts: the garage's cars: their look, their places, the parked ones (`crate::garage`).
    if let Ok(mut garage) = GARAGE.lock() {
        unsafe { garage.get_or_insert_with(Default::default).tick(hook, cfg, spawner, ped, now) };
    }
    // LinkoArts: the police's tools (`crate::police`).
    if let Ok(mut police) = POLICE.lock() {
        unsafe { police.get_or_insert_with(Default::default).tick(hook, cfg, spawner, ped, now) };
    }
    // LinkoArts: the black market's weapons (`crate::crime`).
    if let Ok(mut crime) = CRIME.lock() {
        unsafe { crime.get_or_insert_with(Default::default).tick(hook, spawner, ped, now) };
    }
    // LinkoArts: the people at the server's places (`crate::npcs`): each player's own, so not of the
    // street a host sends (`made`).
    if let Ok(mut npcs) = NPCS.lock() {
        let npcs = npcs.get_or_insert_with(Default::default);
        unsafe { npcs.tick(hook, spawner, ped, shared.in_world(), now) };
        made.extend(npcs.made());
    }
    // LinkoArts: a civil job's work vehicle, and a repair for the mechanic's call (`crate::jobs`).
    let mut own: Vec<Entity> = perks.bought().into_iter().collect();
    let mut apart_seen: Vec<entities::Seen> = sync.police_seen();
    if let Ok(mut jobcar) = JOBCAR.lock() {
        let jobcar = jobcar.get_or_insert_with(Default::default);
        unsafe { jobcar.tick(hook, spawner, ped, now) };
        own.extend(jobcar.made());
        // A city's call's broken car: out of the host's street and its sweep, on the packet of
        // this player's own spawns, as the police are.
        if let Some(car) = jobcar.broken() {
            made.push(car);
            apart_seen.push(unsafe { seen_of(hook, car) });
        }
    }
    if let Ok(mut taxi) = TAXI.lock() {
        let taxi = taxi.get_or_insert_with(Default::default);
        unsafe { taxi.tick(hook, spawner, ped, now) };
        own.extend(taxi.made());
    }
    // LinkoArts: the RP voice (`crate::voice_net`): where each voice heard is, the line while
    // talking, a call ringing.
    if let Ok(mut voice) = VOICE.lock() {
        unsafe { voice.get_or_insert_with(Default::default).tick(hook, ped, puppets, now) };
    }
    unsafe { lead_tick(hook, shared, ped, now) };
    // LinkoArts: the veil over a place still loading after the way in or a move (`crate::veil`).
    if let Ok(mut veil) = VEIL.lock() {
        let in_world = shared.status().in_world;
        let veil = veil.get_or_insert_with(Default::default);
        unsafe { veil.tick(hook, ped, in_world, now) };
        // An RP player without a character yet, or yet to say where it came from, stands still (larp's windows).
        unsafe { veil.keep_still(hook, in_world && crate::rp::is_rp() && !crate::rpstart::away() && (!crate::rp::has_char() || crate::rpstart::choosing())) };
    }
    part_done(19, &mut part_at);
    // LinkoArts: the street's share of the game's own traffic, before the neighbourhood's (`traffic_act`).
    unsafe { traffic_act::tick(hook, shared, ped, &[made.as_slice(), own.as_slice()].concat(), now) };
    // The world's peds and vehicles: ours out when we are the host, the host's
    // in when we are a client.
    unsafe { neighbourhood.publish(hook, shared, ped, cfg, now, &made) };
    part_done(3, &mut part_at);
    unsafe { neighbourhood.follow(hook, spawner, shared, cfg, now) };
    part_done(4, &mut part_at);
    // What the players' mods spawned: ours out when we are a client, the others' in.
    unsafe { spawns.publish(hook, shared, ped, cfg, now, &apart_seen, &own) };
    part_done(5, &mut part_at);
    unsafe { spawns.follow(hook, spawner, shared, cfg, now) };
    part_done(6, &mut part_at);
    unsafe { neighbourhood.sweep(hook, cfg, ped, &made, now) };
    // LinkoArts: one street for everyone (`crate::street`), beside what is not the street's.
    let mut not_street = made.clone();
    not_street.extend(own.iter().copied());
    not_street.extend(neighbourhood.made());
    not_street.extend(crate::addon::spawned().iter().map(|s| Entity { a: s.entity[0], b: s.entity[1] }));
    let driven = neighbourhood.mine.clone();
    unsafe { street_act::tick(hook, spawner, &mut neighbourhood.stream, shared, cfg, ped, &not_street, &driven, now) };
    part_done(7, &mut part_at);

    if let Some(note) = unsafe { models.poll(hook, now) } {
        log_line(hook, &note);
    }
    part_done(8, &mut part_at);
    let ready = models.ready();
    // The reading of the ground just under a ped is tried on the local player,
    // who stands on it, before it says anything of another (`legs::Gauge`).
    if cfg.in_air
        && !puppets.is_empty()
        && !neighbourhood.gauge.trusted()
        && now >= neighbourhood.gauge_at
        && let Some((p, _)) = on_foot
    {
        neighbourhood.gauge_at = now + GAUGE_EVERY;
        if unsafe { standing(hook, ped) }
            && let Some(line) = neighbourhood.gauge.sample(p[2], unsafe { ground_z(hook, p) })
        {
            // And what the same place reads asked from the sky, the way a
            // player in the open is looked at: for whoever reads the log.
            let sky = match unsafe { ground_from(hook, p, SKY) } {
                Some(top) => format!("the topmost surface is {:.2} m under you", p[2] - top),
                None => "nothing is found".to_string(),
            };
            log_line(hook, &format!("{line}; asked from the sky, {sky}"));
        }
    }

    let mut peers = shared.peers();
    // LinkoArts: those in another home stand in the same rooms and are not drawn (`crate::indoors`).
    peers.retain(|(uid, _)| crate::indoors::seen(uid));
    // How the doubles are given legs: what the settings say, or, in the legs
    // test, whichever way the test is on -- with a double of its own to watch.
    let mut mode = cfg.gait;
    let mut legs_at = None;
    if cfg.legs_test != 0 {
        legs_at = legs_step(hook, legs_test, legs::ways(cfg.legs_test), on_foot, ped, &mut peers, now);
        if let Some(step) = legs_at {
            mode = step.mode;
        }
    }
    // Until its probe is over, the legs test's copies are the probe's.
    let probing = cfg.legs_test != 0 && legs_test.line.is_some() && legs_test.tour_from.is_none();
    // LinkoArts: the cars a passenger may name: this player's own, and the copies of the others'.
    let my_name = shared.status().name;
    let cars: HashMap<String, Entity> = peers
        .iter()
        .filter_map(|(uid, peer)| puppets.get(uid).and_then(|p| p.ride).map(|car| (peer.name.clone(), car)))
        .collect();
    for (uid, peer) in &peers {
        let puppet = puppets.entry(uid.clone()).or_insert(Puppet {
            entity: Entity::default(),
            pending: None,
            name: peer.name.clone(),
            passenger_of: None,
            p: peer.p,
            h: peer.h,
            retry: now,
            gun: 0,
            gun_at: now,
            play: Playback::new(now),
            settle: true,
            ride_pending: None,
            ride_said: 0,
            play_said: now + Duration::from_secs(10),
            measured: Default::default(),
            slip: Default::default(),
            stride: None,
            pacer: Pacer::new(),
            heard: peer.seen,
            mode,
            note_at: now,
            ride: None,
            ride_model: 0,
            model: 0,
            checked: now,
            seat_at: now,
            guide: None,
            guide_retry: now,
            guide_coming: None,
            auto: legs::Auto::new(AUTO_RUNG.load(Ordering::Relaxed)),
            pushed: None,
            aloft: legs::Aloft::new(),
            aloft_at: now,
            aloft_said: now,
            aloft_lines: 0,
            aloft_unsaid: 0,
            sync: world_sync::PuppetSync::default(),
        });
        // The look the player has: their own model, when their mod says it and this game makes
        // it; on foot only (a ped is not swapped out of a car it sits in).
        // By the server's word on an RP server (`crate::peer_looks`).
        let body = crate::peer_looks::body(uid, peer.model);
        let wanted = if body != 0 { body } else { models.key() };
        // LinkoArts: every packet since the last frame onto their line, and the line on to now.
        let mut landed = shared.take_moves(uid);
        if uid.starts_with("legs-test-") && peer.seen != puppet.heard {
            landed.push(Move { ts: None, at: peer.seen, p: peer.p, h: peer.h, car: None });
        }
        puppet.heard = peer.seen;
        let fresh = !landed.is_empty();
        for m in &landed {
            // The pacer counts the metres of a packet over the time since the last: with the
            // link's jitter taken out.
            if let Some(even) = puppet.play.heard(m) {
                puppet.pacer.heard(m.p, even);
            }
        }
        puppet.play.frame(now);
        // How they are drawn, now and then, for whoever reads the log; in a test run every frame
        // is looked at: where the engine has the copy against its line, a leap, a step back.
        let (there, line) = match (puppet.ride, puppet.play.car()) {
            (Some(car), Some(d)) => (car, Some(d)),
            _ => (puppet.entity, puppet.play.foot()),
        };
        if let Some(d) = line
            && there.valid()
        {
            let test = TESTING.with(|t| *t);
            if test {
                puppet.measured.frame(there.cells(), unsafe { coords(hook, there) }, &d, now);
            }
            if now >= puppet.play_said {
                puppet.play_said = now + Duration::from_secs(if test { 5 } else { 30 });
                let off = apart(unsafe { coords(hook, there) }, d.p);
                let clock = if puppet.play.timed() { "their clock" } else { "arrivals" };
                let more = if test { puppet.measured.said() } else { String::new() };
                let tilt = match (d.tilt.filter(|_| test), unsafe { tilt_of(hook, there) }) {
                    (Some(t), Some(own)) if puppet.ride.is_some() => {
                        format!(", tilt {:.2} {:.2} of {:.2} {:.2}", own[0], own[1], t[0], t[1])
                    }
                    _ => String::new(),
                };
                log_line(hook, &format!("play: {} drawn {:.2} s behind ({clock}), {off:.2} m off the line{more}{tilt}", peer.name, puppet.play.behind()));
            }
        }
        if puppet.entity.valid() && puppet.model != 0 && puppet.model != wanted && peer.vehicle.is_none() && peer.seat.is_none() {
            unsafe { delete(hook, puppet.entity) };
            puppet.entity = Entity::default();
            puppet.gun = 0;
            puppet.retry = now;
        }
        if !puppet.entity.valid() {
            // A guide outlives no double: a new one gets a new guide.
            unsafe { leave_guide(hook, puppet.entity, puppet) };
            // The legs test's far copy is made of a street model of its own; a player who
            // sent a model of their own is drawn with it (LinkoArts); every other double of
            // the model remote players are drawn with.
            let far_copy = is_far_copy(uid);
            let own_look = !far_copy && body != 0;
            let (key, streamed) = if far_copy {
                let key = model::key_of(LEGS_STREET_MODEL).unwrap_or(0);
                (key, unsafe { neighbourhood.stream.ready(hook, key, now) })
            } else if own_look {
                let ready = unsafe { neighbourhood.stream.ready(hook, wanted, now) };
                if let Some(been) = crate::peer_looks::waited(uid, wanted, ready, now) {
                    let known = unsafe { cell(hook, id::IS_MODEL_VALID, &[wanted]) } & 0xFF != 0;
                    let why = if known { "it is still not in memory" } else { "this game has no such model" };
                    log_line(hook, &format!("no body for {} yet, {} s: model 0x{wanted:016X}: {why}", peer.name, been.as_secs()));
                }
                (wanted, ready)
            } else {
                (models.key(), ready)
            };
            // (Their model slow to come into memory is waited for: nobody is drawn in their place.)
            // LinkoArts: the create runs over the next passes instead of holding this one
            // (`load: ... players 231.4 ms`, 15.12).
            let mut made = None;
            if let Some((mut pending, of)) = puppet.pending.take() {
                match spawner.poll(&mut pending) {
                    None => puppet.pending = Some((pending, of)),
                    Some(Ok(entity)) if of != key => unsafe { delete(hook, entity) },
                    Some(done) => made = Some(done),
                }
            } else if streamed && now >= puppet.retry {
                puppet.retry = now + Duration::from_secs(3);
                match spawner.start_ped(hook, key, peer.p, peer.h) {
                    Ok(mut pending) => match spawner.poll(&mut pending) {
                        None => puppet.pending = Some((pending, key)),
                        Some(done) => made = Some(done),
                    },
                    Err(why) => made = Some(Err(why)),
                }
            }
            if let Some(made) = made {
                match made {
                    Ok(entity) => {
                        puppet.model = wanted;
                        unsafe {
                            show_ped(hook, entity);
                            give_body(hook, entity);
                            give_gait(hook, entity);
                        }
                        puppet.entity = entity;
                        puppet.p = peer.p;
                        puppet.h = peer.h;
                        puppet.settle = true;
                        puppet.stride = None;
                        let line = format!(
                            "remote ped for {} (0x{:016X}) at {:.1},{:.1},{:.1}",
                            peer.name, key, peer.p[0], peer.p[1], peer.p[2]
                        );
                        if uid.starts_with("legs-test-") {
                            legs_note(hook, &line);
                        } else {
                            log_line(hook, &line);
                        }
                    }
                    Err(why) => {
                        if uid.starts_with("legs-test-") {
                            legs_note(hook, &format!("no ped for {}: {why}", peer.name));
                        }
                        spawn_note(hook, &format!("ped for {}: {why}", peer.name));
                        // The far copy's model is not the one other players
                        // are drawn with: its refusal says nothing about that.
                        // The same model again; its files asked for anew, they may be gone.
                        neighbourhood.stream.loaded.remove(&key);
                        if !far_copy
                            && crate::peer_looks::next_model(own_look, &why)
                            && let Some(note) = models.refused(now)
                        {
                            log_line(hook, &note);
                        }
                    }
                }
            }
            continue;
        }
        if fresh || now >= puppet.checked {
            puppet.checked = now + Duration::from_millis(1000);
            if !unsafe { exists(hook, puppet.entity) } {
                if let Some(car) = puppet.ride.take() {
                    unsafe { delete(hook, car) };
                }
                unsafe { leave_guide(hook, Entity::default(), puppet) };
                puppet.entity = Entity::default();
                continue;
            }
        }
        if probing && uid.starts_with("legs-test-") {
            // The probe gives the copies their orders, and nothing else moves
            // them until it is over.
            continue;
        }
        // The gun this player is carrying, in the puppet's hands: what is
        // pointed at you across the street is what their game says is there.
        if peer.vehicle.is_none() {
            puppet.ride_said = 0;
            leave_ride(puppet);
        }
        if peer.gun.w != puppet.gun && now >= puppet.gun_at {
            puppet.gun_at = now + Duration::from_secs(4);
            if unsafe { arm_puppet(hook, spawner, puppet.entity, peer.gun.w) } {
                puppet.gun = peer.gun.w;
                log_line(
                    hook,
                    &format!("{} carries 0x{:08X}", peer.name, peer.gun.w),
                );
            }
        }
        // LinkoArts: the player reloads: so does the double.
        unsafe { world_sync::reload(hook, cfg, &mut puppet.sync, puppet.entity, peer.gun.rl) };
        // LinkoArts: an RP player knocked out lies where their own game has them (`crate::downed`),
        // frozen and held on their packets' spot: slid, carried off or pushed, both games have the
        // body in one place. (In a car's seat, a medic's, they sit there as any passenger.)
        if crate::rp::is_peer_down(uid) && peer.seat.is_none() {
            let lies = puppet.play.foot().unwrap_or(Drawn { p: peer.p, h: peer.h, ..Drawn::default() });
            let new = puppet.sync.laid != puppet.entity;
            if new {
                puppet.sync.laid = puppet.entity;
                puppet.stride = None;
                puppet.passenger_of = None;
                unsafe {
                    leave_guide(hook, puppet.entity, puppet);
                    out_of_ride(hook, puppet);
                    place(hook, puppet.entity, lies.p);
                    set_heading(hook, puppet.entity, lies.h);
                    let [a, b] = puppet.entity.cells();
                    call(hook, id::SET_PED_CAN_RAGDOLL, &[a, b, 1]);
                    puppet.sync.lying = Some(rp_act::lie_down(hook, puppet.entity, now));
                }
                puppet.ride_model = 0;
                log_line(hook, &format!("rp: {} lies knocked out at {:.1} {:.1} {:.1}", peer.name, lies.p[0], lies.p[1], lies.p[2]));
                puppet.sync.hold = Default::default();
            } else if puppet.sync.lying.is_some_and(|l| l.done()) || distance(unsafe { coords(hook, puppet.entity) }, lies.p) > 2.5 {
                // (While it lies down the scenario moves it, as it moved its player.)
                use crate::downed::Way;
                let going = lies.v.iter().any(|v| v.abs() > 0.1);
                let was = puppet.sync.hold.way();
                let way = puppet.sync.hold.next(unsafe { coords(hook, puppet.entity) }, lies.p, going, now);
                if puppet.sync.hold.way() != was {
                    log_line(hook, &format!("rp: {}'s body did not follow ({was:?}): now {:?}", peer.name, puppet.sync.hold.way()));
                }
                unsafe {
                    match way {
                        None if puppet.sync.hold.way() == Way::Loose && !going && puppet.sync.lying.is_some_and(|l| l.may_freeze()) => freeze(hook, puppet.entity, true),
                        None => {}
                        Some(Way::Kept) => place_walking(hook, puppet.entity, lies.p),
                        Some(Way::Loose) => {
                            freeze(hook, puppet.entity, false);
                            place_walking(hook, puppet.entity, lies.p);
                        }
                        Some(Way::Again) => {
                            freeze(hook, puppet.entity, false);
                            place(hook, puppet.entity, lies.p);
                            set_heading(hook, puppet.entity, lies.h);
                            puppet.sync.lying = Some(rp_act::lie_down(hook, puppet.entity, now));
                        }
                    }
                }
            }
            (puppet.p, puppet.h) = (lies.p, lies.h);
            if let Some(lay) = &mut puppet.sync.lying
                && lay.due(now)
            {
                unsafe { rp_act::see_lying(hook, puppet.entity, lay, &peer.name, now) };
                // (Frozen on its feet it would stay on them; one followed loose, when its body rests.)
                if lay.may_freeze() && (puppet.sync.hold.way() != crate::downed::Way::Loose || !lies.v.iter().any(|v| v.abs() > 0.1)) {
                    unsafe { freeze(hook, puppet.entity, true) };
                }
            }
            continue;
        }
        // LinkoArts: an emote this player plays, on their double where it stands (`emote_act`).
        if peer.vehicle.is_none() && peer.seat.is_none() && unsafe { emote_act::double(hook, uid, puppet, now) } {
            continue;
        }
        if puppet.sync.lying.take().is_some() {
            puppet.sync.laid = Entity::default();
            unsafe {
                freeze(hook, puppet.entity, false);
                rp_act::get_up(hook, puppet.entity);
                let [a, b] = puppet.entity.cells();
                call(hook, id::SET_PED_CAN_RAGDOLL, &[a, b, 0]);
            }
            puppet.settle = true;
        }
        if puppet.name != peer.name {
            puppet.name = peer.name.clone();
        }
        // LinkoArts: a passenger of another player's car sits in that car here too: in this
        // player's own car when it is theirs, in the copy of the driver's car otherwise.
        if let Some(seat) = &peer.seat {
            let car = if !my_name.is_empty() && seat.o == my_name { own_car } else { cars.get(&seat.o).copied() };
            if let Some(car) = car.filter(|&car| unsafe { exists(hook, car) }) {
                if puppet.ride.is_some() {
                    unsafe { out_of_ride(hook, puppet) };
                    puppet.ride_model = 0;
                }
                if puppet.passenger_of.as_deref() != Some(seat.o.as_str()) {
                    puppet.passenger_of = Some(seat.o.clone());
                    puppet.seat_at = now;
                    log_line(hook, &format!("passenger: {} rides in {}'s car", peer.name, seat.o));
                }
                if now >= puppet.seat_at {
                    puppet.seat_at = now + Duration::from_millis(500);
                    if unsafe { seat_of(hook, puppet.entity, car) }.is_none()
                        && let Some(free) = unsafe { free_passenger_seat(hook, car, Some(seat.s)) }
                    {
                        unsafe { sit_in(hook, puppet.entity, car, free) };
                    }
                }
                puppet.stride = None;
                unsafe { leave_guide(hook, puppet.entity, puppet) };
                continue;
            }
        }
        if puppet.passenger_of.take().is_some() {
            // Out of the other player's car: back on its feet where the packet says.
            let [a, b] = puppet.entity.cells();
            unsafe { call(hook, id::CLEAR_PED_TASKS_IMMEDIATELY, &[a, b, 0, 0]) };
            puppet.settle = true;
            log_line(hook, &format!("passenger: {} got out", peer.name));
        }
        if let Some(ride) = peer.vehicle {
            // This player is in a car: the car is what moves and the puppet
            // rides in it, so the other side sees a car drive up rather than
            // a pedestrian running after one.
            if ride.m != 0 && puppet.ride_said != ride.m {
                puppet.ride_said = ride.m;
                log_line(
                    hook,
                    &format!("{} is in a car 0x{:016X}", peer.name, ride.m),
                );
            }
            let along = unsafe {
                ride_along(hook, cfg, &mut neighbourhood.stream, spawner, puppet, ride, now)
            };
            if along {
                // Seated: whatever walk it was on ended at the door, and the
                // guide it followed is no use in a car.
                puppet.stride = None;
                unsafe { leave_guide(hook, puppet.entity, puppet) };
                continue;
            }
            // The car's model never streamed (a peer's game may name one this
            // build does not have): fall through and draw them on foot.
            unsafe { out_of_ride(hook, puppet) };
            puppet.ride_model = 0;
            puppet.settle = true;
        }
        if puppet.ride.is_some() {
            // Out of the car: it is not ours any more, and the ped is back on
            // its own feet wherever the packet says.
            unsafe { out_of_ride(hook, puppet) };
            puppet.ride_model = 0;
            puppet.settle = true;
        }
        // Between two packets the puppet walks the segment they describe, one
        // frame at a time: no placement is left to a whole packet's worth of
        // ground, so a peer who walks is drawn walking instead of jumping five
        // metres every time a packet lands.  Tasking the ped was tried and is
        // what read as a teleport: the engine's task starts after the packet's
        // position is already stale, and a task that never finishes is only
        // corrected by a placement -- which is a jump.
        let drawn = puppet.play.foot().unwrap_or(Drawn { p: peer.p, h: peer.h, cut: true, ..Drawn::default() });
        let (goal, goal_h) = (drawn.p, drawn.h);
        // One placement per frame, on the segment the last two packets
        // describe: that is what reads as a walk instead of a jump, and it
        // stays.  What it lacked is legs.  The two earlier attempts at a walk
        // task each failed for a reason of their own, and neither was the
        // task: the first aimed it 25 m ahead and then placed the ped every
        // frame with the placement's "keep tasks" flag at 0, which threw the
        // task away again in the same frame; the second left the ped alone but
        // aimed the task one metre ahead four times a second, a walk too short
        // to start, and read its status under a name the engine does not file
        // it by (see `SCRIPT_TASK_WALK_NAME`), so `7` said nothing.  Here the
        // task is the long one, given once and re-aimed only when the peer
        // turns or changes pace, and the placement keeps it (`carry_walking`):
        // the task plays the gait, the placement keeps the spot.
        let going = puppet.pacer.pace(now);
        let velocity = drawn.v;
        // The automatic way (`gait=11`, in the settings or the legs test's
        // tour) puts each double on the way it has found for it.
        let asked = mode;
        let mode = if asked == legs::AUTO { puppet.auto.mode() } else { asked };
        // Set when the ped must be put on its spot whether or not that spot
        // has moved: its legs may have carried it off.
        let mut settle = std::mem::take(&mut puppet.settle) || drawn.cut;
        if puppet.mode != mode {
            // Another way of giving a double legs (the legs test moves on):
            // what the last one left on the ped goes first, its guide too.
            unsafe {
                clear_tasks(hook, puppet.entity);
                if matches!(puppet.mode, 2 | 3 | 13 | 16) {
                    force_motion(hook, puppet.entity, id::MOTION_IDLE);
                }
                leave_guide(hook, puppet.entity, puppet);
            }
            puppet.stride = None;
            puppet.mode = mode;
            settle = true;
        }
        let moved =
            apart(puppet.p, goal) > 0.001 || shortest_angle(goal_h - puppet.h).abs() > 0.001;
        // A spot that has stopped moving is a peer standing (or a late
        // packet): no push along a way nobody is going any more.
        let push = if moved { velocity } else { [0.0; 3] };
        // A peer off the ground (flying in Kerosene's noclip, on a ladder,
        // swimming, or where this game has no floor) cannot be walked after:
        // its double is placed where its packets say on every frame, moved or
        // not, as a double with no legs is (and so that one hanging in the air
        // does not drop), and is back on its legs when the peer lands.  A
        // peer that falls is left alone: its double falls after it.
        let flying = cfg.in_air && {
            let (up, landed) = unsafe {
                aloft_frame(hook, puppet, &peer.name, peer.p, mode, going, neighbourhood.gauge.trusted(), now)
            };
            settle |= landed;
            up
        };
        if flying {
            unsafe {
                carry(hook, puppet.entity, goal, push);
                set_heading(hook, puppet.entity, goal_h);
            }
            puppet.p = goal;
            puppet.h = goal_h;
        } else if legs::guided(mode) {
            unsafe {
                guided_frame(
                    hook,
                    spawner,
                    &mut neighbourhood.stream,
                    puppet,
                    &peer.name,
                    Order { mode, going, goal, goal_h, velocity, push, moved, settle },
                    cfg.legs_test != 0,
                    now,
                )
            };
        } else {
            match going.filter(|_| mode != 0) {
                Some(pace) => {
                    let way = velocity[1].atan2(velocity[0]);
                    let due = match &puppet.stride {
                        None => true,
                        Some(stride) => {
                            now >= stride.at + STRIDE_PAUSE
                                && (stride.pace != pace
                                    || shortest_angle(way - stride.way).abs() > STRIDE_TURN
                                    || now >= stride.at + STRIDE_RENEW
                                    || flat(goal, stride.to) < STRIDE_LEFT)
                        }
                    };
                    if due && let Some(ahead) = crate::glide::carrot(&drawn, STRIDE_AHEAD) {
                        unsafe {
                            if puppet.stride.is_none() {
                                keep_task(hook, puppet.entity);
                            }
                            if !matches!(mode, 3 | 13) {
                                let cells = walk_cells(mode);
                                task_stride(hook, puppet.entity, ahead, pace.blend(), cells);
                                if cfg.legs_test != 0 {
                                    // Whether the engine took it at all, in the
                                    // very frame it was given.
                                    let status = walk_status(hook, puppet.entity);
                                    legs_note(
                                        hook,
                                        &format!(
                                            "order to {} gait={mode} {pace:?} (time {}, last cell {:.1}): status {status} at once",
                                            peer.name, cells.time, cells.last
                                        ),
                                    );
                                }
                            }
                            if matches!(mode, 2 | 3 | 13) {
                                force_motion(hook, puppet.entity, motion_of(pace));
                            }
                        }
                        puppet.stride = Some(Stride { pace, way, at: now, to: ahead });
                    }
                }
                None => {
                    if puppet.stride.take().is_some() {
                        unsafe {
                            clear_tasks(hook, puppet.entity);
                            if matches!(mode, 2 | 3 | 13) {
                                force_motion(hook, puppet.entity, id::MOTION_IDLE);
                            }
                        }
                        settle = true;
                    }
                }
            }
            if puppet.stride.is_some() && mode == 13 {
                // Forced into its gait every frame and pushed onto its spot,
                // never put on it while it moves (that stops the legs): turned
                // only when it faces well away from its way.
                let here = unsafe { coords(hook, puppet.entity) };
                puppet.pushed = None;
                unsafe {
                    if let Some(stride) = &puppet.stride {
                        force_motion(hook, puppet.entity, motion_of(stride.pace));
                    }
                    if settle || apart(here, goal) > legs::PUSH_FAR {
                        carry_walking(hook, puppet.entity, goal, push);
                        set_heading(hook, puppet.entity, goal_h);
                    } else {
                        if shortest_angle(goal_h - heading(hook, puppet.entity)).abs() > HEADING_SLACK {
                            set_heading(hook, puppet.entity, goal_h);
                        }
                        puppet.pushed = push_double(hook, puppet.entity, goal, false, Some(push), legs::PUSH_MAX_FED);
                    }
                }
                puppet.p = goal;
                puppet.h = goal_h;
            } else if puppet.stride.is_some() && mode == 4 {
                // On its own legs, and left to them: the engine moves the ped, and
                // it is put back only when it has strayed.
                let here = unsafe { coords(hook, puppet.entity) };
                if apart(here, goal) > LOOSE_GAP {
                    unsafe {
                        carry_walking(hook, puppet.entity, goal, push);
                        set_heading(hook, puppet.entity, goal_h);
                    }
                }
                puppet.p = goal;
                puppet.h = goal_h;
            } else if puppet.stride.is_some() {
                // Walking on its task and held on the segment, every frame, moved
                // or not: a double whose peer has just stopped steps on the spot
                // for a moment instead of walking off towards the far point.
                puppet.p = goal;
                puppet.h = goal_h;
                unsafe {
                    if mode == 5 {
                        place_walking(hook, puppet.entity, goal);
                    } else {
                        carry_walking(hook, puppet.entity, goal, push);
                    }
                    set_heading(hook, puppet.entity, goal_h);
                    if mode == 3 {
                        // With no task to keep the state up, it is asked for on
                        // every frame (without a reset, so the clip runs on).
                        if let Some(stride) = &puppet.stride {
                            force_motion(hook, puppet.entity, motion_of(stride.pace));
                        }
                    }
                }
            } else if settle || moved {
                puppet.p = goal;
                puppet.h = goal_h;
                unsafe {
                    carry(hook, puppet.entity, goal, push);
                    set_heading(hook, puppet.entity, goal_h);
                }
            }
        }
        if asked == legs::AUTO {
            // Judged only where the player can see it walk.
            let near = unsafe { coords(hook, ped) }
                .iter()
                .zip(unsafe { coords(hook, puppet.entity) })
                .map(|(a, b)| (a - b) * (a - b))
                .sum::<f32>()
                < legs::JUDGE_REACH * legs::JUDGE_REACH;
            // A double far from the player is not animated at all.  (In a
            // lobby a way that walks was given up for a peer who was only
            // ever moving a long way off.)
            // Nor is one that is placed for a peer off the ground.
            if near && !flying {
                unsafe { auto_frame(hook, puppet, &peer.name, mode, going, cfg.legs_test != 0, now) };
            } else {
                puppet.auto.pause(now);
            }
        }
        unsafe { gait_note(hook, puppet, &peer.name, asked, mode, going, goal, cfg, now) };
    }
    if cfg.legs_test != 0 {
        unsafe { probe_frame(hook, legs_test, puppets, (ped, on_foot), legs::trials(cfg.legs_test), now) };
        let drawn = [legs_test.uid(), legs_test.uid_far()]
            .iter()
            .any(|uid| puppets.get(uid).is_some_and(|puppet| puppet.entity.valid()));
        let banner = Banner {
            step: legs_at,
            trial: legs_test.probe.showing(now),
            trials: legs_test.probe.trials,
            laid: legs_test.line.is_some(),
            drawn,
            refused: legs_test.refused.as_deref(),
        };
        unsafe { legs_banner(hook, &banner) };
    }

    puppets.retain(|uid, puppet| {
        if peers.iter().any(|(peer_uid, _)| peer_uid == uid) {
            return true;
        }
        unsafe {
            leave_guide(hook, puppet.entity, puppet);
            delete(hook, puppet.entity);
            if let Some(car) = puppet.ride {
                delete(hook, car);
            }
        }
        if let Some((pending, _)) = puppet.pending.take() {
            leave_create(pending);
        }
        leave_ride(puppet);
        false
    });

    part_done(9, &mut part_at);
    unsafe { replay_shots(hook, shared, puppets, ped) };
    part_done(10, &mut part_at);
    if let Ok(mut fight) = FIGHT.lock() {
        unsafe { fight.get_or_insert_with(Fight::default).tick(hook, shared, cfg, ped, puppets, &peers, now) };
    }
    part_done(11, &mut part_at);
    // LinkoArts: while a new look is previewed the player stands still and the mod draws nothing.
    unsafe { dresser.preview.tick(hook, shared, cfg, ped, now) };
    unsafe { dresser.settled.tick(hook, shared, ped, now) };
    // LinkoArts: the server moved this player (an admin's `tp`).
    if let Some(p) = shared.take_teleport()
        && ped.valid()
    {
        // Held until the ground there is in, never let go under it (`enter_act`, 21.12).
        let held = crate::indoors::hold(&serde_json::json!({ "p": p, "hold": true, "name": "the server's move" }));
        if !held {
            unsafe { place(hook, ped, p) };
        }
        log_line(hook, "teleport: the server moved this player");
    }
    // LinkoArts: the server put this player on a floor to be waited for (a home's rooms, its door).
    unsafe { enter_act::tick(hook, ped, now) };
    // LinkoArts: the RP's public buildings: their places open, their doors (`crate::halls`).
    if let Ok(mut halls) = HALLS.lock() {
        unsafe { halls.get_or_insert_with(Default::default).tick(hook, ped, now) };
    }
    if !shared.previewing() {
        // LinkoArts: none over larp's windows or the game's map (`crate::cover`).
        // On an RP server nothing of it before the way in, nor over a veil (`crate::entry`).
        let open = !crate::rp::is_rp() || crate::entry::open(now);
        if open && !crate::cover::covered() {
            if let Ok(mut tags) = TAGS.lock() {
                unsafe { tags.get_or_insert_with(Default::default).tick(hook, &peers, puppets, now) };
            }
            if let Ok(mut ranks) = RANKS.lock() {
                unsafe { ranks.get_or_insert_with(Default::default).tick(hook, ped, &peers, puppets, now) };
            }
        }
        // LinkoArts: the RP places: rings, signs, the key to hold, the shift's waypoint.
        if open && let Ok(mut places) = PLACES.lock() {
            crate::places::set_use_key(&cfg.use_key);
            unsafe { places.get_or_insert_with(Default::default).tick(hook, ped, now) };
        }
        // LinkoArts: the RP server's fires: the game's own flames, the engine's water.
        if open && let Ok(mut fires) = FIRES.lock() {
            unsafe { fires.get_or_insert_with(Default::default).tick(hook, ped, now) };
        }
    }
    if !shared.previewing()
        && let Ok(mut cuffs) = CUFFS.lock()
    {
        unsafe { cuffs.get_or_insert_with(Default::default).tick(hook, cfg, ped, puppets, &shared.self_uid(), now) };
    }
    if let Ok(mut colleagues) = COLLEAGUES.lock() {
        unsafe { colleagues.get_or_insert_with(Default::default).tick(hook, cfg, puppets, now) };
    }
    // LinkoArts: the emote wheel, this player's emote, dancing along (`emote_act`).
    if !shared.previewing()
        && let Ok(mut emotes) = EMOTES.lock()
    {
        unsafe { emotes.get_or_insert_with(Default::default).tick(hook, cfg, ped, puppets, &shared.self_uid(), now) };
    }
    if let Ok(mut convoy) = CONVOY.lock() {
        unsafe { convoy.get_or_insert_with(Default::default).tick(hook, cfg, ped, puppets, now) };
    }
    if let Ok(mut ems) = EMS.lock() {
        unsafe { ems.get_or_insert_with(Default::default).tick(hook, cfg, ped, now) };
    }
    part_done(12, &mut part_at);
    if !shared.previewing() {
        unsafe { hud(hook, shared) };
    }
    part_done(13, &mut part_at);
    if crate::peer_looks::synced(cfg.outfit_sync) {
        unsafe { dresser.tick(hook, shared, ped, puppets, &peers, now) };
        part_done(14, &mut part_at);
        unsafe { dresser.shaper.tick(hook, shared, puppets, &peers, now) };
        part_done(15, &mut part_at);
    } else {
        // LinkoArts: the RP editor's body is the player's own, whatever the lobby's clothes do.
        unsafe { dresser.shaper.editor_only(hook, now) };
    }
}

// ---- LinkoArts: body shape (`crate::shape`) ----------------------------------------------
//
// A body's controls live in a store the ped owns, found from the ped through the entity it
// stands for and three of its component slots; a control is set with the title's own writer,
// which is what an editor does (the store's layout and its writer were found by KLVS and Z-ROX,
// `bodyshape.rs`, the size slots and the ped pool by Modmee, `plugin.cpp`). Every title function
// is checked by its first bytes before it is used; a build where one differs keeps shapes off.

type FnEntityFromId = unsafe extern "C" fn(u32) -> u64;
type FnSetParam = unsafe extern "C" fn(u64, u32, f32);
type FnEntityToRef = unsafe extern "C" fn(u64, *mut EntityRef, i32);

/// An entity reference as the title writes one: the two cells of `Entity`, 16-aligned.
#[repr(C, align(16))]
#[derive(Default)]
struct EntityRef {
    a: u64,
    b: u64,
}

#[derive(Clone, Copy)]
struct ShapeFns {
    base: u64,
    entity_from_id: FnEntityFromId,
    set_param: FnSetParam,
    entity_to_ref: FnEntityToRef,
}

const ENTITY_FROM_ID_RVA: u64 = 0x4D9_FA40;
const ENTITY_FROM_ID_HEAD: [u8; 16] = [0x48, 0x83, 0xEC, 0x28, 0xE8, 0x17, 0x00, 0x00, 0x00, 0x48, 0x85, 0xC0, 0x74, 0x09, 0x48, 0x8B];
const SET_PARAM_RVA: u64 = 0x4F9_5310;
const SET_PARAM_HEAD: [u8; 16] = [0x41, 0x57, 0x41, 0x56, 0x41, 0x55, 0x41, 0x54, 0x56, 0x57, 0x55, 0x53, 0x48, 0x83, 0xEC, 0x58];
const ENTITY_TO_REF_RVA: u64 = 0x2A_6520;
const ENTITY_TO_REF_HEAD: [u8; 16] = [0x41, 0x56, 0x56, 0x57, 0x53, 0x48, 0x83, 0xEC, 0x38, 0xC5, 0xF8, 0x57, 0xC0, 0x48, 0x89, 0xD6];
/// The ped pool, the played character's ped, and the three component type bytes.
const PED_POOL_RVA: u64 = 0xABB_6918;
const PLAYER_PED_RVA: u64 = 0xAB5_6E38;
const COMPONENT_TYPES_RVA: [u64; 3] = [0xABC_3B18, 0x99A_9FE8, 0xA95_DF30];
/// A store entry of this type is a body control.
const BODY_CONTROL: u32 = 0x2DEE_FADD;
/// The two slots of a ped's matrices that hold "size - 1".
const SIZE_SLOTS: [u64; 2] = [0x1C, 0x2C];

unsafe fn shape_fns() -> Option<ShapeFns> {
    let base = unsafe { title_base() }?;
    let all = unsafe {
        head_is(base, ENTITY_FROM_ID_RVA, &ENTITY_FROM_ID_HEAD)
            && head_is(base, SET_PARAM_RVA, &SET_PARAM_HEAD)
            && head_is(base, ENTITY_TO_REF_RVA, &ENTITY_TO_REF_HEAD)
    };
    if !all {
        return None;
    }
    unsafe {
        Some(ShapeFns {
            base,
            entity_from_id: std::mem::transmute::<u64, FnEntityFromId>(base + ENTITY_FROM_ID_RVA),
            set_param: std::mem::transmute::<u64, FnSetParam>(base + SET_PARAM_RVA),
            entity_to_ref: std::mem::transmute::<u64, FnEntityToRef>(base + ENTITY_TO_REF_RVA),
        })
    }
}

unsafe fn rd8(p: u64) -> Option<u8> {
    unsafe { readable(p, 1).then(|| (p as *const u8).read()) }
}

unsafe fn rd_f32s<const N: usize>(p: u64) -> Option<[f32; N]> {
    unsafe { readable(p, N * 4).then(|| (p as *const [f32; N]).read_unaligned()) }
}

/// A component of `obj` by its type byte: the first of six slot bytes that is not empty.
unsafe fn component(obj: u64, kind: u8) -> u64 {
    for k in 0..6u64 {
        let Some(slot) = (unsafe { rd8(obj + 0x18 + kind as u64 * 6 + k) }) else { return 0 };
        if slot != 0x1E {
            return unsafe { rd64(obj + 0xA0 + slot as u64 * 8) };
        }
    }
    0
}

/// The store of `ped`'s body controls, 0 when it has none (yet).
unsafe fn control_store(fns: &ShapeFns, ped: u64) -> u64 {
    let id = unsafe { rd32(ped + 0x9C) };
    if id == 0 {
        return 0;
    }
    let entity = unsafe { (fns.entity_from_id)(id) };
    let kinds: Option<Vec<u8>> = COMPONENT_TYPES_RVA.iter().map(|r| unsafe { rd8(fns.base + r) }).collect();
    let Some([t3, t1, t2]) = kinds.and_then(|k| <[u8; 3]>::try_from(k).ok()) else { return 0 };
    if entity < 0x1_0000 {
        return 0;
    }
    let x = unsafe { component(entity, t3) };
    let obj = if x != 0 { unsafe { rd64(x + 8) } } else { 0 };
    let a = if obj != 0 { unsafe { component(obj, t1) } } else { 0 };
    let c = if a != 0 { unsafe { rd64(a + 0x18) } } else { 0 };
    if c == 0 {
        return 0;
    }
    match unsafe { rd8(c + 0xC0 + t2 as u64) } {
        Some(i) if i != 0xFF => unsafe { rd64(c + 0x10 + i as u64 * 8) },
        _ => 0,
    }
}

/// The body controls in a store, (id, value).
unsafe fn body_controls(store: u64) -> Vec<(u32, f32)> {
    let (list, n, values) = unsafe { (rd64(store + 0x20), rd32(store + 0x50) as u64, rd64(store + 0x68)) };
    if list == 0 || values == 0 || n == 0 || n > 50_000 || !unsafe { readable(list, n as usize * 12) } {
        return Vec::new();
    }
    // LinkoArts: the slots first, then one check of the values they point into: a check (a system
    // call) per control made the once-a-second read of this player's body cost far too much.
    let mut found = Vec::new();
    let mut most = 0u64;
    for k in 0..n {
        let e = list + k * 12;
        let (id, kind) = unsafe { ((e as *const u32).read_unaligned(), ((e + 4) as *const u32).read_unaligned()) };
        if kind != BODY_CONTROL {
            continue;
        }
        let slot = unsafe { ((e + 0xA) as *const u16).read_unaligned() } as u64;
        most = most.max(slot);
        found.push((id, slot));
    }
    if found.is_empty() || !unsafe { readable(values, (most as usize + 1) * 4) } {
        return Vec::new();
    }
    found
        .into_iter()
        .filter_map(|(id, slot)| {
            let v = unsafe { ((values + slot * 4) as *const f32).read_unaligned() };
            v.is_finite().then_some((id, v))
        })
        .collect()
}

/// The matrices of `ped` that carry its size: its own, and the copies the game moves it by,
/// each only when it holds a size pair and stands where the ped does.
unsafe fn size_matrices(ped: u64) -> Vec<u64> {
    let Some(own) = (unsafe { rd_f32s::<16>(ped + 0x40) }) else { return Vec::new() };
    let (oa, ob) = unsafe { (rd64(ped + 0x28), rd64(ped + 0x38)) };
    let mut out = Vec::new();
    for m in [ped + 0x40, oa + 0x160, oa + 0x1E0, ob + 0x50] {
        if m < 0x1_0000 + 0x1E0 {
            continue;
        }
        let Some(f) = (unsafe { rd_f32s::<16>(m) }) else { continue };
        let pair = f[7].is_finite() && f[11].is_finite() && f[7].abs() <= 0.3 && (f[7] - f[11]).abs() <= 1e-5;
        let here = (0..3).all(|i| (f[12 + i] - own[12 + i]).abs() <= 1.0);
        if pair && here {
            out.push(m);
        }
    }
    out
}

/// `ped`'s "size - 1", when its own matrix carries one.
unsafe fn size_of(ped: u64) -> Option<f32> {
    let f = unsafe { rd_f32s::<16>(ped + 0x40) }?;
    (f[7].is_finite() && f[7].abs() <= 0.3 && (f[7] - f[11]).abs() <= 1e-5).then_some(f[7])
}

unsafe fn size_set(ped: u64, want: f32) {
    for m in unsafe { size_matrices(ped) } {
        for slot in SIZE_SLOTS {
            let at = (m + slot) as *mut f32;
            if unsafe { at.read_unaligned() } != want {
                unsafe { at.write_unaligned(want) };
            }
        }
    }
}

/// Whether `ped` (a pointer) is the entity `e` stands for.
unsafe fn ped_is(fns: &ShapeFns, ped: u64, e: Entity) -> bool {
    if ped < 0x1_0000 || !unsafe { readable(ped, 0xA0) } || unsafe { rd64(ped + 0x20) } < 0x1_0000 {
        return false;
    }
    let mut r = EntityRef::default();
    unsafe { (fns.entity_to_ref)(ped, &mut r, 2) };
    r.a == e.a && r.b == e.b
}

/// Whether `ped`, a slot of a pool already checked to be readable, is the entity `e` stands for:
/// as [`ped_is`] without a system call per ped.
unsafe fn pool_ped_is(fns: &ShapeFns, ped: u64, e: Entity) -> bool {
    if unsafe { ((ped + 0x20) as *const u64).read_unaligned() } < 0x1_0000 {
        return false;
    }
    let mut r = EntityRef::default();
    unsafe { (fns.entity_to_ref)(ped, &mut r, 2) };
    r.a == e.a && r.b == e.b
}

/// The ped `e` stands for, found by walking the ped pool (not for every tick).
unsafe fn ped_of(fns: &ShapeFns, e: Entity) -> u64 {
    let pool = unsafe { rd64(fns.base + PED_POOL_RVA) };
    if pool == 0 || !unsafe { readable(pool, 0x38) } {
        return 0;
    }
    let (storage, stride, capacity) = unsafe { (rd64(pool), rd32(pool + 8) as u64, rd32(pool + 0xC) as u64) };
    let (slots, mask) = unsafe { (rd64(pool + 0x28), rd32(pool + 0x30)) };
    if storage < 0x1_0000 || !(0x40..=0x4000).contains(&stride) || capacity == 0 || capacity > 16_384 || mask == 0 {
        return 0;
    }
    // LinkoArts: the slots and the whole storage checked once; each ped was checked with system
    // calls of its own, and a walk took 180-560 ms in players' logs (the online stutter).
    if !unsafe { readable(slots, capacity as usize * 4) } {
        return 0;
    }
    // A storage not readable as a whole (pages of it not committed) keeps the old check per ped.
    let whole = unsafe { readable(storage, (capacity * stride) as usize) };
    for i in 0..capacity {
        let state = unsafe { ((slots + i * 4) as *const u32).read_unaligned() };
        if state & mask != mask {
            continue;
        }
        let ped = storage + i * stride;
        let found = if whole { unsafe { pool_ped_is(fns, ped, e) } } else { unsafe { ped_is(fns, ped, e) } };
        if found {
            return ped;
        }
    }
    0
}

/// A copy's body as last seen.
#[derive(Default)]
struct Shaped {
    entity: Entity,
    ped: u64,
    since: Option<Instant>,
    look_at: Option<Instant>,
    fold: u64,
    /// Writes per control since `fights_since`: a control the game keeps taking back is let go.
    fights: HashMap<u32, u16>,
    fights_since: Option<Instant>,
    told: bool,
    /// LinkoArts: when the ped found is next checked to still be this copy's, and how many walks
    /// of the pool in a row found none (each waits longer).
    checked_at: Option<Instant>,
    misses: u32,
}

/// LinkoArts: reads this player's body shape once a second, and keeps each other player's copy
/// in theirs (`outfit_sync=1`).
#[derive(Default)]
struct Shaper {
    fns: Option<Option<ShapeFns>>,
    read_at: Option<Instant>,
    mine: u64,
    copies: HashMap<String, Shaped>,
    /// The faces, on the same copies, and Modmee's own copies kept off them.
    facer: Facer,
    quiet: EditorQuiet,
    /// LinkoArts: when a slow pass was last said (its parts, in the log).
    slow_said: Option<Instant>,
    /// LinkoArts: the RP editor's «Внешность» (`crate::editor_body`) on this player.
    editor: EditorBody,
}

/// LinkoArts: the base's own body as it was before the editor's steps were put on it, read once
/// per base model; the steps last written.
#[derive(Default)]
struct EditorBody {
    at: Option<Instant>,
    /// The model the own values are of, those values and the own size.
    key: u64,
    own: HashMap<u32, f32>,
    own_size: Option<f32>,
    /// When the base's model was first seen on: its body read a moment later (the game dresses it).
    seen: Option<Instant>,
    put: Option<crate::editor_body::Body>,
}

/// LinkoArts: how often the editor's body is written while it is shown (the game puts its own back).
const EDITOR_BODY_EVERY: Duration = Duration::from_millis(250);
/// After the base's model is on, its own body is read this much later.
const EDITOR_BODY_SETTLE: Duration = Duration::from_millis(800);

/// How often this player's own body is read (and so sent, and saved with the character).
const OWN_SHAPE_EVERY: Duration = Duration::from_secs(5);
/// A pass of the shapes longer than this is said in the log.
const SLOW_SHAPE_PASS: Duration = Duration::from_millis(5);

/// A copy's controls are looked at this often; a control written this many times within
/// `SHAPE_FIGHT_SPAN` is left to the game.
const SHAPE_EVERY: Duration = Duration::from_millis(250);
const SHAPE_FIGHTS: u16 = 40;
const SHAPE_FIGHT_SPAN: Duration = Duration::from_secs(30);

impl Shaper {
    /// LinkoArts: while the RP editor is shown with a base on the player: its own body read once
    /// (a moment after the model went on), then that body moved by the editor's steps, written
    /// again and again (the game puts its own values back when it dresses or moves the ped).
    /// LinkoArts: the editor's body alone (`outfit_sync=0`: the copies are not shaped).
    unsafe fn editor_only(&mut self, hook: &Hook, now: Instant) {
        let Some(fns) = *self.fns.get_or_insert_with(|| unsafe { shape_fns() }) else { return };
        unsafe { self.editor_body(hook, &fns, now) };
    }

    unsafe fn editor_body(&mut self, hook: &Hook, fns: &ShapeFns, now: Instant) {
        let e = &mut self.editor;
        let Some((key, body)) = crate::rpstart::body_now() else {
            *e = EditorBody::default();
            return;
        };
        if e.at.is_some_and(|at| now < at + EDITOR_BODY_EVERY) {
            return;
        }
        e.at = Some(now);
        let me = unsafe { rd64(fns.base + PLAYER_PED_RVA) };
        if me < 0x1_0000 {
            return;
        }
        let store = unsafe { control_store(fns, me) };
        if store == 0 {
            return;
        }
        if e.key != key {
            // Another base: its own body is read once it has settled.
            let since = *e.seen.get_or_insert(now);
            if now < since + EDITOR_BODY_SETTLE {
                return;
            }
            e.own = unsafe { body_controls(store) }.into_iter().collect();
            e.own_size = unsafe { size_of(me) };
            e.key = key;
            e.seen = None;
            e.put = None;
            log_line(hook, &format!("editor: the base {key:016X} has {} body controls, size {:?}", e.own.len(), e.own_size.map(|s| 1.0 + s)));
        }
        if body.is_own() && e.put.is_none_or(|p| p.is_own()) {
            e.put = Some(body);
            return;
        }
        if let Some(size) = e.own_size {
            unsafe { size_set(me, body.size(size)) };
        }
        let have: HashMap<u32, f32> = unsafe { body_controls(store) }.into_iter().collect();
        for (id, want) in body.controls(&e.own) {
            if have.get(&id).is_some_and(|v| !crate::shape::close(*v, want)) {
                unsafe { (fns.set_param)(store, id, want) };
            }
        }
        if e.put != Some(body) {
            e.put = Some(body);
            log_line(hook, &format!("editor: the body put on ({})", body.to_line()));
        }
    }

    unsafe fn tick(
        &mut self,
        hook: &Hook,
        shared: &Shared,
        puppets: &HashMap<String, Puppet>,
        peers: &[(String, crate::share::Peer)],
        now: Instant,
    ) {
        let fns = *self.fns.get_or_insert_with(|| {
            let found = unsafe { shape_fns() };
            if found.is_none() {
                log_line(hook, "shape: bodies stay as the game makes them (this build's body controls were not found)");
            }
            found
        });
        let Some(fns) = fns else { return };
        let t0 = Instant::now();
        // Ours: every 5 s (each second while a look is previewed, at once when a saved body waits).
        // LinkoArts: once a second it was 90-185 ms of the script thread online (`readable`).
        if self.read_at.is_none_or(|at| now >= at) || shared.restore_shape_waiting() {
            let every = if shared.previewing() { Duration::from_secs(1) } else { OWN_SHAPE_EVERY };
            self.read_at = Some(now + every);
            let me = unsafe { rd64(fns.base + PLAYER_PED_RVA) };
            if me >= 0x1_0000 {
                let store = unsafe { control_store(&fns, me) };
                let controls = if store != 0 { unsafe { body_controls(store) } } else { Vec::new() };
                let shape = crate::shape::Shape { size: unsafe { size_of(me) }, controls }.tidy();
                let fold = shape.fold();
                if fold != self.mine {
                    self.mine = fold;
                    log_line(hook, &format!("shape: our body has {} controls, size {:?}", shape.controls.len(), shape.size.map(|s| 1.0 + s)));
                }
                shared.set_local_shape(shape);
                // LinkoArts: the body of the character saved on the server (`crate::account`).
                if let Some(saved) = shared.take_restore_shape() {
                    if let Some(size) = saved.size {
                        unsafe { size_set(me, size) };
                    }
                    let mut wrote = 0;
                    if store != 0 {
                        let have: HashMap<u32, f32> = unsafe { body_controls(store) }.into_iter().collect();
                        for (id, want) in &saved.controls {
                            if have.contains_key(id) {
                                unsafe { (fns.set_param)(store, *id, *want) };
                                wrote += 1;
                            }
                        }
                    }
                    log_line(hook, &format!("shape: the saved character's body put on ({wrote} of {} controls)", saved.controls.len()));
                }
            }
        }
        // LinkoArts: the RP editor's figure, height and proportions on this player.
        unsafe { self.editor_body(hook, &fns, now) };
        let t1 = Instant::now();
        self.copies.retain(|uid, _| peers.iter().any(|(u, _)| u == uid));
        let mut walked = false;
        for (uid, peer) in peers {
            let Some(puppet) = puppets.get(uid) else { continue };
            if !puppet.entity.valid() || !in_own_body(uid, peer, puppet) {
                continue;
            }
            let shape = crate::peer_looks::shape(uid, shared.peer_shape(uid)).unwrap_or_default();
            let entry = self.copies.entry(uid.clone()).or_default();
            if entry.entity != puppet.entity {
                *entry = Shaped { entity: puppet.entity, since: Some(now), ..Shaped::default() };
            }
            if entry.since.is_some_and(|at| now < at + DRESS_SETTLE) {
                continue;
            }
            // Its ped: checked twice a second (a ped gone frees its memory), looked for at most one a
            // tick; a copy whose ped is not found is looked for less and less often (2 s up to 30 s).
            if entry.ped != 0 && entry.checked_at.is_none_or(|at| now >= at) {
                entry.checked_at = Some(now + Duration::from_millis(500));
                if !unsafe { ped_is(&fns, entry.ped, entry.entity) } {
                    entry.ped = 0;
                }
            }
            if entry.ped == 0 {
                if walked || entry.look_at.is_some_and(|at| now < at) {
                    continue;
                }
                walked = true;
                entry.ped = unsafe { ped_of(&fns, entry.entity) };
                if entry.ped == 0 {
                    entry.misses = entry.misses.saturating_add(1);
                    let wait = (2u64 << entry.misses.min(4)).min(30);
                    entry.look_at = Some(now + Duration::from_secs(wait));
                    continue;
                }
                entry.misses = 0;
                entry.checked_at = Some(now + Duration::from_millis(500));
            }
            // The size, every tick: the game copies its own back when it moves the body.
            if let Some(size) = shape.size {
                unsafe { size_set(entry.ped, size) };
            }
            if entry.look_at.is_some_and(|at| now < at) {
                continue;
            }
            entry.look_at = Some(now + SHAPE_EVERY);
            if entry.fold != shape.fold() || entry.fights_since.is_none_or(|at| now > at + SHAPE_FIGHT_SPAN) {
                entry.fights.clear();
                entry.fights_since = Some(now);
            }
            entry.fold = shape.fold();
            let store = unsafe { control_store(&fns, entry.ped) };
            if store == 0 {
                continue;
            }
            let have: HashMap<u32, f32> = unsafe { body_controls(store) }.into_iter().collect();
            let mut wrote = 0;
            for (id, want) in &shape.controls {
                let Some(now_value) = have.get(id) else { continue };
                if crate::shape::close(*now_value, *want) {
                    continue;
                }
                let fights = entry.fights.entry(*id).or_default();
                if *fights >= SHAPE_FIGHTS {
                    continue;
                }
                *fights += 1;
                unsafe { (fns.set_param)(store, *id, *want) };
                wrote += 1;
            }
            if wrote > 0 && !entry.told {
                entry.told = true;
                log_line(hook, &format!("shape: {uid}'s copy given their body ({wrote} of {} controls)", shape.controls.len()));
            }
        }
        let t2 = Instant::now();
        let copies: Vec<(String, u64)> = self.copies.iter().filter(|(_, c)| c.ped != 0).map(|(u, c)| (u.clone(), c.ped)).collect();
        let me = unsafe { rd64(fns.base + PLAYER_PED_RVA) };
        unsafe { self.facer.tick(hook, shared, fns.base, me, &copies, now) };
        let t3 = Instant::now();
        unsafe { self.quiet.tick(hook, !peers.is_empty(), now) };
        let t4 = Instant::now();
        // LinkoArts: a slow pass (over the 5 ms a pass of ours may take) says which part, at most once in 10 s.
        if t4.duration_since(t0) > SLOW_SHAPE_PASS && self.slow_said.is_none_or(|at| now >= at + LOAD_EVERY) {
            self.slow_said = Some(now);
            let ms = |a: Instant, b: Instant| b.duration_since(a).as_secs_f32() * 1000.0;
            log_line(
                hook,
                &format!(
                    "shape: a slow pass: ours {:.1} ms, copies {:.1} ms, faces {:.1} ms, editor {:.1} ms",
                    ms(t0, t1),
                    ms(t1, t2),
                    ms(t2, t3),
                    ms(t3, t4)
                ),
            );
        }
    }
}

// ---- LinkoArts: faces (`crate::face`) ----------------------------------------------------
//
// A face shape lives in the pose: an editor moves some head bones each time the game poses a
// skeleton. So does ours on the copies, from a hook on the game's pose routine. The hook is the
// one Modmee puts there when it is in use (it says where in `MODMEE_POSE_HOOK`), with our step
// put in front of Modmee's; otherwise ours, laid out as Modmee's so that a Modmee started later
// takes it over instead of failing on a routine already changed (Modmee found the routine, the
// way to change a pose in place and this layout, `posehook.inc`). Our code.
//
// On a copy only our step runs: an editor that takes every body of a main character's model for
// its player's own (Modmee does) would put this player's face on everyone else's copy.

#[link(name = "kernel32")]
unsafe extern "system" {
    fn VirtualAlloc(addr: *mut c_void, size: usize, kind: u32, protect: u32) -> *mut c_void;
    fn VirtualProtect(addr: *mut c_void, size: usize, protect: u32, old: *mut u32) -> i32;
    fn FlushInstructionCache(process: *mut c_void, addr: *const c_void, size: usize) -> i32;
    fn GetCurrentProcess() -> *mut c_void;
    fn GetCurrentProcessId() -> u32;
    fn GetCurrentThreadId() -> u32;
    fn CreateToolhelp32Snapshot(flags: u32, pid: u32) -> *mut c_void;
    fn Thread32First(snap: *mut c_void, entry: *mut ThreadEntry) -> i32;
    fn Thread32Next(snap: *mut c_void, entry: *mut ThreadEntry) -> i32;
    fn OpenThread(access: u32, inherit: i32, id: u32) -> *mut c_void;
    fn SuspendThread(thread: *mut c_void) -> u32;
    fn ResumeThread(thread: *mut c_void) -> u32;
    fn GetThreadContext(thread: *mut c_void, context: *mut ThreadContext) -> i32;
    fn CloseHandle(handle: *mut c_void) -> i32;
    fn RtlAddFunctionTable(table: *const RuntimeFunction, count: u32, base: u64) -> u8;
    fn GetEnvironmentVariableA(name: *const u8, out: *mut u8, size: u32) -> u32;
    fn SetEnvironmentVariableA(name: *const u8, value: *const u8) -> i32;
    fn K32EnumProcessModules(process: *mut c_void, out: *mut Module, size: u32, needed: *mut u32) -> i32;
}

#[repr(C)]
#[derive(Default)]
struct ThreadEntry {
    size: u32,
    usage: u32,
    thread: u32,
    process: u32,
    base_priority: i32,
    delta_priority: i32,
    flags: u32,
}

/// `CONTEXT` on x64: only the flags (+0x30) and the instruction pointer (+0xF8) are used.
#[repr(C, align(16))]
struct ThreadContext([u8; 0x4D0]);

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct RuntimeFunction {
    begin: u32,
    end: u32,
    unwind: u32,
}

/// The hook as Modmee lays it out, so either can take over the other's: the routine's first
/// bytes, the code that runs it and then the step, and the step (`cb`, a `fn(skeleton)`).
#[repr(C)]
struct PoseHook {
    magic: u64,
    target: u64,
    cb: std::sync::atomic::AtomicU64,
    busy: std::sync::atomic::AtomicI32,
    installed: u32,
    saved: [u8; 24],
    tramp: u64,
    rf: RuntimeFunction,
    unwind: [u8; 12],
    stub: [u8; 0x60],
    tramp_code: [u8; 0x40],
}

const POSE_HOOK_MAGIC: u64 = 0x3148_4545_4D44_4F4D; // "MODMEEH1"
const POSE_HOOK_ENV: &[u8] = b"MODMEE_POSE_HOOK\0";
/// In a hook of ours, a second step after `cb` (ours while `cb` is free for an editor to take),
/// and a mark that it is ours; both past Modmee's layout, in the same page.
const OWN_STEP: u64 = 0x100;
const OWN_MARK: u64 = 0x108;
const OWN_MARK_VALUE: u64 = 0x3143_4641_4F4B_4E49; // "INKOAFC1"

const SKEL_POSE_RVA: u64 = 0x4DA_5740;
const SKEL_POSE_HEAD: [u8; 19] = [0x41, 0x57, 0x41, 0x56, 0x41, 0x55, 0x41, 0x54, 0x56, 0x57, 0x55, 0x53, 0x48, 0x81, 0xEC, 0x28, 0x01, 0x00, 0x00];
const SKEL_UPDATE_RVA: u64 = 0x4DA_4DB0;
const SKEL_UPDATE_HEAD: [u8; 16] = [0x56, 0x57, 0x48, 0x83, 0xEC, 0x28, 0x8B, 0x81, 0xD4, 0x01, 0x00, 0x00, 0x85, 0xC0, 0x7E, 0x4A];
const BONE_INDEX_RVA: u64 = 0x7_46E0;
const BONE_INDEX_HEAD: [u8; 16] = [0x41, 0x57, 0x41, 0x56, 0x41, 0x55, 0x41, 0x54, 0x56, 0x57, 0x55, 0x53, 0x48, 0x83, 0xEC, 0x38];

type FnSkelUpdate = unsafe extern "C" fn(u64);
type FnBoneIndex = unsafe extern "C" fn(u64, u32, *mut i32) -> u8;
type FnGetter = unsafe extern "C" fn(u64) -> u64;
type FnStep = unsafe extern "C" fn(u64);

/// One bone of a skeleton the step looks after: its slot, the change wanted (copies), and what
/// the step keeps between poses.
struct FaceSlot {
    slot: u32,
    bone: crate::face::Bone,
    state: Mutex<(crate::face::Steer, crate::face::Watch)>,
}

/// A skeleton the step looks after: the local player's (watched) or a copy's (steered; Modmee's
/// step is not run on it).
struct FaceSkel {
    skel: u64,
    slots_in_pose: u32,
    mine: bool,
    slots: Vec<FaceSlot>,
}

/// What the step reads, swapped whole by the script; an old set is freed some seconds later.
static FACE_SETS: std::sync::atomic::AtomicPtr<Vec<FaceSkel>> = std::sync::atomic::AtomicPtr::new(std::ptr::null_mut());
/// The step that was in the hook before ours (Modmee's), run from ours; 0 for none.
static PRIOR_STEP: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static SKEL_UPDATE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// A bone's pose in the skeleton's local array: position at +16, scale at +32.
unsafe fn pose_at(buf: u64, slot: u32) -> crate::face::Pose {
    let d = (buf + slot as u64 * 48) as *const f32;
    unsafe { [*d.add(4), *d.add(5), *d.add(6), *d.add(8), *d.add(9), *d.add(10)] }
}

unsafe fn pose_put(buf: u64, slot: u32, p: &crate::face::Pose) {
    let d = (buf + slot as u64 * 48) as *mut f32;
    unsafe {
        *d.add(4) = p[0];
        *d.add(5) = p[1];
        *d.add(6) = p[2];
        *d.add(8) = p[3];
        *d.add(9) = p[4];
        *d.add(10) = p[5];
    }
}

unsafe fn run_prior(skel: u64) {
    let prior = PRIOR_STEP.load(Ordering::Acquire);
    if prior != 0 && prior != face_step as *const () as usize as u64 {
        unsafe { std::mem::transmute::<u64, FnStep>(prior)(skel) };
    }
}

/// Our step, on whatever thread posed `skel`, after the game's routine.
unsafe extern "C" fn face_step(skel: u64) {
    let sets = FACE_SETS.load(Ordering::Acquire);
    let found = if sets.is_null() { None } else { unsafe { (*sets).iter().find(|s| s.skel == skel) } };
    let Some(set) = found else {
        unsafe { run_prior(skel) };
        return;
    };
    let buf = unsafe { rd64(skel) };
    let n = unsafe { rd32(skel + 0x1D8) };
    let usable = buf != 0 && n == set.slots_in_pose && unsafe { readable(buf, n as usize * 48) };
    if set.mine {
        if !usable {
            unsafe { run_prior(skel) };
            return;
        }
        let before: Vec<crate::face::Pose> = set.slots.iter().map(|s| unsafe { pose_at(buf, s.slot) }).collect();
        unsafe { run_prior(skel) };
        let mut wrote = false;
        for (s, b) in set.slots.iter().zip(&before) {
            if let Ok(mut st) = s.state.try_lock() {
                let after = unsafe { pose_at(buf, s.slot) };
                st.1.observe(b, &after);
                // The saved face, on the bones the editor leaves alone.
                if !s.bone.still()
                    && !st.1.edited()
                    && let Some(out) = st.0.apply(&after, &s.bone)
                {
                    unsafe { pose_put(buf, s.slot, &out) };
                    // What it holds now is ours, not a pose of the game's.
                    st.1.observe_put(&out);
                    wrote = true;
                }
            }
        }
        let update = SKEL_UPDATE.load(Ordering::Acquire);
        if wrote && update != 0 {
            unsafe { std::mem::transmute::<u64, FnSkelUpdate>(update)(skel) };
        }
        return;
    }
    if !usable || set.slots.is_empty() {
        return;
    }
    let mut wrote = false;
    for s in &set.slots {
        let Ok(mut st) = s.state.try_lock() else { continue };
        let now = unsafe { pose_at(buf, s.slot) };
        if let Some(out) = st.0.apply(&now, &s.bone) {
            unsafe { pose_put(buf, s.slot, &out) };
            wrote = true;
        }
    }
    let update = SKEL_UPDATE.load(Ordering::Acquire);
    if wrote && update != 0 {
        unsafe { std::mem::transmute::<u64, FnSkelUpdate>(update)(skel) };
    }
}

/// Writes `bytes` over code while every other thread of the game is held, and only when none of
/// them is inside the first `guard` bytes. `Err` with why not.
unsafe fn patch_code(target: u64, bytes: &[u8], guard: u64) -> Result<usize, &'static str> {
    const SNAP_THREAD: u32 = 0x4;
    const SUSPEND_RESUME: u32 = 0x2;
    const GET_CONTEXT: u32 = 0x8;
    const CONTEXT_CONTROL: u32 = 0x0010_0001;
    const RWX: u32 = 0x40;
    let (pid, me) = unsafe { (GetCurrentProcessId(), GetCurrentThreadId()) };
    let snap = unsafe { CreateToolhelp32Snapshot(SNAP_THREAD, 0) };
    if snap.is_null() || snap as isize == -1 {
        return Err("the threads could not be listed");
    }
    let mut threads = Vec::new();
    let mut e = ThreadEntry { size: std::mem::size_of::<ThreadEntry>() as u32, ..ThreadEntry::default() };
    let mut more = unsafe { Thread32First(snap, &mut e) } != 0;
    while more {
        if e.process == pid && e.thread != me && threads.len() < 4096 {
            let t = unsafe { OpenThread(SUSPEND_RESUME | GET_CONTEXT, 0, e.thread) };
            if !t.is_null() {
                threads.push(t);
            }
        }
        more = unsafe { Thread32Next(snap, &mut e) } != 0;
    }
    unsafe { CloseHandle(snap) };
    let held: Vec<bool> = threads.iter().map(|t| unsafe { SuspendThread(*t) } != u32::MAX).collect();
    let mut result = Ok(threads.len());
    for (t, h) in threads.iter().zip(&held) {
        if !*h {
            continue;
        }
        let mut c = ThreadContext([0; 0x4D0]);
        c.0[0x30..0x34].copy_from_slice(&CONTEXT_CONTROL.to_le_bytes());
        if unsafe { GetThreadContext(*t, &mut c) } != 0 {
            let rip = u64::from_le_bytes(c.0[0xF8..0x100].try_into().unwrap_or([0; 8]));
            if (target..target + guard).contains(&rip) {
                result = Err("a thread was inside the routine's first bytes");
                break;
            }
        }
    }
    if result.is_ok() {
        let mut old = 0u32;
        if unsafe { VirtualProtect(target as *mut c_void, bytes.len(), RWX, &mut old) } != 0 {
            unsafe {
                std::ptr::copy_nonoverlapping(bytes.as_ptr(), target as *mut u8, bytes.len());
                VirtualProtect(target as *mut c_void, bytes.len(), old, &mut old);
                FlushInstructionCache(GetCurrentProcess(), target as *const c_void, bytes.len());
            }
        } else {
            result = Err("the code could not be made writable");
        }
    }
    for (t, h) in threads.iter().zip(&held) {
        if *h {
            unsafe { ResumeThread(*t) };
        }
        unsafe { CloseHandle(*t) };
    }
    result
}

/// The hook named in `MODMEE_POSE_HOOK`, when it is one on this routine and in place.
unsafe fn registered_hook(base: u64) -> Option<u64> {
    let mut v = [0u8; 40];
    let n = unsafe { GetEnvironmentVariableA(POSE_HOOK_ENV.as_ptr(), v.as_mut_ptr(), v.len() as u32) } as usize;
    if n == 0 || n >= v.len() {
        return None;
    }
    let at = u64::from_str_radix(std::str::from_utf8(&v[..n]).ok()?, 16).ok()?;
    if !unsafe { readable(at, std::mem::size_of::<PoseHook>()) } {
        return None;
    }
    let h = unsafe { &*(at as *const PoseHook) };
    let fits = h.magic == POSE_HOOK_MAGIC
        && h.target == base + SKEL_POSE_RVA
        && h.installed == 1
        && h.tramp == at + std::mem::offset_of!(PoseHook, tramp_code) as u64
        && h.saved[..19] == SKEL_POSE_HEAD;
    fits.then_some(at)
}

/// Puts a hook of ours on the pose routine, registered as Modmee's would be. Its address, or why not.
unsafe fn install_hook(base: u64) -> Result<u64, &'static str> {
    if !unsafe { head_is(base, SKEL_POSE_RVA, &SKEL_POSE_HEAD) } {
        return Err("the pose routine is already changed by something else");
    }
    unsafe { build_hook(base + SKEL_POSE_RVA) }
}

/// The hook itself on a routine at `target` that starts with `SKEL_POSE_HEAD`.
unsafe fn build_hook(target: u64) -> Result<u64, &'static str> {
    const COMMIT_RESERVE: u32 = 0x3000;
    const RWX: u32 = 0x40;
    let page = unsafe { VirtualAlloc(std::ptr::null_mut(), 0x1000, COMMIT_RESERVE, RWX) } as u64;
    if page == 0 {
        return Err("no memory for the hook");
    }
    let h = unsafe { &mut *(page as *mut PoseHook) };
    h.magic = POSE_HOOK_MAGIC;
    h.target = target;
    h.saved[..19].copy_from_slice(&SKEL_POSE_HEAD);
    // The routine's own first instructions, then on into it.
    let back = target + 19;
    let mut t = Vec::with_capacity(33);
    t.extend_from_slice(&SKEL_POSE_HEAD);
    t.extend_from_slice(&[0xFF, 0x25, 0, 0, 0, 0]);
    t.extend_from_slice(&back.to_le_bytes());
    h.tramp_code[..t.len()].copy_from_slice(&t);
    h.tramp = page + std::mem::offset_of!(PoseHook, tramp_code) as u64;
    // The routine, then `cb`, then our own step, each with the skeleton.
    let stub_at = page + std::mem::offset_of!(PoseHook, stub) as u64;
    let mut s: Vec<u8> = Vec::with_capacity(0x60);
    let rel = |s: &Vec<u8>, to: u64| -> [u8; 4] { ((to as i64 - (stub_at + s.len() as u64 + 4) as i64) as i32).to_le_bytes() };
    s.extend_from_slice(&[0x53, 0x56, 0x48, 0x83, 0xEC, 0x28, 0x48, 0x89, 0xCB]); // push rbx; push rsi; sub rsp,28h; mov rbx,rcx
    s.extend_from_slice(&[0xFF, 0x15]); // call [tramp]
    let r = rel(&s, page + std::mem::offset_of!(PoseHook, tramp) as u64);
    s.extend_from_slice(&r);
    s.extend_from_slice(&[0x48, 0x89, 0xC6, 0xF0, 0xFF, 0x05]); // mov rsi,rax; lock inc [busy]
    let r = rel(&s, page + std::mem::offset_of!(PoseHook, busy) as u64);
    s.extend_from_slice(&r);
    for slot in [page + std::mem::offset_of!(PoseHook, cb) as u64, page + OWN_STEP] {
        s.extend_from_slice(&[0x48, 0x8B, 0x05]); // mov rax,[step]
        let r = rel(&s, slot);
        s.extend_from_slice(&r);
        s.extend_from_slice(&[0x48, 0x85, 0xC0, 0x74, 0x05, 0x48, 0x89, 0xD9, 0xFF, 0xD0]); // test rax,rax; jz +5; mov rcx,rbx; call rax
    }
    s.extend_from_slice(&[0xF0, 0xFF, 0x0D]); // lock dec [busy]
    let r = rel(&s, page + std::mem::offset_of!(PoseHook, busy) as u64);
    s.extend_from_slice(&r);
    s.extend_from_slice(&[0x48, 0x89, 0xF0, 0x48, 0x83, 0xC4, 0x28, 0x5E, 0x5B, 0xC3]); // mov rax,rsi; add rsp,28h; pop rsi; pop rbx; ret
    if s.len() > h.stub.len() {
        return Err("the hook's code is too long");
    }
    h.stub[..s.len()].copy_from_slice(&s);
    // Its unwind data (push rbx, push rsi, sub rsp 28h), so the system can walk through it.
    h.unwind = [0x01, 0x06, 0x03, 0x00, 0x06, 0x42, 0x02, 0x60, 0x01, 0x30, 0x00, 0x00];
    h.rf = RuntimeFunction {
        begin: (stub_at - page) as u32,
        end: (stub_at - page) as u32 + s.len() as u32,
        unwind: std::mem::offset_of!(PoseHook, unwind) as u32,
    };
    unsafe {
        ((page + OWN_MARK) as *mut u64).write(OWN_MARK_VALUE);
        FlushInstructionCache(GetCurrentProcess(), page as *const c_void, 0x1000);
        RtlAddFunctionTable(&h.rf, 1, page);
    }
    let mut jump = [0x90u8; 19];
    jump[..6].copy_from_slice(&[0xFF, 0x25, 0, 0, 0, 0]);
    jump[6..14].copy_from_slice(&(stub_at).to_le_bytes());
    let mut tries = 0;
    loop {
        match unsafe { patch_code(target, &jump, 19) } {
            Ok(_) => break,
            Err(why) if why.starts_with("a thread") && tries < 20 => tries += 1,
            Err(why) => return Err(why),
        }
    }
    h.installed = 1;
    let name = format!("{page:x}\0");
    unsafe { SetEnvironmentVariableA(POSE_HOOK_ENV.as_ptr(), name.as_ptr()) };
    Ok(page)
}

/// Puts our step in the hook at `at`: in front of whatever step is there (it is then run from
/// ours), or, in a hook of ours with its `cb` free, in the second place.
unsafe fn keep_step(at: u64) {
    let h = unsafe { &*(at as *const PoseHook) };
    let ours = face_step as *const () as usize as u64;
    let own = unsafe { rd64(at + OWN_MARK) } == OWN_MARK_VALUE;
    let cb = h.cb.load(Ordering::Acquire);
    if cb == ours {
        if own {
            unsafe { (*((at + OWN_STEP) as *const std::sync::atomic::AtomicU64)).store(0, Ordering::Release) };
        }
        return;
    }
    if cb == 0 && own {
        PRIOR_STEP.store(0, Ordering::Release);
        unsafe { (*((at + OWN_STEP) as *const std::sync::atomic::AtomicU64)).store(ours, Ordering::Release) };
        return;
    }
    PRIOR_STEP.store(cb, Ordering::Release);
    if h.cb.compare_exchange(cb, ours, Ordering::AcqRel, Ordering::Acquire).is_ok() && own {
        unsafe { (*((at + OWN_STEP) as *const std::sync::atomic::AtomicU64)).store(0, Ordering::Release) };
    }
}

/// The skeleton of a ped, checked as a pose array: the object, its pose array and slot count.
unsafe fn skeleton_of(base: u64, image_end: u64, ped: u64) -> Option<(u64, u64, u32, u32)> {
    let in_image = |p: u64| (base..image_end).contains(&p);
    let vt = unsafe { rd64(ped) };
    if !in_image(vt) {
        return None;
    }
    let getter = unsafe { rd64(vt + 0xA8) };
    if !in_image(getter) {
        return None;
    }
    let obj = unsafe { std::mem::transmute::<u64, FnGetter>(getter)(ped) };
    if obj < 0x1_0000 || !unsafe { readable(obj, 0x1E0) } {
        return None;
    }
    let (buf, parts, count, n) = unsafe { (rd64(obj), rd32(obj + 0x14), rd32(obj + 0x1D4), rd32(obj + 0x1D8)) };
    if buf == 0 || !(1..=2048).contains(&n) || !(1..=4096).contains(&count) || !(1..=48).contains(&parts) {
        return None;
    }
    if !unsafe { readable(buf, (2 * n as usize + 1) * 48 + count as usize * 2) } {
        return None;
    }
    Some((obj, buf, n, count))
}

/// The slots of `ids` in a skeleton; a bone it has not got is left out.
unsafe fn slots_of(index: FnBoneIndex, skel: (u64, u64, u32, u32), ids: &[u32]) -> Vec<(u32, u32)> {
    let (obj, buf, n, count) = skel;
    let table = buf + (2 * n as u64 + 1) * 48;
    let mut out = Vec::new();
    for id in ids {
        let mut ix = -1i32;
        if unsafe { index(obj, *id, &mut ix) } & 1 == 0 || ix < 0 || ix as u32 >= count {
            continue;
        }
        let slot = unsafe { ((table + ix as u64 * 2) as *const i16).read_unaligned() };
        if slot >= 0 && (slot as u32) < n {
            out.push((*id, slot as u32));
        }
    }
    out
}

/// LinkoArts: watches this player's face as the editor shapes it, and keeps each other player's
/// copy in theirs (`outfit_sync=1`).
#[derive(Default)]
struct Facer {
    /// The title's base and end, the bone lookup; looked for once.
    ready: Option<Option<(u64, u64, FnBoneIndex)>>,
    hook: u64,
    hook_tried: bool,
    next: Option<Instant>,
    read_at: Option<Instant>,
    mine: u64,
    /// What the step reads now, as built: (skeleton, slot count, mine, face fold).
    key: Vec<(u64, u32, bool, u64)>,
    old: Vec<(Instant, *mut Vec<FaceSkel>)>,
    told: std::collections::HashSet<String>,
}

const FACE_EVERY: Duration = Duration::from_millis(250);

impl Facer {
    unsafe fn tick(&mut self, hook: &Hook, shared: &Shared, base: u64, me: u64, copies: &[(String, u64)], now: Instant) {
        let ready = *self.ready.get_or_insert_with(|| {
            let ok = unsafe { head_is(base, SKEL_UPDATE_RVA, &SKEL_UPDATE_HEAD) && head_is(base, BONE_INDEX_RVA, &BONE_INDEX_HEAD) };
            let size = unsafe { rd32(base + rd32(base + 0x3C) as u64 + 0x18 + 0x38) } as u64;
            if !ok || size == 0 {
                log_line(hook, "face: faces stay as the game makes them (this build's pose functions were not found)");
                return None;
            }
            SKEL_UPDATE.store(base + SKEL_UPDATE_RVA, Ordering::Release);
            Some((base, base + size, unsafe { std::mem::transmute::<u64, FnBoneIndex>(base + BONE_INDEX_RVA) }))
        });
        let Some((base, image_end, index)) = ready else { return };
        if self.next.is_some_and(|at| now < at) {
            return;
        }
        self.next = Some(now + FACE_EVERY);
        // Old sets, freed once no step can be reading them.
        self.old.retain(|(at, p)| {
            if now.duration_since(*at) > Duration::from_secs(10) {
                drop(unsafe { Box::from_raw(*p) });
                false
            } else {
                true
            }
        });
        // The hook: Modmee's when it has one; ours when a copy has a face to show.
        if self.hook == 0 {
            self.hook = unsafe { registered_hook(base) }.unwrap_or(0);
        }
        let faces: Vec<(String, u64, crate::face::Face)> =
            copies.iter().map(|(uid, ped)| (uid.clone(), *ped, crate::peer_looks::face(uid, shared.peer_face(uid)).unwrap_or_default())).collect();
        let saved = shared.saved_face();
        if self.hook == 0 && !self.hook_tried && (!saved.bones.is_empty() || faces.iter().any(|(_, _, f)| !f.bones.is_empty())) {
            self.hook_tried = true;
            match unsafe { install_hook(base) } {
                Ok(at) => {
                    self.hook = at;
                    log_line(hook, "face: pose hook in place");
                }
                Err(why) => log_line(hook, &format!("face: other players' faces cannot be shown ({why})")),
            }
        }
        if self.hook == 0 {
            return;
        }
        unsafe { keep_step(self.hook) };
        // What the step is to look after now.
        let ids: Vec<u32> = crate::face::BONES.iter().map(|b| crate::face::joaat(b)).collect();
        let mut sets: Vec<FaceSkel> = Vec::new();
        let mut key = Vec::new();
        if me >= 0x1_0000
            && let Some(skel) = unsafe { skeleton_of(base, image_end, me) }
        {
            let slots = unsafe { slots_of(index, skel, &ids) };
            key.push((skel.0, skel.2, true, slots.len() as u64 ^ saved.fold()));
            sets.push(FaceSkel {
                skel: skel.0,
                slots_in_pose: skel.2,
                mine: true,
                slots: slots
                    .into_iter()
                    .map(|(id, slot)| {
                        let plain = crate::face::Bone { id, t: [0.0; 3], s: [1.0; 3] };
                        let bone = saved.bones.iter().find(|b| b.id == id).copied().unwrap_or(plain);
                        FaceSlot { slot, bone, state: Mutex::default() }
                    })
                    .collect(),
            });
        }
        for (uid, ped, face) in &faces {
            let Some(skel) = (unsafe { skeleton_of(base, image_end, *ped) }) else { continue };
            let slots = unsafe { slots_of(index, skel, &face.bones.iter().map(|b| b.id).collect::<Vec<_>>()) };
            key.push((skel.0, skel.2, false, face.fold()));
            let slots: Vec<FaceSlot> = slots
                .into_iter()
                .filter_map(|(id, slot)| face.bones.iter().find(|b| b.id == id).map(|b| FaceSlot { slot, bone: *b, state: Mutex::default() }))
                .collect();
            if !slots.is_empty() && self.told.insert(uid.clone()) {
                log_line(hook, &format!("face: {uid}'s copy given their face ({} bones)", slots.len()));
            }
            sets.push(FaceSkel { skel: skel.0, slots_in_pose: skel.2, mine: false, slots });
        }
        self.told.retain(|u| copies.iter().any(|(c, _)| c == u));
        // This player's face, as watched across the editor's step.
        let live = FACE_SETS.load(Ordering::Acquire);
        if self.read_at.is_none_or(|at| now >= at) {
            self.read_at = Some(now + Duration::from_secs(1));
            let mut face = crate::face::Face::default();
            if !live.is_null() && PRIOR_STEP.load(Ordering::Acquire) != 0 {
                for set in unsafe { (*live).iter() }.filter(|s| s.mine) {
                    for s in &set.slots {
                        if let Ok(st) = s.state.lock()
                            && let Some((t, sc)) = st.1.change
                        {
                            face.bones.push(crate::face::Bone { id: s.bone.id, t, s: sc });
                        }
                    }
                }
            }
            let face = face.tidy();
            if face.fold() != self.mine {
                self.mine = face.fold();
                log_line(hook, &format!("face: our face changes {} bones", face.bones.len()));
            }
            shared.set_local_face(face);
        }
        if key == self.key {
            return;
        }
        // A new set: what the step kept for a bone carries over.
        if !live.is_null() {
            for set in sets.iter_mut() {
                let Some(old) = (unsafe { (*live).iter() }).find(|o| o.skel == set.skel && o.slots_in_pose == set.slots_in_pose) else { continue };
                for s in set.slots.iter_mut() {
                    if let Some(o) = old.slots.iter().find(|o| o.slot == s.slot)
                        && let Ok(st) = o.state.lock()
                    {
                        s.state = Mutex::new(*st);
                    }
                }
            }
        }
        self.key = key;
        let fresh = Box::into_raw(Box::new(sets));
        let was = FACE_SETS.swap(fresh, Ordering::AcqRel);
        if !was.is_null() {
            self.old.push((now, was));
        }
    }
}

#[cfg(test)]
mod pose_hook_tests {
    use super::*;

    /// The tests share the step's globals: one at a time.
    static SERIAL: Mutex<()> = Mutex::new(());

    static SEEN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    static ORDER: Mutex<Vec<u8>> = Mutex::new(Vec::new());

    unsafe extern "C" fn first(skel: u64) {
        SEEN.store(skel, Ordering::SeqCst);
        ORDER.lock().unwrap().push(1);
    }
    unsafe extern "C" fn second(skel: u64) {
        assert_eq!(skel, SEEN.load(Ordering::SeqCst));
        ORDER.lock().unwrap().push(2);
    }

    /// A routine that starts as the game's pose routine does and gives 42 + its argument.
    fn fake_routine() -> u64 {
        let page = unsafe { VirtualAlloc(std::ptr::null_mut(), 0x1000, 0x3000, 0x40) } as u64;
        let mut code = SKEL_POSE_HEAD.to_vec();
        // add rsp,128h; pop rbx; pop rbp; pop rdi; pop rsi; pop r12; pop r13; pop r14; pop r15
        code.extend_from_slice(&[0x48, 0x81, 0xC4, 0x28, 0x01, 0x00, 0x00, 0x5B, 0x5D, 0x5F, 0x5E, 0x41, 0x5C, 0x41, 0x5D, 0x41, 0x5E, 0x41, 0x5F]);
        // lea rax,[rcx+42]; ret
        code.extend_from_slice(&[0x48, 0x8D, 0x41, 0x2A, 0xC3]);
        unsafe { std::ptr::copy_nonoverlapping(code.as_ptr(), page as *mut u8, code.len()) };
        page
    }

    #[test]
    fn the_hook_runs_the_routine_then_both_steps_and_keeps_its_result() {
        let _one = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let target = fake_routine();
        let routine = unsafe { std::mem::transmute::<u64, unsafe extern "C" fn(u64) -> u64>(target) };
        assert_eq!(unsafe { routine(100) }, 142);
        let at = unsafe { build_hook(target) }.expect("hook");
        // Free, both steps empty: the routine alone.
        assert_eq!(unsafe { routine(7) }, 49);
        let h = unsafe { &*(at as *const PoseHook) };
        assert_eq!(h.installed, 1);
        assert_eq!(h.tramp, at + std::mem::offset_of!(PoseHook, tramp_code) as u64);
        h.cb.store(first as *const () as usize as u64, Ordering::SeqCst);
        unsafe { (*((at + OWN_STEP) as *const std::sync::atomic::AtomicU64)).store(second as *const () as usize as u64, Ordering::SeqCst) };
        assert_eq!(unsafe { routine(0x1234) }, 0x1234 + 42);
        assert_eq!(SEEN.load(Ordering::SeqCst), 0x1234);
        assert_eq!(*ORDER.lock().unwrap(), vec![1, 2]);
        assert_eq!(h.busy.load(Ordering::SeqCst), 0);
        // Registered as Modmee's hook is, for Modmee to find.
        let mut v = [0u8; 40];
        let n = unsafe { GetEnvironmentVariableA(POSE_HOOK_ENV.as_ptr(), v.as_mut_ptr(), 40) } as usize;
        assert_eq!(u64::from_str_radix(std::str::from_utf8(&v[..n]).unwrap(), 16).unwrap(), at);
    }

    static EDITOR_RUNS: AtomicU32 = AtomicU32::new(0);
    static UPDATES: AtomicU32 = AtomicU32::new(0);

    /// An editor's step: moves slot 3 of the skeleton 1 cm along x and doubles its x scale.
    unsafe extern "C" fn editor(skel: u64) {
        EDITOR_RUNS.fetch_add(1, Ordering::SeqCst);
        let buf = unsafe { rd64(skel) };
        let mut p = unsafe { pose_at(buf, 3) };
        p[0] += 0.01;
        p[3] *= 2.0;
        unsafe { pose_put(buf, 3, &p) };
    }
    unsafe extern "C" fn update(_skel: u64) {
        UPDATES.fetch_add(1, Ordering::SeqCst);
    }

    /// A skeleton object with `n` slots of identity poses.
    fn fake_skeleton(n: u32) -> (u64, Vec<f32>) {
        let mut buf = vec![0f32; n as usize * 12];
        for i in 0..n as usize {
            buf[i * 12 + 4] = i as f32;
            buf[i * 12 + 8..i * 12 + 11].copy_from_slice(&[1.0; 3]);
        }
        let obj = Box::leak(vec![0u8; 0x200].into_boxed_slice()).as_mut_ptr() as u64;
        unsafe {
            (obj as *mut u64).write_unaligned(buf.as_ptr() as u64);
            ((obj + 0x1D8) as *mut u32).write_unaligned(n);
        }
        (obj, buf)
    }

    #[test]
    fn the_step_learns_the_editors_change_and_puts_it_on_a_copy_without_the_editor() {
        let _one = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let (mine, _mine_buf) = fake_skeleton(8);
        let (copy, copy_buf) = fake_skeleton(8);
        let bone = crate::face::Bone { id: 9, t: [0.0; 3], s: [1.0; 3] };
        let sets = vec![
            FaceSkel { skel: mine, slots_in_pose: 8, mine: true, slots: vec![FaceSlot { slot: 3, bone, state: Mutex::default() }] },
            FaceSkel {
                skel: copy,
                slots_in_pose: 8,
                mine: false,
                slots: vec![FaceSlot { slot: 3, bone: crate::face::Bone { id: 9, t: [0.02, 0.0, 0.0], s: [1.5, 1.0, 1.0] }, state: Mutex::default() }],
            },
        ];
        FACE_SETS.store(Box::into_raw(Box::new(sets)), Ordering::SeqCst);
        PRIOR_STEP.store(editor as *const () as usize as u64, Ordering::SeqCst);
        SKEL_UPDATE.store(update as *const () as usize as u64, Ordering::SeqCst);
        unsafe { face_step(mine) };
        assert_eq!(EDITOR_RUNS.load(Ordering::SeqCst), 1);
        let sets = unsafe { &*FACE_SETS.load(Ordering::SeqCst) };
        let (t, s) = sets[0].slots[0].state.lock().unwrap().1.change.unwrap();
        assert!((t[0] - 0.01).abs() < 1e-6 && (s[0] - 2.0).abs() < 1e-6);
        // The copy: ours only, twice without a new pose, the change once.
        for _ in 0..2 {
            unsafe { face_step(copy) };
        }
        assert_eq!(EDITOR_RUNS.load(Ordering::SeqCst), 1, "the editor's step is not run on a copy");
        assert!((copy_buf[3 * 12 + 4] - 3.02).abs() < 1e-6);
        assert!((copy_buf[3 * 12 + 8] - 1.5).abs() < 1e-6);
        assert_eq!(UPDATES.load(Ordering::SeqCst), 2);
        // A skeleton nobody looks after: the editor's step alone.
        let (other, _b) = fake_skeleton(8);
        unsafe { face_step(other) };
        assert_eq!(EDITOR_RUNS.load(Ordering::SeqCst), 2);
        FACE_SETS.store(std::ptr::null_mut(), Ordering::SeqCst);
        PRIOR_STEP.store(0, Ordering::SeqCst);
    }

    #[test]
    fn our_step_goes_in_front_of_an_editors_and_leaves_a_free_place_for_one() {
        let _one = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let at = unsafe { build_hook(fake_routine()) }.expect("hook");
        let h = unsafe { &*(at as *const PoseHook) };
        let own_step = unsafe { &*((at + OWN_STEP) as *const std::sync::atomic::AtomicU64) };
        let ours = face_step as *const () as usize as u64;
        unsafe { keep_step(at) };
        assert_eq!(h.cb.load(Ordering::SeqCst), 0, "the editor's place stays free");
        assert_eq!(own_step.load(Ordering::SeqCst), ours);
        // An editor takes the hook over: ours goes in front of it, the second place is emptied.
        h.cb.store(editor as *const () as usize as u64, Ordering::SeqCst);
        unsafe { keep_step(at) };
        assert_eq!(h.cb.load(Ordering::SeqCst), ours);
        assert_eq!(PRIOR_STEP.load(Ordering::SeqCst), editor as *const () as usize as u64);
        assert_eq!(own_step.load(Ordering::SeqCst), 0);
        // The editor leaves (its place emptied): ours alone, nothing of the editor's run.
        h.cb.store(0, Ordering::SeqCst);
        unsafe { keep_step(at) };
        assert_eq!(PRIOR_STEP.load(Ordering::SeqCst), 0);
        assert_eq!(own_step.load(Ordering::SeqCst), ours);
        PRIOR_STEP.store(0, Ordering::SeqCst);
    }
}

// ---- LinkoArts: an editor's own copies kept off other players --------------------------
//
// Modmee dresses every body of its main character's models as its player (a cutscene's copies),
// which in a lobby would be every other player playing her. Its list of those models is found in
// its data by the one model of hers it always puts second, and emptied while other players are
// here; it is put back when they are gone.

const LUCIA_COPY_MODEL: u64 = 0x6B13_B6B4_3F95_9856;

#[derive(Default)]
struct EditorQuiet {
    /// The list's place in Modmee's data and its end as Modmee left it.
    list: Option<(u64, u64)>,
    look_at: Option<Instant>,
    quiet: bool,
}

/// Modmee's list of its copies' models: a vector of 2 to 16 model hashes whose second is hers.
unsafe fn find_copy_models() -> Option<u64> {
    let mut mods: Vec<Module> = vec![std::ptr::null_mut(); 1024];
    let mut needed = 0u32;
    let size = (mods.len() * std::mem::size_of::<Module>()) as u32;
    if unsafe { K32EnumProcessModules(GetCurrentProcess(), mods.as_mut_ptr(), size, &mut needed) } == 0 {
        return None;
    }
    mods.truncate((needed as usize / std::mem::size_of::<Module>()).min(1024));
    let mut found = Vec::new();
    for m in mods {
        if unsafe { GetProcAddress(m, c"core_tick".as_ptr().cast()) }.is_null() {
            continue;
        }
        let base = m as u64;
        let pe = base + unsafe { rd32(base + 0x3C) } as u64;
        let (count, opt) = unsafe { (*((pe + 6) as *const u16), *((pe + 20) as *const u16)) };
        for i in 0..count.min(32) as u64 {
            let sec = pe + 24 + opt as u64 + i * 40;
            let (vsize, va, flags) = unsafe { (rd32(sec + 8) as u64, rd32(sec + 12) as u64, rd32(sec + 36)) };
            if flags & 0x8000_0000 == 0 || !(24..=64 << 20).contains(&vsize) || !unsafe { readable(base + va, vsize as usize) } {
                continue;
            }
            let mut off = 0;
            while off + 24 <= vsize {
                let at = base + va + off;
                // LinkoArts: the section is checked once above; a check per read here (three
                // system calls every 8 bytes of up to 64 MB) froze the game for seconds.
                let (b, e, c) = unsafe {
                    ((at as *const u64).read_unaligned(), ((at + 8) as *const u64).read_unaligned(), ((at + 16) as *const u64).read_unaligned())
                };
                off += 8;
                if b < 0x1_0000 || e <= b || c < e || (e - b) % 8 != 0 || !(2..=16).contains(&((e - b) / 8)) {
                    continue;
                }
                if unsafe { readable(b, 16) } && unsafe { rd64(b + 8) } == LUCIA_COPY_MODEL && unsafe { rd64(b) } != 0 {
                    found.push(at);
                }
            }
        }
    }
    (found.len() == 1).then(|| found[0])
}

impl EditorQuiet {
    unsafe fn tick(&mut self, hook: &Hook, want_quiet: bool, now: Instant) {
        if want_quiet && self.list.is_none() && self.look_at.is_none_or(|at| now >= at) {
            self.look_at = Some(now + Duration::from_secs(5));
            if let Some(at) = unsafe { find_copy_models() } {
                self.list = Some((at, unsafe { rd64(at + 8) }));
            }
        }
        let Some((at, end)) = self.list else { return };
        let begin = unsafe { rd64(at) };
        let live_end = unsafe { rd64(at + 8) };
        if want_quiet {
            if live_end != begin {
                // Modmee may have filled it again (a load): note its end and empty it again.
                if unsafe { rd64(begin + 8) } == LUCIA_COPY_MODEL {
                    self.list = Some((at, live_end));
                    unsafe { ((at + 8) as *mut u64).write_volatile(begin) };
                    if !self.quiet {
                        log_line(hook, "editor: Modmee's own copies kept off other players while they are here");
                    }
                    self.quiet = true;
                } else {
                    self.list = None;
                }
            }
        } else if self.quiet {
            if live_end == begin && end > begin {
                unsafe { ((at + 8) as *mut u64).write_volatile(end) };
            }
            self.quiet = false;
            log_line(hook, "editor: Modmee's own copies back");
        }
    }
}

// ---- LinkoArts: clothes (`crate::outfit`) ------------------------------------------------

/// What `ped` wears, read from the game's own list of it; `None` when it cannot be read.
unsafe fn worn(hook: &Hook, ped: Entity) -> Option<Vec<crate::outfit::Worn>> {
    use crate::outfit::{ARRAY_HEADER, ELEMENT};
    let arr = unsafe { cell(hook, id::OUTFIT_WORN, &ped.cells()) };
    if !unsafe { readable(arr, ARRAY_HEADER) } {
        return None;
    }
    let mut header = [0u8; ARRAY_HEADER];
    unsafe { std::ptr::copy_nonoverlapping(arr as *const u8, header.as_mut_ptr(), ARRAY_HEADER) };
    let len = crate::outfit::count(&header) * ELEMENT;
    let mut data = vec![0u8; len];
    if len > 0 {
        let at = arr + ARRAY_HEADER as u64;
        if !unsafe { readable(at, len) } {
            return None;
        }
        unsafe { std::ptr::copy_nonoverlapping(at as *const u8, data.as_mut_ptr(), len) };
    }
    crate::outfit::parse(&header, &data).ok()
}

/// The game's own outfit request (`Outfit_Request(outfit, owner, done, failed)`): the outfit
/// command wraps it in a script task this mod has not got, so the function is called itself,
/// as VI:MP does. Found once in the title's image, and only when its first bytes are the ones
/// of the build it was read from.
type FnOutfitRequest = unsafe extern "C" fn(u32, i32, *const u64, *const u64) -> bool;
const TITLE_IMAGE: &str = "larp-image-b99f876b74d4a77f.dll";
const OUTFIT_REQUEST_RVA: u64 = 0x27_993D0;
const OUTFIT_REQUEST_HEAD: [u8; 16] =
    [0x41, 0x56, 0x56, 0x57, 0x53, 0x48, 0x81, 0xEC, 0x98, 0x00, 0x00, 0x00, 0x89, 0xCE, 0x48, 0x8D];
/// The owner the request is made for: a script's.
const OUTFIT_OWNER_SCRIPT: i32 = 6;

unsafe fn outfit_request_fn() -> Option<FnOutfitRequest> {
    let name: Vec<u16> = TITLE_IMAGE.encode_utf16().chain(Some(0)).collect();
    let base = unsafe { GetModuleHandleW(name.as_ptr()) } as u64;
    if base == 0 {
        return None;
    }
    let at = base + OUTFIT_REQUEST_RVA;
    if !unsafe { readable(at, OUTFIT_REQUEST_HEAD.len()) } {
        return None;
    }
    let head = unsafe { std::slice::from_raw_parts(at as *const u8, OUTFIT_REQUEST_HEAD.len()) };
    if head != OUTFIT_REQUEST_HEAD {
        return None;
    }
    Some(unsafe { std::mem::transmute::<u64, FnOutfitRequest>(at) })
}

/// The game's list of bodies an item that belongs to one may be put on, which the title fills
/// for its two lead characters only: an item of Jason's or Lucia's own on another player's copy
/// is dropped unless its body is added (ReVIved-MP's finding, as VI:MP does it). Four functions
/// of the title: the outfit pool's lock and unlock, an item's body lookup, the list's add; each
/// found only when its first bytes are the ones of the build they were read from.
type FnLock = unsafe extern "C" fn(u64);
type FnItemBody = unsafe extern "C" fn(u32, u32, u32) -> u64;
type FnBodiesAdd = unsafe extern "C" fn(u64);

#[derive(Clone, Copy)]
struct BodyFns {
    lock: FnLock,
    unlock: FnLock,
    lock_object: u64,
    item_body: FnItemBody,
    add: FnBodiesAdd,
}

const LOCK_ENTER_RVA: u64 = 0x4B40;
const LOCK_ENTER_HEAD: [u8; 16] = [0x41, 0x57, 0x41, 0x56, 0x56, 0x57, 0x55, 0x53, 0x48, 0x83, 0xEC, 0x28, 0x8B, 0x69, 0x1C, 0x48];
const LOCK_LEAVE_RVA: u64 = 0x4D9_DAB0;
const LOCK_LEAVE_HEAD: [u8; 16] = [0x48, 0x8B, 0x01, 0xFF, 0x49, 0x10, 0x75, 0x2A, 0x49, 0xB8, 0x00, 0x00, 0x00, 0x00, 0xFF, 0xFF];
const OUTFIT_LOCK_RVA: u64 = 0x789_5AB8;
const ITEM_BODY_RVA: u64 = 0x3E4_9960;
const ITEM_BODY_HEAD: [u8; 17] = [0x56, 0x57, 0x53, 0x48, 0x83, 0xEC, 0x20, 0x89, 0xD6, 0x89, 0xCA, 0x44, 0x89, 0xC3, 0x44, 0x89, 0xC1];
const BODIES_ADD_RVA: u64 = 0x277_6A40;
const BODIES_ADD_HEAD: [u8; 24] = [
    0x41, 0x57, 0x41, 0x56, 0x56, 0x57, 0x53, 0x48, 0x83, 0xEC, 0x20, 0x48, 0x8B, 0x05, 0x8E, 0x2A, 0x13, 0x05, 0x8B, 0x15, 0x84,
    0x2A, 0x13, 0x05,
];

/// The title image's base in this process.
unsafe fn title_base() -> Option<u64> {
    let name: Vec<u16> = TITLE_IMAGE.encode_utf16().chain(Some(0)).collect();
    let base = unsafe { GetModuleHandleW(name.as_ptr()) } as u64;
    (base != 0).then_some(base)
}

/// Whether the code at `base + rva` starts with `head`.
unsafe fn head_is(base: u64, rva: u64, head: &[u8]) -> bool {
    let at = base + rva;
    unsafe { readable(at, head.len()) && std::slice::from_raw_parts(at as *const u8, head.len()) == head }
}

unsafe fn body_fns() -> Option<BodyFns> {
    let base = unsafe { title_base() }?;
    let all = unsafe {
        head_is(base, LOCK_ENTER_RVA, &LOCK_ENTER_HEAD)
            && head_is(base, LOCK_LEAVE_RVA, &LOCK_LEAVE_HEAD)
            && head_is(base, ITEM_BODY_RVA, &ITEM_BODY_HEAD)
            && head_is(base, BODIES_ADD_RVA, &BODIES_ADD_HEAD)
    };
    if !all {
        return None;
    }
    unsafe {
        Some(BodyFns {
            lock: std::mem::transmute::<u64, FnLock>(base + LOCK_ENTER_RVA),
            unlock: std::mem::transmute::<u64, FnLock>(base + LOCK_LEAVE_RVA),
            lock_object: base + OUTFIT_LOCK_RVA,
            item_body: std::mem::transmute::<u64, FnItemBody>(base + ITEM_BODY_RVA),
            add: std::mem::transmute::<u64, FnBodiesAdd>(base + BODIES_ADD_RVA),
        })
    }
}

/// The bodies of `keys` (item | variant << 32) not looked up before go on the game's list,
/// under the outfit pool's lock. How many were added.
unsafe fn allow_bodies(fns: BodyFns, keys: &[u64], seen: &mut std::collections::HashSet<u64>) -> usize {
    let fresh: Vec<u64> = keys.iter().copied().filter(|k| seen.insert(*k)).collect();
    if fresh.is_empty() {
        return 0;
    }
    let mut added = 0;
    unsafe {
        (fns.lock)(fns.lock_object);
        for key in fresh {
            let entry = (fns.item_body)(key as u32, (key >> 32) as u32, 0);
            if !(0x1_0000..=0x7FFF_FFFF_FFFF).contains(&entry) {
                continue;
            }
            let body = rd64(entry + 8);
            if body != 0 {
                (fns.add)(body);
                added += 1;
            }
        }
        (fns.unlock)(fns.lock_object);
    }
    added
}

/// A new outfit, its handle; `None` when the game has none free.
unsafe fn outfit_create(hook: &Hook) -> Option<u32> {
    let h = unsafe { cell(hook, id::OUTFIT_CREATE, &[]) } as u32;
    (h & 0xFFFF != 0xFFFF).then_some(h)
}

unsafe fn outfit_release(hook: &Hook, h: u32) {
    unsafe { call(hook, id::OUTFIT_RELEASE, &[u64::from(h)]) };
}

/// The outfit's request id, two cells (the second's low half only).
unsafe fn outfit_request_id(hook: &Hook, h: u32) -> [u64; 2] {
    let ret = unsafe { call(hook, id::OUTFIT_REQUEST_ID, &[u64::from(h)]) };
    if ret.is_null() {
        return [0; 2];
    }
    unsafe { [*ret, *ret.add(1) & 0xFFFF_FFFF] }
}

/// A copy of another player being dressed in that player's clothes, and how its last dressing went.
#[derive(Default)]
struct Dressed {
    ped: Entity,
    /// Since when this copy's ped exists (a body made a moment before takes no clothes).
    since: Option<Instant>,
    /// The list it was last dressed in (0: none).
    fold: u64,
    /// The failed tries and the passes for the list it is being dressed in, and when to try again.
    rounds: crate::outfit::Rounds,
    next: Option<Instant>,
    /// When its worn list is read back, and the keys it should have.
    check_at: Option<Instant>,
    wanted: Vec<u64>,
    /// The pieces the game would not take the last time (`crate::outfit::refused`).
    refused: Vec<u64>,
    /// Since when the base their pieces come with is waited for.
    base_since: Option<Instant>,
    /// Hidden until its clothes are on (`crate::peer_looks::shown`): since when; when they went on.
    bare: Option<Instant>,
    on_at: Option<Instant>,
}

/// Whether a player's double is made of the model they are (or says none).
fn in_own_body(uid: &str, peer: &crate::share::Peer, puppet: &Puppet) -> bool {
    let body = crate::peer_looks::body(uid, peer.model);
    body == 0 || puppet.model == body
}

/// A dressing under way: the outfit made for it, waiting for its items to be in.
struct DressJob {
    uid: String,
    ped: Entity,
    handle: u32,
    fold: u64,
    wanted: Vec<u64>,
    /// Put on without some pieces the game would not take: they are asked for again later.
    short: bool,
    since: Instant,
}

/// LinkoArts: reads this player's clothes once a second, and dresses the other players' copies
/// in theirs, one at a time (`outfit_sync=1`).
#[derive(Default)]
struct Dresser {
    read_at: Option<Instant>,
    read_fails: u32,
    mine: u64,
    /// The request function: looked for once; `Some(None)` when this build has not got it.
    request: Option<Option<FnOutfitRequest>>,
    /// The allowed-bodies functions, looked for once, and the items whose body was looked up.
    bodies: Option<Option<BodyFns>>,
    bodies_seen: std::collections::HashSet<u64>,
    copies: HashMap<String, Dressed>,
    /// The bases asked for (`base_ready`), and when each is asked for again.
    bases: HashMap<u64, Instant>,
    /// The clothes kept wait for the hero and the base look they go on.
    base_wait: crate::dressing::Wait,
    job: Option<DressJob>,
    /// The slot of each item asked about (`OUTFIT_SLOT`).
    slots: HashMap<u32, u32>,
    /// The bodies' shapes, alongside the clothes.
    shaper: Shaper,
    /// LinkoArts: a new look seen before it is kept (`crate::preview`, `preview_cam`).
    preview: preview_cam::PreviewCam,
    /// LinkoArts: whether the player is in the world yet (the welcome window waits for it).
    settled: settled::Settled,
}

/// LinkoArts: the preview of a new look: the player held still, and a camera at the front.
mod preview_cam;

/// LinkoArts: whether the player is in the world yet, past the loading screen.
mod settled;

/// LinkoArts: the key the local player is kept under among the dressed copies, when the
/// character saved on the server is put on them.
const SELF_COPY: &str = "\u{0}self";

/// A body made this long ago takes clothes; a dressing gives up after this long; a copy is read
/// back this long after it was dressed, and dressed again while items are missing, this many times.
const DRESS_SETTLE: Duration = Duration::from_millis(800);
const DRESS_TIMEOUT: Duration = Duration::from_secs(8);
const DRESS_CHECK: Duration = Duration::from_millis(1500);
const DRESS_PASSES: u8 = 3;
/// This player's own clothes are looked at again this long after they were on: Kerosene's watcher
/// looks once a second and puts its look back at most every 3 s (`crate::outfit::Rounds::later`).
const DRESS_LATER: Duration = Duration::from_secs(5);
const DRESS_TRIES: u8 = 3;
/// A copy waits this long for its player's base to be in memory, then is dressed without it.
const DRESS_BASE: Duration = Duration::from_secs(6);

/// Whether the model `key` is in memory, asked for (and so held) when it was not asked for yet or
/// has gone. The game knows a character's own pieces only while that character's model is in memory:
/// without it `OUTFIT_ADD` refuses each of them (23.12: 29 of 44, the copy stayed in Lucia's own).
/// Not let go of again, as every model of this mod: the bases are the few of the server's list.
unsafe fn base_ready(bases: &mut HashMap<u64, Instant>, hook: &Hook, key: u64, now: Instant) -> bool {
    let loaded = unsafe { cell(hook, id::HAS_MODEL_LOADED, &[key]) } & 0xFF != 0;
    let first = !bases.contains_key(&key);
    let ask = bases.entry(key).or_insert(now);
    if first || (!loaded && now >= *ask) {
        *ask = now + Duration::from_secs(1);
        unsafe { call(hook, id::REQUEST_MODEL, &[key, 0]) };
    }
    loaded
}

impl Dresser {
    #[allow(clippy::too_many_arguments)]
    unsafe fn tick(
        &mut self,
        hook: &Hook,
        shared: &Shared,
        me: Entity,
        puppets: &HashMap<String, Puppet>,
        peers: &[(String, crate::share::Peer)],
        now: Instant,
    ) {
        // Ours, about once a second.
        if me.valid() && self.read_at.is_none_or(|at| now >= at) {
            self.read_at = Some(now + Duration::from_secs(1));
            match unsafe { worn(hook, me) } {
                Some(list) => {
                    let keys: Vec<u64> = list.iter().map(|w| w.key).collect();
                    let fold = crate::outfit::fold(&keys);
                    if fold != self.mine {
                        self.mine = fold;
                        log_line(hook, &format!("outfit: we wear {} items", keys.len()));
                    }
                    crate::uniform::wearing(crate::lead::now(), &keys);
                    shared.set_local_outfit(keys);
                }
                None => {
                    self.read_fails += 1;
                    if self.read_fails == 1 || self.read_fails.is_multiple_of(120) {
                        log_line(hook, &format!("outfit: our clothes could not be read ({} times)", self.read_fails));
                    }
                }
            }
        }
        self.copies.retain(|uid, _| uid == SELF_COPY || peers.iter().any(|(u, _)| u == uid));
        // A new double the server told of is hidden until its clothes are on.
        for (uid, puppet) in peers.iter().filter_map(|(uid, _)| Some((uid, puppets.get(uid)?))) {
            if !puppet.entity.valid() || uid.starts_with("legs-test-") {
                continue;
            }
            let [a, b] = puppet.entity.cells();
            let entry = self.copies.entry(uid.clone()).or_default();
            if entry.ped != puppet.entity {
                *entry = Dressed { ped: puppet.entity, since: Some(now), ..Dressed::default() };
                if crate::peer_looks::known(uid) && !matches!(self.request, Some(None)) {
                    entry.bare = Some(now);
                    unsafe { call(hook, id::SET_ENTITY_VISIBLE, &[a, b, 0]) };
                }
            } else if let Some(at) = entry.bare
                && crate::peer_looks::shown(now.duration_since(at), entry.on_at.map(|on| now.duration_since(on)))
            {
                entry.bare = None;
                unsafe { call(hook, id::SET_ENTITY_VISIBLE, &[a, b, 1]) };
                let how = if entry.on_at.is_some() { "dressed" } else { "not dressed in time, as the game made it" };
                log_line(hook, &format!("outfit: {uid}'s copy shown after {:.1} s ({how})", now.duration_since(at).as_secs_f32()));
            }
        }
        // The dressing under way.
        if let Some(job) = self.job.take() {
            let entry = self.copies.entry(job.uid.clone()).or_default();
            if !unsafe { exists(hook, job.ped) } || entry.ped != job.ped {
                unsafe { outfit_release(hook, job.handle) };
                return;
            }
            let rid = unsafe { outfit_request_id(hook, job.handle) };
            let loaded = unsafe { cell(hook, id::OUTFIT_LOADED, &rid) } & 0xFF != 0;
            if loaded {
                let [a, b] = job.ped.cells();
                let put = unsafe { cell(hook, id::OUTFIT_APPLY, &[a, b, rid[0], rid[1], 0]) } & 0xFF != 0;
                unsafe { outfit_release(hook, job.handle) };
                // Short of some pieces: this player is left at that, a copy is tried again (`next`).
                entry.fold = if job.short && job.uid != SELF_COPY { 0 } else { job.fold };
                entry.wanted = job.wanted;
                entry.check_at = Some(now + DRESS_CHECK);
                if put {
                    entry.on_at = Some(now);
                } else {
                    log_line(hook, "outfit: the game would not put a player's clothes on");
                }
            } else if now.duration_since(job.since) > DRESS_TIMEOUT {
                unsafe { outfit_release(hook, job.handle) };
                entry.rounds.failed();
                entry.next = Some(now + crate::peer_looks::dress_again(entry.rounds.tries));
                log_line(hook, &format!("outfit: a player's {} items did not load in time", job.wanted.len()));
            } else {
                self.job = Some(job);
            }
            return;
        }
        // A dressed copy read back: items missing are put on again, a few times.
        for (uid, entry) in self.copies.iter_mut() {
            let Some(at) = entry.check_at else { continue };
            if now < at {
                continue;
            }
            entry.check_at = None;
            let Some(have) = (unsafe { worn(hook, entry.ped) }) else {
                // Not to be read this moment: looked at again, or its clothes would count as on.
                if entry.rounds.again(DRESS_PASSES) {
                    entry.check_at = Some(now + DRESS_CHECK);
                }
                continue;
            };
            let have: Vec<u64> = have.iter().map(|w| w.key).collect();
            let miss = crate::outfit::missing(&entry.wanted, &have);
            // Looked at later: a piece or two the player changed since is theirs to change.
            let changed = uid == SELF_COPY && entry.rounds.is_late() && !crate::outfit::undone(miss, entry.wanted.len());
            if miss > 0 && !changed && entry.rounds.again(DRESS_PASSES) {
                entry.fold = 0;
                log_line(hook, &format!("outfit: {miss} of {} items missing on {uid}'s copy: dressing it again", entry.wanted.len()));
            } else {
                log_line(hook, &format!("outfit: {uid}'s copy dressed ({} of {} items)", entry.wanted.len() - miss, entry.wanted.len()));
                if miss > 0 && !changed {
                    let gone: Vec<u64> = entry.wanted.iter().copied().filter(|k| !have.contains(k)).collect();
                    log_line(hook, &format!("outfit: left as it is; not on it: {}", crate::outfit::some(&gone)));
                }
                if uid == SELF_COPY {
                    if miss == 0 && entry.rounds.later() {
                        entry.check_at = Some(now + DRESS_LATER);
                        return;
                    }
                    shared.restored_outfit(entry.fold);
                    crate::uniform::own_back();
                    // The same clothes may be asked for again (the next shift's end).
                    entry.fold = 0;
                    entry.rounds = crate::outfit::Rounds::default();
                }
            }
            return;
        }
        // The next copy to dress.
        if matches!(self.request, Some(None)) {
            return;
        }
        // LinkoArts: the character saved on a LinkoArts server goes on this player first
        // (`crate::account`), then each copy gets its player's clothes.
        // After the hero's swap and the base look, which would take them off again (`crate::dressing`).
        let mine = shared
            .restore_outfit()
            .filter(|keys| me.valid() && !keys.is_empty())
            .filter(|_| self.base_wait.over(crate::dressing::base_going(), now))
            .map(|keys| (SELF_COPY.to_string(), me, keys));
        // In a car as on foot; the nearest first (one is dressed at a time).
        let at = if me.valid() { unsafe { coords(hook, me) } } else { [0.0; 3] };
        let slots = &mut self.slots;
        let mut slot_of = |item: u32| *slots.entry(item).or_insert_with(|| unsafe { cell(hook, id::OUTFIT_SLOT, &[u64::from(item)]) } as u32);
        let mut theirs: Vec<(f32, (String, Entity, Vec<u64>))> = peers
            .iter()
            .filter_map(|(uid, peer)| {
                let puppet = puppets.get(uid)?;
                // A copy still in another body is left as it is: it is being made anew.
                if !puppet.entity.valid() || !in_own_body(uid, peer, puppet) {
                    return None;
                }
                let keys = crate::peer_looks::clothes(uid, shared.peer_outfit(uid), &mut slot_of)?;
                (!keys.is_empty()).then(|| (distance(at, puppet.p), (uid.clone(), puppet.entity, keys)))
            })
            .collect();
        theirs.sort_by(|a, b| a.0.total_cmp(&b.0));
        let theirs = theirs.into_iter().map(|(_, one)| one);
        for (uid, ped, keys) in mine.into_iter().chain(theirs) {
            let uid = &uid;
            let fold = crate::outfit::fold(&keys);
            let entry = self.copies.entry(uid.clone()).or_default();
            if entry.ped != ped {
                *entry = Dressed { ped, since: Some(now), ..Dressed::default() };
            }
            // This player dressed in it already, or given up on: nothing left to put on.
            if uid == SELF_COPY && ((entry.fold == fold && entry.check_at.is_none()) || (entry.rounds.of(fold) && entry.rounds.tries >= DRESS_TRIES)) {
                shared.restored_outfit(fold);
                crate::uniform::own_back();
                entry.fold = 0;
                entry.rounds = crate::outfit::Rounds::default();
                continue;
            }
            if entry.fold == fold
                || entry.check_at.is_some()
                || entry.since.is_some_and(|at| now < at + DRESS_SETTLE)
                || entry.next.is_some_and(|at| now < at)
            {
                continue;
            }
            if !entry.rounds.of(fold) {
                entry.rounds = crate::outfit::Rounds::new(fold);
                entry.refused.clear();
                entry.base_since = None;
            }
            // Their pieces are known to the game only with their base in memory.
            let base = if uid == SELF_COPY { None } else { crate::peer_looks::base(uid) };
            let base_in = base.is_none_or(|key| unsafe { base_ready(&mut self.bases, hook, key, now) });
            if !base_in && now.duration_since(*entry.base_since.get_or_insert(now)) < DRESS_BASE {
                continue;
            }
            let request = *self.request.get_or_insert_with(|| {
                let found = unsafe { outfit_request_fn() };
                if found.is_none() {
                    log_line(hook, "outfit: this build's outfit request was not found: other players are drawn in default clothes");
                }
                found
            });
            let Some(request) = request else { return };
            let bodies = *self.bodies.get_or_insert_with(|| {
                let found = unsafe { body_fns() };
                if found.is_none() {
                    log_line(hook, "outfit: the lead characters' items stay off other players' copies (this build's body list was not found)");
                }
                found
            });
            if let Some(fns) = bodies {
                let added = unsafe { allow_bodies(fns, &keys, &mut self.bodies_seen) };
                if added > 0 {
                    log_line(hook, &format!("outfit: {added} bodies allowed for {uid}'s items"));
                }
            }
            let Some(h) = (unsafe { outfit_create(hook) }) else { return };
            let [a, b] = ped.cells();
            unsafe { call(hook, id::OUTFIT_BODY, &[a, b, u64::from(h)]) };
            let mut asked = Vec::new();
            for key in &keys {
                let slot = unsafe { cell(hook, id::OUTFIT_SLOT, &[*key & 0xFFFF_FFFF]) } as u32;
                if slot != 0 {
                    asked.push((*key, unsafe { cell(hook, id::OUTFIT_ADD, &[u64::from(h), *key]) } & 0xFF != 0));
                }
            }
            let on: Vec<u64> = unsafe { worn(hook, ped) }.unwrap_or_default().iter().map(|w| w.key).collect();
            let refused = crate::outfit::refused(&asked, &on);
            let short = !refused.is_empty();
            if short {
                // Their bodies were not to be read either: looked up again with the next try.
                refused.iter().for_each(|k| {
                    self.bodies_seen.remove(k);
                });
                entry.rounds.failed();
                entry.next = Some(now + crate::peer_looks::dress_again(entry.rounds.tries));
                let news = refused.len() != entry.refused.len();
                if news {
                    let of = match base {
                        Some(key) => format!("; their base {key:016X} is {}in memory", if base_in { "" } else { "not " }),
                        None => String::new(),
                    };
                    let who = if uid == SELF_COPY { "our own" } else { uid.as_str() };
                    log_line(hook, &format!("outfit: the game would not take {} of {} items for {who}{of}: {}", refused.len(), asked.len(), crate::outfit::some(&refused)));
                }
                entry.refused = refused;
                // Half a look is put on only when the rest does not come, and once.
                if !(entry.rounds.tries == DRESS_TRIES || (news && entry.rounds.tries > DRESS_TRIES)) {
                    unsafe { outfit_release(hook, h) };
                    return;
                }
            }
            let wanted: Vec<u64> = asked.iter().map(|(k, _)| *k).filter(|k| !short || !entry.refused.contains(k)).collect();
            let done = [0u64; 4];
            let failed = [0u64; 4];
            let loading = unsafe { request(h, OUTFIT_OWNER_SCRIPT, done.as_ptr(), failed.as_ptr()) };
            if !loading {
                unsafe { outfit_release(hook, h) };
                entry.rounds.failed();
                entry.next = Some(now + crate::peer_looks::dress_again(entry.rounds.tries));
                return;
            }
            self.job = Some(DressJob { uid: uid.clone(), ped, handle: h, fold, wanted, short, since: now });
            return;
        }
    }
}

fn distance(a: [f32; 3], b: [f32; 3]) -> f32 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
}

/// Where a point of the world is on the screen, `0..1` across and down; `None` when it is
/// off the screen or behind the camera.
unsafe fn screen_of(hook: &Hook, w: [f32; 3]) -> Option<(f32, f32)> {
    #[repr(C, align(16))]
    struct Lane([f32; 4]);
    let mut x = Lane([-1.0; 4]);
    let mut y = Lane([-1.0; 4]);
    let xy = (w[0].to_bits() as u64) | ((w[1].to_bits() as u64) << 32);
    let z = w[2].to_bits() as u64;
    let on = unsafe {
        cell(hook, id::GET_SCREEN_COORD_FROM_WORLD_COORD, &[xy, z, &mut x as *mut Lane as u64, &mut y as *mut Lane as u64])
    } & 0xFF
        != 0;
    let (sx, sy) = (x.0[0], y.0[0]);
    (on && (0.0..=1.0).contains(&sx) && (0.0..=1.0).contains(&sy)).then_some((sx, sy))
}

// ---- The world one player owns ---------------------------------------------
//
// The host's game owns the clock, the sky and the police, and sends them with
// its packets; every other client applies them here (`follow`).  The game then
// spawns its own traffic and its own patrols around each player from the same
// inputs, which is as close to one shared world as a guest script can get: the
// story, the missions and each client's saved progress stay its own.

/// How far the host's clock may drift before a client pulls its own back, in
/// game minutes.  Both sides run the clock themselves.
const CLOCK_SLACK: i32 = 5;
/// How often the wanted level and the weather may be corrected: they rebuild
/// game state, so not every frame.
const WORLD_EVERY: Duration = Duration::from_secs(1);

/// What the host's world last made this client do.
struct Applied {
    weather: u32,
    wanted: i32,
    next: Instant,
}

impl Applied {
    fn new() -> Applied {
        Applied { weather: 0, wanted: -1, next: Instant::now() }
    }
}

/// LinkoArts: this player's stars, read by the player's index (not the ped).
unsafe fn stars(hook: &Hook) -> i32 {
    let index = unsafe { cell(hook, id::GET_PLAYER_INDEX, &[]) } as u32;
    (unsafe { cell(hook, id::GET_PLAYER_WANTED_LEVEL, &[u64::from(index)]) } as u32 as i32).clamp(0, 6)
}

/// The world this game has, as the host sends it.
unsafe fn world_of(hook: &Hook, ped: Entity) -> World {
    let hour = unsafe { cell(hook, id::GET_CLOCK_HOURS, &[]) } as u32 as i32;
    let minute = unsafe { cell(hook, id::GET_CLOCK_MINUTES, &[]) } as u32 as i32;
    let weather = unsafe { cell(hook, id::GET_NEXT_WEATHER_TYPE_HASH_NAME, &[]) } as u32;
    let wanted = if ped.valid() { unsafe { stars(hook) } } else { 0 };
    World::at(hour, minute, weather, wanted)
}

/// Copies the host's world into this game, when this is a client.  The host
/// itself returns at once: its world is the one being copied.
unsafe fn follow(hook: &Hook, shared: &Shared, ped: Entity, applied: &mut Applied, host_wanted: bool, now: Instant) {
    if shared.status().role != "client" {
        return;
    }
    let Some(world) = shared.world() else { return };
    let here = [
        unsafe { cell(hook, id::GET_CLOCK_HOURS, &[]) } as u32 as i32,
        unsafe { cell(hook, id::GET_CLOCK_MINUTES, &[]) } as u32 as i32,
    ];
    if clock_apart(here, world.tm) > CLOCK_SLACK {
        unsafe {
            call(
                hook,
                id::SET_CLOCK_TIME,
                &[world.tm[0] as u64, world.tm[1] as u64, 0, 0],
            );
        }
    }
    if now < applied.next {
        return;
    }
    applied.next = now + WORLD_EVERY;
    if world.wt != 0 && world.wt != applied.weather {
        unsafe {
            call(
                hook,
                id::SET_WEATHER_TYPE,
                &[u64::from(world.wt), 1, 0, 1, 0, 0, 0],
            );
        }
        applied.weather = world.wt;
    }
    // LinkoArts: each player has their own stars now (`wanted_sync`); the host's are forced on
    // the clients only when `host_wanted` asks for the old way.
    if host_wanted && ped.valid() && world.wl != applied.wanted {
        let [a, b] = ped.cells();
        unsafe {
            call(hook, id::CLEAR_PLAYER_WANTED_LEVEL, &[a, b]);
            if world.wl > 0 {
                call(hook, id::VI_RAISE_PLAYER_WANTED_LEVEL, &[a, b, world.wl as u64]);
            }
        }
        applied.wanted = world.wl;
    }
}

/// Game minutes between two times of day, the short way round.
fn clock_apart(a: [i32; 2], b: [i32; 2]) -> i32 {
    let minutes = |t: [i32; 2]| (t[0].rem_euclid(24) * 60 + t[1].rem_euclid(60)) % 1440;
    let d = (minutes(a) - minutes(b)).rem_euclid(1440);
    d.min(1440 - d)
}

/// The shortest way round from one heading to another, in radians.
/// The overlay's palette.  ViceHook takes colours as `0xRRGGBBAA` -- red in
/// the top byte, alpha in the bottom -- so every box this mod draws is one of
/// these, and none of them is written the other way round.
mod ink {
    pub const GLASS: u32 = 0x080B12CC;
    /// Hairlines, and the row under the cursor.
    pub const LINE: u32 = 0xFFFFFF18;
    /// The house blue, for names, headings and the selected row's bar.
    pub const ACCENT: u32 = 0x4C9DFFFF;
    pub const TEXT: u32 = 0xE9EEF7FF;
    pub const DIM: u32 = 0x98A2B4FF;
    pub const MUTED: u32 = 0x5E6980FF;
    pub const OK: u32 = 0x54D68AFF;
    pub const WARN: u32 = 0xFFB65CFF;
    pub const BAD: u32 = 0xFF6E6EFF;
    /// LinkoArts RP's look (the server banner's): orange on black, the build's windows' own.
    #[allow(dead_code)]
    pub const RP_ACCENT: u32 = 0xFF7A00FF;
    #[allow(dead_code)]
    pub const RP_GLASS: u32 = 0x0B0B0CE0;
    #[allow(dead_code)]
    pub const RP_INK: u32 = 0x0B0B0CFF;

    /// The accent and the glass of what the mod draws: the banner's on an RP server.
    #[allow(dead_code)]
    pub fn accent() -> u32 {
        if crate::rp::is_rp() { RP_ACCENT } else { ACCENT }
    }
    #[allow(dead_code)]
    pub fn glass() -> u32 {
        if crate::rp::is_rp() { RP_GLASS } else { GLASS }
    }
}

/// What of the status line and the player list is drawn. The list goes with the line where that is on
/// by default; on an RP server, where the line is hidden till its key, the list has its own key alone.
fn hud_parts(rp: bool, line: bool, held: bool, covered: bool) -> (bool, bool) {
    (line && !covered, held && (line || rp) && !covered)
}

unsafe fn strip_of(hook: &Hook, status: &crate::share::Status, left: f32, top: f32, edge: u32, detail: &str, tint: u32) {
    unsafe {
        rect(hook, left, top, STATUS_WIDTH, STATUS_HEIGHT, ink::GLASS);
        rect(hook, left, top, 0.0032, STATUS_HEIGHT, edge);
        rect(hook, left, top + STATUS_HEIGHT - 0.0012, STATUS_WIDTH, 0.0012, ink::LINE);
        let y = top + (STATUS_HEIGHT - STATUS_SIZE) * 0.5;
        text(hook, "MULTI", left + 0.016, y, STATUS_SIZE, ink::ACCENT, 0);
        text(hook, detail, left + 0.080, y, STATUS_SIZE, tint, 0);
        if status.connected && !status.node.is_empty() {
            text(
                hook,
                &short_node(&status.node),
                left + STATUS_WIDTH - 0.014,
                y,
                STATUS_SIZE - 0.002,
                ink::MUTED,
                2,
            );
        }
    }
}

unsafe fn hud(hook: &Hook, shared: &Shared) {
    let status = shared.status();
    // One notification per status change, not one per frame.
    if !status.note.is_empty() {
        if let Ok(mut last) = LAST_NOTE.lock() {
            if *last != status.note {
                *last = status.note.clone();
                if let Some(notify) = hook.notify {
                    if let Ok(text) = CString::new(status.note.replace('\0', "")) {
                        unsafe { notify(text.as_ptr() as *const u8) };
                    }
                }
            }
        }
    }
    // LinkoArts: the strip is not drawn over larp's windows or the game's map (`crate::cover`).
    let (strip, list) = hud_parts(crate::rp::is_rp(), hud_switch().load(Ordering::Relaxed), list_held(), crate::cover::covered());
    if !strip && !list {
        return;
    }
    let peers = shared.peers();
    // LinkoArts: the places the node said its lobby has; the settings' number only when it said none.
    let max = match status.max_players {
        0 => CONFIG.get().map(|c| c.max_players).unwrap_or(0),
        n => n,
    };
    let players = peers.len() + 1;

    // The status is one pill at the top centre: a bar of the state's colour,
    // the mod's name, then what the lobby is -- and, on the right and dimmed,
    // the node it is on.  The pill is the same size every frame, so a digit
    // changing never moves it and the line inside it never jumps.
    let (edge, detail, tint) = status_parts(&status, players, max);
    let left = (1.0 - STATUS_WIDTH) * 0.5;
    let top = 0.010;
    if strip {
        unsafe { strip_of(hook, &status, left, top, edge, &detail, tint) };
    }

    if !list {
        return;
    }

    // Held down: who is in the lobby, right under the pill, and gone the moment
    // the key is let go.  The same width as the pill, so the two read as one
    // block and neither moves under the other.
    // LinkoArts: each player's stars beside their name.
    let mine = shared.local().map(|l| l.gun.wl).unwrap_or(0);
    let mut names: Vec<(&str, bool, u8)> = Vec::with_capacity(players);
    names.push(("you", true, mine));
    names.extend(peers.iter().map(|(_, peer)| (peer.name.as_str(), false, peer.gun.wl)));
    let top = if strip { top + STATUS_HEIGHT + 0.006 } else { top };
    let height = LIST_HEAD + names.len() as f32 * LIST_LINE + 0.006;
    unsafe {
        rect(hook, left, top, LIST_WIDTH, height, ink::GLASS);
        rect(hook, left, top, LIST_WIDTH, 0.0014, ink::ACCENT);
        text(
            hook,
            if status.connected { "IN LOBBY" } else { "NO LOBBY" },
            left + 0.016,
            top + 0.005,
            LIST_SIZE,
            ink::MUTED,
            0,
        );
        if status.connected {
            let count = if max == 0 {
                players.to_string()
            } else {
                format!("{players}/{max}")
            };
            text(
                hook,
                &count,
                left + LIST_WIDTH - 0.014,
                top + 0.005,
                LIST_SIZE,
                ink::MUTED,
                2,
            );
        }
        for (i, (name, you, wl)) in names.iter().enumerate() {
            let y = top + LIST_HEAD + i as f32 * LIST_LINE;
            rect(
                hook,
                left + 0.016,
                y + 0.006,
                0.006,
                0.006,
                if *you { ink::ACCENT } else { ink::OK },
            );
            text(
                hook,
                name,
                left + 0.030,
                y + 0.001,
                LIST_SIZE,
                if *you { ink::TEXT } else { ink::DIM },
                0,
            );
            let stars = crate::sync::stars(*wl);
            if !stars.is_empty() {
                text(hook, &stars, left + LIST_WIDTH - 0.090, y + 0.001, LIST_SIZE, ink::WARN, 2);
            }
            if *you && !status.role.is_empty() {
                text(
                    hook,
                    &status.role,
                    left + LIST_WIDTH - 0.014,
                    y + 0.001,
                    LIST_SIZE - 0.002,
                    ink::MUTED,
                    2,
                );
            }
        }
    }
}

/// The status pill's font size, the fixed box around it, and the player list
/// under it.
const STATUS_SIZE: f32 = 0.0165;
const STATUS_HEIGHT: f32 = 0.038;
const STATUS_WIDTH: f32 = 0.52;
const LIST_SIZE: f32 = 0.016;
const LIST_LINE: f32 = 0.024;
const LIST_HEAD: f32 = 0.026;
const LIST_WIDTH: f32 = 0.52;

/// `text`, cut to what fits on a menu line.
fn clip(text: &str, chars: usize) -> String {
    if text.chars().count() <= chars {
        return text.to_string();
    }
    let head: String = text.chars().take(chars.saturating_sub(2)).collect();
    format!("{head}..")
}

/// What the status pill says, and in which colour: the bar's colour, the line
/// itself, and its tint.
fn status_parts(status: &Status, players: usize, max: u32) -> (u32, String, u32) {
    if !status.enabled {
        return (ink::MUTED, "off    F10 > Linkomods > Party".into(), ink::DIM);
    }
    if !status.connected {
        return if status.error.is_empty() {
            (ink::WARN, "connecting...".into(), ink::WARN)
        } else {
            (ink::BAD, clip(&status.error, 40), ink::BAD)
        };
    }
    let mut parts: Vec<String> = Vec::new();
    if !status.code.is_empty() {
        parts.push(status.code.clone());
    } else if !status.room.is_empty() {
        parts.push(short_id(&status.room));
    }
    parts.push(if max == 0 {
        players.to_string()
    } else {
        format!("{players}/{max}")
    });
    if !status.role.is_empty() {
        parts.push(status.role.clone());
    }
    let edge = if status.role == "host" { ink::ACCENT } else { ink::OK };
    (edge, parts.join("   /   "), ink::TEXT)
}

/// A public lobby's id without its prefix, cut to what fits.
fn short_id(room: &str) -> String {
    room.strip_prefix("public::").unwrap_or(room).chars().take(8).collect()
}

/// A node id cut down to what fits on the line.
fn short_node(node: &str) -> String {
    const KEEP: usize = 18;
    if node.chars().count() <= KEEP {
        return node.to_string();
    }
    let head: String = node.chars().take(KEEP - 2).collect();
    format!("{head}..")
}

/// A filled box; skipped when it would be invisible.  `rgba` is ViceHook's
/// `0xRRGGBBAA`, and a zero alpha is what the overlay itself skips.
unsafe fn rect(hook: &Hook, x: f32, y: f32, w: f32, h: f32, rgba: u32) {
    if rgba & 0xFF == 0 || w <= 0.0 || h <= 0.0 {
        return;
    }
    if let Some(rect) = hook.draw_rect {
        unsafe { rect(x, y, w, h, rgba) };
    }
}

/// A line of text, in `rgba`, aligned by the overlay's own `align` (`0` left,
/// `1` centre, `2` right) so a right-aligned value lands where it is put
/// rather than where an estimate of its width says.
unsafe fn text(hook: &Hook, line: &str, x: f32, y: f32, size: f32, rgba: u32, align: i32) {
    if rgba & 0xFF == 0 || line.is_empty() || size <= 0.0 {
        return;
    }
    if let Ok(text) = CString::new(line.replace('\0', "")) {
        unsafe { (hook.draw_text)(text.as_ptr() as *const u8, x, y, size, rgba, align) };
    }
}

// ---- Settings --------------------------------------------------------------

/// `Multi/settings.ini` (edited by LinkoArts Launcher, F10's orders and by
/// hand) and `Multi/status.ini` (written here for F10 and the launcher), beside
/// the `.asi`.  `command.ini` and `lobbies.ini` are in the same folder.
fn config_files(module: Module) -> Option<(PathBuf, PathBuf)> {
    let folder = module_dir(module)?.join("Multi");
    Some((folder.join("settings.ini"), folder.join("status.ini")))
}

fn load_config(module: Module) -> Config {
    let Some((file, _)) = config_files(module) else { return Config::default() };
    if let Ok(text) = std::fs::read_to_string(&file) {
        return Config::parse(&text);
    }
    if let Some(folder) = file.parent() {
        let _ = std::fs::create_dir_all(folder);
        let _ = std::fs::write(&file, Config::default_text());
    }
    Config::default()
}

fn module_dir(module: Module) -> Option<PathBuf> {
    let mut buf = [0u16; 1024];
    let len = unsafe { GetModuleFileNameW(module, buf.as_mut_ptr(), buf.len() as u32) };
    if len == 0 || len as usize >= buf.len() {
        return None;
    }
    let path = String::from_utf16_lossy(&buf[..len as usize]);
    PathBuf::from(path).parent().map(|p| p.to_path_buf())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_player_list_has_its_key_on_rp_without_the_status_line() {
        // (RP, the line shown, the list's key held, something over the game) -> (line, list)
        assert_eq!(hud_parts(true, false, true, false), (false, true));
        assert_eq!(hud_parts(true, false, false, false), (false, false));
        assert_eq!(hud_parts(true, true, true, false), (true, true));
        assert_eq!(hud_parts(true, true, true, true), (false, false));
        // Elsewhere as before: hidden together.
        assert_eq!(hud_parts(false, false, true, false), (false, false));
        assert_eq!(hud_parts(false, true, true, false), (true, true));
    }

    #[test]
    fn memory_is_judged_readable_without_walking_the_region() {
        // What the working set says (the values a test process got on Windows 11).
        assert_eq!(page_readable(0x500_0041), Some(true), "in it, read-write");
        assert_eq!(page_readable(0xD40_0000), None, "a guard page is not in it: asked of VirtualQuery");
        assert_eq!(page_readable(0x11), Some(false), "no access");
        assert_eq!(page_readable(0x21), Some(true), "read-only");
        unsafe {
            let data = vec![7u8; 3 * 4096];
            assert!(readable(data.as_ptr() as u64, data.len()));
            assert!(!readable(0x10, 8) && !readable(u64::MAX - 4, 8));
            assert!(readable(data.as_ptr() as u64, 0), "nothing to read");
            // Reserved only; committed but never touched (not in the working set); no access; a guard.
            let reserved = VirtualAlloc(std::ptr::null_mut(), 0x10000, 0x2000, 0x04) as u64;
            assert!(reserved != 0 && !readable(reserved, 8));
            let fresh = VirtualAlloc(std::ptr::null_mut(), 0x40_0000, 0x3000, 0x04) as u64;
            assert!(readable(fresh, 0x40_0000), "committed, never touched: still readable");
            for k in 0..0x400u64 {
                ((fresh + k * 0x1000) as *mut u8).write(1);
            }
            assert!(readable(fresh + 0x123, 0x3F_0000), "touched, across more than one ask");
            let mut old = 0;
            VirtualProtect((fresh + 0x10_0000) as *mut c_void, 0x1000, 0x01, &mut old);
            VirtualProtect((fresh + 0x20_0000) as *mut c_void, 0x1000, 0x104, &mut old);
            assert!(!readable(fresh + 0x10_0000, 4) && !readable(fresh + 0xF_FFF0, 0x20), "no access");
            assert!(!readable(fresh + 0x20_0000, 4) && !readable(fresh + 0x1F_0000, 0x20_000), "a guard page");
            assert!(readable(fresh + 0x10_1000, 0xF_F000), "between them");
            assert_eq!(rd32(fresh + 0x10_0000), 0);
            assert_eq!(rd32(fresh + 0x30_0000), 1);
            // The wallet's write check: a page's protection from the working set.
            assert_eq!(working_set_protect(fresh + 0x30_0000, 8), Some(vec![0x04]), "read-write, in it");
            VirtualProtect((fresh + 0x31_0000) as *mut c_void, 0x1000, 0x02, &mut old);
            assert_eq!(working_set_protect(fresh + 0x31_0000, 8), Some(vec![0x02]), "read-only");
            assert_eq!(working_set_protect(fresh + 0x20_0000, 8), None, "a guard page is not in it");
            assert_eq!(working_set_protect(fresh, 0x100_0000), None, "a long range: VirtualQuery's");
        }
    }

    #[test]
    fn the_hosts_street_is_the_circle_around_what_it_sent() {
        // Nothing sent: no street, and nothing of the client's is taken.
        assert_eq!(host_street(&[]), None);
        assert_eq!(host_street(&[[f32::NAN, 0.0, 0.0]]), None);
        // One thing: a circle of the least radius around it.
        let (centre, radius) = host_street(&[[100.0, 200.0, 5.0]]).unwrap();
        assert_eq!((centre, radius), ([100.0, 200.0], STREET_LEAST));
        // A street's worth: centred on them, reaching past the outermost.
        let spots = [[0.0, 0.0, 0.0], [100.0, 0.0, 3.0], [50.0, 60.0, 9.0], [50.0, -60.0, 1.0]];
        let street = host_street(&spots).unwrap();
        assert_eq!(street.0, [50.0, 0.0]);
        assert!((street.1 - (60.0 + STREET_MARGIN)).abs() < 1e-3, "{street:?}");
        for spot in spots {
            assert!(on_street(street, spot));
        }
        // Height is no part of it; a block away is off it, and so is a
        // client's own street on the far side of the map.
        assert!(on_street(street, [50.0, 0.0, 400.0]));
        assert!(!on_street(street, [50.0, 80.0, 0.0]));
        assert!(!on_street(street, [2000.0, -3000.0, 0.0]));
    }

    #[test]
    fn the_load_is_said_every_ten_seconds_and_starts_over() {
        let start = Instant::now();
        let mut load = Load::new(start);
        let mut said = Vec::new();
        // Thirty passes a second for twenty seconds: 2 ms each, one of 40 ms.
        for i in 1..=600u32 {
            let spent = Duration::from_millis(if i == 100 { 40 } else { 2 });
            if let Some(line) = load.add(spent, start + Duration::from_millis(u64::from(i) * 1000 / 30)) {
                said.push(line);
            }
        }
        assert_eq!(said.len(), 2, "{said:?}");
        assert_eq!(said[0], "load: 30 passes a second, 2.13 ms each, the longest 40.0 ms");
        assert_eq!(said[1], "load: 30 passes a second, 2.00 ms each, the longest 2.0 ms");
    }

    #[test]
    fn a_vector_packs_into_two_cells_and_back() {
        for p in [[0.0, 0.0, 0.0], [1.5, -2.25, 3.75], [-90.5, 12.0, 0.125]] {
            assert_eq!(unpack(pack(p)), p);
        }
    }

    #[test]
    fn a_weapon_group_is_the_games_own_hash() {
        // The game's hash for WEAPON_PISTOL, as GTA V's own tables give it.
        assert_eq!(joaat("WEAPON_PISTOL"), 0x1B06_D571);
        assert_eq!(joaat("weapon_pistol"), 0x1B06_D571); // names are hashed lower-case
        assert_ne!(joaat("GROUP_PISTOL"), joaat("GROUP_RIFLE"));
    }

    #[test]
    fn an_orders_status_is_asked_for_under_the_names_it_is_filed_by() {
        for (name, script, plain) in [
            ("GO_STRAIGHT_TO_COORD", id::SCRIPT_TASK_WALK_NAME, id::TASK_WALK_NAME),
            ("GO_TO_COORD_ANY_MEANS", id::SCRIPT_TASK_ANY_MEANS_NAME, id::TASK_ANY_MEANS_NAME),
            ("WANDER_STANDARD", id::SCRIPT_TASK_WANDER_NAME, id::TASK_WANDER_NAME),
            ("FOLLOW_TO_OFFSET_OF_ENTITY", id::SCRIPT_TASK_FOLLOW_NAME, id::TASK_FOLLOW_NAME),
        ] {
            assert_eq!(u64::from(joaat(&format!("SCRIPT_TASK_{name}"))), script, "{name}");
            assert_eq!(u64::from(joaat(&format!("TASK_{name}"))), plain, "{name}");
        }
        // Each order the probe gives reads its status under its own names.
        for trial in legs::ALL_TRIALS {
            let (script, plain) = trial_names(trial);
            assert_ne!(script, plain);
        }
        assert_eq!(trial_names(legs::Trial::FollowPlayer), (id::SCRIPT_TASK_FOLLOW_NAME, id::TASK_FOLLOW_NAME));
        assert_eq!(trial_names(legs::Trial::Street), (id::SCRIPT_TASK_WALK_NAME, id::TASK_WALK_NAME));
        assert_eq!(status_names(9), (id::SCRIPT_TASK_FOLLOW_NAME, id::TASK_FOLLOW_NAME));
        assert_eq!(status_names(1), (id::SCRIPT_TASK_WALK_NAME, id::TASK_WALK_NAME));
    }

    #[test]
    fn one_round_hurts_by_the_kind_of_gun() {
        assert_eq!(damage_in_group(joaat("GROUP_PISTOL")), 18);
        assert_eq!(damage_in_group(joaat("GROUP_SNIPER")), 80);
        assert_eq!(damage_in_group(joaat("GROUP_MELEE")), 0); // nothing to fire
        assert_eq!(damage_in_group(0xDEAD_BEEF), DEFAULT_DAMAGE);
        // A shotgun's one event stands for the whole blast.
        assert!(damage_in_group(joaat("GROUP_SHOTGUN")) > damage_in_group(joaat("GROUP_SMG")));
    }

    #[test]
    fn the_clock_is_compared_the_short_way_round() {
        assert_eq!(clock_apart([12, 0], [12, 0]), 0);
        assert_eq!(clock_apart([12, 4], [12, 0]), 4);
        assert_eq!(clock_apart([23, 58], [0, 2]), 4); // across midnight
        assert_eq!(clock_apart([0, 2], [23, 58]), 4);
        assert_eq!(clock_apart([3, 0], [15, 0]), 720);
    }

    #[test]
    fn headings_turn_the_short_way() {
        let pi = std::f32::consts::PI;
        assert!((shortest_angle(pi / 2.0) - pi / 2.0).abs() < 1e-5);
        assert!((shortest_angle(-pi / 2.0) + pi / 2.0).abs() < 1e-5);
        assert!((shortest_angle(3.0 * pi / 2.0) + pi / 2.0).abs() < 1e-5);
    }

    #[test]
    fn a_vector_takes_two_cells() {
        let v = Vec3::at([1.0, 2.0, 3.0]);
        assert_eq!((v.x, v.y, v.z, v.w), (1.0, 2.0, 3.0, 0.0));
    }

    #[test]
    fn the_configured_model_is_tried_first() {
        let rising = model_candidates("player_story000_00");
        assert_eq!(rising.first().copied(), Some(model::key("player_story000_00")));
        assert!(rising.len() > 2); // the protagonist first, then ambient peds
        let ambient = model_candidates("a_m_y_beach_01");
        assert_eq!(ambient.first().copied(), Some(model::key("a_m_y_beach_01")));
        assert!(ambient.contains(&model::key("player_story000_00")));
        assert!(!model_candidates("").is_empty());
        // The log names the model it is on, so a test in game can tell which
        // one the game actually streamed.
        assert_eq!(
            model_names("a_m_y_beach_01").first().map(String::as_str),
            Some("a_m_y_beach_01")
        );
    }

    #[test]
    fn a_late_model_is_not_reported_ready() {
        let models = Models::new(
            model_candidates("player_story000_00"),
            model_names("player_story000_00"),
            Instant::now(),
        );
        assert!(!models.ready());
        assert_eq!(models.key(), model::key("player_story000_00"));
    }
}
