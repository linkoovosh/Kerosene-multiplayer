//! LinkoArts: Kerosene Multi as a Kerosene addon (addon API 1.1, Kerosene 0.10.0 and later).
//!
//! Kerosene finds an addon among the `.asi` files of its own folder by two exports,
//! `kerosene_addon_info` and `kerosene_addon_init` (see Kerosene's `include/kerosene_addon.h`
//! and `docs/ADDONS.md`); `Multi.asi` sits there, so it has them. All it asks for is
//! `KEROSENE_EVENT_ENTITY_SPAWNED`: every ped and vehicle Kerosene creates for this player is
//! remembered here, and the fiber sends what is left of them to the other players
//! (`game::own_spawns`), so a car or a crowd spawned from Kerosene's menu is in everybody's
//! world, not only in the one of the player who made it.
//!
//! Without Kerosene, or with one before 0.10, nothing calls these: the mod works as before.

use std::ffi::c_void;
use std::sync::Mutex;

const ABI_MAJOR: u32 = 1;
const ABI_MINOR: u32 = 1;
const KEROSENE_OK: i32 = 0;
const KEROSENE_ERROR: i32 = 1;
const EVENT_ENTITY_SPAWNED: u32 = 3;
/// The most spawns remembered: what no longer exists is dropped first (`keep`).
const MAX_KEPT: usize = 256;

/// `KeroseneAddonInfoV1`.
#[repr(C)]
pub struct InfoV1 {
    size: u32,
    abi_major: u32,
    abi_minor: u32,
    flags: u32,
    id: [u8; 65],
    name: [u8; 97],
    version: [u8; 33],
}

type EventFn = unsafe extern "C" fn(user: *mut c_void, event: *const EventV1);
type AnyFn = *const c_void;

/// `KeroseneApiV1`, up to the two fields this addon calls (`log`, `subscribe`); a newer
/// Kerosene's table only grows after them, and `size` says how far this one goes.
#[repr(C)]
pub struct ApiV1 {
    size: u32,
    abi_major: u32,
    abi_minor: u32,
    init_reason: u32,
    kerosene_major: u32,
    kerosene_minor: u32,
    kerosene_patch: u32,
    game_build: u32,
    kerosene_version: *const u8,
    context: *mut c_void,
    // register_tick .. notify: 20 functions this addon does not call.
    unused: [AnyFn; 20],
    log: Option<unsafe extern "C" fn(ctx: *mut c_void, level: i32, utf8: *const u8)>,
    subscribe: Option<
        unsafe extern "C" fn(ctx: *mut c_void, event: u32, f: EventFn, user: *mut c_void) -> i32,
    >,
}

/// `KeroEventV1`.
#[repr(C)]
pub struct EventV1 {
    size: u32,
    kind: u32,
    time: f64,
    data: *const c_void,
    data_size: u32,
}

/// `KeroEntitySpawnedV1`.
#[repr(C)]
struct SpawnedV1 {
    kind: u32,
    model: u64,
    entity: [u64; 2],
}

/// One entity Kerosene made here: its 16-byte reference and its model key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Spawned {
    pub entity: [u64; 2],
    pub model: u64,
    pub vehicle: bool,
}

static SPAWNED: Mutex<Vec<Spawned>> = Mutex::new(Vec::new());

/// Whether Kerosene took the subscription (for the log line the fiber writes).
static SUBSCRIBED: Mutex<Option<bool>> = Mutex::new(None);

/// What Kerosene made here, oldest first.
pub fn spawned() -> Vec<Spawned> {
    SPAWNED.lock().map(|list| list.clone()).unwrap_or_default()
}

/// Keeps only the spawns `alive` says still exist.
pub fn keep(alive: impl Fn(&Spawned) -> bool) {
    if let Ok(mut list) = SPAWNED.lock() {
        list.retain(|s| alive(s));
    }
}

/// `Some(true)` once Kerosene took the subscription, `Some(false)` if it refused it, `None`
/// while Kerosene has not loaded this addon.
pub fn subscribed() -> Option<bool> {
    SUBSCRIBED.lock().ok().and_then(|s| *s)
}

fn remember(s: Spawned) {
    if let Ok(mut list) = SPAWNED.lock() {
        if list.contains(&s) {
            return;
        }
        if list.len() >= MAX_KEPT {
            list.remove(0);
        }
        list.push(s);
    }
}

fn put(out: &mut [u8], text: &str) {
    let n = text.len().min(out.len() - 1);
    out[..n].copy_from_slice(&text.as_bytes()[..n]);
    out[n] = 0;
}

/// # Safety
/// Kerosene passes a `KeroseneAddonInfoV1` it owns.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn kerosene_addon_info(out: *mut InfoV1) -> i32 {
    let Some(info) = (unsafe { out.as_mut() }) else {
        return KEROSENE_ERROR;
    };
    info.size = size_of::<InfoV1>() as u32;
    info.abi_major = ABI_MAJOR;
    info.abi_minor = ABI_MINOR;
    info.flags = 0;
    put(&mut info.id, "linkoarts.kerosene-multi");
    put(&mut info.name, "Kerosene Multi (LinkoArts)");
    put(&mut info.version, crate::VERSION);
    KEROSENE_OK
}

unsafe extern "C" fn on_event(_user: *mut c_void, event: *const EventV1) {
    let Some(event) = (unsafe { event.as_ref() }) else {
        return;
    };
    if event.kind != EVENT_ENTITY_SPAWNED
        || event.data.is_null()
        || (event.data_size as usize) < size_of::<SpawnedV1>()
    {
        return;
    }
    let d = unsafe { &*(event.data as *const SpawnedV1) };
    if d.entity == [0, 0] {
        return;
    }
    remember(Spawned {
        entity: d.entity,
        model: d.model,
        vehicle: d.kind == 1,
    });
}

/// # Safety
/// Kerosene passes its API table, valid until the addon is shut down.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn kerosene_addon_init(api: *const ApiV1) -> i32 {
    let Some(api) = (unsafe { api.as_ref() }) else {
        return KEROSENE_ERROR;
    };
    let need = std::mem::offset_of!(ApiV1, subscribe) + size_of::<AnyFn>();
    let took = match api.subscribe {
        Some(subscribe) if api.size as usize >= need => {
            (unsafe {
                subscribe(
                    api.context,
                    EVENT_ENTITY_SPAWNED,
                    on_event,
                    std::ptr::null_mut(),
                )
            }) > 0
        }
        _ => false,
    };
    if let Ok(mut s) = SUBSCRIBED.lock() {
        *s = Some(took);
    }
    if let Some(log) = api.log {
        let line: &[u8] = if took {
            b"what Kerosene spawns here is sent to the other players of the lobby\0"
        } else {
            b"this Kerosene has no spawn events (addon API 1.1): spawns stay local\0"
        };
        unsafe { log(api.context, 0, line.as_ptr()) };
    }
    KEROSENE_OK
}

/// # Safety
/// Called by Kerosene when it lets the addon go.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn kerosene_addon_shutdown() {
    if let Ok(mut s) = SUBSCRIBED.lock() {
        *s = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tables_match_keroseness_layout() {
        // KeroseneAddonInfoV1: 4 u32, then 65 + 97 + 33 chars, padded to 4.
        assert_eq!(size_of::<InfoV1>(), 16 + 65 + 97 + 33 + 1);
        // KeroseneApiV1: 8 u32, two pointers, then log is the 21st function and subscribe the 22nd.
        assert_eq!(std::mem::offset_of!(ApiV1, log), 48 + 20 * 8);
        assert_eq!(std::mem::offset_of!(ApiV1, subscribe), 48 + 21 * 8);
        // KeroEntitySpawnedV1: u32, padding, u64, two u64.
        assert_eq!(size_of::<SpawnedV1>(), 32);
        assert_eq!(size_of::<EventV1>(), 32);
    }

    #[test]
    fn a_spawn_is_remembered_once_and_forgotten_when_gone() {
        let a = Spawned {
            entity: [1, 2],
            model: 9,
            vehicle: true,
        };
        remember(a);
        remember(a);
        assert_eq!(spawned().iter().filter(|s| **s == a).count(), 1);
        keep(|s| *s != a);
        assert!(!spawned().contains(&a));
    }
}
