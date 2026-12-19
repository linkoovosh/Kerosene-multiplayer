//! LinkoArts: the game's half of a player's progress kept on the server (`crate::progress`).
//!
//! * Every 5 s a snapshot of this player for the net thread (which sends one every 30 s and on
//!   leaving): where, the heading, health, armour (vital 1, as Kerosene's Armour Vest reads it),
//!   the weapons carried with their ammo, the one in hand. None of a dead player, one under the
//!   map (nothing under the feet), or while a purchase or the putting back moves the player.
//! * The weapons are looked for over Kerosene's list (`weapons.txt`, `HAS_PED_GOT_WEAPON`), 24
//!   hashes a pass, so no pass pays for the whole list.
//! * Once per entry, when the player is in the world (`status.ini`'s `in_world=1`) and no new look
//!   is being previewed: back to the spot they left (`perks_act`'s exact teleport), then health,
//!   armour, one weapon a pass with its ammo, the one in hand, and the notice «Вы там, где вышли».
//!
//! Natives: this build's (`natives.h`). The armour profile and vital are Kerosene's (`player.cpp`,
//! checked in game 2026-12-10). Nothing here has been watched in game yet.

use super::*;
use crate::progress::{self, Progress, SpawnAt, Weapon};

mod nid {
    /// (ped, weapon, 0, FALSE): Kerosene's `weapons.cpp`.
    pub const HAS_PED_GOT_WEAPON: u64 = 0x770B_D743_7213_4FD0;
    /// (ped, ammo type).
    pub const GET_PED_AMMO_BY_TYPE: u64 = 0xAA86_B93E_C62D_DFCE;
    /// (ped, ammo type, amount, 0).
    pub const SET_PED_AMMO_BY_TYPE: u64 = 0xEE18_9281_A02E_1E0F;
    pub const IS_WEAPON_VALID: u64 = 0xA30C_CB4C_6C83_8EE9;
    /// (ped, vital), a float: vital 1 is the armour.
    pub const VI_GET_PED_VITAL: u64 = 0x8A0D_0444_46E8_FB87;
    pub const VI_GET_PED_VITAL_MAX: u64 = 0x9B2B_5774_6024_69A3;
    /// (ped, float value, vital).
    pub const VI_SET_PED_VITAL: u64 = 0xC335_7AF4_A6E5_DEC9;
    /// (ped, joaat("standard_player_armour")): the player's armour profile (Kerosene).
    pub const ARMOUR_PROFILE: u64 = 0x3A50_3835_85BB_93AA;
    /// (ped, FALSE).
    pub const GET_ENTITY_MAX_HEALTH: u64 = 0x92E8_F3C3_EA28_A89F;
    /// `_REMOVE_PED_WEAPONS_OF_TYPE` (ped, carry class, 0): the game's own removal of the first
    /// weapon of that class on the body (Kerosene's loadouts, checked in game).
    pub const REMOVE_PED_WEAPONS_OF_TYPE: u64 = 0xEA2B_B989_24C1_1E6C;
    /// `_REMOVE_ALL_PED_AMMO` (ped).
    pub const REMOVE_ALL_PED_AMMO: u64 = 0x1434_4DEB_E47C_3F21;
}

/// The pause map's fog (Kerosene's World > Reveal Map, checked in game 2026-12-09): the one fog
/// map this build has, revealed point by point every 25 m over the map's extent.
const FOG_MAP: u64 = 0x3654_8962;
const SET_MINIMAP_FOW_REVEAL_COORDINATE: u64 = 0xA991_3491_8CCB_7BFD;
const SET_MINIMAP_FOW_SHOULD_UPDATE: u64 = 0x0815_AC2C_9CD5_5EF4;
const FOW_STEP: f32 = 25.0;
const MAP_X: (f32, f32) = (-10_500.0, 3_800.0);
const MAP_Y: (f32, f32) = (-8_700.0, 9_600.0);
/// The time a pass may spend revealing.
const FOW_BUDGET: Duration = Duration::from_millis(2);

/// The carry classes a weapon on the body is removed by (Kerosene: 1..=3).
const CARRY_CLASSES: [u64; 3] = [1, 2, 3];
/// Removal rounds on a first entry (each takes one weapon of each class), a quarter second apart.
const STRIP_ROUNDS: u8 = 8;
/// How often the game's money is read against the server's.
const MONEY_EVERY: Duration = Duration::from_secs(1);

const ARMOUR_VITAL: u64 = 1;
/// Kerosene's weapon list: `0xHASH|name`.
const WEAPON_LIST: &str = include_str!("weapons.txt");
/// How long the server's answer to `spawn_point` is waited for.
const SPAWN_WAIT: Duration = Duration::from_secs(10);
/// Random spots tried around the spawn before its centre.
const SPAWN_TRIES: usize = 8;
/// How often a snapshot is made.
const SNAPSHOT_EVERY: Duration = Duration::from_secs(5);
/// Weapons looked for in one pass.
const SCAN_A_PASS: usize = 24;

pub(super) fn weapon_hashes() -> Vec<u32> {
    WEAPON_LIST
        .lines()
        .filter_map(|l| l.split('|').next()?.trim().strip_prefix("0x").and_then(|h| u32::from_str_radix(h, 16).ok()))
        .collect()
}

enum Restore {
    /// A first entry with nothing kept: single player's weapons taken off, one round a step.
    Strip { round: u8, next: Instant },
    /// Waiting for the place (`perks_act`).
    Place(Progress),
    /// `spawn_point {}` asked; the server's `teleport` is waited for this long at most.
    AskedSpawn { since: Instant },
    /// On the way to the spawn (`perks_act`, the ground found there).
    SpawnTravel(SpawnAt),
    /// Health, armour, then the weapons one a pass.
    Rest { p: Progress, next: usize },
}

pub(super) struct ProgressAct {
    list: Vec<u32>,
    /// Weapons this game takes (`IS_WEAPON_VALID`), learned once.
    valid: Option<Vec<u32>>,
    scan_at: usize,
    found: Vec<Weapon>,
    carried: Vec<Weapon>,
    next_snapshot: Instant,
    restore: Option<Restore>,
    /// LinkoArts: the game's money (`crate::money`, `wallet`).
    wallet: wallet::Wallet,
    next_money: Instant,
    money_on: bool,
    wallet_said: bool,
    /// LinkoArts: the game's bank and stash held at their least (`crate::money::held_cut`): the
    /// least reached, and a failure said once.
    bank_floor: i64,
    stash_floor: i64,
    bank_said: bool,
    /// The map being revealed: the next point, and when it started.
    reveal: Option<([f32; 2], Instant)>,
    /// Research only (`story_debug=1`).
    debug: story_debug::StoryDebug,
    /// The story kept off on an RP server (`crate::story`).
    story_off: story_off::StoryOff,
}

impl ProgressAct {
    pub(super) fn new(now: Instant) -> ProgressAct {
        ProgressAct {
            list: weapon_hashes(),
            valid: None,
            scan_at: 0,
            found: Vec::new(),
            carried: Vec::new(),
            next_snapshot: now,
            restore: None,
            wallet: wallet::Wallet::default(),
            next_money: now,
            money_on: false,
            wallet_said: false,
            bank_floor: 0,
            stash_floor: 0,
            bank_said: false,
            reveal: None,
            debug: story_debug::StoryDebug::default(),
            story_off: story_off::StoryOff::default(),
        }
    }

    pub(super) unsafe fn tick(
        &mut self,
        hook: &Hook,
        shared: &Shared,
        spawner: &mut create::Spawner,
        perks: &mut perks_act::PerksAct,
        ped: Entity,
        now: Instant,
    ) {
        if !ped.valid() {
            return;
        }
        unsafe { self.restore_step(hook, shared, spawner, perks, ped, now) };
        unsafe { self.money_step(hook, shared, ped, now) };
        unsafe { self.reveal_step(hook, shared, now) };
        unsafe { self.debug.tick(hook, shared, perks, &mut self.wallet, ped, now) };
        unsafe { self.story_off.tick(hook, ped, shared.in_world(), now) };
        unsafe { self.scan(hook, ped) };
        if now < self.next_snapshot {
            return;
        }
        self.next_snapshot = now + SNAPSHOT_EVERY;
        let status = shared.status();
        if !status.connected
            || status.account.signed.is_none()
            || !status.in_world
            || self.restore.is_some()
            || perks.busy()
            || unsafe { dead_or_dying(hook, ped) }
        {
            progress::clear_snapshot();
            return;
        }
        let pos = unsafe { coords(hook, ped) };
        // Under the map: nothing under the feet.
        if pos[2] < progress::LOWEST || unsafe { ground_from(hook, pos, pos[2] + HEAD_ROOM) }.is_none() {
            progress::clear_snapshot();
            return;
        }
        let snapshot = Progress {
            pos: Some(pos),
            heading: Some(unsafe { heading(hook, ped) }),
            health: Some(unsafe { health(hook, ped) }),
            armor: Some(unsafe { armour(hook, ped) }),
            weapons: self.carried.clone(),
            current: unsafe { weapon_of(hook, ped) },
            lead: crate::lead::now(),
        };
        progress::set_snapshot(snapshot, now);
    }

    /// A few more weapons of the list looked for; a sweep done is what the player carries.
    unsafe fn scan(&mut self, hook: &Hook, ped: Entity) {
        let valid = match &self.valid {
            Some(valid) => valid,
            None => {
                let valid: Vec<u32> = self
                    .list
                    .iter()
                    .copied()
                    .filter(|w| unsafe { cell(hook, nid::IS_WEAPON_VALID, &[u64::from(*w)]) } & 0xFF != 0)
                    .collect();
                // A build that knows none of them: look for all (HAS_PED_GOT_WEAPON says no).
                self.valid = Some(if valid.is_empty() { self.list.clone() } else { valid });
                return;
            }
        };
        if valid.is_empty() {
            return;
        }
        let [a, b] = ped.cells();
        for _ in 0..SCAN_A_PASS {
            let w = valid[self.scan_at % valid.len()];
            if unsafe { cell(hook, nid::HAS_PED_GOT_WEAPON, &[a, b, u64::from(w), 0, 0]) } & 0xFF != 0 {
                let kind = unsafe { cell(hook, id::GET_PED_AMMO_TYPE, &[a, b, u64::from(w)]) } as u32;
                let ammo = if kind == 0 { 0 } else { (unsafe { cell(hook, nid::GET_PED_AMMO_BY_TYPE, &[a, b, u64::from(kind)]) }) as u32 as i32 };
                if self.found.len() < progress::WEAPONS {
                    self.found.push(Weapon { id: w, ammo: ammo.clamp(0, progress::AMMO_MOST) });
                }
            }
            self.scan_at += 1;
            if self.scan_at.is_multiple_of(valid.len()) {
                self.carried = std::mem::take(&mut self.found);
                self.scan_at = 0;
                break;
            }
        }
    }

    unsafe fn restore_step(
        &mut self,
        hook: &Hook,
        shared: &Shared,
        spawner: &mut create::Spawner,
        perks: &mut perks_act::PerksAct,
        ped: Entity,
        now: Instant,
    ) {
        match self.restore.take() {
            None => {
                let status = shared.status();
                if !status.in_world || status.account.preview.active || perks.busy() || unsafe { dead_or_dying(hook, ped) } {
                    return;
                }
                // The server sends the player to its spawn (an answer to `spawn_point`).
                if let Some(at) = progress::take_spawn_to() {
                    unsafe { self.go_to_spawn(hook, perks, ped, at, now) };
                    return;
                }
                // A first entry with nothing kept: single player's weapons go first.
                if progress::take_strip() {
                    log_line(hook, "progress: nothing kept here: single player's weapons taken off");
                    self.restore = Some(Restore::Strip { round: 0, next: now });
                    return;
                }
                // What was kept (or the start weapons) next; then, with no place kept, the spawn.
                if let Some(p) = progress::take_restore() {
                    unsafe { self.start_restore(hook, perks, ped, p, now) };
                    return;
                }
                // Nothing kept, or no account: to the spawn, asked of the server (it allows the jump).
                if progress::take_want_spawn() {
                    if progress::ask_spawn() {
                        log_line(hook, "progress: no place kept here: to the spawn point");
                        self.restore = Some(Restore::AskedSpawn { since: now });
                    } else {
                        progress::restored();
                    }
                }
            }
            Some(Restore::Place(p)) => match perks.take_restored() {
                None => self.restore = Some(Restore::Place(p)),
                Some(outcome) => {
                    if let Err(why) = outcome {
                        // A bad place: the spawn instead (the rest still comes back).
                        log_line(hook, &format!("progress: the place was not put back ({why}): to the spawn point"));
                        progress::ask_spawn();
                    }
                    self.restore = Some(Restore::Rest { p, next: 0 });
                }
            },
            Some(Restore::Strip { round, next }) => {
                if now < next {
                    self.restore = Some(Restore::Strip { round, next });
                    return;
                }
                let [a, b] = ped.cells();
                if round == 0 {
                    unsafe { call(hook, nid::REMOVE_ALL_PED_AMMO, &[a, b]) };
                    // Health full, no armour: what a new player starts with.
                    let most = unsafe { cell(hook, nid::GET_ENTITY_MAX_HEALTH, &[a, b, 0]) } as u32 as i32;
                    if most > 0 {
                        unsafe { set_health(hook, ped, most) };
                    }
                    unsafe { set_armour_value(hook, ped, 0.0) };
                }
                for class in CARRY_CLASSES {
                    unsafe { call(hook, nid::REMOVE_PED_WEAPONS_OF_TYPE, &[a, b, class, 0]) };
                }
                if round + 1 < STRIP_ROUNDS {
                    self.restore = Some(Restore::Strip { round: round + 1, next: now + Duration::from_millis(250) });
                } else {
                    // What is carried is looked for again from the start.
                    self.found.clear();
                    self.carried.clear();
                    self.scan_at = 0;
                }
            }
            Some(Restore::AskedSpawn { since }) => match progress::take_spawn_to() {
                Some(at) => unsafe { self.go_to_spawn(hook, perks, ped, at, now) },
                None if now.duration_since(since) > SPAWN_WAIT => {
                    log_line(hook, "progress: the server sent no spawn point");
                    progress::restored();
                }
                None => self.restore = Some(Restore::AskedSpawn { since }),
            },
            Some(Restore::SpawnTravel(at)) => match perks.take_restored() {
                None => self.restore = Some(Restore::SpawnTravel(at)),
                Some(outcome) => {
                    if let Err(why) = outcome {
                        log_line(hook, &format!("progress: no ground found at the spawn point ({why})"));
                    } else {
                        let (spot, h, how) = unsafe { spawn_spot(hook, ped, at, progress::spawn()) };
                        unsafe {
                            place(hook, ped, spot);
                            let [a, b] = ped.cells();
                            call(hook, id::SET_ENTITY_HEADING, &[a, b, u64::from(h.to_bits())]);
                        }
                        log_line(hook, &format!("progress: at the spawn point ({how})"));
                    }
                    progress::restored();
                }
            },
            Some(Restore::Rest { p, next }) => {
                let [a, b] = ped.cells();
                if next == 0 {
                    if let Some(hp) = p.health {
                        let most = unsafe { cell(hook, nid::GET_ENTITY_MAX_HEALTH, &[a, b, 0]) } as u32 as i32;
                        unsafe { set_health(hook, ped, if most > 0 { hp.min(most) } else { hp }) };
                    }
                    if let Some(ar) = p.armor.filter(|ar| *ar > 0) {
                        unsafe { set_armour(hook, ped, ar) };
                    }
                }
                if let Some(w) = p.weapons.get(next) {
                    unsafe { give_weapon(hook, spawner, ped, *w) };
                    self.restore = Some(Restore::Rest { next: next + 1, p });
                    return;
                }
                if p.current != 0 {
                    unsafe { call(hook, id::SET_CURRENT_PED_WEAPON, &[a, b, u64::from(p.current), 1, 0, 0, 0, 0]) };
                }
                log_line(
                    hook,
                    &format!(
                        "progress: put back ({} weapons{}{})",
                        p.weapons.len(),
                        if p.health.is_some() { ", health" } else { "" },
                        if p.armor.is_some_and(|a| a > 0) { ", armour" } else { "" }
                    ),
                );
                // The server says it itself once the player is back, when it kept a `progress`.
                if p.pos.is_some() && !progress::server_says_back() {
                    crate::chat::local("info", "Вы там, где вышли", "Ваше место, здоровье и оружие сохранены на сервере.");
                }
                progress::restored();
            }
        }
    }
}

impl ProgressAct {
    /// What was kept put back: the place first (`perks_act`'s exact teleport), then the rest; a
    /// first sign-in's start weapons have no place.
    unsafe fn start_restore(&mut self, hook: &Hook, perks: &mut perks_act::PerksAct, ped: Entity, p: Progress, now: Instant) {
        match p.pos {
            Some(at) if unsafe { perks.restore_place(hook, ped, at, true, p.heading, now) } => {
                log_line(hook, "progress: putting the player back where they left");
                self.restore = Some(Restore::Place(p));
            }
            _ => self.restore = Some(Restore::Rest { p, next: 0 }),
        }
    }

    /// To where the server sent the player: the ground found there first (`perks_act`), then a
    /// spot near it that is clear ([`spawn_spot`]).
    unsafe fn go_to_spawn(&mut self, hook: &Hook, perks: &mut perks_act::PerksAct, ped: Entity, at: SpawnAt, now: Instant) {
        let p = [at.x, at.y, at.z.unwrap_or(0.0)];
        if unsafe { perks.restore_place(hook, ped, p, false, None, now) } {
            self.restore = Some(Restore::SpawnTravel(at));
        } else {
            progress::restored();
        }
    }
}

/// A small random number generator (xorshift), seeded from the clock: where around the spawn.
struct Dice(u64);

impl Dice {
    fn new() -> Dice {
        let seed = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(1, |d| d.as_nanos() as u64);
        Dice(seed | 1)
    }

    /// 0..1.
    fn next(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 40) as f32 / (1u64 << 24) as f32
    }
}

/// The lowest surface under `(x, y)` from the topmost down (a roof, a canopy, then the ground
/// under them), at most 15 m below the topmost.
unsafe fn lowest_surface(hook: &Hook, x: f32, y: f32) -> Option<f32> {
    let top = unsafe { ground_from(hook, [x, y, 0.0], SKY) }?;
    let mut g = top;
    for _ in 0..4 {
        match unsafe { ground_from(hook, [x, y, 0.0], g - 0.6) } {
            Some(n) if n < g - 1.5 && n > top - 15.0 => g = n,
            _ => break,
        }
    }
    Some(g)
}

/// The surface under `(x, y)` near the spawn's height `level` (the server's z): asked for from
/// [`SPAWN_LEVEL_SLACK`] over it, and none when it is lower still (a cellar, a hole). A roof over
/// the spawn's street is so never taken for its ground.
unsafe fn surface_near(hook: &Hook, x: f32, y: f32, level: f32) -> Option<f32> {
    near_level(unsafe { ground_from(hook, [x, y, 0.0], level + SPAWN_LEVEL_SLACK) }, level)
}

/// A surface `found` taken only within [`SPAWN_LEVEL_SLACK`] of `level`.
fn near_level(found: Option<f32>, level: f32) -> Option<f32> {
    found.filter(|z| (z - level).abs() <= SPAWN_LEVEL_SLACK)
}

/// How far from the server's spawn height the ground there may be, m.
const SPAWN_LEVEL_SLACK: f32 = 3.0;

/// Whether a player can stand at `(x, y)` on `z`: nothing at the chest 0.5 m around (a wall, a
/// car, a fence), nothing over the head; `sky`: nothing over it at all (outdoors).
unsafe fn standable(hook: &Hook, ped: Entity, x: f32, y: f32, z: f32, sky: bool) -> bool {
    let chest = z + 1.0;
    for i in 0..8 {
        let a = i as f32 * std::f32::consts::FRAC_PI_4;
        let to = [x + 0.5 * a.cos(), y + 0.5 * a.sin(), chest];
        if unsafe { probe(hook, [x, y, chest], to, ped) }.is_some() {
            return false;
        }
    }
    let over = if sky { 25.0 } else { 2.0 };
    unsafe { probe(hook, [x, y, z + 0.3], [x, y, z + over], ped) }.is_none()
}

/// Where at the spawn the player stands, its heading (away from the spawn's centre, the house)
/// and how it was chosen: the point the server gave, else random points within the spawn's
/// radius (outdoors first), else the centre. With the server's height, the ground is looked for
/// near it (a roof over it is no spawn); without, from the topmost surface down.
unsafe fn spawn_spot(hook: &Hook, ped: Entity, at: SpawnAt, spawn: Option<progress::Spawn>) -> ([f32; 3], f32, &'static str) {
    let (centre, radius) = spawn.as_ref().map_or(([at.x, at.y], 2.0), |s| (s.center, s.radius.max(1.0)));
    let mut dice = Dice::new();
    let mut points = vec![(at.x, at.y)];
    for _ in 0..SPAWN_TRIES {
        let (a, r) = (dice.next() * std::f32::consts::TAU, radius * dice.next().sqrt());
        points.push((centre[0] + r * a.cos(), centre[1] + r * a.sin()));
    }
    let facing = |x: f32, y: f32| {
        let (dx, dy) = (x - centre[0], y - centre[1]);
        if dx * dx + dy * dy < 0.25 { None } else { Some((-dx).atan2(dy)) }
    };
    let here = unsafe { heading(hook, ped) };
    let level = at.z.or(spawn.as_ref().and_then(|s| s.z));
    let surface = |x: f32, y: f32| match level {
        Some(level) => unsafe { surface_near(hook, x, y, level) },
        None => unsafe { lowest_surface(hook, x, y) },
    };
    for (sky, how) in [(true, "outdoors"), (false, "under a roof")] {
        for (i, &(x, y)) in points.iter().enumerate() {
            let Some(z) = surface(x, y) else { continue };
            if unsafe { standable(hook, ped, x, y, z, sky) } {
                let how = if i == 0 { if sky { "the server's point" } else { "the server's point, under a roof" } } else { how };
                return ([x, y, z + 1.0], facing(x, y).unwrap_or(here), how);
            }
        }
    }
    let z = surface(centre[0], centre[1]).or(level).unwrap_or_else(|| unsafe { coords(hook, ped) }[2] - 1.0);
    ([centre[0], centre[1], z + 1.0], here, "the centre: no clear spot found")
}

impl ProgressAct {
    /// LinkoArts: a first sign-in reveals the whole pause map (everyone starts the same), a few
    /// milliseconds of it a pass. The online profile's save keeps it; single player's is apart.
    unsafe fn reveal_step(&mut self, hook: &Hook, shared: &Shared, now: Instant) {
        if self.reveal.is_none() {
            if !shared.status().in_world || !progress::take_reveal() {
                return;
            }
            self.reveal = Some(([MAP_X.0, MAP_Y.0], now));
        }
        let Some(([mut x, mut y], since)) = self.reveal else { return };
        let until = Instant::now() + FOW_BUDGET;
        let mut sent = 0u32;
        while y <= MAP_Y.1 {
            let [xy, z] = pack([x, y, 0.0]);
            unsafe { call(hook, SET_MINIMAP_FOW_REVEAL_COORDINATE, &[xy, z, FOG_MAP]) };
            x += FOW_STEP;
            if x > MAP_X.1 {
                x = MAP_X.0;
                y += FOW_STEP;
            }
            sent += 1;
            if sent.is_multiple_of(64) && Instant::now() >= until {
                self.reveal = Some(([x, y], since));
                return;
            }
        }
        unsafe { call(hook, SET_MINIMAP_FOW_SHOULD_UPDATE, &[1, FOG_MAP]) };
        log_line(hook, &format!("progress: the map revealed in {:.1} s", now.duration_since(since).as_secs_f32()));
        self.reveal = None;
    }

    /// LinkoArts: on a server with accounts, the game's money is the server's $ (`crate::money`):
    /// set when a new amount came, read once a second; spent kept to send, more put back.
    unsafe fn money_step(&mut self, hook: &Hook, shared: &Shared, ped: Entity, now: Instant) {
        if now < self.next_money {
            return;
        }
        self.next_money = now + MONEY_EVERY;
        let cfg = CONFIG.get();
        let status = shared.status();
        let accounts = status.account.welcome.as_ref().is_some_and(|w| w.accounts != crate::account::Accounts::Off);
        let active = cfg.is_none_or(|c| c.money_sync) && status.connected && accounts && status.account.signed.is_some();
        if !active {
            if self.money_on {
                self.money_on = false;
                crate::money::reset();
                (self.bank_floor, self.stash_floor, self.bank_said) = (0, 0, false);
            }
            return;
        }
        self.money_on = true;
        if !status.in_world || !crate::money::following() || unsafe { dead_or_dying(hook, ped) } {
            return;
        }
        if !unsafe { self.wallet.usable() } {
            if !self.wallet_said {
                self.wallet_said = true;
                log_line(hook, &format!("money: the game's money cannot be set here ({})", self.wallet.why()));
            }
            return;
        }
        if let Some(target) = crate::money::take_apply(now) {
            unsafe { self.set_money(hook, target, "the server's") };
            return;
        }
        let Some(b) = (unsafe { self.wallet.balances() }) else { return };
        // LinkoArts: money of the game's the server does not see, held at its least: the stash on
        // our servers, the bank too on an RP server (the server's is the account there).
        if let Some(zero) = crate::money::held_cut(true, b.stash, self.stash_floor) {
            match unsafe { self.wallet.set_stash(zero) } {
                Ok(left) => {
                    self.stash_floor = left;
                    log_line(hook, &format!("money: the game's stash (${}) emptied (${left} left): on our servers money is the server's", b.stash));
                }
                Err(e) => {
                    self.stash_floor = b.stash;
                    log_line(hook, &format!("money: the game's stash (${}) not emptied ({e})", b.stash));
                }
            }
            return;
        }
        if let Some(zero) = crate::money::held_cut(crate::rp::is_rp(), b.bank, self.bank_floor) {
            match unsafe { self.wallet.set_bank(zero) } {
                Ok(left) => {
                    self.bank_floor = left;
                    log_line(hook, &format!("money: the game's bank (${}) emptied (${left} left): on an RP server the bank is the server's", b.bank));
                }
                Err(e) if !self.bank_said => {
                    self.bank_said = true;
                    log_line(hook, &format!("money: the game's bank (${}) not emptied ({e})", b.bank));
                }
                Err(_) => {}
            }
            return;
        }
        // LinkoArts: an RP server's bank is its own account: the game's is not counted there.
        let bank = if crate::rp::is_rp() { 0 } else { b.bank };
        match crate::money::observe(b.cash + bank) {
            crate::money::Seen::Same | crate::money::Seen::Spent(_) => {}
            crate::money::Seen::Over(back) => unsafe { self.set_money(hook, back, "more than the server's, put back to") },
        }
    }

    /// The game's money made `target`: pocket cash up to [`crate::money::POCKET`], the rest in the
    /// bank (no amount is cut).
    unsafe fn set_money(&mut self, hook: &Hook, target: i64, why: &str) {
        // LinkoArts: on an RP server the server's `cash` is the pocket (up to its limit, topped up
        // after each spend); its bank is the server's own, the game's is left alone.
        if crate::rp::is_rp() {
            let cash = match unsafe { self.wallet.set_cash(target.clamp(1, wallet::WALLET_CAP)) } {
                Ok(cash) => cash,
                Err(e) => {
                    log_line(hook, &format!("money: pocket cash not set ({e})"));
                    unsafe { self.wallet.balances() }.map_or(0, |b| b.cash)
                }
            };
            crate::money::applied(cash);
            let kept = (target - cash).max(0);
            let hud = unsafe { self.wallet.post_hud() };
            log_line(hook, &format!("money: {why} ${target} (RP cash): pocket ${cash}{}; HUD told {hud}", if kept > 0 { format!(", ${kept} tops the pocket up") } else { String::new() }));
            return;
        }
        let (pocket, _) = crate::money::split(target);
        let cash = match unsafe { self.wallet.set_cash(pocket) } {
            Ok(cash) => cash,
            Err(e) => {
                log_line(hook, &format!("money: pocket cash not set ({e})"));
                unsafe { self.wallet.balances() }.map_or(0, |b| b.cash)
            }
        };
        let (cash, bank) = match unsafe { self.wallet.set_bank((target - cash).max(0)) } {
            Ok(bank) => (cash, bank),
            Err("no_bank_item") => {
                // No BuckMe in this save (the online base has none): the pocket holds up to its
                // limit, the rest stays on the server and tops the pocket up after each spend.
                let cash = unsafe { self.wallet.set_cash(target.clamp(1, wallet::WALLET_CAP)) }.unwrap_or(cash);
                (cash, 0)
            }
            Err(e) => {
                log_line(hook, &format!("money: bank not set ({e})"));
                (cash, unsafe { self.wallet.balances() }.map_or(0, |b| b.bank))
            }
        };
        crate::money::applied(cash + bank);
        let kept = (target - cash - bank).max(0);
        // LinkoArts: the HUD told, as the game's own wallet-changed handler tells it.
        let hud = unsafe { self.wallet.post_hud() };
        log_line(
            hook,
            &format!(
                "money: {why} ${target}: pocket ${cash}, bank ${bank}{}; HUD told {hud}",
                if kept > 0 { format!(", ${kept} kept on the server (tops the pocket up)") } else { String::new() }
            ),
        );
    }
}

/// The armour: vital 1, while the ped has a max for it.
pub(super) unsafe fn armour(hook: &Hook, ped: Entity) -> i32 {
    let [a, b] = ped.cells();
    let max = f32::from_bits(unsafe { cell(hook, nid::VI_GET_PED_VITAL_MAX, &[a, b, ARMOUR_VITAL]) } as u32);
    if max.is_nan() || max <= 0.0 {
        return 0;
    }
    let now = f32::from_bits(unsafe { cell(hook, nid::VI_GET_PED_VITAL, &[a, b, ARMOUR_VITAL]) } as u32);
    if now.is_finite() { now.round().clamp(0.0, progress::ARMOR_MOST as f32) as i32 } else { 0 }
}

/// Armour back on: the player's armour profile (which gives vital 1 a max where it can), then
/// the value. A ped the profile gives no max to (it needs a vest) gets none: said in the log.
pub(super) unsafe fn set_armour(hook: &Hook, ped: Entity, value: i32) {
    let [a, b] = ped.cells();
    let max = |hook: &Hook| f32::from_bits(unsafe { cell(hook, nid::VI_GET_PED_VITAL_MAX, &[a, b, ARMOUR_VITAL]) } as u32);
    if max(hook).is_nan() || max(hook) <= 0.0 {
        unsafe { call(hook, nid::ARMOUR_PROFILE, &[a, b, u64::from(crate::model::joaat("standard_player_armour"))]) };
    }
    let most = max(hook);
    if most.is_nan() || most <= 0.0 {
        log_line(hook, "progress: no armour put back (this character has no vest on)");
        return;
    }
    let v = (value as f32).min(most);
    unsafe { call(hook, nid::VI_SET_PED_VITAL, &[a, b, u64::from(v.to_bits()), ARMOUR_VITAL]) };
}

/// The armour vital set as it is (0: none), where the ped has a max for it.
unsafe fn set_armour_value(hook: &Hook, ped: Entity, value: f32) {
    let [a, b] = ped.cells();
    let max = f32::from_bits(unsafe { cell(hook, nid::VI_GET_PED_VITAL_MAX, &[a, b, ARMOUR_VITAL]) } as u32);
    if max > 0.0 {
        unsafe { call(hook, nid::VI_SET_PED_VITAL, &[a, b, u64::from(value.min(max).to_bits()), ARMOUR_VITAL]) };
    }
}

/// One weapon back with its ammo (the game's own item give, as a puppet's gun is given).
pub(super) unsafe fn give_weapon(hook: &Hook, spawner: &mut create::Spawner, ped: Entity, w: Weapon) {
    let [a, b] = ped.cells();
    let had = unsafe { cell(hook, nid::HAS_PED_GOT_WEAPON, &[a, b, u64::from(w.id), 0, 0]) } & 0xFF != 0;
    if !had && let Err(why) = spawner.give(hook, ped, w.id) {
        log_line(hook, &format!("progress: weapon 0x{:08X} not given ({why})", w.id));
        return;
    }
    let kind = unsafe { cell(hook, id::GET_PED_AMMO_TYPE, &[a, b, u64::from(w.id)]) } as u32;
    if kind != 0 {
        unsafe { call(hook, nid::SET_PED_AMMO_BY_TYPE, &[a, b, u64::from(kind), w.ammo.max(0) as u64, 0]) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_dice_stay_in_zero_to_one_and_vary() {
        let mut dice = Dice::new();
        let rolls: Vec<f32> = (0..1000).map(|_| dice.next()).collect();
        assert!(rolls.iter().all(|r| (0.0..1.0).contains(r)));
        assert!(rolls.iter().any(|r| *r < 0.1) && rolls.iter().any(|r| *r > 0.9));
    }

    #[test]
    fn the_spawn_is_on_the_ground_near_the_servers_height_not_a_roof() {
        // The owner's test: the street at z 2.9, a house's roof over a random point at 11.2.
        assert_eq!(near_level(Some(2.9), 2.9), Some(2.9));
        assert_eq!(near_level(Some(11.2), 2.9), None, "a roof is no spawn");
        assert_eq!(near_level(Some(5.8), 2.9), Some(5.8), "a porch, steps: still the street's");
        assert_eq!(near_level(Some(-0.5), 2.9), None, "a cellar, a hole");
        assert_eq!(near_level(None, 2.9), None);
    }

    #[test]
    fn kerosenes_weapon_list_reads_whole() {
        let list = weapon_hashes();
        assert!(list.len() > 250, "{}", list.len());
        assert!(list.contains(&0x7D03_1916));
        assert!(list.iter().all(|w| *w != 0));
    }
}
