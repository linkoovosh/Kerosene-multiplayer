//! LinkoArts: the RP places in the world (`crate::places`), drawn by the overlay every frame:
//! a ring on the ground of the place's radius, a sign over it (its name and what is done there),
//! and, in the ring of a place with something to do, the key to hold in the top right corner with
//! its progress.  Held to the end, the place's op goes to the server once (it checks the distance).
//!
//! The shift's point is the game's waypoint (the game draws the route to it), and arriving is told
//! in the corner.  F10's `rp_mark` puts the waypoint on any place.
//!
//! What it costs: a ring is [`RING_POINTS`] points put on the screen by the game
//! (`GET_SCREEN_COORD_FROM_WORLD_COORD`), drawn only within [`RING_RANGE`]; a sign is one point.
//! The list is read again every [`LIST_EVERY`], the ground under a place asked for at most every
//! [`GROUND_EVERY`] until found.
//!
//! LinkoArts .26 (the owner's test, 15.12): the game's projection answers for a point behind the
//! camera or off the screen too, pressed to the screen's edge (a sign at the bottom all the time,
//! «…а Джейсона» cut at the left, a ring's dots across the sky). A point is drawn only in front of
//! the rendered camera ([`View`]) and well inside the screen; a sign only within [`SIGN_RANGE`]
//! and with nothing between the camera and it (one line-of-sight probe a place every
//! [`SIGHT_EVERY`], at most [`SIGHTS_A_PASS`] a pass), fading in and out instead of blinking; the
//! ring only near and in sight, with a light of the place's colour on the ground under it (the
//! game's own, so walls hide it). Nothing is drawn while the game is paused (its clock stands).
//! A place's point is put on the ground near the player's level ([`PlacesAct::height`]), the key
//! works within [`ACT_RADIUS`] of it, and its sign is [`SIGN_HEIGHT`] over it.
//!
//! LinkoArts .30 (the owner's test of the merged RP, 16.12: «метки не там где надо и в мире не
//! отображается»): no sign was seen at all. The camera's rotation was read as radians, the game's
//! headings are degrees: the way the camera looks is now the reading that has the player ahead of
//! it ([`View::read`]). Signs are seen from [`SIGN_RANGE`] (150 m), growing nearer, with a column of
//! the place's colour down to the point on the ground; a wall within 2 m of the sign does not hide
//! it. A sign near that stays unseen says why in the log once. The point on the ground: the
//! server's height when it gives one, else the lowest ground found under the place (a glass roof
//! is not the street, [`lowest_ground`]). In the ring of a place on foot, E is the place's: the
//! game's «enter a vehicle» is held off there. The prompt is at the bottom of the screen, under
//! Home's notices.
//!
//! LinkoArts (rp-civil-jobs): a job's point done on foot (`point.foot`) asks the driver out of the
//! car before its key works; while its key is held the job's scenario plays (`point.anim`,
//! `crate::jobs::scenario_of`: the game's own in-place scenarios, as the knockout's lying down),
//! and the player's tasks are cleared once it is let go. A point without a key (`auto`, `wait`)
//! is drawn with its sign only.

use super::*;
use crate::places::{Place, SIGN_FULL, SIGN_RANGE};

/// The game's waypoint at a place: three plain floats and a flag (VISE's notes: not a packed
/// vector on 1.0.2.1).
const SET_NEW_WAYPOINT_AT_COORD: u64 = 0x43D5_F41A_ED04_7FF0;
const LIST_EVERY: Duration = Duration::from_millis(250);
const GROUND_EVERY: Duration = Duration::from_secs(1);
const RING_RANGE: f32 = 25.0;
const RING_POINTS: usize = 24;
/// After a key held to its end: no second one for this long (and the key let go first).
const AGAIN_AFTER: Duration = Duration::from_secs(2);
/// The sign's height over the place's point on the ground.
const SIGN_HEIGHT: f32 = 1.0;
/// The key works this close to the point at most (the server's radius when smaller), and this
/// close in height.
const ACT_RADIUS: f32 = 3.0;
const ACT_HEIGHT: f32 = 2.5;
/// A place this near the shift's point is the same spot.
const SAME_SPOT: f32 = 2.0;
/// Nearer than this the ground is asked for at the player's own level (and asked again once).
const GROUND_NEAR: f32 = 60.0;
/// How often each sign's line of sight is probed, and at most how many probes a pass.
const SIGHT_EVERY: Duration = Duration::from_millis(250);
const SIGHTS_A_PASS: usize = 4;
/// Something this near the sign (its own house's wall, an awning) does not hide it.
const SIGHT_SLACK: f32 = 2.0;
/// The column down to the point: drawn this near, a dot every this many metres.
const COLUMN_RANGE: f32 = 70.0;
const COLUMN_STEP: f32 = 0.45;
/// A sign this near that stays unseen this long says why in the log, once a place.
const UNSEEN_NEAR: f32 = 20.0;
const UNSEEN_AFTER: Duration = Duration::from_secs(3);
/// The game's «enter a vehicle» controls, held off in the ring of a place on foot (E is the
/// place's there; RAGE's names, as `rp_act`'s jail and cuffs).
const DISABLE_CONTROL_ACTION: u64 = 0xF863_0943_0166_4992;
const ENTER_CONTROLS: [&str; 2] = ["INPUT_ENTER", "INPUT_VEH_ENTER"];
/// How fast a sign fades in and out (its whole opacity a second times this).
const FADE_RATE: f32 = 6.0;
/// The screen's border no point is drawn in (the projection presses points off it there).
const EDGE: f32 = 0.02;
const GET_FINAL_RENDERED_CAM_COORD: u64 = 0x13D4_BE90_ACAD_1FDA;
const GET_FINAL_RENDERED_CAM_ROT: u64 = 0x7A22_D935_9FD9_7A42;
const GET_GAME_TIMER: u64 = 0x582C_0998_B098_1713;
const DRAW_LIGHT_WITH_RANGE: u64 = 0xF206_D80B_2D26_1FB3;
/// The knockout's own (`rp_act`): a scenario by its hash, in place.
const TASK_START_SCENARIO_IN_PLACE_HASH: u64 = 0xEDD6_EAB0_ADB4_ABC9;

#[derive(Default)]
pub(super) struct PlacesAct {
    list: Vec<Place>,
    next_list: Option<Instant>,
    /// The ground under each place, by id (and whether it was asked for near), and when it was
    /// last asked for where not found.
    ground: HashMap<String, (f32, bool)>,
    asked: HashMap<String, Instant>,
    /// LinkoArts: each sign's opacity now (0..1), whether it is in sight and when that is next probed.
    signs: HashMap<String, Sight>,
    /// The game's clock at the last pass, and since when it stands (the game paused).
    clock: Option<(i64, Instant)>,
    last: Option<Instant>,
    no_view_told: Option<Instant>,
    /// The key held: at which place, since when; and whether it must be let go first.
    hold: Option<(String, Instant)>,
    let_go: bool,
    again: Option<Instant>,
    /// The shift's point the waypoint was put on, and the one arrived at (told once).
    routed: Option<[f32; 2]>,
    arrived: Option<[f32; 2]>,
    /// LinkoArts: the job's scenario this player plays while holding a key, if one was started.
    playing: Option<u32>,
    /// LinkoArts .30: how the camera's rotation reads (told once), the controls held off.
    units_told: Option<bool>,
    enter_controls: Vec<u64>,
}

/// LinkoArts: a sign's state between passes.
#[derive(Default)]
struct Sight {
    alpha: f32,
    clear: bool,
    next: Option<Instant>,
    /// Since when it is near and not drawn, and whether that was said.
    unseen: Option<Instant>,
    told: bool,
}

/// LinkoArts: the rendered camera this pass: where it is and the way it looks.
#[derive(Clone, Copy)]
struct View {
    at: [f32; 3],
    ahead: [f32; 3],
}

impl View {
    /// The rendered camera, looking the way that has `me` (the player) ahead of it
    /// ([`ahead_toward`]: the rotation's units are not taken on trust); whether it read as degrees.
    unsafe fn read(hook: &Hook, me: [f32; 3]) -> Option<(View, bool)> {
        let at = unsafe { call(hook, GET_FINAL_RENDERED_CAM_COORD, &[]) };
        let rot = unsafe { call(hook, GET_FINAL_RENDERED_CAM_ROT, &[2]) };
        if at.is_null() || rot.is_null() {
            return None;
        }
        let at = unsafe { unpack([*at, *at.add(1)]) };
        let rot = unsafe { unpack([*rot, *rot.add(1)]) };
        if at == [0.0; 3] || !at.iter().chain(&rot).all(|v| v.is_finite()) {
            return None;
        }
        let (ahead, degrees) = ahead_toward(rot, at, me);
        Some((View { at, ahead }, degrees))
    }

    /// How far ahead of the camera `w` is, along the way it looks.
    fn depth(&self, w: [f32; 3]) -> f32 {
        (0..3).map(|i| (w[i] - self.at[i]) * self.ahead[i]).sum()
    }

    /// Where `w` is on the screen: only in front of the camera and inside the screen's border.
    unsafe fn screen(&self, hook: &Hook, w: [f32; 3]) -> Option<(f32, f32)> {
        if self.depth(w) < 0.5 {
            return None;
        }
        let (x, y) = unsafe { screen_of(hook, w) }?;
        on_screen(x, y).then_some((x, y))
    }
}

/// The way a camera with rotation `rot` (pitch `x`, yaw `z`, radians) looks.
fn ahead_of(rot: [f32; 3]) -> [f32; 3] {
    let (pitch, yaw) = (rot[0], rot[2]);
    [-yaw.sin() * pitch.cos(), yaw.cos() * pitch.cos(), pitch.sin()]
}

/// The way the camera looks, of the two readings of its rotation (radians, degrees): the one with
/// the player ahead when the camera is behind them (third person); near them (first person) the
/// one the numbers fit (degrees when beyond a radian's range). And whether it was degrees.
pub(super) fn ahead_toward(rot: [f32; 3], cam: [f32; 3], me: [f32; 3]) -> ([f32; 3], bool) {
    let rad = ahead_of(rot);
    let deg = ahead_of(rot.map(f32::to_radians));
    let to = [me[0] - cam[0], me[1] - cam[1], me[2] + 0.6 - cam[2]];
    let len = (to[0] * to[0] + to[1] * to[1] + to[2] * to[2]).sqrt();
    let degrees = if len > 1.5 {
        let dot = |a: [f32; 3]| (a[0] * to[0] + a[1] * to[1] + a[2] * to[2]) / len;
        dot(deg) > dot(rad)
    } else {
        rot[0].abs() > 1.6 || rot[2].abs() > 3.2
    };
    (if degrees { deg } else { rad }, degrees)
}

/// Of the grounds found, the one to stand on: near the player, the one closest to their height (a
/// civil job's work vehicle, `jobcar_act`).
pub(super) fn pick_ground(found: &[f32], near_z: Option<f32>) -> Option<f32> {
    match near_z {
        Some(z) => found.iter().copied().min_by(|a, b| (a - z).abs().total_cmp(&(b - z).abs())),
        None => found.first().copied(),
    }
}

/// Of the grounds found under a place, the lowest (a glass roof, an awning, a balcony are over the
/// street: the owner's test, 16.12), not under the sea's floor nor far below the player near.
pub(super) fn lowest_ground(found: &[f32], near_z: Option<f32>) -> Option<f32> {
    found.iter().copied().filter(|z| *z > -20.0 && near_z.is_none_or(|me| *z > me - 12.0)).min_by(f32::total_cmp)
}

/// Whether a point of the screen is inside its border.
fn on_screen(x: f32, y: f32) -> bool {
    (EDGE..=1.0 - EDGE).contains(&x) && (EDGE..=1.0 - EDGE).contains(&y)
}

/// A sign's opacity one step on toward `target`.
fn faded(alpha: f32, target: f32, dt: f32) -> f32 {
    let step = (FADE_RATE * dt).min(1.0);
    if (target - alpha).abs() <= step { target } else if target > alpha { alpha + step } else { alpha - step }
}

/// How near a place's key works: the server's `reach` when it gives one (a fire: from its edge),
/// else its radius, [`ACT_RADIUS`] at most.
fn reach_of(p: &Place) -> f32 {
    p.reach.unwrap_or_else(|| p.radius.min(ACT_RADIUS))
}

/// LinkoArts: how near the key works here: driven up to the shift's point (a courier's van at
/// the door, 21.12: stopped 5-8 m off), the whole of the point's radius, as the server takes it;
/// else [`reach_of`]. A point done on foot still says «Выйдите из машины» (`key`).
fn reach_here(p: &Place, shift_point: bool, riding: bool) -> f32 {
    if shift_point && riding { p.radius.max(reach_of(p)) } else { reach_of(p) }
}

/// How far over or under it: a place with a `reach` is wide (a burning forecourt, a crash on a
/// slope), so a storey's height is not asked of it.
fn height_of(p: &Place) -> f32 {
    if p.reach.is_some() { ACT_HEIGHT * 3.0 } else { ACT_HEIGHT }
}

/// A colour by the place's kind (`0xRRGGBBAA`, the alpha given apart).
fn tint(kind: &str) -> u32 {
    let kind = crate::places::map_kind(kind);
    // LinkoArts RP's look: jobs and the city's places in the banner's orange; the services keep
    // their own colours, which say what they are.
    if crate::rp::is_rp() && matches!(kind, "job" | "place" | "guide") {
        return ink::RP_ACCENT & 0xFFFF_FF00;
    }
    // The criminal world: red.
    if matches!(kind, "crime" | "crime_money" | "heist") {
        return 0xE0_38_3E_00;
    }
    match kind {
        "job" => 0xF0_6E_B4_00,
        "rent" | "property" | "shack" => 0x3F_D1_C2_00,
        "ems" => 0x6E_C6_FF_00,
        "police" | "jail" => 0x5C_86_FF_00,
        "fire" => 0xFF_6A_3D_00,
        "ranger" => 0x9C_C8_5A_00,
        "call" => 0xFF_B0_3F_00,
        "taxi" => 0xFF_D2_3F_00,
        "bank" | "shop" | "garage" | "pawn" => 0x7B_E0_7B_00,
        "place" => 0xC8_A8_FF_00,
        _ => 0xE9_EE_F7_00,
    }
}

/// The sign's size and opacity `d` metres away: whole up to [`SIGN_FULL`], fading out to
/// [`SIGN_RANGE`], smaller the farther.
fn sign_look(d: f32) -> (f32, u32) {
    let size = (0.027 - d * 0.0001).clamp(0.012, 0.027);
    let fade = if d <= SIGN_FULL { 1.0 } else { ((SIGN_RANGE - d) / (SIGN_RANGE - SIGN_FULL)).clamp(0.0, 1.0) };
    (size, (fade * 255.0) as u32)
}

unsafe fn say(hook: &Hook, line: &str) {
    if let Some(notify) = hook.notify
        && let Ok(text) = CString::new(line.replace('\0', ""))
    {
        unsafe { notify(text.as_ptr() as *const u8) };
    }
}

unsafe fn waypoint(hook: &Hook, at: [f32; 2], z: f32) {
    let f = |v: f32| u64::from(v.to_bits());
    unsafe { call(hook, SET_NEW_WAYPOINT_AT_COORD, &[f(at[0]), f(at[1]), f(z), 0]) };
}

fn flat2(a: [f32; 2], b: [f32; 3]) -> f32 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)).sqrt()
}

/// Whether the shift's point `job` is at the spot of the business `p` (within [`SAME_SPOT`]): then
/// only the shift's point is drawn and used there (a supply is handed in, the shop's page is not
/// opened instead).
fn stands_for(job: &Place, p: &Place) -> bool {
    p.kind == "business" && (job.at[0] - p.at[0]).hypot(job.at[1] - p.at[1]) <= SAME_SPOT
}

/// Of two places the player stands in, whose key it is: the nearer's; of the shift's point and a
/// business (a supply's point a few steps from its sign), the shift's.
fn nearer(p: &Place, d: f32, than: &Place, dd: f32) -> bool {
    match (p.id == "job" && than.kind == "business", than.id == "job" && p.kind == "business") {
        (true, _) => true,
        (_, true) => false,
        _ => d < dd,
    }
}

impl PlacesAct {
    fn clear(&mut self) {
        *self = PlacesAct::default();
    }

    /// The place's point on the ground: the server's height when it gives one (believed: the
    /// owner's test, 16.12); else the lowest ground found under the place (from the sky down,
    /// surface under surface, and from over the player's head near), found once far and once
    /// near.
    unsafe fn height(&mut self, hook: &Hook, p: &Place, me: [f32; 3], now: Instant) -> Option<f32> {
        if let Some(z) = p.z {
            return Some(z);
        }
        let near = flat2(p.at, me) <= GROUND_NEAR;
        if let Some(&(z, asked_near)) = self.ground.get(&p.id)
            && (asked_near || !near)
        {
            return Some(z);
        }
        if self.asked.get(&p.id).is_some_and(|t| now < *t + GROUND_EVERY) {
            return self.ground.get(&p.id).map(|g| g.0).or(p.z);
        }
        self.asked.insert(p.id.clone(), now);
        let at = [p.at[0], p.at[1], 0.0];
        let mut found = Vec::with_capacity(6);
        // From the sky down, each surface found and the next under it (a roof, then the street).
        let mut from = SKY;
        for _ in 0..4 {
            let Some(z) = (unsafe { ground_from(hook, at, from) }) else { break };
            found.push(z);
            from = z - 0.5;
        }
        if near && let Some(z) = unsafe { ground_from(hook, at, me[2] + 3.0) } {
            found.push(z);
        }
        let Some(z) = lowest_ground(&found, near.then_some(me[2])) else {
            return self.ground.get(&p.id).map(|g| g.0);
        };
        if near {
            let all: Vec<String> = found.iter().map(|f| format!("{f:.1}")).collect();
            log_line(hook, &format!("places: {} ({:.0} {:.0}): the point on the ground at z {z:.1} (the lowest of {}; the server gave none)", p.name, p.at[0], p.at[1], all.join(", ")));
        }
        self.ground.insert(p.id.clone(), (z, near));
        Some(z)
    }

    /// Whether the game stands still (paused): its clock has not moved for a while.
    unsafe fn paused(&mut self, hook: &Hook, now: Instant) -> bool {
        let clock = unsafe { cell(hook, GET_GAME_TIMER, &[]) } as u32 as i32 as i64;
        match self.clock {
            Some((was, since)) if was == clock => now.duration_since(since) > Duration::from_millis(150),
            _ => {
                self.clock = Some((clock, now));
                false
            }
        }
    }

    pub(super) unsafe fn tick(&mut self, hook: &Hook, ped: Entity, now: Instant) {
        if !crate::rp::is_rp() || !ped.valid() {
            if ped.valid() {
                unsafe { self.play(hook, ped, None) };
            }
            if !self.list.is_empty() || self.routed.is_some() {
                self.clear();
            }
            return;
        }
        if self.next_list.is_none_or(|t| now >= t) {
            self.next_list = Some(now + LIST_EVERY);
            self.list = crate::places::all();
            if let Some(note) = crate::places::take_note() {
                log_line(hook, &note);
            }
        }
        // A refusal of the server's: the game's own notification too (Home's notice is the other).
        while let Some(line) = crate::rp::take_said() {
            unsafe { say(hook, &line) };
            log_line(hook, &format!("places: said: {line}"));
        }
        let me = unsafe { coords(hook, ped) };
        if me == [0.0; 3] {
            return;
        }
        crate::places::set_me(me);

        // F10's mark, and the shift's point: the game's waypoint, so the game draws the route.
        if let Some((at, z, name)) = crate::places::take_mark() {
            unsafe { waypoint(hook, at, z.unwrap_or(me[2])) };
            log_line(hook, &format!("places: waypoint on {name} ({:.0} {:.0})", at[0], at[1]));
        }
        let job = self.list.iter().find(|p| p.id == "job").cloned();
        match &job {
            Some(j) if self.routed != Some(j.at) => {
                self.routed = Some(j.at);
                self.arrived = None;
                unsafe { waypoint(hook, j.at, j.z.unwrap_or(me[2])) };
                log_line(hook, &format!("places: the shift's point {} is the waypoint", j.name));
            }
            None => self.routed = None,
            _ => {}
        }
        if let Some(j) = &job
            && flat2(j.at, me) <= j.radius
            && self.arrived != Some(j.at)
        {
            self.arrived = Some(j.at);
            let what = j.use_.as_ref().map_or("ждите оплату".to_string(), |u| crate::places::prompt_line(u, &j.name));
            unsafe { say(hook, &format!("Вы на месте. {what}")) };
        }

        // The signs and the rings, the far ones first (the near drawn over them); nothing while
        // the game is paused, or without the camera.
        let dt = self.last.map_or(0.0, |t| now.duration_since(t).as_secs_f32()).min(0.25);
        self.last = Some(now);
        // LinkoArts: nothing either under larp's windows or the game's map (`crate::cover`).
        // Lying knocked out (larp's «Без сознания» over it) nothing is done at a place either.
        let covered = crate::cover::covered() || crate::rp::is_down();
        let paused = unsafe { self.paused(hook, now) } || covered;
        let read = if paused { None } else { unsafe { View::read(hook, me) } };
        if let Some((_, degrees)) = read
            && self.units_told != Some(degrees)
        {
            self.units_told = Some(degrees);
            log_line(hook, &format!("places: the camera's rotation reads in {}", if degrees { "degrees" } else { "radians" }));
        }
        let view = read.map(|(v, _)| v);
        if !paused && view.is_none() && self.no_view_told.is_none() {
            self.no_view_told = Some(now);
            log_line(hook, "places: no rendered camera: the signs and rings are not drawn");
        }
        let mut near: Vec<(f32, Place)> = self.list.iter().map(|p| (flat2(p.at, me), p.clone())).filter(|(d, _)| *d <= SIGN_RANGE).collect();
        near.sort_by(|a, b| b.0.total_cmp(&a.0));
        self.signs.retain(|id, _| near.iter().any(|(_, p)| p.id == *id));
        let ignore = unsafe { vehicle_in(hook, ped) }.unwrap_or(ped);
        let riding = ignore != ped;
        let mut probes = 0;
        let mut inside: Option<(f32, Place)> = None;
        for (d, p) in &near {
            // LinkoArts: the shift's point at a business's own spot (a supply hauled to its sign)
            // stands for the business while the shift lasts: one sign, and the shift's key.
            if job.as_ref().is_some_and(|j| stands_for(j, p)) {
                continue;
            }
            let Some(z) = (unsafe { self.height(hook, p, me, now) }) else { continue };
            let colour = tint(&p.kind);
            let lift = SIGN_HEIGHT + d * 0.01;
            let top = [p.at[0], p.at[1], z + lift];
            let sight = self.signs.entry(p.id.clone()).or_default();
            if let Some(v) = view {
                // Nothing between the camera and the sign (a wall, a house): probed now and then.
                if probes < SIGHTS_A_PASS && sight.next.is_none_or(|t| now >= t) {
                    probes += 1;
                    sight.next = Some(now + SIGHT_EVERY);
                    let far = distance(v.at, top);
                    sight.clear = match unsafe { probe(hook, v.at, top, ignore) } {
                        Some(hit) => distance(v.at, hit) >= far - SIGHT_SLACK,
                        None => true,
                    };
                }
                let (size, range) = sign_look(*d);
                let shown = unsafe { v.screen(hook, top) };
                let target = if sight.clear && shown.is_some() { range as f32 / 255.0 } else { 0.0 };
                sight.alpha = faded(sight.alpha, target, dt);
                let alpha = (sight.alpha * 255.0) as u32;
                if sight.clear && *d <= RING_RANGE {
                    unsafe { ring(hook, &v, p.at, z, reach_of(p), colour | 0xB0) };
                }
                // A column of the place's colour from the sign down to the point where E works.
                if sight.clear && *d <= COLUMN_RANGE && alpha > 4 {
                    unsafe { column(hook, &v, p.at, z, lift - 0.25, colour | (alpha * 0x90 / 255)) };
                }
                // Near and not drawn for a while: why, once (the owner's test saw none at all).
                if *d <= UNSEEN_NEAR && alpha <= 4 {
                    let since = *sight.unseen.get_or_insert(now);
                    if !sight.told && now.duration_since(since) >= UNSEEN_AFTER {
                        sight.told = true;
                        let why = if v.depth(top) < 0.5 {
                            "behind the camera".to_string()
                        } else if shown.is_none() {
                            "off the screen".to_string()
                        } else {
                            "something between the camera and it".to_string()
                        };
                        log_line(hook, &format!("places: the sign of {} ({:.0} m) not drawn: {why}", p.name, d));
                    }
                } else {
                    sight.unseen = None;
                }
                if let Some((x, y)) = shown
                    && alpha > 4
                {
                    let small = size * 0.72;
                    unsafe {
                        text(hook, &p.name, x + 0.0012, y + 0.0016, size, alpha.min(0xB0), 1);
                        text(hook, &p.name, x, y, size, colour | alpha, 1);
                        if !p.sign.is_empty() {
                            let y2 = y + size * 1.25;
                            if on_screen(x, y2) {
                                text(hook, &p.sign, x + 0.0010, y2 + 0.0014, small, alpha.min(0xB0), 1);
                                text(hook, &p.sign, x, y2, small, (ink::TEXT & 0xFFFF_FF00) | alpha, 1);
                            }
                        }
                    }
                }
            } else {
                sight.alpha = 0.0;
            }
            let shift_point = job.as_ref().is_some_and(|j| j.id == p.id);
            if p.use_.is_some()
                && *d <= reach_here(p, shift_point, riding)
                && (me[2] - z).abs() < height_of(p)
                && inside.as_ref().is_none_or(|(dd, q)| nearer(p, *d, q, *dd))
            {
                inside = Some((*d, p.clone()));
            }
        }

        // In the ring of a place whose key is E, on foot: E is the place's, not the car's beside it.
        if let Some((_, p)) = &inside
            && p.use_.as_ref().is_some_and(|u| u.vk == b'E')
            && unsafe { vehicle_in(hook, ped) }.is_none()
        {
            if self.enter_controls.is_empty() {
                self.enter_controls = ENTER_CONTROLS.iter().map(|n| u64::from(crate::model::joaat(n))).collect();
            }
            for c in &self.enter_controls {
                unsafe { call(hook, DISABLE_CONTROL_ACTION, &[0, *c, 1]) };
            }
        }

        // The key to hold, in the ring of a place with something to do; the job's scenario while held.
        let scenario = unsafe { self.key(hook, ped, inside.map(|(_, p)| p), paused, covered, now) };
        unsafe { self.play(hook, ped, scenario) };
    }

    /// The key of the place the player is in: held, its progress in the corner, the place's op sent
    /// at its end. The scenario to play while it is held (`point.anim`), if one fits.
    unsafe fn key(&mut self, hook: &Hook, ped: Entity, inside: Option<Place>, paused: bool, covered: bool, now: Instant) -> Option<u32> {
        crate::places::set_here(inside.as_ref());
        // Under larp's window E is the window's (a letter typed), not the place's: held no further.
        let inside = inside.filter(|_| !covered);
        let Some(p) = inside else {
            self.hold = None;
            self.let_go = false;
            // Research only: `place_use` outside any place is dropped, not kept for the next one.
            crate::places::take_press();
            return None;
        };
        let u = &crate::places::as_now(p.use_.as_ref()?);
        // LinkoArts: a point done on foot: out of the car first (the server would say `on_foot`).
        let riding = unsafe { vehicle_in(hook, ped) }.is_some();
        if u.foot && riding {
            self.hold = None;
            if !paused {
                unsafe { prompt(hook, &u.key, "Выйдите из машины", 0.0, false) };
            }
            return None;
        }
        // Research only (`place_use`): used at once, as the key held to its end would.
        let forced = crate::places::take_press();
        if forced {
            crate::places::used(u, &p.id);
            log_line(hook, &format!("places: {} used at {} ({}) by the test order place_use", u.key, p.id, u.action));
            self.hold = None;
            self.again = Some(now + AGAIN_AFTER);
            return None;
        }
        let down = (unsafe { GetAsyncKeyState(i32::from(u.vk)) } as u16) & 0x8000 != 0;
        if !down {
            self.let_go = false;
        }
        let waiting = self.again.is_some_and(|t| now < t);
        let progress = if down && !self.let_go && !waiting {
            let since = match &self.hold {
                Some((id, t)) if *id == p.id => *t,
                _ => {
                    self.hold = Some((p.id.clone(), now));
                    now
                }
            };
            let done = if u.hold_ms == 0 { 1.0 } else { (now.duration_since(since).as_millis() as f32 / u.hold_ms as f32).min(1.0) };
            if done >= 1.0 {
                crate::places::used(u, &p.id);
                log_line(hook, &format!("places: {} held at {} ({})", u.key, p.id, u.action));
                self.hold = None;
                self.let_go = true;
                self.again = Some(now + AGAIN_AFTER);
            }
            done
        } else {
            self.hold = None;
            0.0
        };
        if !paused {
            unsafe { prompt(hook, &u.key, &crate::places::prompt_line(u, &p.name), progress, waiting || self.let_go) };
        }
        self.hold.as_ref().filter(|_| !riding).and_then(|_| crate::jobs::scenario_of(&u.anim))
    }

    /// The job's scenario: started when a key is held on foot, the player's tasks cleared once when
    /// it is let go (or done, or the player left the ring).
    unsafe fn play(&mut self, hook: &Hook, ped: Entity, scenario: Option<u32>) {
        let [a, b] = ped.cells();
        match (scenario, self.playing) {
            (Some(h), None) => {
                self.playing = Some(h);
                unsafe { call(hook, TASK_START_SCENARIO_IN_PLACE_HASH, &[a, b, u64::from(h), (-1i64) as u64, 1, 0, u64::from((-1.0f32).to_bits()), 0]) };
                log_line(hook, &format!("places: the job's scenario {h:08X} while the key is held"));
            }
            (None, Some(_)) => {
                self.playing = None;
                unsafe { call(hook, id::CLEAR_PED_TASKS, &[a, b, 0, 0]) };
            }
            _ => {}
        }
    }
}

/// A ring of dots on the ground around `at`, `r` metres, each only where the camera sees it, and
/// a light of the place's colour on the ground in the middle (the game's own, hidden by walls).
unsafe fn ring(hook: &Hook, view: &View, at: [f32; 2], z: f32, r: f32, rgba: u32) {
    for i in 0..RING_POINTS {
        let a = i as f32 / RING_POINTS as f32 * std::f32::consts::TAU;
        let w = [at[0] + r * a.cos(), at[1] + r * a.sin(), z + 0.08];
        if let Some((x, y)) = unsafe { view.screen(hook, w) } {
            unsafe { rect(hook, x - 0.0018, y - 0.0028, 0.0036, 0.0056, rgba) };
        }
    }
    let f = |v: f32| u64::from(v.to_bits());
    let [xy, hz] = pack([at[0], at[1], z + 1.2]);
    let (red, green, blue) = (u64::from(rgba >> 24), u64::from((rgba >> 16) & 0xFF), u64::from((rgba >> 8) & 0xFF));
    unsafe { call(hook, DRAW_LIGHT_WITH_RANGE, &[xy, hz, red, green, blue, f(r + 1.5), f(4.0)]) };
}

/// A column of dots from `top` metres over the point down to it (the place's colour).
unsafe fn column(hook: &Hook, view: &View, at: [f32; 2], z: f32, top: f32, rgba: u32) {
    let steps = (top / COLUMN_STEP).ceil() as usize;
    for i in 0..=steps {
        let w = [at[0], at[1], z + 0.05 + i as f32 * COLUMN_STEP];
        if let Some((x, y)) = unsafe { view.screen(hook, w) } {
            unsafe { rect(hook, x - 0.0011, y - 0.0022, 0.0022, 0.0044, rgba) };
        }
    }
}

/// The prompt: the key in its cap, what holding it does, and how far along it is. At the bottom of
/// the screen, in the middle (Home's notices are at the top right: the owner's test saw them over
/// each other, 16.12).
unsafe fn prompt(hook: &Hook, key: &str, what: &str, progress: f32, done: bool) {
    // Above the game's subtitles (two lines from about 0.84 of the height down; the run of 19.12).
    let (left, top, width, height) = (0.36, 0.735, 0.28, 0.058);
    // On an RP server in its banner's look: black glass, an orange bar and key cap.
    let rp = crate::rp::is_rp();
    let (cap, cap_ink) = if rp { (ink::RP_ACCENT, ink::RP_INK) } else { (0xE9EEF7F0, 0x080B12FF) };
    unsafe {
        rect(hook, left, top, width, height, ink::glass());
        rect(hook, left, top, if rp { 0.0048 } else { 0.0032 }, height, ink::accent());
        // The key's cap.
        let (kx, ky, kw, kh) = (left + 0.014, top + 0.011, 0.024, 0.036);
        rect(hook, kx, ky, kw, kh, cap);
        text(hook, key, kx + kw * 0.5, ky + 0.004, 0.024, cap_ink, 1);
        let line = if done { "Готово".to_string() } else { what.to_string() };
        text(hook, &line, kx + kw + 0.012, top + 0.017, 0.0175, ink::TEXT, 0);
        // How long it is held.
        let (bx, by, bw) = (left + 0.014, top + height - 0.008, width - 0.028);
        rect(hook, bx, by, bw, 0.0035, ink::LINE);
        let fill = if done { bw } else { bw * progress };
        rect(hook, bx, by, fill, 0.0035, if done { ink::OK } else { ink::accent() });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sign_fades_out_past_its_full_range_and_shrinks() {
        let (near, a) = sign_look(5.0);
        let (mid, b) = sign_look(SIGN_FULL);
        let (far, c) = sign_look(SIGN_RANGE);
        assert_eq!((a, b, c), (255, 255, 0));
        assert!(near > mid && mid > far * 0.99);
        assert_eq!(tint("courier"), tint("job"));
    }

    #[test]
    fn the_camera_looks_north_at_yaw_zero_and_east_at_minus_a_quarter() {
        let n = ahead_of([0.0, 0.0, 0.0]);
        assert!((n[1] - 1.0).abs() < 1e-5 && n[0].abs() < 1e-5);
        let e = ahead_of([0.0, 0.0, -std::f32::consts::FRAC_PI_2]);
        assert!((e[0] - 1.0).abs() < 1e-5, "{e:?}");
        let v = View { at: [0.0, 0.0, 0.0], ahead: n };
        assert!(v.depth([0.0, 10.0, 0.0]) > 9.0);
        assert!(v.depth([0.0, -10.0, 0.0]) < 0.0, "behind the camera");
    }

    #[test]
    fn a_point_pressed_to_the_edge_is_not_drawn() {
        assert!(on_screen(0.5, 0.5));
        assert!(!on_screen(0.5, 1.0) && !on_screen(0.0, 0.4) && !on_screen(0.995, 0.5));
    }

    #[test]
    fn a_sign_fades_instead_of_blinking() {
        let a = faded(0.0, 1.0, 1.0 / 60.0);
        assert!(a > 0.0 && a < 0.2);
        assert_eq!(faded(0.95, 1.0, 0.1), 1.0);
        assert!(faded(1.0, 0.0, 1.0 / 60.0) > 0.8);
    }

    #[test]
    fn the_shifts_point_at_a_places_spot_stands_for_it() {
        let place = |id: &str, kind: &str, at: [f32; 2]| Place { id: id.into(), kind: kind.into(), name: String::new(), sign: String::new(), at, z: None, radius: 10.0, kind_title: String::new(), use_: None, reach: None, btype: String::new() };
        // A supply hauled to a business's sign: the shift's point is the one drawn and used.
        let (job, shop, bar) = (place("job", "supply", [10.0, 0.0]), place("shop_ocean", "business", [10.5, 0.5]), place("bar_1", "business", [20.0, 0.0]));
        let depot = place("trucker_depot", "trucker", [10.0, 0.0]);
        assert!(stands_for(&job, &shop) && !stands_for(&job, &bar) && !stands_for(&job, &job) && !stands_for(&job, &depot));
        // Standing in the rings of the point and of a business apart: the shift's key.
        assert!(nearer(&job, 2.5, &bar, 1.0) && !nearer(&bar, 1.0, &job, 2.5));
        // Any other two: the nearer's, as before.
        assert!(nearer(&shop, 1.0, &bar, 2.0) && !nearer(&shop, 2.0, &bar, 1.0));
        assert!(nearer(&depot, 1.0, &job, 2.0) && !nearer(&job, 2.0, &depot, 1.0));
    }

    #[test]
    fn the_cameras_rotation_is_read_in_the_units_that_have_the_player_ahead() {
        // The camera 4 m south of the player, looking north: yaw 0 either way, pitch -10.
        let (a, deg) = ahead_toward([-10.0, 0.0, 0.0], [0.0, -4.0, 1.5], [0.0, 0.0, 0.0]);
        assert!(deg && a[1] > 0.9, "{a:?}");
        // Looking east from the west of the player: yaw -90 degrees, or -pi/2 radians.
        let (a, deg) = ahead_toward([0.0, 0.0, -90.0], [-4.0, 0.0, 1.0], [0.0, 0.0, 0.0]);
        assert!(deg && a[0] > 0.9, "{a:?}");
        let (a, deg) = ahead_toward([0.0, 0.0, -std::f32::consts::FRAC_PI_2], [-4.0, 0.0, 1.0], [0.0, 0.0, 0.0]);
        assert!(!deg && a[0] > 0.9, "{a:?}");
        // First person (the camera at the head): by the numbers.
        assert!(ahead_toward([0.0, 0.0, 120.0], [0.0, 0.0, 1.7], [0.0, 0.0, 1.0]).1);
        assert!(!ahead_toward([0.1, 0.0, 2.0], [0.0, 0.0, 1.7], [0.0, 0.0, 1.0]).1);
    }

    #[test]
    fn near_the_player_the_ground_at_their_level_wins() {
        // A roof at 14 m and the street at 2 m: the player stands at 2.3 m.
        assert_eq!(pick_ground(&[14.0, 2.0], Some(2.3)), Some(2.0));
        assert_eq!(pick_ground(&[14.0, 2.0], None), Some(14.0));
        assert_eq!(pick_ground(&[], Some(0.0)), None);
    }

    #[test]
    fn the_lowest_ground_is_the_points_not_a_glass_roof() {
        // The police's glass awning at 8.7 m over the street at 1.4 m.
        assert_eq!(lowest_ground(&[8.7, 1.4], Some(1.6)), Some(1.4));
        assert_eq!(lowest_ground(&[8.7, 1.4], None), Some(1.4));
        // The sea's floor and a hole far under the player are none.
        assert_eq!(lowest_ground(&[5.0, -40.0], None), Some(5.0));
        assert_eq!(lowest_ground(&[30.0, 2.0], Some(30.2)), Some(30.0), "a rooftop helipad the player stands on");
        assert_eq!(lowest_ground(&[], None), None);
    }

    #[test]
    fn driven_up_to_the_shifts_point_its_whole_radius_counts() {
        let p = Place { id: "job".into(), kind: "job".into(), name: String::new(), sign: String::new(), at: [0.0, 0.0], z: None, radius: 12.0, kind_title: String::new(), use_: None, reach: None, btype: String::new() };
        // On foot: the key's own reach.
        assert_eq!(reach_here(&p, true, false), ACT_RADIUS);
        // In a car at the shift's point: the point's radius (the server's 12 m).
        assert_eq!(reach_here(&p, true, true), 12.0);
        // Any other place: not from a car.
        assert_eq!(reach_here(&p, false, true), ACT_RADIUS);
    }
}
