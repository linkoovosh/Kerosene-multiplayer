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
/// «Ground Passedout (Female, Male)»: Kerosene's scenario list, `Lying Down`.
const LIE_DOWN: u64 = 0x25AB_A0AF;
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
fn mark_style(kind: &str) -> (&'static str, Option<&'static str>) {
    match kind {
        "job" => ("blip_style_objective", None),
        "taxi" | "taxi_call" => ("blip_style_activity", Some("blip_taxi")),
        "police" => ("blip_style_cop_persistent", None),
        "jail" => ("blip_style_cop_persistent", Some("blip_lock")),
        "ems" => ("blip_style_friendly", None),
        "home" => ("blip_style_safehouse", None),
        "rent" | "property" => ("blip_style_store", None),
        "garage" => ("blip_style_personal_vehicle", Some("blip_car")),
        "bank" => ("blip_style_store", Some("blip_cash")),
        "shop" => ("blip_style_store", None),
        "place" => ("blip_style_activity", None),
        _ => ("blip_style_waypoint", None),
    }
}
/// A blip's icon in place of its style's own (Kerosene's `blips::setIcon`).
const SET_BLIP_SPRITE: u64 = 0xF812_ADA3_8B08_B2CD;
const MARKS_EVERY: Duration = Duration::from_millis(500);
/// In handcuffs (`crate::rpcity`): the game's own cuffs flag, and no car, no weapon, no fight.
const CUFF_PED: u64 = 0x6918_2E8B_867E_FC85;
const UNCUFF_PED: u64 = 0x7078_03B0_98BF_90D3;
const SET_ENABLE_HANDCUFFS: u64 = 0x2A9A_BD05_20E5_074A;
const CUFF_CONTROLS: [&str; 6] = ["INPUT_ENTER", "INPUT_VEH_ENTER", "INPUT_ATTACK", "INPUT_AIM", "INPUT_MELEE_ATTACK", "INPUT_JUMP"];

#[derive(Default)]
pub(super) struct RpAct {
    /// This player is laid down (and frozen, unhurt), and when it is next checked.
    lying: Option<Instant>,
    raised_at: Option<Instant>,
    /// A hospital still to be taken to (something else was moving the player).
    hospital: Option<[f32; 3]>,
    next_jail: Option<Instant>,
    /// The jail this player is in (to see one begin and end), and its ground once stood on.
    jailed: Option<crate::rp::Jail>,
    jail_floor: Option<f32>,
    jail_moved: bool,
    controls: Vec<u64>,
    /// What is marked on the map (`crate::rp::marks`), each with its blip, and when it is next looked at.
    marks: Vec<((&'static str, [f32; 2], String), u32)>,
    next_marks: Option<Instant>,
    /// In handcuffs: the game's flag is set; the controls cut off.
    cuffed: bool,
    cuff_controls: Vec<u64>,
}

/// Lays a ped down where it is: the passed-out scenario, with empty hands.
pub(super) unsafe fn lie_down(hook: &Hook, ped: Entity) {
    let [a, b] = ped.cells();
    unsafe {
        call(hook, id::SET_CURRENT_PED_WEAPON, &[a, b, UNARMED, 1, 0, 0, 0, 0]);
        call(hook, TASK_START_SCENARIO_IN_PLACE_HASH, &[a, b, LIE_DOWN, (-1i64) as u64, 1, 0, u64::from((-1.0f32).to_bits()), 0]);
    }
}

/// Whether a ped is still lying (in a scenario).
pub(super) unsafe fn lying(hook: &Hook, ped: Entity) -> bool {
    let [a, b] = ped.cells();
    (unsafe { cell(hook, id::IS_PED_USING_ANY_SCENARIO, &[a, b]) } & 0xFF) != 0
}

/// Back on its feet.
pub(super) unsafe fn get_up(hook: &Hook, ped: Entity) {
    let [a, b] = ped.cells();
    unsafe { call(hook, id::CLEAR_PED_TASKS_IMMEDIATELY, &[a, b, 0, 0]) };
}

impl RpAct {
    /// The marks on the map (`crate::rp::marks`): when they change, the old taken away and the new put.
    unsafe fn mark(&mut self, hook: &Hook, now: Instant) {
        if self.next_marks.is_some_and(|at| now < at) {
            return;
        }
        self.next_marks = Some(now + MARKS_EVERY);
        let want = crate::rp::marks(now);
        if want.len() == self.marks.len() && want.iter().zip(&self.marks).all(|(w, (m, _))| w == m) {
            return;
        }
        unsafe { self.unmark(hook) };
        for m in want {
            let [xy, z] = pack([m.1[0], m.1[1], 0.0]);
            let (style, icon) = mark_style(m.0);
            let style = u64::from(crate::model::joaat(style));
            let blip = unsafe { cell(hook, BLIP_ADD_FOR_COORDS, &[style, xy, z]) } as u32;
            let there = blip != 0 && unsafe { cell(hook, DOES_BLIP_EXIST, &[u64::from(blip)]) } & 0xFF != 0;
            if there && let Some(icon) = icon {
                unsafe { call(hook, SET_BLIP_SPRITE, &[u64::from(blip), u64::from(crate::model::joaat(icon)), 0]) };
            }
            log_line(hook, &format!("rp: marked on the map: {} {} ({:.0} {:.0}): {}", m.0, m.2, m.1[0], m.1[1], if there { "shown" } else { "not shown" }));
            self.marks.push((m, if there { blip } else { 0 }));
        }
    }

    unsafe fn unmark(&mut self, hook: &Hook) {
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
        if unsafe { vehicle_in(hook, ped) }.is_some() {
            unsafe { get_up(hook, ped) };
        }
    }

    pub(super) unsafe fn tick(&mut self, hook: &Hook, perks: &mut perks_act::PerksAct, ped: Entity, now: Instant) {
        if !ped.valid() {
            return;
        }
        if !crate::rp::is_rp() {
            // Off an RP server (or it went away): nothing held.
            if self.lying.is_some() {
                unsafe { self.stand(hook, ped, None) };
            }
            self.hospital = None;
            unsafe { self.unmark(hook) };
            if self.cuffed {
                unsafe { self.cuffs(hook, ped) };
            }
            return;
        }
        unsafe { self.mark(hook, now) };
        unsafe { self.cuffs(hook, ped) };
        // The game's death: a knockout instead.
        if unsafe { dead_or_dying(hook, ped) } && self.raised_at.is_none_or(|at| now >= at + RAISE_EVERY) && crate::rp::fell(now) {
            self.raised_at = Some(now);
            let [a, b] = ped.cells();
            unsafe { call(hook, RESURRECT_PED, &[a, b]) };
            self.lying = None;
            log_line(hook, &format!("rp: knocked out (raised in place: dead {})", unsafe { dead_or_dying(hook, ped) }));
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
            if unsafe { perks.restore_place(hook, ped, p, false, None, now) } {
                self.hospital = None;
                unsafe { heal(hook, ped, 1.0) };
                log_line(hook, "rp: taken to a hospital");
            }
            return;
        }
        if crate::rp::is_down() {
            match self.lying {
                None => {
                    let [a, b] = ped.cells();
                    unsafe {
                        get_up(hook, ped);
                        call(hook, id::SET_ENTITY_INVINCIBLE, &[a, b, 1]);
                        lie_down(hook, ped);
                        call(hook, id::FREEZE_ENTITY_POSITION, &[a, b, 1]);
                    }
                    self.lying = Some(now + LIE_EVERY);
                }
                Some(at) if now >= at => {
                    if !unsafe { lying(hook, ped) } {
                        unsafe { lie_down(hook, ped) };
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
        unsafe { self.jail(hook, perks, ped, now) };
    }

    /// Up again; `heal`: with that share of the full health.
    unsafe fn stand(&mut self, hook: &Hook, ped: Entity, heal_to: Option<f32>) {
        let [a, b] = ped.cells();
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
        if jail.is_some() {
            unsafe { self.hold(hook, ped) };
        }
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
}
