//! LinkoArts: the RP's emotes in the game (`crate::emotes`): the wheel, this player's emote, the hint
//! to dance along, a pair offered, and the others' emotes on their doubles.
//!
//! * The wheel: `emote_key` (5) held, or on a pad the game's own emote wheel's action (`emote_pad`, its
//!   `INPUT_OPEN_EMOTE_WHEEL`: which button it is, to see in game; the game's own wheel kept shut): pages of [`crate::emotes::SLOTS`], the
//!   mouse or the right stick point (the game's look axes, read, and the camera, weapons, phone and the
//!   game's wheels kept from the game meanwhile), `[` `]` or the pad's radial page actions turn the page;
//!   let go: played. Not in a car, cuffed, knocked out or with a window of larp's open (the chat, F10,
//!   Home). Larp passes the game only the keys it binds (its `mouse.rs`): 5, O, `[`, `]` are none of
//!   them, nor of this mod's (Home, F10, T, E, Y, N, G, L, B, H, U the voice, PageUp and PageDown the
//!   calls, Alt, F8, Shift); 1–4 and the arrows are larp's d-pad and walk. All four are in the settings:
//!   `emote_key`, `dance_key`, `emote_back`, `emote_on`.
//! * Played when the server says so (`emote` with this player's uid), so all start from one moment:
//!   the game's scenario in place (`TASK_START_SCENARIO_IN_PLACE_HASH`, as the knockout's lying down) or
//!   its hands up (`TASK_HANDS_UP`). Moving off the spot, a blow, a car, the water or a fall end it:
//!   `emote_stop` to the server.
//! * By a dancer: «Танцевать вместе» and `dance_key` (O), or `dance_pad` (`INPUT_EMOTE_DANCE`): `dance_join`. A pair offered:
//!   the same key says yes.
//! * The others: their double plays theirs where it stands (its walk held meanwhile), again when the
//!   game lets it go; done, it is let go and set on its spot.
//!
//! The control names are the game's own (larp's `actionnames.rs`, build 1.0.2.1); the game knows each by
//! two hashes of its name (as written and with the case ignored): both are given.

use super::*;
use crate::emotes::{Kind, Seen};

const TASK_START_SCENARIO_IN_PLACE_HASH: u64 = 0xEDD6_EAB0_ADB4_ABC9;
const TASK_HANDS_UP: u64 = 0x8658_06EF_0D15_4CE6;
const IS_ENTITY_IN_WATER: u64 = 0x53BB_98DC_221A_3EDA;
/// `IS_PED_RUNNING_MOBILE_PHONE_TASK(ped, p1)` (Kerosene's `natives.h`): the phone out; to see in game.
const IS_PED_RUNNING_MOBILE_PHONE_TASK: u64 = 0x7D0D_A88A_D501_AD08;
const GET_CONTROL_UNBOUND_NORMAL: u64 = 0x13AD_F63A_A47B_2F63;
const DISABLE_CONTROL_ACTION: u64 = 0xF863_0943_0166_4992;
const IS_CONTROL_PRESSED: u64 = 0x6A8D_A5B5_0C5D_E432;
const IS_CONTROL_JUST_PRESSED: u64 = 0xE224_B6D0_A7FB_E8EF;
/// Kept from the game while the wheel is open: the camera, the weapons and their wheels, the phone, the
/// game's own emotes.
const WHEEL_CONTROLS: [&str; 19] = [
    "INPUT_LOOK_LR",
    "INPUT_LOOK_UD",
    "INPUT_ATTACK",
    "INPUT_AIM",
    "INPUT_NEXT_CAMERA",
    "INPUT_SELECT_NEXT_WEAPON",
    "INPUT_SELECT_PREV_WEAPON",
    "INPUT_SELECT_NEXT_WHEEL",
    "INPUT_SELECT_ITEM_WHEEL",
    "INPUT_RADIAL_MENU_NAV_UD",
    "INPUT_RADIAL_MENU_NAV_LR",
    "INPUT_RADIAL_MENU_SLOT_NAV_NEXT",
    "INPUT_RADIAL_MENU_SLOT_NAV_PREV",
    "INPUT_PHONE",
    "INPUT_EMOTES_FAVORITE",
    "INPUT_EMOTES_MANAGE",
    "INPUT_EMOTES_SLOT_NAV_NEXT",
    "INPUT_OPEN_EMOTE_WHEEL",
    "INPUT_EMOTE_DANCE",
];
/// Hands up are held this long and given again before.
const HANDS_UP_MS: u64 = 30_000;
/// How often a scenario is looked at for having ended, and given again.
const AGAIN: Duration = Duration::from_secs(2);
/// A double farther than this from its spot walks there before it plays.
const DOUBLE_SPOT_M: f32 = 2.0;
/// `[` and `]` (the keys, whatever the layout writes on them).

/// The two hashes the game knows an action by: as written, and with the case ignored.
fn action(name: &str) -> [u64; 2] {
    let one = |lower: bool| {
        let mut h: u32 = 0;
        for b in name.bytes() {
            let b = if lower { b.to_ascii_lowercase() } else { b };
            h = h.wrapping_add(u32::from(b));
            h = h.wrapping_add(h << 10);
            h ^= h >> 6;
        }
        h = h.wrapping_add(h << 3);
        h ^= h >> 11;
        h = h.wrapping_add(h << 15);
        u64::from(h)
    };
    [one(false), one(true)]
}

/// Whether the game's action `name` is held (or just pressed) on the pad or keys it is bound to.
unsafe fn pressed(hook: &Hook, name: &str, just: bool) -> bool {
    if name.is_empty() {
        return false;
    }
    let native = if just { IS_CONTROL_JUST_PRESSED } else { IS_CONTROL_PRESSED };
    action(name).iter().any(|h| unsafe { cell(hook, native, &[0, *h]) } & 0xFF != 0)
}

static DOUBLES: Mutex<Option<HashMap<String, Double>>> = Mutex::new(None);

const REQUEST_ANIM_DICT: u64 = 0xCDE0_6B4B_579D_5D52;
const HAS_ANIM_DICT_LOADED: u64 = 0xFF64_BF35_D800_9017;
const DOES_ANIM_DICT_EXIST: u64 = 0xF280_EAF2_AC80_BB34;
const PLAY_ENTITY_SCRIPTED_ANIM: u64 = 0xB818_030E_885E_113A;
const IS_ENTITY_PLAYING_ANIM: u64 = 0x593B_6EB7_211B_62A3;
const GET_ENTITY_ANIM_CURRENT_TIME: u64 = 0x61D7_758C_9D8A_DFC7;
const STOP_ANIM_TASK: u64 = 0x2BF1_5FF5_6800_C95E;
/// The probe's clips (fable-new-base's table of the clips in anim.rpf's dictionaries, 22.12): a street
/// dancer's techno (one clip, `base`) and Jason's own hip-hop (`idle_lf`). Dictionary, clip (joaat).
const PROBE: [(&str, u32, u32); 2] = [
    ("ambient@scenarios@stand@dance@techno@high@male_a@average@base / base", 0xFEDE_5FB8, 0x44E2_1C90),
    ("jason@special@dance@hiphop@solo@standing@idle@stance_neutral / idle_lf", 0x1F3D_178F, 0xF775_2724),
];
/// Where in the clip the probe starts it: the half (a phase works if the time read back is past it).
const PROBE_PHASE: f32 = 0.5;

/// The probe of the second step: the game's clip played on this player by the game's own way of
/// playing one (`PLAY_ENTITY_SCRIPTED_ANIM` and its block of parameters: the dictionary and the clip by
/// their joaat at +8, the phase, the rate, the blends, looped; the block's layout is the game's, as
/// another emote mod calls it), from its half, and what the game says of it written to the log.
struct Probe {
    clip: usize,
    stage: u8,
    at: Instant,
    block: Box<[u8; 0xA0]>,
}

fn probe_block(dict: u32, clip: u32, phase: f32) -> Box<[u8; 0xA0]> {
    let mut b = Box::new([0u8; 0xA0]);
    let mut put = |at: usize, bytes: [u8; 4]| b[8 + at..8 + at + 4].copy_from_slice(&bytes);
    put(0x00, dict.to_le_bytes());
    put(0x04, clip.to_le_bytes());
    put(0x08, phase.to_le_bytes());
    put(0x0C, 1.0f32.to_le_bytes()); // the rate
    put(0x10, 1.0f32.to_le_bytes());
    put(0x18, 0.3f32.to_le_bytes()); // blend in
    put(0x1C, 0.3f32.to_le_bytes()); // blend out
    put(0x20, (-1i32).to_le_bytes()); // as long as it lasts
    put(0x30, 1u32.to_le_bytes()); // looped
    put(0x38, 0u32.to_le_bytes()); // the whole body
    put(0x40, 0u32.to_le_bytes());
    put(0x48, (-1.0f32).to_le_bytes());
    b
}

impl Probe {
    /// One step a frame; `false` when it is over.
    unsafe fn step(&mut self, hook: &Hook, ped: Entity, now: Instant) -> bool {
        let Some(&(name, dict, clip)) = PROBE.get(self.clip) else { return false };
        let [a, b] = ped.cells();
        let (d, c) = (u64::from(dict), u64::from(clip));
        match self.stage {
            0 => {
                let exists = unsafe { cell(hook, DOES_ANIM_DICT_EXIST, &[d]) } & 0xFF != 0;
                log_line(hook, &format!("emotes: probe {name}: the dictionary is {}", if exists { "there" } else { "not there" }));
                unsafe { call(hook, REQUEST_ANIM_DICT, &[d]) };
                (self.stage, self.at) = (1, now);
            }
            1 => {
                let loaded = unsafe { cell(hook, HAS_ANIM_DICT_LOADED, &[d]) } & 0xFF != 0;
                if !loaded && now < self.at + Duration::from_secs(5) {
                    unsafe { call(hook, REQUEST_ANIM_DICT, &[d]) };
                    return true;
                }
                log_line(hook, &format!("emotes: probe {name}: loaded {loaded}; played from {PROBE_PHASE}"));
                self.block = probe_block(dict, clip, PROBE_PHASE);
                unsafe { call(hook, PLAY_ENTITY_SCRIPTED_ANIM, &[a, b, self.block.as_ptr() as u64]) };
                (self.stage, self.at) = (2, now);
            }
            _ => {
                let spent = now.duration_since(self.at);
                let tick = (spent.as_millis() / 500) as u8;
                if tick + 2 > self.stage {
                    self.stage = tick + 2;
                    let playing = unsafe { cell(hook, IS_ENTITY_PLAYING_ANIM, &[a, b, d, c, 3]) } & 0xFF != 0;
                    let time = f32::from_bits(unsafe { cell(hook, GET_ENTITY_ANIM_CURRENT_TIME, &[a, b, d, c]) } as u32);
                    log_line(hook, &format!("emotes: probe {name}: {:.1} s on, playing {playing}, at {time:.3} of the clip", spent.as_secs_f32()));
                }
                if spent >= Duration::from_secs(4) {
                    unsafe { call(hook, STOP_ANIM_TASK, &[a, b, d, c, u64::from(0.25f32.to_bits())]) };
                    (self.clip, self.stage, self.at) = (self.clip + 1, 0, now);
                }
            }
        }
        true
    }
}

/// What a double has been given.
struct Double {
    entity: Entity,
    id: String,
    since: Instant,
    again: Instant,
}

#[derive(Default)]
struct Wheel {
    page: usize,
    push: [f32; 2],
    pick: Option<usize>,
    keys: [bool; 2],
}

#[derive(Default)]
pub(super) struct EmoteAct {
    wheel: Option<Wheel>,
    /// What this player plays here: the emote and since when (the server's moment), where it began
    /// and the health then; when it is given again.
    playing: Option<(String, Instant)>,
    from: [f32; 3],
    hp: i32,
    again: Option<Instant>,
    controls: Vec<u64>,
    wheel_key: crate::emotes::Key,
    dance_key: crate::emotes::Key,
    phone_was: bool,
    walls: crate::emotes::Walls,
    probe: Option<Probe>,
}

/// A wall this near behind or beside the player, metres, at the chest.
const WALL_M: f32 = 0.7;

/// The walls about the player: behind and on either side (a lean needs one).
unsafe fn walls(hook: &Hook, ped: Entity, me: [f32; 3]) -> crate::emotes::Walls {
    let h = unsafe { heading(hook, ped) };
    let from = [me[0], me[1], me[2] + 0.3];
    let wall = |dx: f32, dy: f32| {
        let to = [from[0] + dx * WALL_M, from[1] + dy * WALL_M, from[2]];
        unsafe { probe(hook, from, to, ped) }.is_some()
    };
    // Facing: (-sin h, cos h); behind the other way; left and right a quarter round.
    crate::emotes::Walls { back: wall(h.sin(), -h.cos()), left: wall(-h.cos(), -h.sin()), right: wall(h.cos(), h.sin()) }
}

/// The phone out in this player's hand.
unsafe fn on_phone(hook: &Hook, ped: Entity) -> bool {
    let [a, b] = ped.cells();
    (unsafe { cell(hook, IS_PED_RUNNING_MOBILE_PHONE_TASK, &[a, b, 0]) }) & 0xFF != 0
}

fn down(vk: i32) -> bool {
    vk != 0 && (unsafe { GetAsyncKeyState(vk) } as u16) & 0x8000 != 0
}

unsafe fn play_on(hook: &Hook, ped: Entity, e: &crate::emotes::Emote) {
    let [a, b] = ped.cells();
    unsafe {
        match (e.kind, e.scenario) {
            (Kind::HandsUp, _) => {
                call(hook, TASK_HANDS_UP, &[a, b, HANDS_UP_MS, 0, 0, (-1i64) as u64, 0]);
            }
            (_, Some(h)) => {
                call(hook, TASK_START_SCENARIO_IN_PLACE_HASH, &[a, b, u64::from(h), (-1i64) as u64, 1, 0, u64::from((-1.0f32).to_bits()), 0]);
            }
            _ => {}
        }
    }
}

unsafe fn still_playing(hook: &Hook, ped: Entity, e: &crate::emotes::Emote) -> bool {
    let [a, b] = ped.cells();
    e.kind == Kind::HandsUp || unsafe { cell(hook, id::IS_PED_USING_ANY_SCENARIO, &[a, b, 0]) } & 0xFF != 0
}

unsafe fn let_go(hook: &Hook, ped: Entity) {
    let [a, b] = ped.cells();
    unsafe { call(hook, id::CLEAR_PED_TASKS, &[a, b, 0, 0]) };
}

impl EmoteAct {
    pub(super) unsafe fn tick(&mut self, hook: &Hook, cfg: &Config, ped: Entity, puppets: &HashMap<String, Puppet>, mine: &str, now: Instant) {
        if !crate::rp::is_rp() || !crate::emotes::on() || !ped.valid() {
            // Turned off (`[parts] emotes = false`) or out of the RP while one plays: it ends here, the
            // player is not left in it.
            if self.playing.take().is_some() && ped.valid() {
                unsafe { let_go(hook, ped) };
                log_line(hook, "emotes: off: the emote ended");
            }
            self.wheel = None;
            self.probe = None;
            return;
        }
        let me = unsafe { coords(hook, ped) };
        let near: Vec<(String, f32)> = puppets
            .iter()
            .filter(|(_, p)| p.entity.valid() && p.ride.is_none() && p.passenger_of.is_none())
            .map(|(uid, p)| (uid.clone(), flat_apart(me, unsafe { coords(hook, p.entity) })))
            .collect();
        crate::emotes::set_near(mine, near.clone());
        let in_car = unsafe { vehicle_in(hook, ped) }.is_some();
        let held = crate::rp::is_down() || crate::rpcity::is_cuffed();
        let covered = crate::cover::covered();
        let busy = crate::emotes::Busy {
            window: covered,
            map: crate::cover::bits() & crate::cover::MAP != 0,
            phone: unsafe { on_phone(hook, ped) },
            down: crate::rp::is_down(),
            cuffed: crate::rpcity::is_cuffed(),
            in_car,
        };
        // The keys read every frame, kept or not: a press begun under a window never counts.
        let pad = unsafe { pressed(hook, &cfg.emote_pad, false) };
        let (_, wheel_held) = self.wheel_key.step(down(crate::config::key_code(&cfg.emote_key) as i32) || pad, busy.any());
        if pad && wheel_held && self.wheel.is_none() {
            log_line(hook, &format!("emotes: the wheel opened by the pad ({})", cfg.emote_pad));
        }
        let dance_down = down(crate::config::key_code(&cfg.dance_key) as i32) || unsafe { pressed(hook, &cfg.dance_pad, false) };
        let (dance_pressed, _) = self.dance_key.step(dance_down, busy.any());
        if busy.phone != self.phone_was {
            self.phone_was = busy.phone;
            log_line(hook, if busy.phone { "emotes: the phone is out: the keys kept" } else { "emotes: the phone put away" });
        }
        unsafe { self.mine(hook, ped, mine, me, in_car, held, now) };
        // `/e probe`: the second step's clip on this player, the log says what the game made of it.
        if crate::emotes::take_probe() && !in_car {
            log_line(hook, "emotes: probe begun");
            self.probe = Some(Probe { clip: 0, stage: 0, at: now, block: Box::new([0; 0xA0]) });
        }
        if let Some(p) = self.probe.as_mut()
            && !unsafe { p.step(hook, ped, now) }
        {
            self.probe = None;
            log_line(hook, "emotes: probe over");
        }
        let free = !busy.any();
        if !free {
            // Shut with nothing played: a window, the phone, a car, the cuffs or a knockout came over it.
            self.wheel = None;
        }
        if covered {
            return;
        }
        unsafe { self.wheel(hook, cfg, ped, mine, me, wheel_held, now) };
        if self.wheel.is_some() {
            return;
        }
        // A pair offered, else the dancer near: the same key.
        let pressed = dance_pressed && free;
        let cap = cfg.dance_key.to_uppercase();
        let shape = places_act::shape();
        if let Some(o) = crate::emotes::offered(now) {
            let what = crate::emotes::find(&o.id).map_or("вместе", |e| e.name);
            let line = format!("{}: «{}»? Согласиться", o.name, what);
            unsafe { places_act::prompt_at(hook, shape, 0.665, &cap, &line, 0.0, false) };
            if pressed {
                crate::rp::send_soon("emote_answer", serde_json::json!({ "offer": o.offer, "yes": true }));
            }
        } else if let Some(uid) = crate::emotes::join_target(mine, crate::emotes::of(mine).as_ref(), &near).filter(|_| free) {
            let name = crate::rp::tag_of(&uid).map(|t| t.split(" · ").next().unwrap_or_default().to_string()).unwrap_or_default();
            unsafe { places_act::prompt_at(hook, shape, 0.665, &cap, &format!("Танцевать вместе: {name}"), 0.0, false) };
            if pressed {
                log_line(hook, &format!("emotes: dancing along with {uid}"));
                crate::rp::send_soon("dance_join", serde_json::json!({ "uid": uid }));
            }
        }
        if let Some(note) = crate::emotes::noted(now) {
            unsafe { text(hook, &note, 0.5, 0.62, 0.018, 0xF5F2_ECFF, 1) };
        }
    }

    /// This player's own emote, as the server said it.
    unsafe fn mine(&mut self, hook: &Hook, ped: Entity, mine: &str, me: [f32; 3], in_car: bool, held: bool, now: Instant) {
        let said = crate::emotes::of(mine);
        let shown = said.as_ref().and_then(crate::emotes::shown);
        match (&said, shown) {
            (Some(s), Some(e)) => {
                let fresh = self.playing.as_ref().is_none_or(|(id, since)| *id != s.id || *since != s.since);
                // A group starting again together: at its moment.
                if fresh && now < s.since {
                    return;
                }
                if fresh {
                    if in_car || held {
                        crate::rp::send_soon("emote_stop", serde_json::json!({}));
                        crate::emotes::left(mine);
                        return;
                    }
                    // The same one again (a group starting together): from its beginning.
                    if self.playing.as_ref().is_some_and(|(id, _)| *id == s.id) {
                        unsafe { let_go(hook, ped) };
                    }
                    unsafe { play_on(hook, ped, e) };
                    self.playing = Some((s.id.clone(), s.since));
                    self.from = me;
                    self.hp = unsafe { health(hook, ped) };
                    self.again = Some(now + AGAIN);
                    log_line(hook, &format!("emotes: playing {} ({})", e.id, e.name));
                    return;
                }
                let [a, b] = ped.cells();
                let water = unsafe { cell(hook, IS_ENTITY_IN_WATER, &[a, b]) } & 0xFF != 0;
                let ragdoll = unsafe { cell(hook, id::IS_PED_RAGDOLL, &[a, b]) } & 0xFF != 0;
                let hp = unsafe { health(hook, ped) };
                let why = crate::emotes::over(self.from, me, self.hp, hp, in_car, water, ragdoll).or(held.then_some("held"));
                if let Some(why) = why {
                    log_line(hook, &format!("emotes: {} over ({why})", e.id));
                    crate::rp::send_soon("emote_stop", serde_json::json!({}));
                    crate::emotes::left(mine);
                    self.playing = None;
                    // Moved, cuffed or knocked out: the emote's task goes (hands up must not stay over the
                    // cuffs' pose); a blow, a fall, a car or the water have their own already.
                    if matches!(why, "moved" | "held") {
                        unsafe { let_go(hook, ped) };
                    }
                    return;
                }
                self.hp = self.hp.max(hp);
                if self.again.is_none_or(|t| now >= t) {
                    self.again = Some(now + if e.kind == Kind::HandsUp { Duration::from_millis(HANDS_UP_MS - 2000) } else { AGAIN });
                    if e.kind == Kind::HandsUp || !unsafe { still_playing(hook, ped, e) } {
                        unsafe { play_on(hook, ped, e) };
                    }
                }
            }
            _ => {
                if self.playing.take().is_some() {
                    unsafe { let_go(hook, ped) };
                    log_line(hook, "emotes: stopped");
                }
            }
        }
    }

    /// The wheel while its key is held; let go: what it points to is asked for.
    #[allow(clippy::too_many_arguments)]
    unsafe fn wheel(&mut self, hook: &Hook, cfg: &Config, ped: Entity, mine: &str, me: [f32; 3], held: bool, now: Instant) {
        let sex = crate::rp::my_sex();
        // The walls about the player, looked for as the wheel opens.
        if held && self.wheel.is_none() {
            self.walls = unsafe { walls(hook, ped, me) };
        }
        let pages = crate::emotes::pages(&sex, self.walls);
        if !held || pages.is_empty() {
            if let Some(w) = self.wheel.take()
                && let Some(e) = w.pick.and_then(|i| pages.get(w.page).and_then(|(_, l)| l.get(i)))
            {
                let e = crate::emotes::next_level(*e, crate::emotes::of(mine).as_ref(), &sex);
                match crate::emotes::order(e) {
                    Ok((op, payload)) => {
                        log_line(hook, &format!("emotes: {} asked by the wheel", e.id));
                        crate::rp::send_soon(op, payload);
                    }
                    Err(text) => crate::emotes::note(&text, now),
                }
            }
            return;
        }
        let w = self.wheel.get_or_insert_with(Default::default);
        w.page = w.page.min(pages.len() - 1);
        if self.controls.is_empty() {
            self.controls = WHEEL_CONTROLS.iter().flat_map(|n| action(n)).collect();
        }
        // Read before they are kept from the game this frame.
        let axis = |n: &str| {
            action(n)
                .iter()
                .map(|h| f32::from_bits(unsafe { cell(hook, GET_CONTROL_UNBOUND_NORMAL, &[0, *h]) } as u32))
                .filter(|v| v.is_finite())
                .max_by(|a, b| a.abs().total_cmp(&b.abs()))
                .unwrap_or(0.0)
        };
        let (dx, dy) = (axis("INPUT_LOOK_LR"), axis("INPUT_LOOK_UD"));
        let pad_back = unsafe { pressed(hook, "INPUT_RADIAL_MENU_SLOT_NAV_PREV", true) };
        let pad_on = unsafe { pressed(hook, "INPUT_RADIAL_MENU_SLOT_NAV_NEXT", true) };
        for &c in &self.controls {
            unsafe { call(hook, DISABLE_CONTROL_ACTION, &[0, c, 1]) };
        }
        if dx.is_finite() && dy.is_finite() && dx.hypot(dy) > 0.02 {
            w.push = [(w.push[0] + dx * 0.25).clamp(-1.0, 1.0), (w.push[1] + dy * 0.25).clamp(-1.0, 1.0)];
        }
        let list = &pages[w.page].1;
        if let Some(i) = crate::emotes::slot_at(w.push[0], w.push[1], crate::emotes::SLOTS) {
            w.pick = (i < list.len()).then_some(i);
        }
        // `[` `]` (or the pad's page actions) turn the page, on the key's going down.
        let keys = [cfg.emote_back.as_str(), cfg.emote_on.as_str()].map(|k| down(crate::config::key_code(k) as i32));
        if (keys[0] && !w.keys[0]) || pad_back {
            w.page = (w.page + pages.len() - 1) % pages.len();
            w.pick = None;
            w.push = [0.0; 2];
        }
        if (keys[1] && !w.keys[1]) || pad_on {
            w.page = (w.page + 1) % pages.len();
            w.pick = None;
            w.push = [0.0; 2];
        }
        w.keys = keys;
        let (page, pick) = (w.page, w.pick);
        unsafe { draw_wheel(hook, &pages, page, pick) };
    }
}

/// The wheel on the screen: the page's name in the middle, its emotes round it, the one pointed at lit.
unsafe fn draw_wheel(hook: &Hook, pages: &[(String, Vec<&crate::emotes::Emote>)], page: usize, pick: Option<usize>) {
    let aspect = places_act::shape();
    let (cx, cy, r) = (0.5, 0.5, 0.21);
    const SIZE: f32 = 0.018;
    const HIGH: f32 = 0.040;
    let (title, list) = (&pages[page].0, &pages[page].1);
    unsafe {
        let mid = format!("{title}  {}/{}", page + 1, pages.len());
        let w = (mid.chars().count() as f32 * SIZE * 0.54 + 0.03) / aspect;
        rect(hook, cx - w * 0.5, cy - HIGH * 0.5, w, HIGH, 0x1111_13E0);
        text(hook, &mid, cx, cy - SIZE * 0.5, SIZE, 0xF5F2_ECFF, 1);
        text(hook, "[ ]  страница   мышь, стик  выбор", cx, cy + HIGH * 0.5 + 0.006, SIZE * 0.8, 0xF5F2_ECB0, 1);
        for (i, e) in list.iter().enumerate() {
            let a = i as f32 / crate::emotes::SLOTS as f32 * std::f32::consts::TAU;
            let (x, y) = (cx + a.sin() * r / aspect, cy - a.cos() * r);
            let line = crate::emotes::label(e).trim_start_matches("Танец: ").to_string();
            let w = (line.chars().count() as f32 * SIZE * 0.54 + 0.024) / aspect;
            let lit = pick == Some(i);
            rect(hook, x - w * 0.5, y - HIGH * 0.5, w, HIGH, if lit { 0xF5F2_ECF0 } else { 0x1111_13D8 });
            text(hook, &line, x, y - SIZE * 0.5, SIZE, if lit { 0x1111_13FF } else { 0xF5F2_ECFF }, 1);
        }
    }
}

/// A double whose player plays an emote: played where it stands; `true` while it plays (its walk and
/// legs are left alone this frame).
pub(super) unsafe fn double(hook: &Hook, uid: &str, puppet: &mut Puppet, now: Instant) -> bool {
    let mut doubles = DOUBLES.lock().unwrap_or_else(|e| e.into_inner());
    let doubles = doubles.get_or_insert_with(HashMap::new);
    let seen: Option<Seen> = crate::emotes::of(uid);
    let shown = seen.as_ref().and_then(crate::emotes::shown);
    let riding = puppet.ride.is_some() || puppet.passenger_of.is_some();
    let (Some(s), Some(e)) = (seen.as_ref(), shown) else {
        if let Some(d) = doubles.remove(uid)
            && d.entity == puppet.entity
            && puppet.entity.valid()
        {
            unsafe { let_go(hook, puppet.entity) };
            puppet.settle = true;
            log_line(hook, &format!("emotes: {uid}'s double let go"));
        }
        return false;
    };
    if riding || !puppet.entity.valid() {
        return false;
    }
    let spot = puppet.play.foot().unwrap_or(Drawn { p: puppet.p, h: puppet.h, ..Drawn::default() });
    let fresh = doubles.get(uid).is_none_or(|d| d.entity != puppet.entity || d.id != s.id || d.since != s.since);
    let playing = doubles.get(uid).is_some_and(|d| d.entity == puppet.entity);
    // A group starting again together: at its moment (meanwhile it plays on).
    if fresh && now < s.since {
        return playing;
    }
    if fresh {
        // Not there yet: it walks there first.
        if flat_apart(unsafe { coords(hook, puppet.entity) }, spot.p) > DOUBLE_SPOT_M {
            return false;
        }
        if doubles.get(uid).is_some_and(|d| d.entity == puppet.entity && d.id == s.id) {
            unsafe { let_go(hook, puppet.entity) };
        }
        puppet.stride = None;
        unsafe {
            drop_guide(hook, puppet.entity, puppet.guide.take());
            set_heading(hook, puppet.entity, spot.h);
            play_on(hook, puppet.entity, e);
        }
        doubles.insert(uid.to_string(), Double { entity: puppet.entity, id: s.id.clone(), since: s.since, again: now + AGAIN });
        log_line(hook, &format!("emotes: {uid}'s double plays {}", e.id));
        return true;
    }
    if let Some(d) = doubles.get_mut(uid)
        && now >= d.again
    {
        d.again = now + if e.kind == Kind::HandsUp { Duration::from_millis(HANDS_UP_MS - 2000) } else { AGAIN };
        if e.kind == Kind::HandsUp || !unsafe { still_playing(hook, puppet.entity, e) } {
            unsafe { play_on(hook, puppet.entity, e) };
        }
    }
    true
}
