//! LinkoArts: the game's side of a look previewed before it is kept (`crate::preview`).
//!
//! While the preview lasts the player is held where they stand (`FREEZE_ENTITY_POSITION`), and
//! with `preview_camera=1` a script camera looks at them from the front: Z and X turn it round the
//! player, C goes close on the face (Ctrl held: the keys are Modmee's undo and redo, left alone).
//! The camera is made the way Kerosene's freecam makes one (`freecam.cpp`): a camera type known
//! to render first (the one Kerosene's settings keep, `0x019286A9`), then `DEFAULT_SCRIPTED_CAMERA`,
//! each kept only if the game says it renders; when none does there is no camera, the rest goes
//! on.  Not tried in the game yet, hence off by default (Modmee points its own camera at the
//! character while its editor is open).

use std::time::{Duration, Instant};

use super::{Config, Entity, GetAsyncKeyState, Hook, Shared, call, cell, id, joaat, log_line, pack};

const CREATE_CAMERA: u64 = 0x15B9_93B9_A832_0786;
const SET_CAM_ACTIVE: u64 = 0x9EC7_FF37_78D6_A435;
const RENDER_SCRIPT_CAMS: u64 = 0x1B6B_D1B0_CCD7_EE98;
const SET_CAM_COORD: u64 = 0x611B_6219_0611_82BE;
const POINT_CAM_AT_COORD: u64 = 0xE3C5_BF3D_6B74_C6CB;
const SET_CAM_FOV: u64 = 0x7726_2BD6_D899_91A6;
const IS_CAM_RENDERING: u64 = 0x3AC9_2C60_BBEA_0759;
const DESTROY_CAM: u64 = 0x2802_AEBA_B198_1F49;
const OFFSET_IN_WORLD: u64 = 0x4F1E_D7B7_E766_0CD7;
/// LinkoArts: where the camera on screen is (`places_act`'s).
const GET_FINAL_RENDERED_CAM_COORD: u64 = 0x13D4_BE90_ACAD_1FDA;
/// LinkoArts: the way a ped faces, as the game says it (a unit vector in the world).
const GET_ENTITY_FORWARD_VECTOR: u64 = 0xA44F_6468_DBED_263F;
/// The RP editor's camera: this far ahead of the player and this high over its root, looking at
/// its chest; its field of view.
const EDITOR_AHEAD: f32 = 2.6;
const EDITOR_UP: f32 = 0.45;
const EDITOR_AIM_UP: f32 = 0.3;
const EDITOR_FOV: f32 = 42.0;
/// How often the RP editor's player is turned to the camera.
const FACE_EVERY: Duration = Duration::from_millis(500);

/// The camera type Kerosene's freecam renders with on this build (LinkoArts Launcher writes it as
/// `freecam_cam_hash`).
const KEROSENE_CAMERA: u32 = 0x0192_86A9;

/// How long a new camera has to say it renders.
const VERIFY_AFTER: Duration = Duration::from_millis(400);

const KEY_LEFT: i32 = 0x5A; // Z
const KEY_RIGHT: i32 = 0x58; // X
const KEY_FACE: i32 = 0x43; // C
const KEY_CTRL: i32 = 0x11;

#[derive(Default)]
pub(super) struct PreviewCam {
    /// The preview is under way here (the player frozen).
    on: bool,
    /// The camera's handle, and when it is checked to render.
    cam: Option<(i32, Option<Instant>)>,
    /// Camera types not tried yet, for this preview.
    left: Vec<u32>,
    /// Round the player (radians), close on the face, the face key's last state.
    turn: f32,
    face: bool,
    face_was: bool,
    last: Option<Instant>,
    /// LinkoArts: the ped the camera was made for: another one (the RP editor's base put on by
    /// Kerosene swaps the lead) gets a camera of its own, the game having dropped the old one.
    ped: Entity,
    /// LinkoArts: when the RP editor's player was last turned to the camera, and whether that was said.
    faced: Option<Instant>,
    face_said: bool,
}

fn down(key: i32) -> bool {
    (unsafe { GetAsyncKeyState(key) } as u16) & 0x8000 != 0
}

impl PreviewCam {
    pub(super) unsafe fn tick(&mut self, hook: &Hook, shared: &Shared, cfg: &Config, me: Entity, now: Instant) {
        // LinkoArts: and while the RP editor's steps are shown (`crate::rpstart`): the player seen from the front.
        let wanted = (shared.previewing() || crate::rpstart::editing()) && me.valid();
        if wanted != self.on {
            self.on = wanted;
            // A character editor does not open on a player in a car (Modmee's waits for one on
            // foot): out of it first, beside it, before the player is held still.
            if wanted && me.valid() && unsafe { super::riding(hook, me) } {
                log_line(hook, "preview: out of the car for the editor");
                unsafe { super::clear_now(hook, me) };
            }
            if me.valid() {
                let [a, b] = me.cells();
                unsafe { call(hook, id::FREEZE_ENTITY_POSITION, &[a, b, u64::from(wanted)]) };
            }
            if wanted {
                log_line(hook, "preview: the new look is being seen (the player held still)");
                self.turn = 0.0;
                self.face = false;
                self.last = None;
                self.left = [cfg.preview_cam_hash, KEROSENE_CAMERA, joaat("DEFAULT_SCRIPTED_CAMERA")]
                    .into_iter()
                    .filter(|&h| h != 0)
                    .rev()
                    .collect();
                self.left.dedup();
            } else {
                unsafe { self.drop_cam(hook) };
                log_line(hook, "preview: over");
            }
        }
        // LinkoArts: the RP editor always has its camera (the player is what it changes), and its
        // arrows are the editor's (its looks' steps), not the camera's.
        let editor = crate::rpstart::editing() && !shared.previewing();
        if !self.on || (!cfg.preview_camera && !editor) {
            unsafe { self.drop_cam(hook) };
            return;
        }
        // LinkoArts: the RP editor's own camera, ahead of the player by the way the game says it
        // faces (the preview's offsets in the ped's frame showed Jason side on, 20.12). Only when
        // no camera type renders, the player is turned to the game's camera instead.
        if editor && self.cam.is_none() && self.left.is_empty() {
            if self.faced.is_none_or(|at| now >= at + FACE_EVERY) {
                self.faced = Some(now);
                unsafe { self.face_camera(hook, me) };
            }
            return;
        }
        if me != self.ped {
            self.ped = me;
            // LinkoArts: the RP editor's player out of its standing idle (arms crossed, the body a
            // turn off the ped's own heading, a different one each time, 20.12): the body then faces
            // the way the game says the ped does, and the camera put ahead of it sees the front.
            if editor {
                let [a, b] = me.cells();
                unsafe { call(hook, id::CLEAR_PED_TASKS_IMMEDIATELY, &[a, b, 0, 0]) };
            }
            if self.cam.is_some() {
                log_line(hook, "preview: another ped: a camera of its own");
                unsafe { self.drop_cam(hook) };
                self.left = [cfg.preview_cam_hash, KEROSENE_CAMERA, joaat("DEFAULT_SCRIPTED_CAMERA")].into_iter().filter(|&h| h != 0).rev().collect();
            }
        }
        // The keys: turn round the player, close on the face.
        let dt = self.last.map_or(0.0, |at| now.duration_since(at).as_secs_f32().min(0.1));
        self.last = Some(now);
        if !down(KEY_CTRL) && !editor {
            if down(KEY_LEFT) {
                self.turn -= crate::preview::TURN_SPEED * dt;
            }
            if down(KEY_RIGHT) {
                self.turn += crate::preview::TURN_SPEED * dt;
            }
            let face = down(KEY_FACE);
            if face && !self.face_was {
                self.face = !self.face;
            }
            self.face_was = face;
        }
        // A camera: made, then kept only if the game renders it.
        match self.cam {
            None => {
                let Some(kind) = self.left.pop() else { return };
                let handle = unsafe { cell(hook, CREATE_CAMERA, &[u64::from(kind), 0]) } as u32 as i32;
                if handle < 0 {
                    return;
                }
                unsafe {
                    call(hook, SET_CAM_ACTIVE, &[handle as u64, 1]);
                    if editor { self.place_editor(hook, me, handle) } else { self.place(hook, me, handle) };
                    call(hook, RENDER_SCRIPT_CAMS, &[1, 0, 0, 1, 0, 0]);
                }
                log_line(hook, &format!("preview: camera type 0x{kind:08X} (handle {handle})"));
                self.cam = Some((handle, Some(now + VERIFY_AFTER)));
            }
            Some((handle, Some(at))) if now >= at => {
                if unsafe { cell(hook, IS_CAM_RENDERING, &[handle as u64]) } & 0xFF != 0 {
                    self.cam = Some((handle, None));
                } else {
                    log_line(hook, "preview: that camera does not render; trying the next");
                    unsafe { self.drop_cam(hook) };
                }
            }
            Some((handle, _)) => unsafe { if editor { self.place_editor(hook, me, handle) } else { self.place(hook, me, handle) } },
        }
    }

    /// LinkoArts: the RP editor's camera ahead of `me` (its forward vector, flat), at chest height,
    /// looking back at it.
    unsafe fn place_editor(&self, hook: &Hook, me: Entity, handle: i32) {
        let f = unsafe { call(hook, GET_ENTITY_FORWARD_VECTOR, &me.cells()) };
        if f.is_null() {
            return;
        }
        let f = super::unpack(unsafe { [*f, *f.add(1)] });
        let n = f[0].hypot(f[1]);
        if !n.is_finite() || n < 0.1 {
            return;
        }
        let at = unsafe { super::coords(hook, me) };
        let cam = [at[0] + f[0] / n * EDITOR_AHEAD, at[1] + f[1] / n * EDITOR_AHEAD, at[2] + EDITOR_UP];
        let aim = [at[0], at[1], at[2] + EDITOR_AIM_UP];
        let ([cxy, cz], [axy, az]) = (super::pack(cam), super::pack(aim));
        unsafe {
            call(hook, SET_CAM_COORD, &[handle as u64, cxy, cz, 0]);
            call(hook, POINT_CAM_AT_COORD, &[handle as u64, axy, az]);
            call(hook, SET_CAM_FOV, &[handle as u64, u64::from(EDITOR_FOV.to_bits())]);
        }
    }

    /// LinkoArts: the player turned to face the camera on screen (heading in radians, 0 north,
    /// counter-clockwise, as this build reads rotations).
    unsafe fn face_camera(&mut self, hook: &Hook, me: Entity) {
        let cam = unsafe { call(hook, GET_FINAL_RENDERED_CAM_COORD, &[]) };
        if cam.is_null() {
            return;
        }
        let cam = super::unpack(unsafe { [*cam, *cam.add(1)] });
        let at = unsafe { super::coords(hook, me) };
        let (dx, dy) = (cam[0] - at[0], cam[1] - at[1]);
        if !(dx.is_finite() && dy.is_finite()) || dx.hypot(dy) < 0.3 {
            return;
        }
        let want = (-dx).atan2(dy);
        unsafe { super::set_heading(hook, me, want) };
        if !self.face_said {
            self.face_said = true;
            let back = unsafe { super::heading(hook, me) };
            log_line(hook, &format!("preview: the editor's player faces the camera (heading {want:.3}, read back {back:.3})"));
        }
    }

    /// The camera where `crate::preview::camera` says, in the player's frame.
    unsafe fn place(&self, hook: &Hook, me: Entity, handle: i32) {
        let (at, aim, fov) = crate::preview::camera(self.turn, self.face);
        let world = |local: [f32; 3]| -> Option<[u64; 2]> {
            let [a, b] = me.cells();
            let [xy, z] = pack(local);
            let ret = unsafe { call(hook, OFFSET_IN_WORLD, &[a, b, xy, z]) };
            if ret.is_null() {
                return None;
            }
            Some(unsafe { [*ret, *ret.add(1)] })
        };
        let (Some(at), Some(aim)) = (world(at), world(aim)) else { return };
        unsafe {
            call(hook, SET_CAM_COORD, &[handle as u64, at[0], at[1], 0]);
            call(hook, POINT_CAM_AT_COORD, &[handle as u64, aim[0], aim[1]]);
            call(hook, SET_CAM_FOV, &[handle as u64, u64::from(fov.to_bits())]);
        }
    }

    /// The camera gone, and the game's own back.
    unsafe fn drop_cam(&mut self, hook: &Hook) {
        if let Some((handle, _)) = self.cam.take() {
            unsafe {
                call(hook, SET_CAM_ACTIVE, &[handle as u64, 0]);
                call(hook, DESTROY_CAM, &[handle as u64, 0]);
                call(hook, RENDER_SCRIPT_CAMS, &[0, 0, 0, 1, 0, 0]);
            }
        }
    }
}
