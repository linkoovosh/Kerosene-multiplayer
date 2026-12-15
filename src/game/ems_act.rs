//! LinkoArts: EMS deeper in the game (`crate::rpems`, server `ems.rs`).
//!
//! * **Hurts**: the player's health is watched; a drop is told to the server as `hurt {cause, part,
//!   pct}`. The cause from what the game says of that moment (on fire, in or hit by a car, falling,
//!   hit by a ped — a shot when it takes much at once), the part from the bone last hit
//!   (`GET_PED_LAST_DAMAGE_BONE`, RAGE's skeleton tags: to check in game; unknown: by the cause).
//! * **Effects** of what the server keeps (`injury`): a limp — no sprint (`limp 1`) or a walk only
//!   (`limp 2`, a broken leg: `SET_PED_MAX_MOVE_BLEND_RATIO` each frame, the move rate slowed, sprint
//!   and jump off); a broken arm — the aim shakes; blood lost or a concussion — the view blurs (the
//!   camera's motion blur each frame and the drunk shake). All of RDR2's and GTA V's names on
//!   1.0.2.1, their layouts to check in game: one that does nothing hurts nothing.
//! * The server's lines (`ems_treating`, a heavy bleeding) in the corner of the screen.

use super::*;

const GET_PED_MAX_HEALTH: u64 = 0x17CD_B10C_B8FF_5BE9;
const IS_ENTITY_ON_FIRE: u64 = 0x31DA_83C1_E428_3C8E;
const IS_ENTITY_BEING_DAMAGED_BY_FIRE: u64 = 0x2308_366D_5BBA_BA6D;
const HAS_ENTITY_BEEN_DAMAGED_BY_ANY_VEHICLE: u64 = 0x219A_3BDC_96A2_83D9;
const HAS_ENTITY_BEEN_DAMAGED_BY_ANY_PED: u64 = 0xD2AD_2781_66CB_163B;
const CLEAR_ENTITY_LAST_DAMAGE_ENTITY: u64 = 0xB231_02F0_44E6_5382;
const IS_PED_RAGDOLL: u64 = 0xA7E3_A4AA_B81B_1688;
const GET_PED_LAST_DAMAGE_BONE: u64 = 0x4261_5B63_28A6_9F09;
const SET_PED_MAX_MOVE_BLEND_RATIO: u64 = 0xBD88_2D14_6BFE_0D2D;
const CLEAR_PED_MAX_MOVE_BLEND_RATIO: u64 = 0x213B_0A1D_34B2_79B2;
const SET_PED_MOVE_RATE_OVERRIDE: u64 = 0x5AF5_C62E_F7A4_07F0;
const CLEAR_PED_MOVE_RATE_OVERRIDE: u64 = 0xA61F_8F08_4BE6_748A;
const DISABLE_CONTROL_ACTION: u64 = 0xF863_0943_0166_4992;
const SET_GAMEPLAY_CAM_MAX_MOTION_BLUR_STRENGTH_THIS_UPDATE: u64 = 0xE43A_0FAF_D2A6_321A;
const SHAKE_GAMEPLAY_CAM: u64 = 0xAFAD_FAD6_264C_E4B9;
const STOP_GAMEPLAY_CAM_SHAKING: u64 = 0x6F04_9A06_1F21_BC2D;
const IS_AIM_CAM_ACTIVE: u64 = 0x46F6_1F88_9670_BA90;
/// No sprint, no jump with a broken leg (RAGE's input names, as `rp_act`'s jail).
const LIMP_CONTROLS: [&str; 2] = ["INPUT_SPRINT", "INPUT_JUMP"];
/// The move blend: a walk, a run (RDR2's and GTA V's scale: 1 walk, 2 run, 3 sprint).
const WALK: f32 = 1.0;
const RUN: f32 = 2.0;
/// Health checked this often; a drop smaller than this many points is noise (regeneration back and forth).
const WATCH_EVERY: Duration = Duration::from_millis(100);
const MIN_DROP: i32 = 2;
/// Lines in the corner at most this often.
const LINE_EVERY: Duration = Duration::from_secs(2);

#[derive(Default)]
pub(super) struct EmsAct {
    last_hp: Option<i32>,
    next_watch: Option<Instant>,
    limp_on: bool,
    shake: Option<&'static str>,
    controls: Vec<u64>,
    next_line: Option<Instant>,
    logged_bone: bool,
    /// Falling or in a ragdoll lately (a fall's hurt comes on landing).
    fell_at: Option<Instant>,
}

impl EmsAct {
    pub(super) unsafe fn tick(&mut self, hook: &Hook, ped: Entity, now: Instant) {
        if !ped.valid() || !crate::rp::is_rp() {
            unsafe { self.off(hook, ped) };
            self.last_hp = None;
            return;
        }
        unsafe { self.watch(hook, ped, now) };
        if self.next_line.is_none_or(|t| now >= t)
            && let Some(line) = crate::rpems::take_line()
        {
            self.next_line = Some(now + LINE_EVERY);
            unsafe { tell(hook, &line) };
        }
        let e = crate::rpems::effects();
        if crate::rp::is_down() {
            unsafe { self.off(hook, ped) };
            return;
        }
        unsafe { self.limp(hook, ped, e.limp) };
        // The view: blurred by blood lost or a blow to the head; the aim shakes with a broken arm.
        if e.blur > 0 {
            let strength: f32 = if e.blur >= 2 { 1.0 } else { 0.5 };
            unsafe { call(hook, SET_GAMEPLAY_CAM_MAX_MOTION_BLUR_STRENGTH_THIS_UPDATE, &[u64::from(strength.to_bits())]) };
        }
        let aiming = e.arm && unsafe { cell(hook, IS_AIM_CAM_ACTIVE, &[]) } & 0xFF != 0;
        let want = if e.blur >= 2 {
            Some(("DRUNK_SHAKE", 1.0f32))
        } else if aiming {
            Some(("HAND_SHAKE", 2.0))
        } else if e.blur == 1 {
            Some(("DRUNK_SHAKE", 0.4))
        } else {
            None
        };
        if want.map(|w| w.0) != self.shake {
            unsafe { call(hook, STOP_GAMEPLAY_CAM_SHAKING, &[1]) };
            if let Some((name, amp)) = want
                && let Ok(c) = CString::new(name)
            {
                unsafe { call(hook, SHAKE_GAMEPLAY_CAM, &[c.as_ptr() as u64, u64::from(amp.to_bits())]) };
                log_line(hook, &format!("ems: the view shakes ({name} {amp})"));
            } else {
                log_line(hook, "ems: the view steady again");
            }
            self.shake = want.map(|w| w.0);
        }
    }

    /// The health watched: a drop is a hurt.
    unsafe fn watch(&mut self, hook: &Hook, ped: Entity, now: Instant) {
        if self.next_watch.is_some_and(|t| now < t) {
            return;
        }
        self.next_watch = Some(now + WATCH_EVERY);
        let [a, b] = ped.cells();
        let yes = |n: u64| unsafe { cell(hook, n, &[a, b]) } & 0xFF != 0;
        if yes(id::IS_PED_FALLING) || yes(IS_PED_RAGDOLL) {
            self.fell_at = Some(now);
        }
        let hp = unsafe { health(hook, ped) };
        let Some(was) = self.last_hp.replace(hp) else { return };
        let lost = was - hp;
        if lost < MIN_DROP || crate::rp::is_down() {
            return;
        }
        let max = unsafe { cell(hook, GET_PED_MAX_HEALTH, &[a, b]) } as u32 as i32;
        let max = if max > 0 { max } else { 200 };
        let pct = (lost as f32 * 100.0 / max as f32).min(100.0);
        let on_fire = yes(IS_ENTITY_ON_FIRE) || yes(IS_ENTITY_BEING_DAMAGED_BY_FIRE);
        let in_car = unsafe { vehicle_in(hook, ped) }.is_some();
        let by_car = yes(HAS_ENTITY_BEEN_DAMAGED_BY_ANY_VEHICLE);
        let by_ped = yes(HAS_ENTITY_BEEN_DAMAGED_BY_ANY_PED);
        let falling = self.fell_at.is_some_and(|t| now < t + Duration::from_secs(2));
        let cause = crate::rpems::cause_of(on_fire, in_car, by_car, falling, by_ped, pct);
        let mut bone: [u64; 2] = [0; 2];
        let hit = unsafe { cell(hook, GET_PED_LAST_DAMAGE_BONE, &[a, b, bone.as_mut_ptr() as u64]) } & 0xFF != 0;
        let tag = bone[0] as u32;
        let part = hit.then(|| crate::rpems::part_of_bone(tag)).flatten().unwrap_or(match cause {
            "fall" => "leg",
            "burn" | "crash" | "other" => "torso",
            _ => "torso",
        });
        if !self.logged_bone {
            self.logged_bone = true;
            log_line(hook, &format!("ems: last damage bone {hit} tag {tag} -> {part}"));
        }
        unsafe { call(hook, CLEAR_ENTITY_LAST_DAMAGE_ENTITY, &[a, b]) };
        crate::rpems::hurt(cause, part, pct, now);
        log_line(hook, &format!("ems: hurt {cause} {part} {pct:.0}% ({was} -> {hp})"));
    }

    /// A limp: a run at most, or a walk with a broken leg; no sprint, no jump.
    unsafe fn limp(&mut self, hook: &Hook, ped: Entity, limp: u8) {
        let [a, b] = ped.cells();
        if limp == 0 {
            if self.limp_on {
                unsafe { self.unlimp(hook, ped) };
            }
            return;
        }
        if !self.limp_on {
            self.limp_on = true;
            log_line(hook, &format!("ems: limping ({limp})"));
        }
        if self.controls.is_empty() {
            self.controls = LIMP_CONTROLS.iter().map(|n| u64::from(crate::model::joaat(n))).collect();
        }
        let n = if limp >= 2 { self.controls.len() } else { 1 };
        for &c in &self.controls[..n] {
            unsafe { call(hook, DISABLE_CONTROL_ACTION, &[0, c, 1]) };
        }
        let (blend, rate) = if limp >= 2 { (WALK, 0.8f32) } else { (RUN, 0.95f32) };
        unsafe {
            call(hook, SET_PED_MAX_MOVE_BLEND_RATIO, &[a, b, u64::from(blend.to_bits())]);
            call(hook, SET_PED_MOVE_RATE_OVERRIDE, &[a, b, u64::from(rate.to_bits())]);
        }
    }

    unsafe fn unlimp(&mut self, hook: &Hook, ped: Entity) {
        self.limp_on = false;
        if ped.valid() {
            let [a, b] = ped.cells();
            unsafe {
                call(hook, CLEAR_PED_MAX_MOVE_BLEND_RATIO, &[a, b]);
                call(hook, CLEAR_PED_MOVE_RATE_OVERRIDE, &[a, b]);
            }
        }
        log_line(hook, "ems: no longer limping");
    }

    /// Nothing shown.
    unsafe fn off(&mut self, hook: &Hook, ped: Entity) {
        if self.limp_on {
            unsafe { self.unlimp(hook, ped) };
        }
        if self.shake.take().is_some() {
            unsafe { call(hook, STOP_GAMEPLAY_CAM_SHAKING, &[1]) };
        }
    }
}
