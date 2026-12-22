//! Kerosene's addon interface (Kerosene 0.10 and later, addon API 1.1).
//!
//! LinkoArts: in this version the addon has **no pages and no rows**.  The
//! author's 1.1.1 put the mod's whole menu under Kerosene's Addons; here the
//! mod is driven by LinkoArts' own interface instead -- the build's F10 menu
//! (Linkomods > Party) through `Multi/command.ini` and `Multi/lobbies.ini`
//! (see [`crate::control`]), and LinkoArts Launcher's Mods page through
//! `Multi/settings.ini`.  The mod takes no key for a menu; only the status
//! line's `hud_key` and the player list's `players_key` are its own.
//!
//! What is left of the addon is the subscription to
//! `KEROSENE_EVENT_ENTITY_SPAWNED` (addon API 1.1): every ped and vehicle
//! Kerosene creates for this player is remembered here, and the fiber sends
//! what is left of them to the other players (`game`'s `Spawns`), so a car or a
//! crowd spawned from Kerosene's menu is in everybody's world, not only in the
//! one of the player who made it.  The callbacks run on Kerosene's UI fiber:
//! they answer at once and never wait.
//!
//! Only the layout below is Kerosene's; the header is
//! `Kerosene/include/kerosene_addon.h` and the field order is that struct's,
//! so it is spelled out in full (a missing field would shift every call after
//! it), the menu calls included although nothing here makes a page any more.

#![allow(dead_code)]

use core::ffi::{c_char, c_void};
use core::mem::{offset_of, size_of};
use core::sync::atomic::{AtomicPtr, Ordering};
use std::sync::Mutex;

/// A page and a row, as Kerosene numbers them.
type Menu = u32;
type Item = u32;

const OK: i32 = 0;
const ERROR: i32 = 1;
const BAD_ARG: i32 = 2;
const UNSUPPORTED_ABI: i32 = 5;

/// `KeroseneAddonInfoV1`: who this addon is.
#[repr(C)]
pub(crate) struct InfoV1 {
    size: u32,
    abi_major: u32,
    abi_minor: u32,
    flags: u32,
    id: [u8; 65],
    name: [u8; 97],
    version: [u8; 33],
}

type TickFn = unsafe extern "C" fn(*mut c_void, f64);
type ActionFn = unsafe extern "C" fn(*mut c_void);
type ToggleFn = unsafe extern "C" fn(*mut c_void, i32);
type TextFn = unsafe extern "C" fn(*mut c_void, *mut c_char, u32);
type StringFn = unsafe extern "C" fn(*mut c_void, *const c_char);
/// `KeroEventFn`: `(user, event)`.
type EventFn = unsafe extern "C" fn(*mut c_void, *const EventV1);

/// `KeroseneApiV1`: Kerosene's table of calls, in header order up to the last
/// one this addon uses.  `size` says how much of it the running Kerosene has.
#[repr(C)]
pub(crate) struct ApiV1 {
    size: u32,
    abi_major: u32,
    abi_minor: u32,
    init_reason: u32,
    kerosene_major: u32,
    kerosene_minor: u32,
    kerosene_patch: u32,
    game_build: u32,
    kerosene_version: *const c_char,
    context: *mut c_void,

    register_tick: unsafe extern "C" fn(*mut c_void, TickFn, *mut c_void) -> i32,
    unregister_addon: unsafe extern "C" fn(*mut c_void) -> i32,
    post_job: unsafe extern "C" fn(*mut c_void, *const c_char, ActionFn, *mut c_void) -> i32,

    menu_create: unsafe extern "C" fn(*mut c_void, *const c_char) -> Menu,
    menu_set_visible: unsafe extern "C" fn(*mut c_void, Menu, i32) -> i32,
    add_action: unsafe extern "C" fn(
        *mut c_void,
        Menu,
        *const c_char,
        *const c_char,
        ActionFn,
        *mut c_void,
    ) -> Item,
    add_toggle: unsafe extern "C" fn(
        *mut c_void,
        Menu,
        *const c_char,
        *const c_char,
        i32,
        ToggleFn,
        *mut c_void,
    ) -> Item,
    add_int: unsafe extern "C" fn(
        *mut c_void,
        Menu,
        *const c_char,
        *const c_char,
        i32,
        i32,
        i32,
        i32,
        *const c_char,
        ToggleFn,
        *mut c_void,
    ) -> Item,
    add_float: unsafe extern "C" fn(
        *mut c_void,
        Menu,
        *const c_char,
        *const c_char,
        f32,
        f32,
        f32,
        f32,
        *const c_char,
        unsafe extern "C" fn(*mut c_void, f32),
        *mut c_void,
    ) -> Item,
    add_list: unsafe extern "C" fn(
        *mut c_void,
        Menu,
        *const c_char,
        *const c_char,
        *const *const c_char,
        u32,
        i32,
        ToggleFn,
        *mut c_void,
    ) -> Item,
    add_link: unsafe extern "C" fn(*mut c_void, Menu, *const c_char, *const c_char, Menu) -> Item,
    add_info: unsafe extern "C" fn(
        *mut c_void,
        Menu,
        *const c_char,
        *const c_char,
        TextFn,
        *mut c_void,
    ) -> Item,

    item_set_label: unsafe extern "C" fn(*mut c_void, Item, *const c_char) -> i32,
    item_set_badge: unsafe extern "C" fn(*mut c_void, Item, i32) -> i32,
    item_set_toggle: unsafe extern "C" fn(*mut c_void, Item, i32) -> i32,
    item_set_int: unsafe extern "C" fn(*mut c_void, Item, i32) -> i32,
    item_set_float: unsafe extern "C" fn(*mut c_void, Item, f32) -> i32,
    item_set_list: unsafe extern "C" fn(*mut c_void, Item, i32) -> i32,
    item_remove: unsafe extern "C" fn(*mut c_void, Item) -> i32,

    notify: unsafe extern "C" fn(*mut c_void, *const c_char),
    log: unsafe extern "C" fn(*mut c_void, i32, *const c_char),

    subscribe: unsafe extern "C" fn(*mut c_void, u32, EventFn, *mut c_void) -> i32,
    unsubscribe: unsafe extern "C" fn(*mut c_void, i32) -> i32,
    menu_clear: unsafe extern "C" fn(*mut c_void, Menu) -> i32,
    item_set_visible: unsafe extern "C" fn(*mut c_void, Item, i32) -> i32,
    item_set_description: unsafe extern "C" fn(*mut c_void, Item, *const c_char) -> i32,
    get_data_dir: unsafe extern "C" fn(*mut c_void, *mut c_char, u32) -> i32,
    get_state: unsafe extern "C" fn(*mut c_void) -> u32,
    add_data: unsafe extern "C" fn(*mut c_void, i32, *const c_char, *const c_char, u64) -> i32,
    add_location: unsafe extern "C" fn(
        *mut c_void,
        *const c_char,
        f32,
        f32,
        f32,
        *const c_char,
        *const c_char,
        *const c_char,
    ) -> i32,
    add_header: unsafe extern "C" fn(*mut c_void, Menu, *const c_char) -> Item,
    add_text_input: unsafe extern "C" fn(
        *mut c_void,
        Menu,
        *const c_char,
        *const c_char,
        *const c_char,
        *const c_char,
        StringFn,
        *mut c_void,
    ) -> Item,
    item_set_text: unsafe extern "C" fn(*mut c_void, Item, *const c_char) -> i32,
    item_set_saved: unsafe extern "C" fn(*mut c_void, Item, i32) -> i32,
    /// LinkoArts: the character swap (our Kerosene's addon API 1.2).
    switch_lead: unsafe extern "C" fn(*mut c_void, i32, LeadFn, *mut c_void) -> i32,
    /// LinkoArts: the model changer (our Kerosene's addon API 1.3).
    wear_model: unsafe extern "C" fn(*mut c_void, u64, i32, LeadFn, *mut c_void) -> i32,
    /// LinkoArts: one wardrobe piece on or off (our Kerosene's addon API 1.4).
    wear_item: unsafe extern "C" fn(*mut c_void, u32, i32, LeadFn, *mut c_void) -> i32,
}

// 8 numbers, then 39 pointers: what `KeroseneApiV1` is on x86-64 (API 1.4).
const _: [(); 8 * 4 + 39 * 8] = [(); size_of::<ApiV1>()];

/// LinkoArts: whether the running Kerosene has the model changer for addons (`wear_model`, API 1.3).
pub fn wear_supported() -> bool {
    api().is_some_and(|api| api.abi_minor >= 3 && api.size as usize >= field_end(offset_of!(ApiV1, wear_model)))
}

unsafe extern "C" fn on_model(_user: *mut c_void, ok: i32, why: *const c_char) {
    let why = if why.is_null() { String::new() } else { unsafe { std::ffi::CStr::from_ptr(why) }.to_string_lossy().into_owned() };
    if ok != 0 {
        crate::uniform::look_replaced();
    }
    crate::rpstart::model_done(ok != 0, &why);
}

/// LinkoArts: asks Kerosene to put the model `key` on the player in its own look `look` (0: its
/// first; key 0: off); the answer comes to `crate::rpstart::model_done`.
pub fn wear_model(key: u64, look: i32) -> Result<(), &'static str> {
    let Some(api) = api() else { return Err("Kerosene не загружен") };
    if !wear_supported() {
        return Err("нужен новый Kerosene");
    }
    match unsafe { (api.wear_model)(ctx(api), key, look, on_model, core::ptr::null_mut()) } {
        OK => Ok(()),
        4 => Err("Kerosene занят"),
        _ => Err("Kerosene отказал"),
    }
}

/// LinkoArts: whether the running Kerosene puts on single wardrobe pieces for addons (`wear_item`,
/// API 1.4).
pub fn items_supported() -> bool {
    api().is_some_and(|api| api.abi_minor >= 4 && api.size as usize >= field_end(offset_of!(ApiV1, wear_item)))
}

unsafe extern "C" fn on_item(user: *mut c_void, ok: i32, why: *const c_char) {
    let why = if why.is_null() { String::new() } else { unsafe { std::ffi::CStr::from_ptr(why) }.to_string_lossy().into_owned() };
    // `user`: null for the RP editor's pieces, [`FOR_UNIFORM`] for a uniform's.
    if user as usize == FOR_UNIFORM {
        crate::uniform::piece_done(ok != 0, &why);
    } else {
        crate::rpstart::item_done(ok != 0, &why);
    }
}

/// `wear_item`'s `user` for a uniform's piece (`crate::uniform`), whose answer goes there.
const FOR_UNIFORM: usize = 1;

/// LinkoArts: asks Kerosene to put the wardrobe piece `item` on the player (`on`) or take it off;
/// the answer comes to `crate::rpstart::item_done`.
pub fn wear_item(item: u32, on: bool) -> Result<(), &'static str> {
    wear_piece(item, on, 0)
}

/// LinkoArts: a uniform's wardrobe piece on or off (`crate::uniform`); the answer goes to
/// `crate::uniform::piece_done`.
pub fn wear_uniform_piece(item: u32, on: bool) -> Result<(), &'static str> {
    wear_piece(item, on, FOR_UNIFORM)
}

fn wear_piece(item: u32, on: bool, user: usize) -> Result<(), &'static str> {
    let Some(api) = api() else { return Err("Kerosene не загружен") };
    if !items_supported() {
        return Err("нужен новый Kerosene");
    }
    match unsafe { (api.wear_item)(ctx(api), item, i32::from(on), on_item, user as *mut c_void) } {
        OK => Ok(()),
        4 => Err("Kerosene занят"),
        _ => Err("Kerosene отказал"),
    }
}

/// `KeroLeadFn`: `(user, ok, why)`.
type LeadFn = unsafe extern "C" fn(*mut c_void, i32, *const c_char);

/// LinkoArts: whether the running Kerosene has the character swap (`switch_lead`, API 1.2).
pub fn lead_supported() -> bool {
    api().is_some_and(|api| api.abi_minor >= 2 && api.size as usize >= field_end(offset_of!(ApiV1, switch_lead)))
}

/// LinkoArts: Kerosene's answer to a swap, on its worker fiber: handed to `crate::lead`, and
/// said to the player.
unsafe extern "C" fn on_lead(_user: *mut c_void, ok: i32, why: *const c_char) {
    let why = if why.is_null() { String::new() } else { unsafe { std::ffi::CStr::from_ptr(why) }.to_string_lossy().into_owned() };
    if let Some(text) = crate::lead::done(ok != 0, &why) {
        crate::chat::local(if ok != 0 { "ok" } else { "warn" }, "Персонаж", &text);
    }
}

/// LinkoArts: asks Kerosene to swap the player into `lead` (Home's «Сменить персонажа»). Its answer
/// comes to `crate::lead::done`; `Err` when it was not even asked.
pub fn switch_lead(lead: crate::lead::Lead) -> Result<(), &'static str> {
    let Some(api) = api() else { return Err("Kerosene не загружен") };
    if !lead_supported() {
        return Err("нужен новый Kerosene");
    }
    let to_jason = i32::from(lead == crate::lead::Lead::Jason);
    match unsafe { (api.switch_lead)(ctx(api), to_jason, on_lead, core::ptr::null_mut()) } {
        OK => Ok(()),
        // KEROSENE_QUEUE_FULL.
        4 => Err("Kerosene занят, попробуйте через мгновение"),
        _ => Err("Kerosene отказал"),
    }
}

static API: AtomicPtr<ApiV1> = AtomicPtr::new(core::ptr::null_mut());

/// The table once Kerosene has called `kerosene_addon_init`.
fn api() -> Option<&'static ApiV1> {
    let api = API.load(Ordering::SeqCst);
    if api.is_null() {
        None
    } else {
        Some(unsafe { &*api })
    }
}

/// The context every call takes first.
fn ctx(api: &ApiV1) -> *mut c_void {
    api.context
}

// ---- LinkoArts: what Kerosene spawns here ----------------------------------

/// `KEROSENE_EVENT_ENTITY_SPAWNED`.
const EVENT_ENTITY_SPAWNED: u32 = 3;
/// `KEROSENE_ENTITY_VEHICLE`.
const ENTITY_VEHICLE: u32 = 1;
/// The most spawns remembered: what no longer exists is dropped first (`keep`).
const MAX_KEPT: usize = 256;

/// `KeroEventV1`.
#[repr(C)]
pub(crate) struct EventV1 {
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

/// `Some(true)` once Kerosene took the subscription, `Some(false)` if it
/// refused it (a Kerosene before addon API 1.1), `None` while Kerosene has not
/// loaded this addon.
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

/// Kerosene's event callback, on its UI fiber: only remembers, never waits.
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
    remember(Spawned { entity: d.entity, model: d.model, vehicle: d.kind == ENTITY_VEHICLE });
}

/// Asks for `KEROSENE_EVENT_ENTITY_SPAWNED` when this Kerosene has events
/// (`KEROSENE_API_HAS(api, subscribe)`), and says in Kerosene's log what came
/// of it.
fn subscribe_spawns(api: &ApiV1) {
    let context = ctx(api);
    let took = api.abi_minor >= 1
        && api.size as usize >= field_end(offset_of!(ApiV1, subscribe))
        && unsafe { (api.subscribe)(context, EVENT_ENTITY_SPAWNED, on_event, core::ptr::null_mut()) } > 0;
    if let Ok(mut s) = SUBSCRIBED.lock() {
        *s = Some(took);
    }
    let line = if took {
        c"what Kerosene spawns here is sent to the other players of the lobby"
    } else {
        c"this Kerosene has no spawn events (addon API 1.1): spawns stay local"
    };
    if api.size as usize >= field_end(offset_of!(ApiV1, log)) {
        unsafe { (api.log)(context, 0, line.as_ptr()) };
    }
}

/// `size` covers the field at `offset` (one pointer).
const fn field_end(offset: usize) -> usize {
    offset + size_of::<*const c_void>()
}

// ---- The exports Kerosene looks for ---------------------------------------

#[unsafe(no_mangle)]
pub extern "C" fn kerosene_addon_info(out: *mut InfoV1) -> i32 {
    if out.is_null() {
        return BAD_ARG;
    }
    // LinkoArts: a copy a hot reload replaced (`crate::unload`) is no addon any more, or
    // Kerosene, which takes the first module with this id, would take it for the new one.
    if crate::unload::retired() {
        return ERROR;
    }
    let info = InfoV1 {
        size: size_of::<InfoV1>() as u32,
        abi_major: 1,
        abi_minor: 1,
        flags: 0,
        id: fixed(b"io.github.satanas1275.kerosenemulti"),
        name: fixed(b"Kerosene Multi (LinkoArts)"),
        version: fixed(crate::VERSION.as_bytes()),
    };
    unsafe { out.write(info) };
    OK
}

#[unsafe(no_mangle)]
pub extern "C" fn kerosene_addon_init(table: *const ApiV1) -> i32 {
    if table.is_null() {
        return BAD_ARG;
    }
    let api = unsafe { &*table };
    if api.abi_major != 1 {
        return UNSUPPORTED_ABI;
    }
    if crate::unload::retired() {
        return ERROR;
    }
    API.store(table as *mut ApiV1, Ordering::SeqCst);
    // LinkoArts: no page, no rows, no tick: the menu is F10's
    // (`Multi/command.ini`), and Kerosene's Addons list only names the addon.
    subscribe_spawns(api);
    OK
}

/// LinkoArts: Kerosene lets the addon go (optional export).  Its handles,
/// the spawn subscription among them, are gone with it.
#[unsafe(no_mangle)]
pub extern "C" fn kerosene_addon_shutdown() {
    if let Ok(mut s) = SUBSCRIBED.lock() {
        *s = None;
    }
}

// ---- Small conversions ---------------------------------------------------

/// A fixed-size, NUL-terminated C string, cut to what the field holds.
const fn fixed<const N: usize>(text: &[u8]) -> [u8; N] {
    let mut out = [0u8; N];
    let mut i = 0;
    while i < text.len() && i + 1 < N {
        out[i] = text[i];
        i += 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_api_layout_stops_where_the_header_does() {
        assert_eq!(size_of::<InfoV1>(), 212);
        assert_eq!(size_of::<ApiV1>(), 344);
        assert_eq!(offset_of!(ApiV1, item_set_text) as usize, 304);
        // LinkoArts: switch_lead (API 1.2) right after item_set_saved, the last of 1.1.
        assert_eq!(offset_of!(ApiV1, switch_lead) as usize, 320);
        // LinkoArts: wear_model (API 1.3) after it.
        assert_eq!(offset_of!(ApiV1, wear_model) as usize, 328);
        // LinkoArts: wear_item (API 1.4) after it.
        assert_eq!(offset_of!(ApiV1, wear_item) as usize, 336);
        // LinkoArts: log is the 21st function and subscribe the 22nd, after
        // 8 numbers and 2 pointers.
        assert_eq!(offset_of!(ApiV1, log), 48 + 20 * 8);
        assert_eq!(offset_of!(ApiV1, subscribe), 48 + 21 * 8);
        // KeroEventV1 and KeroEntitySpawnedV1.
        assert_eq!(size_of::<EventV1>(), 32);
        assert_eq!(offset_of!(EventV1, data_size), 24);
        assert_eq!(size_of::<SpawnedV1>(), 32);
        assert_eq!(offset_of!(SpawnedV1, entity), 16);
    }

    #[test]
    fn a_spawn_is_remembered_once_and_forgotten_when_gone() {
        let a = Spawned { entity: [1, 2], model: 9, vehicle: true };
        remember(a);
        remember(a);
        assert_eq!(spawned().iter().filter(|s| **s == a).count(), 1);
        keep(|s| *s != a);
        assert!(!spawned().contains(&a));
    }

    #[test]
    fn a_spawn_event_is_read_from_keroseness_struct() {
        let data = SpawnedV1 { kind: ENTITY_VEHICLE, model: 0xAB, entity: [7, 8] };
        let event = EventV1 {
            size: size_of::<EventV1>() as u32,
            kind: EVENT_ENTITY_SPAWNED,
            time: 0.0,
            data: &data as *const SpawnedV1 as *const c_void,
            data_size: size_of::<SpawnedV1>() as u32,
        };
        unsafe { on_event(core::ptr::null_mut(), &event) };
        let want = Spawned { entity: [7, 8], model: 0xAB, vehicle: true };
        assert!(spawned().contains(&want));
        keep(|s| *s != want);
    }

    #[test]
    fn a_fixed_string_is_terminated_and_cut() {
        let text: [u8; 5] = fixed(b"abcdefgh");
        assert_eq!(&text, b"abcd\0");
    }
}
