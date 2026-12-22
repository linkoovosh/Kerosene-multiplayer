//! LinkoArts: the fiber's side of the veil (`crate::veil`): the screen dark and the player's keys kept while the place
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
const DISABLE_CONTROL_ACTION: u64 = 0xF863_0943_0166_4992;
/// The keys kept from the game under the veil (GTA's names, hashed as `story_off` does): the player stands still
/// without being frozen. A frozen hero was there at every «Автосохранение не удалось» the F10 session found (19.12),
/// so the freeze is only for the first moments, while there is no floor to stand on.
const STILL_CONTROLS: [&str; 9] = [
    "INPUT_MOVE_LR", "INPUT_MOVE_UD", "INPUT_SPRINT", "INPUT_JUMP", "INPUT_ENTER", "INPUT_ATTACK", "INPUT_AIM", "INPUT_DUCK", "INPUT_COVER",
];
/// The load scene waited for at most this long (the F10 session, 19.12: asked at the way in it never said it was
/// loaded, and the veil stood its whole 30 s; after a move it took 6-8 s).
const SCENE_MOST: Duration = Duration::from_secs(6);
/// A second way in this soon after the first is the same one.
const AGAIN_AFTER: Duration = Duration::from_secs(60);
/// Frozen at most this long, floor or not.
const FREEZE_MOST: Duration = Duration::from_secs(8);

#[derive(Default)]
pub(super) struct VeilAct {
    veil: Option<crate::veil::Veil>,
    why: String,
    scene: bool,
    was_in_world: bool,
    frozen: bool,
    controls: Vec<u64>,
    /// LinkoArts: the «no character yet» hold said in the log.
    still_told: bool,
    /// When the last way in was veiled: the game says «in the world» more than once in its first seconds.
    entered_at: Option<Instant>,
    scene_at: Option<Instant>,
    said_late: bool,
}

impl VeilAct {
    /// Every frame, on an RP server (story off).
    /// LinkoArts, the owner (21.12): «в РП нет Джейсона и Лючии — создание своего персонажа в редакторе
    /// ОБЯЗАТЕЛЬНО до входа в мир». While an RP player has no character yet (larp's editor opens by
    /// itself, `need_char`), the player stands still as under the veil: the moving keys are the
    /// game's no more. The screen stays as it is (the editor shows the look in the world).
    pub(super) unsafe fn keep_still(&mut self, hook: &Hook, on: bool) {
        if on != self.still_told {
            self.still_told = on;
            log_line(hook, if on { "rp: no character yet: the player stands still until one is made" } else { "rp: a character: the player moves again" });
        }
        if !on {
            return;
        }
        if self.controls.is_empty() {
            self.controls = STILL_CONTROLS.iter().map(|n| u64::from(crate::model::joaat(n))).collect();
        }
        for c in &self.controls {
            unsafe { call(hook, DISABLE_CONTROL_ACTION, &[0, *c, 1]) };
        }
    }

    pub(super) unsafe fn tick(&mut self, hook: &Hook, ped: Entity, in_world: bool, now: Instant) {
        if !crate::story::is_off() {
            self.was_in_world = in_world;
            return;
        }
        // Into the world: veiled (the game's own way in, before the server says anything). Once per way in: the game
        // goes out of the world and back in its first seconds (20.12: the veil came on twice, 10 s apart), so not
        // again within [`AGAIN_AFTER`].
        if in_world && !self.was_in_world && self.entered_at.is_none_or(|t| now.duration_since(t) >= AGAIN_AFTER) {
            self.entered_at = Some(now);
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
            self.scene_at = None;
            self.said_late = false;
        }
        let Some(v) = self.veil.as_mut() else { return };
        if !ped.valid() {
            return;
        }
        let p = unsafe { coords(hook, ped) };
        let [xy, z] = pack(p);
        let mut ready = false;
        if v.holding() {
            unsafe { call(hook, REQUEST_COLLISION_AT_COORD, &[xy, z]) };
            if self.controls.is_empty() {
                self.controls = STILL_CONTROLS.iter().map(|n| u64::from(crate::model::joaat(n))).collect();
            }
            for c in &self.controls {
                unsafe { call(hook, DISABLE_CONTROL_ACTION, &[0, *c, 1]) };
            }
            let collision = unsafe { cell(hook, HAS_COLLISION_LOADED_AROUND_ENTITY, &ped.cells()) } & 0xFF != 0;
            // The scene is asked for once the ground is there (asked before, at the way in, it never finished).
            if !self.scene && collision {
                self.scene = true;
                self.scene_at = Some(now);
                unsafe { call(hook, NEW_LOAD_SCENE_START_SPHERE, &[xy, z, u64::from(SCENE_RADIUS.to_bits()), 0]) };
            }
            let scene_on = unsafe { cell(hook, IS_LOAD_SCENE_ACTIVE, &[]) } & 0xFF != 0;
            let scene_loaded = unsafe { cell(hook, IS_LOAD_SCENE_LOADED, &[]) } & 0xFF != 0;
            let scene_late = self.scene_at.is_some_and(|t| now.duration_since(t) >= SCENE_MOST);
            if scene_late && scene_on && !scene_loaded && !self.said_late {
                self.said_late = true;
                log_line(hook, "veil: the load scene not loaded after 6 s: the ground is enough");
            }
            let scene_in = self.scene && (!scene_on || scene_loaded || scene_late);
            ready = collision && scene_in;
            // Never held up any more (21.12: a frozen player when the game's first autosave came
            // made it fail); the screen stays dark instead until the ground is in.
            let freeze = false && !collision && now.duration_since(v.since) < FREEZE_MOST;
            if freeze != self.frozen {
                self.frozen = freeze;
                let [a, b] = ped.cells();
                unsafe { call(hook, id::FREEZE_ENTITY_POSITION, &[a, b, u64::from(freeze)]) };
            }
        }
        let was_holding = v.holding();
        let dark = v.step(ready, now);
        if was_holding && !v.holding() {
            let held = now.duration_since(v.since).as_millis();
            let fine = v.ready_since.is_some();
            if self.frozen {
                self.frozen = false;
                let [a, b] = ped.cells();
                unsafe { call(hook, id::FREEZE_ENTITY_POSITION, &[a, b, 0]) };
            }
            unsafe { call(hook, NEW_LOAD_SCENE_STOP, &[]) };
            log_line(hook, &format!("veil: lifting after {held} ms ({}; {})", self.why, if fine { "the place is in" } else { "not said to be in: the most" }));
        }
        match dark {
            Some(d) => {
                crate::entry::veiled(now);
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
