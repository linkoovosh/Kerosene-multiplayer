//! LinkoArts: the fiber's side of the veil (`crate::veil`): the screen dark and the player still while the place
//! they came to loads, then let go. Natives: the collision ones `enter_act` uses, and the load scene of 1.0.2.1
//! (`NEW_LOAD_SCENE_START_SPHERE`, `IS_LOAD_SCENE_LOADED`; its arguments as the other coordinate natives take them).

use super::*;

const REQUEST_COLLISION_AT_COORD: u64 = 0x9D5F_CC36_F5C8_DF0E;
const HAS_COLLISION_LOADED_AROUND_ENTITY: u64 = 0xAD46_30A3_414E_9FF6;
const NEW_LOAD_SCENE_START_SPHERE: u64 = 0x40D0_E830_AEC0_755A;
const NEW_LOAD_SCENE_STOP: u64 = 0x63C1_863C_A574_FEE6;
const IS_LOAD_SCENE_ACTIVE: u64 = 0x3888_A0D5_30BA_20AF;
const IS_LOAD_SCENE_LOADED: u64 = 0xA3F8_F868_F6F6_08E4;
/// How far round the player the scene is asked for, m.
const SCENE_RADIUS: f32 = 80.0;

#[derive(Default)]
pub(super) struct VeilAct {
    veil: Option<crate::veil::Veil>,
    why: String,
    scene: bool,
    was_in_world: bool,
}

impl VeilAct {
    /// Every frame, on an RP server (story off).
    pub(super) unsafe fn tick(&mut self, hook: &Hook, ped: Entity, in_world: bool, now: Instant) {
        if !crate::story::is_off() {
            self.was_in_world = in_world;
            return;
        }
        // Into the world: veiled (the game's own way in, before the server says anything).
        if in_world && !self.was_in_world {
            crate::veil::ask("into the world");
        }
        self.was_in_world = in_world;
        if let Some(why) = crate::veil::take() {
            if self.veil.is_none() {
                log_line(hook, &format!("veil: on ({why})"));
            }
            self.veil = Some(crate::veil::Veil::new(now));
            self.why = why;
            self.scene = false;
        }
        let Some(v) = self.veil.as_mut() else { return };
        if !ped.valid() {
            return;
        }
        let p = unsafe { coords(hook, ped) };
        let [xy, z] = pack(p);
        let mut ready = false;
        if v.holding() {
            unsafe {
                call(hook, REQUEST_COLLISION_AT_COORD, &[xy, z]);
                let [a, b] = ped.cells();
                call(hook, id::FREEZE_ENTITY_POSITION, &[a, b, 1]);
            }
            if !self.scene {
                self.scene = true;
                unsafe { call(hook, NEW_LOAD_SCENE_START_SPHERE, &[xy, z, u64::from(SCENE_RADIUS.to_bits()), 0]) };
            }
            let collision = unsafe { cell(hook, HAS_COLLISION_LOADED_AROUND_ENTITY, &ped.cells()) } & 0xFF != 0;
            let scene_on = unsafe { cell(hook, IS_LOAD_SCENE_ACTIVE, &[]) } & 0xFF != 0;
            let scene_in = !scene_on || unsafe { cell(hook, IS_LOAD_SCENE_LOADED, &[]) } & 0xFF != 0;
            ready = collision && scene_in;
        }
        let was_holding = v.holding();
        let dark = v.step(ready, now);
        if was_holding && !v.holding() {
            let held = now.duration_since(v.since).as_millis();
            let fine = v.ready_since.is_some();
            unsafe {
                let [a, b] = ped.cells();
                call(hook, id::FREEZE_ENTITY_POSITION, &[a, b, 0]);
                call(hook, NEW_LOAD_SCENE_STOP, &[]);
            }
            log_line(hook, &format!("veil: lifting after {held} ms ({}; {})", self.why, if fine { "the place is in" } else { "not said to be in: the most" }));
        }
        match dark {
            Some(d) => {
                let alpha = (d.clamp(0.0, 1.0) * 255.0) as u32;
                unsafe {
                    rect(hook, 0.0, 0.0, 1.0, 1.0, alpha);
                    if v.holding() {
                        text(hook, "Загрузка…", 0.5, 0.48, 0.03, 0xFFFF_FFFF, 1);
                    }
                }
            }
            None => self.veil = None,
        }
    }
}
