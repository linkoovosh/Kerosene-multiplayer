//! LinkoArts: the RP server's knockout, hospital and admin jail in the game (`crate::rp`).
//!
//! * The game's death is not let through: the player is raised where they fell the moment the
//!   game says they are dead (`RESURRECT_PED`: in place, no «Wasted», no hospital of the game's;
//!   checked in game 14.12), and laid down (`Ground Passedout`), frozen, unhurt and with empty
//!   hands until the server raises them (a medic) or sends them to a hospital.
//! * The admin jail: out of its circle, the player is taken back to its middle.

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
/// A medic's patient gets up with this much of their health.
const REVIVED_SHARE: f32 = 0.6;

#[derive(Default)]
pub(super) struct RpAct {
    /// This player is laid down (and frozen, unhurt), and when it is next checked.
    lying: Option<Instant>,
    raised_at: Option<Instant>,
    /// A hospital still to be taken to (something else was moving the player).
    hospital: Option<[f32; 3]>,
    next_jail: Option<Instant>,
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
            return;
        }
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

    /// The admin jail: out of its circle, back to its middle.
    unsafe fn jail(&mut self, hook: &Hook, perks: &mut perks_act::PerksAct, ped: Entity, now: Instant) {
        if self.next_jail.is_some_and(|at| now < at) {
            return;
        }
        self.next_jail = Some(now + JAIL_EVERY);
        let Some(jail) = crate::rp::jail_now(now) else { return };
        let at = unsafe { coords(hook, ped) };
        let d = ((at[0] - jail.p[0]).powi(2) + (at[1] - jail.p[1]).powi(2)).sqrt();
        if d > jail.r && unsafe { perks.restore_place(hook, ped, jail.p, false, None, now) } {
            log_line(hook, &format!("rp: back into the jail ({d:.0} m out of {:.0})", jail.r));
        }
    }
}

unsafe fn heal(hook: &Hook, ped: Entity, share: f32) {
    let [a, b] = ped.cells();
    let max = unsafe { cell(hook, GET_PED_MAX_HEALTH, &[a, b]) } as u32 as i32;
    let max = if max > 0 { max } else { 200 };
    unsafe { set_health(hook, ped, ((max as f32) * share).round() as i32) };
}
