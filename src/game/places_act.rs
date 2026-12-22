//! LinkoArts: the RP places in the world (`crate::places`), drawn by the overlay every frame:
//! a ring on the ground of the place's radius, a sign over it (its name and what is done there),
//! and, in the ring of a place with something to do, the key to hold in the top right corner with
//! its progress.  Held to the end, the place's op goes to the server once (it checks the distance).
//!
//! The shift's point is the game's waypoint (the game draws the route to it), and arriving is told
//! in the corner.  F10's `rp_mark` puts the waypoint on any place.
//!
//! What it costs: a place near is one point put on the screen by the game
//! (`GET_SCREEN_COORD_FROM_WORLD_COORD`), a drawn one four more; the log says it ([`COST_EVERY`]).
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
//!
//! LinkoArts, 22.12 (the owner: «точка в мире прозрачная, её находишь случайно»): the signs were
//! hidden by the mod itself. ViceHook answers every native in one buffer, and the camera's place
//! was read from it after its rotation had been written over it: the camera «stood» at the world's
//! origin, so every point was «behind» it ([`View::read`]).
//!
//! LinkoArts, 22.12, THE LOOK NOW (the owner's choice, in place of the rings, the lights, the beams and
//! the plates of words told of above): a place is one small round badge ([`badge_act`]), over the head
//! of the NPC who stands there or a little over the ground. It comes on from [`SHOWN_FROM`] metres and is
//! whole from [`WHOLE_AT`]; the nearest one that is seen and the shift's own point are shown, no more.
//! Words are only the prompt's, at the bottom of the screen, by the place; from afar the route on the
//! map leads to the shift's point.
//!
//! The overlay is drawn after the frame and knows no depth: a ray from the camera says whether a badge
//! is seen ([`SIGHTS_A_PASS`]), and the player's own body or car, by their box on the screen ([`Own`]),
//! covers whatever is farther than they are, this very frame.

use super::*;
use super::badge_act::Art;
use crate::places::{Place, SIGN_RANGE, Standing};

/// The game's waypoint at a place: three plain floats and a flag (VISE's notes: not a packed
/// vector on 1.0.2.1).
const SET_NEW_WAYPOINT_AT_COORD: u64 = 0x43D5_F41A_ED04_7FF0;
const LIST_EVERY: Duration = Duration::from_millis(250);
const GROUND_EVERY: Duration = Duration::from_secs(1);
/// A badge comes on from this far and is whole from here, metres.
const SHOWN_FROM: f32 = 25.0;
const WHOLE_AT: f32 = 15.0;
/// The badge's height on the screen: at the player, and at [`SHOWN_FROM`].
const BADGE: (f32, f32) = (0.046, 0.030);
/// The prompt's height on the screen, and how far under the NPC's badge it is.
const PLATE: f32 = 0.046;
const PLATE_GAP: f32 = 0.006;
/// The badge's middle over an NPC's feet (over their head), and over a place's ground.
const OVER_NPC: f32 = 2.1;
const OVER_GROUND: f32 = 1.4;
/// The one shown stays till another is nearer by this much (two as far would take turns).
const STAYS: f32 = 1.0;
/// At most this many places' ground is looked for in a pass (up to five calls each).
const GROUNDS_A_PASS: usize = 2;
/// How often the window's proportions are measured, and the passes' time is said in the log.
const ASPECT_EVERY: Duration = Duration::from_secs(1);
/// The window's shape as last measured, for the other prompts (`cuffs_act`); 16:9 till then.
static SHAPE: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new((16.0f32 / 9.0).to_bits());

pub(super) fn shape() -> f32 {
    f32::from_bits(SHAPE.load(std::sync::atomic::Ordering::Relaxed))
}
const COST_EVERY: Duration = Duration::from_secs(60);
/// After a key held to its end: no second one for this long (and the key let go first).
const AGAIN_AFTER: Duration = Duration::from_secs(2);
/// The key works this close to the point at most (the server's radius when smaller), and this
/// close in height.
const ACT_RADIUS: f32 = 3.0;
const ACT_HEIGHT: f32 = 2.5;
/// A place this near the shift's point is the same spot.
const SAME_SPOT: f32 = 2.0;
/// Nearer than this the ground is asked for at the player's own level (and asked again once).
const GROUND_NEAR: f32 = 60.0;
/// Ground lower than this is under the sea (its level is 0).
const SEA_BED: f32 = -1.0;
/// How often each sign's line of sight is probed, and at most how many probes a pass.
const SIGHT_EVERY: Duration = Duration::from_millis(250);
const SIGHTS_A_PASS: usize = 4;
/// Something this near the point asked for does not hide it (the ground's own unevenness).
const SIGHT_SLACK: f32 = 0.5;
/// The halves of the player's own box and of their car's: across, along, up (metres).
pub(super) const OWN_BODY: [f32; 3] = [0.35, 0.35, 0.95];
pub(super) const OWN_CAR: [f32; 3] = [1.05, 2.5, 0.85];
/// The camera this near the player (first person) sees neither their body nor their car.
pub(super) const OWN_EYES: f32 = 1.2;
/// A sign this near that stays unseen this long says why in the log, once a place.
const UNSEEN_NEAR: f32 = 20.0;
const UNSEEN_AFTER: Duration = Duration::from_secs(3);
/// The game's «enter a vehicle» controls, held off in the ring of a place on foot (E is the
/// place's there; RAGE's names, as `rp_act`'s jail and cuffs).
const DISABLE_CONTROL_ACTION: u64 = 0xF863_0943_0166_4992;
const ENTER_CONTROLS: [&str; 2] = ["INPUT_ENTER", "INPUT_VEH_ENTER"];
/// How much of the badge's own size the player's body must clear it by to be off it again.
const OWN_LEAVE: f32 = 0.35;
/// How fast a sign fades in and out (its whole opacity a second times this).
const FADE_RATE: f32 = 6.0;
/// The screen's border no point is drawn in (the projection presses points off it there).
const EDGE: f32 = 0.02;
const GET_FINAL_RENDERED_CAM_COORD: u64 = 0x13D4_BE90_ACAD_1FDA;
const GET_FINAL_RENDERED_CAM_ROT: u64 = 0x7A22_D935_9FD9_7A42;
const GET_GAME_TIMER: u64 = 0x582C_0998_B098_1713;
/// The knockout's own (`rp_act`): a scenario by its hash, in place.
const TASK_START_SCENARIO_IN_PLACE_HASH: u64 = 0xEDD6_EAB0_ADB4_ABC9;

#[derive(Default)]
pub(super) struct PlacesAct {
    list: Vec<Card>,
    art: Art,
    /// The window's width over its height, and when it is next measured.
    aspect: Option<(f32, Instant)>,
    cost: Cost,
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
    /// Where the prompt goes, and why the key does nothing here (this pass's).
    plate: Plate,
    why: Option<&'static str>,
    pad: super::pad::Pad,
    /// The NPCs without anything to do at them, said once each.
    mute: Vec<String>,
}

/// A place as it is drawn, worked out when the list is read (not every frame).
#[derive(Clone)]
struct Card {
    p: Place,
    standing: Standing,
    icon: &'static str,
    /// Where the NPC of the place stands (their feet), once made.
    npc: Option<[f32; 3]>,
    /// Why its key does nothing for this player now.
    why: Option<&'static str>,
}

impl Card {
    fn new(p: Place, shift: Option<&str>, faction: &str, on_duty: bool) -> Card {
        let kind = crate::places::business_kind(&p.kind, &p.btype).unwrap_or_else(|| crate::places::mark_kind(&p.kind));
        let standing = crate::places::standing(&p, shift, faction, on_duty);
        Card { standing, why: crate::places::why_not(&p, standing, faction), icon: badge_act::icon_of(kind), npc: crate::places::npc_of(&p.id), p }
    }
}

/// Where the prompt of the place the player is at goes.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
enum Plate {
    /// No NPC there: the bottom of the screen.
    #[default]
    Bottom,
    /// In the middle, its top here: the cuffs' own (`prompt_at`).
    At(f32),
    /// An NPC there, not seen now (a wall, off the screen): no prompt.
    Hidden,
    /// By the NPC, under their badge: its middle and top, and the player's own body to keep off.
    By { mid: f32, top: f32, own: Option<[f32; 4]> },
}

impl Plate {
    /// The left and top of a prompt `wide`; none where it has no room.
    fn corner(self, wide: f32) -> Option<(f32, f32)> {
        match self {
            Plate::Bottom => Some((0.5 - wide * 0.5, 0.880)),
            Plate::At(top) => Some((0.5 - wide * 0.5, top)),
            Plate::Hidden => None,
            Plate::By { mid, top, own } => {
                let left = mid - wide * 0.5;
                let left = match own {
                    Some(o) if overlap(o, [left, top, wide, PLATE]) => {
                        let (right, before) = (o[0] + o[2] + 0.008, o[0] - 0.008 - wide);
                        if right + wide <= 1.0 - EDGE { right } else { before }
                    }
                    _ => left,
                };
                let left = if own.is_some() { left } else { left.clamp(EDGE, (1.0 - EDGE - wide).max(EDGE)) };
                (left >= 0.0).then_some((left, top.clamp(EDGE, 1.0 - EDGE - PLATE)))
            }
        }
    }
}

/// What the passes take, for the log.
#[derive(Default)]
struct Cost {
    since: Option<Instant>,
    passes: u32,
    sum: Duration,
    most: Duration,
    drawn: usize,
    /// The rays among it: how many and how long.
    rays: u32,
    rays_took: Duration,
}

impl Cost {
    /// [`seen`], counted and timed.
    unsafe fn ray(&mut self, hook: &Hook, view: &View, to: [f32; 3], ignore: Entity) -> bool {
        let t = Instant::now();
        let clear = unsafe { seen(hook, view, to, ignore) };
        self.rays += 1;
        self.rays_took += t.elapsed();
        clear
    }
}

/// A place whose badge could be drawn this pass.
#[derive(Clone, Copy, Debug)]
struct Spot {
    card: usize,
    d: f32,
    /// Its box on the screen: left, top, width, height.
    on: [f32; 4],
    look: f32,
    /// Seen: not behind a wall nor behind the player.
    seen: bool,
    /// The player's own body or car is before it.
    behind_own: bool,
}

/// LinkoArts: a badge's state between passes.
#[derive(Default)]
struct Sight {
    alpha: f32,
    /// How far the badge is up for the prompt under it, 0 to 1.
    lift: f32,
    clear: bool,
    /// The probes in a row that did not reach it; the player's own body was before it last pass.
    blocked: u8,
    own: bool,
    next: Option<Instant>,
    /// Since when it is near and not drawn, and whether that was said.
    unseen: Option<Instant>,
    told: bool,
}

impl Sight {
    /// A probe's answer. One ray cut by someone walking by, or by a post passed on the way, hides
    /// nothing: the badge blinked on the walk (22.12). Two in a row do; one that reaches it shows it.
    fn probed(&mut self, reached: bool) {
        self.blocked = if reached { 0 } else { self.blocked.saturating_add(1) };
        self.clear = reached || (self.clear && self.blocked < 2);
    }
}

/// LinkoArts: the rendered camera this pass: where it is and the way it looks.
#[derive(Clone, Copy)]
pub(super) struct View {
    pub(super) at: [f32; 3],
    pub(super) ahead: [f32; 3],
}

impl View {
    /// The rendered camera, looking the way that has `me` (the player) ahead of it
    /// ([`ahead_toward`]: the rotation's units are not taken on trust); whether it read as degrees.
    /// Each answer is copied before the next native is called: ViceHook has one buffer for all.
    pub(super) unsafe fn read(hook: &Hook, me: [f32; 3]) -> Option<(View, bool)> {
        let vector = |native: u64, cells: &[u64]| {
            let ret = unsafe { call(hook, native, cells) };
            (!ret.is_null()).then(|| unsafe { unpack([*ret, *ret.add(1)]) })
        };
        let at = vector(GET_FINAL_RENDERED_CAM_COORD, &[])?;
        let rot = vector(GET_FINAL_RENDERED_CAM_ROT, &[2])?;
        if at == [0.0; 3] || !at.iter().chain(&rot).all(|v| v.is_finite()) {
            return None;
        }
        let (ahead, degrees) = ahead_toward(rot, at, me);
        Some((View { at, ahead }, degrees))
    }

    /// How far ahead of the camera `w` is, along the way it looks.
    pub(super) fn depth(&self, w: [f32; 3]) -> f32 {
        (0..3).map(|i| (w[i] - self.at[i]) * self.ahead[i]).sum()
    }

    /// Where `w` is on the screen: only in front of the camera and inside the screen's border.
    pub(super) unsafe fn screen(&self, hook: &Hook, w: [f32; 3]) -> Option<(f32, f32)> {
        if self.depth(w) < 0.5 {
            return None;
        }
        let (x, y) = unsafe { screen_of(hook, w) }?;
        on_screen(x, y).then_some((x, y))
    }

    /// The camera's right, level.
    fn right(&self) -> [f32; 3] {
        let l = self.ahead[0].hypot(self.ahead[1]).max(1e-3);
        [self.ahead[1] / l, -self.ahead[0] / l, 0.0]
    }

    /// The window's width over its height, by how the game itself draws a metre across and a metre
    /// up in the middle of the view.
    pub(super) unsafe fn aspect(&self, hook: &Hook) -> Option<f32> {
        let lens = unsafe { self.lens(hook) }?;
        Some((lens.up / lens.across).clamp(1.0, 4.0))
    }

    /// The camera's up.
    fn up(&self) -> [f32; 3] {
        let (r, a) = (self.right(), self.ahead);
        [r[1] * a[2], -r[0] * a[2], r[0] * a[1] - r[1] * a[0]]
    }

    /// How the game puts the world on the screen, by three points in the middle of the view: for
    /// what is off the screen too, where the game itself gives no answer.
    unsafe fn lens(&self, hook: &Hook) -> Option<Lens> {
        let (r, a, up) = (self.right(), self.ahead, self.up());
        let mid = [0, 1, 2].map(|i| self.at[i] + a[i] * 10.0);
        let by = |v: [f32; 3]| [0, 1, 2].map(|i| mid[i] + v[i]);
        let (cx, cy) = unsafe { self.screen(hook, mid) }?;
        let (rx, _) = unsafe { self.screen(hook, by(r)) }?;
        let (_, uy) = unsafe { self.screen(hook, by(up)) }?;
        let (dx, dy) = ((rx - cx).abs(), (uy - cy).abs());
        (dx > 1e-4 && dy > 1e-4).then_some(Lens { mid: (cx, cy), across: dx * 10.0, up: dy * 10.0 })
    }

}

/// The player's own body, or the car they are in, on the screen: its box and how far ahead it is.
#[derive(Clone, Copy, Debug)]
pub(super) struct Own {
    on: [f32; 4],
    depth: f32,
}

/// The middle of the view on the screen, and how much of the screen a metre is a metre off.
#[derive(Clone, Copy, Debug)]
struct Lens {
    mid: (f32, f32),
    across: f32,
    up: f32,
}

impl Own {
    /// `half`: across, along and up, about `at`, facing `ahead`. None for a camera at their eyes.
    pub(super) unsafe fn read(hook: &Hook, view: &View, at: [f32; 3], ahead: [f32; 3], half: [f32; 3]) -> Option<Own> {
        let depth = view.depth(at);
        // Only a camera within the body itself (at its eyes) sees nothing of it: one close behind sees
        // the head all the larger (22.12, seen in the game: a ring over the hair, under a wall).
        if (view.at[0] - at[0]).hypot(view.at[1] - at[1]) < half[0] || depth < 0.3 {
            return None;
        }
        let lens = unsafe { view.lens(hook) }?;
        let (right, up) = (view.right(), view.up());
        let l = ahead[0].hypot(ahead[1]).max(1e-3);
        let (fx, fy) = (ahead[0] / l, ahead[1] / l);
        let (mut lo, mut hi) = ([f32::MAX; 2], [f32::MIN; 2]);
        for i in 0..8 {
            let k = |bit: usize| if i & bit == 0 { -1.0f32 } else { 1.0 };
            let (a, b, c) = (half[0] * k(1), half[1] * k(2), half[2] * k(4));
            let off = [at[0] + fy * a + fx * b - view.at[0], at[1] - fx * a + fy * b - view.at[1], at[2] + c - view.at[2]];
            let along = |v: [f32; 3]| (0..3).map(|i| off[i] * v[i]).sum::<f32>();
            // (Each corner by the lens, not asked of the game: it gives none off the screen, and with
            // the feet out of the frame the box was a strip at the head's top.)
            let deep = along(view.ahead).max(0.3);
            let (x, y) = (lens.mid.0 + lens.across * along(right) / deep, lens.mid.1 - lens.up * along(up) / deep);
            (lo, hi) = ([lo[0].min(x), lo[1].min(y)], [hi[0].max(x), hi[1].max(y)]);
        }
        let (lo, hi) = (lo.map(|v| v.clamp(-0.5, 1.5)), hi.map(|v| v.clamp(-0.5, 1.5)));
        Some(Own { on: [lo[0], lo[1], hi[0] - lo[0], hi[1] - lo[1]], depth })
    }

    /// Whether they stand before what is drawn in `b`, `depth` ahead.
    pub(super) fn covers(&self, b: [f32; 4], depth: f32) -> bool {
        depth > self.depth && overlap(self.on, b)
    }
}

/// Whether a ray from the camera reaches `to` (`ignore` apart).
pub(super) unsafe fn seen(hook: &Hook, view: &View, to: [f32; 3], ignore: Entity) -> bool {
    match unsafe { probe(hook, view.at, to, ignore) } {
        Some(hit) => distance(view.at, hit) >= distance(view.at, to) - SIGHT_SLACK,
        None => true,
    }
}

/// The rendered camera now: where it is and the way it looks (`police_act`'s spotlight may use it).
#[allow(dead_code)]
pub(super) unsafe fn camera(hook: &Hook, me: [f32; 3]) -> Option<([f32; 3], [f32; 3])> {
    unsafe { View::read(hook, me) }.map(|(v, _)| (v.at, v.ahead))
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
    let fit = || found.iter().copied().filter(|z| *z > -20.0 && near_z.is_none_or(|me| *z > me - 12.0));
    // The bed of the sea is no place to stand (22.12, Vice City Marina: the rings lay at -5 under the
    // pier): what is over the water, else the water's own level.
    fit().filter(|z| *z > SEA_BED).min_by(f32::total_cmp).or_else(|| fit().next().map(|_| 0.0))
}

/// Whether a point of the screen is inside its border.
fn on_screen(x: f32, y: f32) -> bool {
    (EDGE..=1.0 - EDGE).contains(&x) && (EDGE..=1.0 - EDGE).contains(&y)
}

/// `b` with `by` of its own width and height more on each side: the player's body, once before the
/// badge, must leave this much more to be off it (the walk's sway made it blink at the edge).
fn wider([x, y, w, h]: [f32; 4], by: f32) -> [f32; 4] {
    [x - w * by, y - h * by, w * (1.0 + 2.0 * by), h * (1.0 + 2.0 * by)]
}

/// A sign's opacity one step on toward `target`.
pub(super) fn faded(alpha: f32, target: f32, dt: f32) -> f32 {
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

/// The badge's height on the screen and its opacity `d` metres away.
fn badge_look(d: f32, s: Standing) -> (f32, f32) {
    let k = (d / SHOWN_FROM).clamp(0.0, 1.0);
    let most = if s == Standing::Shut { 0.6 } else { 1.0 };
    (BADGE.0 + (BADGE.1 - BADGE.0) * k, ((SHOWN_FROM - d) / (SHOWN_FROM - WHOLE_AT)).clamp(0.0, 1.0) * most)
}

/// The badges drawn last and when: the names over heads keep off them (`tags_act`).
static PLATES: Mutex<(Option<Instant>, Vec<[f32; 4]>)> = Mutex::new((None, Vec::new()));

pub(super) fn plates() -> Vec<[f32; 4]> {
    let Ok(p) = PLATES.lock() else { return Vec::new() };
    if p.0.is_some_and(|t| t.elapsed() < Duration::from_millis(500)) { p.1.clone() } else { Vec::new() }
}

/// The box of a badge `h` high about `at`: round on a screen of that `aspect`.
fn badge_box(at: (f32, f32), h: f32, aspect: f32) -> [f32; 4] {
    let w = h / aspect;
    [at.0 - w * 0.5, at.1 - h * 0.5, w, h]
}

pub(super) fn overlap(a: [f32; 4], b: [f32; 4]) -> bool {
    a[0] < b[0] + b[2] && b[0] < a[0] + a[2] && a[1] < b[1] + b[3] && b[1] < a[1] + a[3]
}

/// Which are drawn: the shift's own point, and the nearest other that is seen, one of use now before one
/// that is not; the one `shown` till now stays while another is no nearer by [`STAYS`]. Not one over
/// the other.
fn choose(spots: &[Spot], cards: &[Card], shown: impl Fn(&str) -> bool) -> [Option<usize>; 2] {
    let id = |s: &Spot| cards[s.card].p.id.as_str();
    let mine = spots.iter().position(|s| s.seen && id(s) == "job");
    let far = |s: &Spot| (cards[s.card].standing == Standing::Shut, s.d - if shown(id(s)) { STAYS } else { 0.0 });
    let other = (0..spots.len())
        .filter(|i| spots[*i].seen && id(&spots[*i]) != "job" && !mine.is_some_and(|m| overlap(spots[m].on, spots[*i].on)))
        .min_by(|a, b| {
            let (a, b) = (far(&spots[*a]), far(&spots[*b]));
            a.0.cmp(&b.0).then(a.1.total_cmp(&b.1))
        });
    [mine, other]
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

/// Of two places the player stands in, whose key it is: the shift's point before any other (it is
/// often at its base's own sign, whose key would end the shift and lose the load: civil jobs,
/// 22.12), else the nearer's.
fn nearer(p: &Place, d: f32, than: &Place, dd: f32) -> bool {
    match (p.id == "job", than.id == "job") {
        (true, false) => true,
        (false, true) => false,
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
    unsafe fn height(&mut self, hook: &Hook, p: &Place, me: [f32; 3], now: Instant, grounds: &mut usize) -> Option<f32> {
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
        if *grounds >= GROUNDS_A_PASS {
            return self.ground.get(&p.id).map(|g| g.0);
        }
        *grounds += 1;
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
        let started = Instant::now();
        let me = unsafe { coords(hook, ped) };
        if me != [0.0; 3] && self.next_list.is_none_or(|t| now >= t) {
            self.next_list = Some(now + LIST_EVERY);
            // (A little over the range: a car goes 15 m before the list is read again.)
            let shift = crate::rp::shift_job();
            let (faction, on_duty) = crate::rpcity::service();
            self.list = crate::places::near(me, SIGN_RANGE + 20.0).into_iter().map(|p| Card::new(p, shift.as_deref(), &faction, on_duty)).collect();
            if let Some(note) = crate::places::take_note() {
                log_line(hook, &note);
            }
        }
        // A refusal of the server's: the game's own notification too (Home's notice is the other).
        while let Some(line) = crate::rp::take_said() {
            unsafe { say(hook, &line) };
            log_line(hook, &format!("places: said: {line}"));
        }
        if me == [0.0; 3] {
            return;
        }
        crate::places::set_me(me);

        // F10's mark, and the shift's point: the game's waypoint, so the game draws the route.
        if let Some((at, z, name)) = crate::places::take_mark() {
            unsafe { waypoint(hook, at, z.unwrap_or(me[2])) };
            log_line(hook, &format!("places: waypoint on {name} ({:.0} {:.0})", at[0], at[1]));
        }
        let job = self.list.iter().find(|c| c.p.id == "job").map(|c| c.p.clone());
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

        // The badges; nothing while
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
            log_line(hook, "places: no rendered camera: the badges are not drawn");
        }
        // The rays pass the player by, not their car, unless the camera is in it; the body and the car
        // seen from outside cover by their box on the screen.
        let car = unsafe { vehicle_in(hook, ped) };
        let within = view.is_some_and(|v| distance(v.at, me) < OWN_EYES);
        let ignore = car.filter(|_| within).unwrap_or(ped);
        let own = view.and_then(|v| match car {
            Some(car) => unsafe { Own::read(hook, &v, coords(hook, car), forward(hook, car), OWN_CAR) },
            None => unsafe { Own::read(hook, &v, me, v.ahead, OWN_BODY) },
        });
        self.pad.read(now);
        let inside = unsafe { self.draw(hook, view, own, me, ignore, car.is_some(), job.as_ref(), now, dt) };
        self.count(hook, started.elapsed(), now);

        // In the ring of a place whose key is E, on foot: E is the place's, not the car's beside it.
        if let Some((_, p)) = &inside
            && p.use_.as_ref().is_some_and(|u| u.vk == b'E' || self.pad.on)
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

    /// The passes' time, said once a [`COST_EVERY`].
    fn count(&mut self, hook: &Hook, took: Duration, now: Instant) {
        let c = &mut self.cost;
        let since = *c.since.get_or_insert(now);
        c.passes += 1;
        c.sum += took;
        c.most = c.most.max(took);
        if now.duration_since(since) >= COST_EVERY {
            let mean = c.sum.as_secs_f64() * 1000.0 / f64::from(c.passes);
            log_line(hook, &format!("places: a pass takes {mean:.2} ms, {:.2} ms at most ({} passes, up to {} places drawn, {} near); the rays: {:.1} a pass, {:.3} ms a pass, {:.1} us each", c.most.as_secs_f64() * 1000.0, c.passes, c.drawn, self.list.len(), f64::from(c.rays) / f64::from(c.passes), c.rays_took.as_secs_f64() * 1000.0 / f64::from(c.passes), c.rays_took.as_secs_f64() * 1e6 / f64::from(c.rays.max(1))));
            *c = Cost::default();
        }
    }

    /// The badges of the places near; the place whose key the player can hold.
    #[allow(clippy::too_many_arguments)]
    unsafe fn draw(&mut self, hook: &Hook, view: Option<View>, own: Option<Own>, me: [f32; 3], ignore: Entity, riding: bool, job: Option<&Place>, now: Instant, dt: f32) -> Option<(f32, Place)> {
        let cards = std::mem::take(&mut self.list);
        // (Indices, nearest first: no place is copied for a frame.)
        let mut near: Vec<(f32, usize)> = cards.iter().enumerate().map(|(i, c)| (flat2(c.p.at, me), i)).filter(|(d, i)| *d <= SHOWN_FROM.max(cards[*i].p.radius).max(reach_of(&cards[*i].p))).collect();
        near.sort_by(|a, b| a.0.total_cmp(&b.0));
        self.signs.retain(|id, _| near.iter().any(|(_, i)| cards[*i].p.id == *id));
        if let Some(v) = view
            && self.aspect.is_none_or(|(_, t)| now >= t)
        {
            let was = self.aspect.map_or(16.0 / 9.0, |a| a.0);
            let shape = unsafe { v.aspect(hook) }.unwrap_or(was);
            SHAPE.store(shape.to_bits(), std::sync::atomic::Ordering::Relaxed);
            self.aspect = Some((shape, now + ASPECT_EVERY));
        }
        let aspect = self.aspect.map_or(16.0 / 9.0, |a| a.0);
        let (mut probes, mut grounds) = (0, 0);
        let mut inside: Option<(f32, usize)> = None;
        let mut spots: Vec<Spot> = Vec::with_capacity(near.len());
        for &(d, i) in &near {
            let (c, p) = (&cards[i], &cards[i].p);
            if c.npc.is_some() && p.use_.is_none() && p.id != "job" && !self.mute.contains(&p.id) {
                self.mute.push(p.id.clone());
                log_line(hook, &format!("places: the NPC of {} ({}) has nothing to do at them: no key is shown", p.name, p.id));
            }
            // LinkoArts: the shift's point at a business's own spot (a supply hauled to its sign)
            // stands for the business while the shift lasts: one sign, and the shift's key.
            if job.is_some_and(|j| stands_for(j, p)) {
                continue;
            }
            let known = unsafe { self.height(hook, p, me, now, &mut grounds) };
            let shift_point = job.is_some_and(|j| j.id == p.id);
            if let Some(z) = known
                && p.use_.is_some()
                && d <= reach_here(p, shift_point, riding)
                && (me[2] - z).abs() < height_of(p)
                && inside.is_none_or(|(dd, q)| nearer(p, d, &cards[q].p, dd))
            {
                inside = Some((d, i));
            }
            let Some(z) = known else { continue };
            // Over the NPC's head; without one (not made yet, too) over the ground.
            let top = match c.npc {
                Some(feet) => [feet[0], feet[1], feet[2] + OVER_NPC],
                None => [p.at[0], p.at[1], z + OVER_GROUND],
            };
            let sight = self.signs.entry(p.id.clone()).or_default();
            let Some(v) = view else {
                sight.alpha = 0.0;
                continue;
            };
            let (size, look) = badge_look(d, c.standing);
            // At the very spot of a place without an NPC: the prompt says it, nothing in the face.
            let look = if c.npc.is_none() { look * ((d - 0.8) / 0.8).clamp(0.0, 1.0) } else { look };
            let shown = unsafe { v.screen(hook, top) };
            // Nothing between the camera and the badge (a wall, a house): probed now and then, and
            // only for one that would be drawn.
            if shown.is_some() && look > 0.0 && probes < SIGHTS_A_PASS && sight.next.is_none_or(|t| now >= t) {
                probes += 1;
                sight.next = Some(now + SIGHT_EVERY);
                sight.probed(unsafe { self.cost.ray(hook, &v, top, ignore) });
            }
            let on = shown.map(|at| badge_box(at, size, aspect));
            // The player's own body or car before it.
            let behind_own = on.zip(own.as_ref()).is_some_and(|(b, o)| o.covers(if sight.own { wider(b, OWN_LEAVE) } else { b }, v.depth(top)));
            sight.own = behind_own;
            // Near and not to be seen for a while: why, once (the owner's test saw none at all).
            let seen = on.is_some() && sight.clear && !behind_own && look > 0.0;
            if d <= UNSEEN_NEAR && look > 0.0 && !seen {
                let since = *sight.unseen.get_or_insert(now);
                if !sight.told && now.duration_since(since) >= UNSEEN_AFTER {
                    sight.told = true;
                    let why = if v.depth(top) < 0.5 {
                        "behind the camera"
                    } else if on.is_none() {
                        "off the screen"
                    } else if behind_own {
                        "behind the player"
                    } else {
                        "something between the camera and it"
                    };
                    log_line(hook, &format!("places: the badge of {} ({:.0} m) not drawn: {why}", p.name, d));
                }
            } else {
                sight.unseen = None;
            }
            match on {
                Some(on) => spots.push(Spot { card: i, d, on, look, seen, behind_own }),
                None => sight.alpha = 0.0,
            }
        }
        // By an NPC the prompt is at them, seen as their badge is; the badge goes up to make room.
        let by = inside.filter(|(_, i)| cards[*i].npc.is_some()).map(|(_, i)| i);
        let by_spot = by.and_then(|i| spots.iter().find(|s| s.card == i)).copied();
        let clear = by.is_some_and(|i| self.signs.get(&cards[i].p.id).is_some_and(|s| s.clear));
        self.why = inside.and_then(|(_, i)| cards[i].why);
        self.plate = match (by, by_spot) {
            (None, _) => Plate::Bottom,
            (Some(_), Some(s)) if clear => {
                let body = if s.behind_own { own.as_ref().map(|o| o.on) } else { None };
                Plate::By { mid: s.on[0] + s.on[2] * 0.5, top: s.on[1] + s.on[3] - PLATE, own: body }
            }
            _ => Plate::Hidden,
        };
        let raised = |i: usize| clear && by == Some(i);
        if view.is_some() {
            let chosen = choose(&spots, &cards, |id| self.signs.get(id).is_some_and(|s| s.alpha > 0.0));
            if let Ok(mut p) = PLATES.lock() {
                *p = (Some(now), chosen.iter().flatten().map(|i| spots[*i].on).collect());
            }
            self.cost.drawn = self.cost.drawn.max(chosen.iter().flatten().count());
            // One picture a pass is loaded, till all that are needed are.
            self.art.load_one(hook, chosen.iter().flatten().map(|i| cards[spots[*i].card].icon));
            for (i, s) in spots.iter().enumerate() {
                let c = &cards[s.card];
                let Some(sight) = self.signs.get_mut(&c.p.id) else { continue };
                // (The own body moves with the player: no fading out over it.)
                // The one whose prompt is shown has its badge, and nothing else is over the two.
                let over = by_spot.is_some_and(|b| raised(b.card) && b.card != s.card && overlap(s.on, wider(b.on, 1.5)));
                let target = if raised(s.card) || (chosen.contains(&Some(i)) && !over) { s.look } else { 0.0 };
                sight.lift = faded(sight.lift, if raised(s.card) { 1.0 } else { 0.0 }, dt);
                let on = [s.on[0], s.on[1] - (PLATE + PLATE_GAP) * sight.lift, s.on[2], s.on[3]];
                sight.alpha = if s.behind_own { 0.0 } else { faded(sight.alpha, target, dt) };
                if sight.alpha > 0.02 {
                    unsafe { self.art.badge(hook, c.icon, on, sight.alpha) };
                }
            }
        }
        let inside = inside.map(|(d, i)| (d, cards[i].p.clone()));
        self.list = cards;
        inside
    }

    /// The key of the place the player is in: held, its progress in the corner, the place's op sent
    /// at its end. The scenario to play while it is held (`point.anim`), if one fits.
    unsafe fn key(&mut self, hook: &Hook, ped: Entity, inside: Option<Place>, paused: bool, covered: bool, now: Instant) -> Option<u32> {
        crate::places::set_here(inside.as_ref());
        let aspect = self.aspect.map_or(16.0 / 9.0, |a| a.0);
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
                unsafe { prompt(hook, aspect, self.plate, None, "Выйдите из машины", 0.0, false) };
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
        let down = (unsafe { GetAsyncKeyState(i32::from(u.vk)) } as u16) & 0x8000 != 0 || self.pad.down;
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
            let key = if self.pad.on { super::pad::NAME } else { &u.key };
            match self.why {
                Some(why) => unsafe { prompt(hook, aspect, self.plate, None, why, 0.0, false) },
                None => unsafe { prompt(hook, aspect, self.plate, Some(key), &crate::places::what_of(u, &p.name), progress, waiting || self.let_go) },
            }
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

/// A prompt in the middle, its top at `top` of the height (the cuffs' own stands over a place's: `cuffs_act`).
pub(super) unsafe fn prompt_at(hook: &Hook, aspect: f32, top: f32, key: &str, what: &str, progress: f32, done: bool) {
    unsafe { prompt(hook, aspect, Plate::At(top), Some(key), what, progress, done) };
}

/// The prompt: the key in its light cap and what holding it does, on dark glass; a thin line fills
/// while it is held (the owner's choice of 22.12). By the NPC when there is one («перед гидами и
/// всеми специальными npc показывай на какую клавишу с ними взаимодействовать»), else at the bottom
/// of the screen. No key: why nothing can be done.
unsafe fn prompt(hook: &Hook, aspect: f32, plate: Plate, key: Option<&str>, what: &str, progress: f32, done: bool) {
    const HIGH: f32 = PLATE;
    const SIZE: f32 = 0.020;
    let line = if done { "Готово" } else { what };
    let (cap_h, gap) = (HIGH - 0.016, 0.008 / aspect);
    let cap = if key.is_some() { cap_h / aspect } else { 0.0 };
    let words = line.chars().count() as f32 * SIZE * 0.54 / aspect;
    let width = gap + cap + gap * 1.6 + words + gap * 1.6;
    let Some((left, top)) = plate.corner(width) else { return };
    unsafe {
        rect(hook, left, top, width, HIGH, 0x1111_13D8);
        if let Some(key) = key {
            rect(hook, left + gap, top + 0.008, cap, cap_h, 0xF5F2_ECFF);
            text(hook, key, left + gap + cap * 0.5, top + 0.008 + (cap_h - SIZE) * 0.5, SIZE, 0x1111_13FF, 1);
        }
        text(hook, line, left + gap + cap + gap * 1.6, top + (HIGH - SIZE) * 0.5, SIZE, 0xF5F2_ECFF, 0);
        let fill = if done { width } else { width * progress };
        if fill > 0.0 {
            rect(hook, left, top + HIGH - 0.003, fill, 0.003, 0xF5F2_ECFF);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// ViceHook in small: natives answered in one buffer, as the real one does, each kind of call
    /// counted, a flat world seen by a camera at `CAM` looking north.
    mod fake {
        use super::*;
        use std::cell::{Cell, RefCell};
        pub const CAM: [f32; 3] = [100.0, 196.0, 12.0];
        thread_local! {
            static ID: Cell<u64> = const { Cell::new(0) };
            static ARGS: RefCell<Vec<u64>> = const { RefCell::new(Vec::new()) };
            static BUFFER: RefCell<Box<[u64; 16]>> = RefCell::new(Box::new([0; 16]));
            /// Boxes in the world, and one drawn on the screen a call each; the last ray's answer.
            pub static WALLS: RefCell<Vec<[[f32; 3]; 2]>> = const { RefCell::new(Vec::new()) };
            pub static DRAWN: RefCell<Vec<[f32; 4]>> = const { RefCell::new(Vec::new()) };
            pub static RAYS: Cell<usize> = const { Cell::new(0) };
            static HIT: Cell<Option<[f32; 3]>> = const { Cell::new(None) };
            pub static CALLS: Cell<usize> = const { Cell::new(0) };
            pub static TEXTS: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
        }
        unsafe extern "system" fn init(id: u64) {
            ID.set(id);
            ARGS.with_borrow_mut(Vec::clear);
        }
        unsafe extern "system" fn push(cell: u64) {
            ARGS.with_borrow_mut(|a| a.push(cell));
        }
        unsafe extern "system" fn call_it() -> *mut u64 {
            CALLS.set(CALLS.get() + 1);
            let args = ARGS.with_borrow(Clone::clone);
            let answer = match ID.get() {
                GET_FINAL_RENDERED_CAM_COORD => pack(CAM),
                GET_FINAL_RENDERED_CAM_ROT => pack([0.0, 0.0, 0.0]),
                id::GET_SCREEN_COORD_FROM_WORLD_COORD => {
                    let w = unpack([args[0], args[1]]);
                    let (dx, dy, dz) = (w[0] - CAM[0], w[1] - CAM[1], w[2] - CAM[2]);
                    let (x, y) = (0.5 + dx / dy.max(0.01) * 0.5, 0.5 - dz / dy.max(0.01) * 0.5 * 16.0 / 9.0);
                    unsafe {
                        *(args[2] as *mut f32) = x.clamp(0.0, 1.0);
                        *(args[3] as *mut f32) = y.clamp(0.0, 1.0);
                    }
                    [1, 0]
                }
                id::START_SHAPE_TEST_LOS => {
                    RAYS.set(RAYS.get() + 1);
                    let (from, to) = (unpack([args[0], args[1]]), unpack([args[2], args[3]]));
                    let point = |k: f32| [0, 1, 2].map(|i| from[i] + (to[i] - from[i]) * k);
                    HIT.set(WALLS.with_borrow(|l| {
                        (0..=1000).map(|k| point(k as f32 / 1000.0)).find(|p| l.iter().any(|[a, b]| (0..3).all(|i| (a[i]..=b[i]).contains(&p[i]))))
                    }));
                    [1, 0]
                }
                id::GET_SHAPE_TEST_RESULT => {
                    let hit = HIT.get();
                    unsafe {
                        *(args[1] as *mut u64) = u64::from(hit.is_some());
                        *(args[2] as *mut [u64; 2]) = pack(hit.unwrap_or_default());
                    }
                    [2, 0]
                }
                _ => [0, 0],
            };
            BUFFER.with_borrow_mut(|b| {
                b[..2].copy_from_slice(&answer);
                b.as_mut_ptr()
            })
        }
        unsafe extern "system" fn register(_: Module, _: ScriptMain) {}
        unsafe extern "system" fn wait(_: u32) {}
        unsafe extern "system" fn spawn(_: u64, _: Vec3, _: f32, _: *mut Entity) -> i32 {
            0
        }
        unsafe extern "system" fn text(t: *const u8, _: f32, _: f32, _: f32, _: u32, _: i32) {
            let t = unsafe { std::ffi::CStr::from_ptr(t as *const _) }.to_string_lossy().into_owned();
            TEXTS.with_borrow_mut(|l| l.push(t));
        }
        unsafe extern "system" fn drawn(x: f32, y: f32, w: f32, h: f32, _: u32) {
            DRAWN.with_borrow_mut(|l| l.push([x, y, w, h]));
        }
        pub fn hook() -> Hook {
            Hook {
                script_register: register,
                script_unregister: None,
                script_wait: wait,
                native_init: init,
                native_push: push,
                native_call: call_it,
                spawn_ped: spawn,
                draw_text: text,
                draw_rect: Some(drawn),
                create_texture: None,
                draw_image: None,
                notify: None,
                log: None,
                keyboard_register: None,
            }
        }
    }

    const ME: [f32; 3] = [100.0, 200.0, 11.0];

    fn place(id: &str, name: &str, at: [f32; 2]) -> Place {
        let use_ = crate::places::use_of(&serde_json::json!({ "action": "bank", "label": "Банкомат — зажмите E" }), "");
        Place { id: id.into(), kind: "atm".into(), name: name.into(), sign: String::new(), at, z: Some(10.0), radius: 3.0, kind_title: String::new(), use_, reach: None, btype: String::new() }
    }

    thread_local!(static WITH_OWN: std::cell::Cell<Option<[f32; 3]>> = const { std::cell::Cell::new(None) });
    fn own(hook: &Hook) -> Option<Own> {
        let half = WITH_OWN.get()?;
        let v = unsafe { View::read(hook, ME) }?.0;
        unsafe { Own::read(hook, &v, ME, v.ahead, half) }
    }

    fn passes(act: &mut PlacesAct, hook: &Hook, n: usize) -> Option<(f32, Place)> {
        let view = unsafe { View::read(hook, ME) }.map(|v| v.0);
        let mut inside = None;
        for i in 0..n {
            let now = Instant::now() + Duration::from_millis(300 * i as u64);
            inside = unsafe { act.draw(hook, view, own(hook), ME, Entity::default(), false, None, now, 0.1) };
        }
        inside
    }

    /// 22.12, the owner: the places in the world were seen by nobody. The camera's place was read
    /// from ViceHook's one buffer after its rotation had been written there: the camera «stood» at
    /// the world's origin and a place at the player's feet was «behind» it.
    #[test]
    fn the_camera_is_where_it_is_not_where_its_rotation_says() {
        let hook = fake::hook();
        let (v, _) = unsafe { View::read(&hook, ME) }.unwrap();
        assert_eq!(v.at, fake::CAM);
        assert!(v.depth([ME[0], ME[1], 10.0]) > 3.0, "the player's own spot is ahead of the camera behind them");
        assert!(unsafe { v.screen(&hook, [ME[0], ME[1] + 5.0, 12.0]) }.is_some());
    }

    /// A chosen place: a badge from 25 m, no words in the air; stood at: its key.
    #[test]
    fn a_place_is_a_badge_from_twenty_five_metres_and_words_are_the_prompts() {
        assert!(drawn("atm_1", [100.0, 226.0], vec![], None).1.is_empty(), "26 m off");
        let (act, rects, texts) = drawn("atm_1", [100.0, 220.0], vec![], None);
        assert!(rects.len() == 1 && texts.is_empty(), "{rects:?} {texts:?}");
        assert!((0.4..0.6).contains(&act.signs["atm_1"].alpha), "halfway in at 20 m");
        assert_eq!(drawn("atm_1", [100.0, 214.0], vec![], None).0.signs["atm_1"].alpha, 1.0);
        assert_eq!(badge_look(WHOLE_AT, Standing::Open).1, 1.0);
        assert_eq!(badge_look(SHOWN_FROM, Standing::Mine).1, 0.0);
        assert!(badge_look(10.0, Standing::Shut).1 < 0.7);
        let hook = fake::hook();
        let mut act = PlacesAct { list: vec![Card::new(place("atm_1", "Банкомат у вокзала", [100.0, 200.5]), None, "", false)], ..Default::default() };
        assert_eq!(passes(&mut act, &hook, 5).map(|i| i.1.id), Some("atm_1".into()));
        // The prompt: the key and the action, nothing else.
        fake::TEXTS.with_borrow_mut(Vec::clear);
        let u = act.list[0].p.use_.clone().unwrap();
        unsafe { prompt(&hook, 16.0 / 9.0, Plate::Bottom, Some(&u.key), &crate::places::what_of(&u, "Банкомат у вокзала"), 0.0, false) };
        assert_eq!(fake::TEXTS.take(), ["E", "Деньги и счёт"]);
    }

    /// One NPC's place 4 m before the camera, two metres from the player: what `key` is told to show.
    fn at_npc(feet: [f32; 3], walls: Vec<[[f32; 3]; 2]>, half: Option<[f32; 3]>, why: Option<&'static str>) -> PlacesAct {
        let hook = fake::hook();
        fake::WALLS.set(walls);
        WITH_OWN.set(half);
        let mut card = Card::new(place("guide_visa", "Гид", [feet[0], feet[1]]), None, "", false);
        (card.npc, card.why) = (Some(feet), why);
        let mut act = PlacesAct { list: vec![card], ..Default::default() };
        assert!(passes(&mut act, &hook, 30).is_some(), "the key works there");
        fake::WALLS.take();
        WITH_OWN.set(None);
        act
    }

    /// 22.12, the owner: «перед гидами и всеми специальными npc показывай на какую клавишу с ними
    /// взаимодействовать»: at the NPC, under their badge, not at the bottom; not through a wall.
    #[test]
    fn the_key_of_an_npc_is_shown_at_them_and_not_through_a_wall() {
        let hook = fake::hook();
        let feet = [101.0, 202.0, 10.0];
        let act = at_npc(feet, vec![], None, None);
        let Plate::By { mid, top, own: None } = act.plate else { panic!("{:?}", act.plate) };
        let v = unsafe { View::read(&hook, ME) }.unwrap().0;
        let over = unsafe { v.screen(&hook, [feet[0], feet[1], feet[2] + OVER_NPC]) }.unwrap();
        assert!((mid - over.0).abs() < 1e-3 && top < over.1 && top + PLATE < over.1 + BADGE.0, "{mid} {top} {over:?}");
        // The badge has made room: it ends over the prompt.
        let sight = &act.signs["guide_visa"];
        assert_eq!((sight.lift, sight.alpha), (1.0, 1.0));
        // Drawn there, the key and the words, and nothing at the bottom.
        fake::DRAWN.with_borrow_mut(Vec::clear);
        fake::TEXTS.with_borrow_mut(Vec::clear);
        unsafe { prompt(&hook, 16.0 / 9.0, act.plate, Some("E"), "Поговорить", 0.0, false) };
        assert_eq!(fake::TEXTS.take(), ["E", "Поговорить"]);
        assert!(fake::DRAWN.take().iter().all(|r| r[1] + r[3] < 0.8), "not at the bottom");
        // Behind a wall the key would work and is not shown.
        let act = at_npc(feet, vec![[[80.0, 200.0, 0.0], [120.0, 200.5, 40.0]]], None, None);
        assert_eq!(act.plate, Plate::Hidden);
        unsafe { prompt(&hook, 16.0 / 9.0, act.plate, Some("E"), "Поговорить", 0.0, false) };
        assert!(fake::TEXTS.take().is_empty() && fake::DRAWN.take().is_empty());
        // A place without an NPC keeps the bottom of the screen.
        assert_eq!(Plate::Bottom.corner(0.2), Some((0.4, 0.880)));
    }

    /// Beside the player's own body, not over it; the reason instead of the key.
    #[test]
    fn an_npcs_prompt_keeps_off_the_player_and_says_why_nothing_can_be_done() {
        let hook = fake::hook();
        let own = [0.42, 0.3, 0.16, 0.6];
        let (left, top) = Plate::By { mid: 0.5, top: 0.4, own: Some(own) }.corner(0.18).unwrap();
        assert!(!overlap(own, [left, top, 0.18, PLATE]) && left + 0.18 <= 1.0, "{left}");
        let (left, _) = Plate::By { mid: 0.9, top: 0.4, own: Some([0.8, 0.3, 0.16, 0.6]) }.corner(0.18).unwrap();
        assert!(left + 0.18 < 0.8, "no room to the right: to the left, {left}");
        let (left, top) = Plate::By { mid: 0.99, top: -0.2, own: None }.corner(0.18).unwrap();
        assert!(left + 0.18 <= 1.0 && top >= 0.0, "on the screen: {left} {top}");
        let act = at_npc([101.0, 202.0, 10.0], vec![], None, Some("Только для полиции"));
        assert_eq!(act.why, Some("Только для полиции"));
        fake::TEXTS.with_borrow_mut(Vec::clear);
        unsafe { prompt(&hook, 16.0 / 9.0, act.plate, None, act.why.unwrap(), 0.0, false) };
        assert_eq!(fake::TEXTS.take(), ["Только для полиции"], "no key");
    }

    /// What is drawn for one place at `at`, with `walls` in the world and the player `half` in size.
    fn drawn(id: &str, at: [f32; 2], walls: Vec<[[f32; 3]; 2]>, half: Option<[f32; 3]>) -> (PlacesAct, Vec<[f32; 4]>, Vec<String>) {
        let hook = fake::hook();
        fake::WALLS.set(walls);
        WITH_OWN.set(half);
        let mut act = PlacesAct { list: vec![Card::new(place(id, "Банкомат", at), None, "", false)], ..Default::default() };
        passes(&mut act, &hook, 30);
        fake::DRAWN.with_borrow_mut(Vec::clear);
        fake::TEXTS.with_borrow_mut(Vec::clear);
        let view = unsafe { View::read(&hook, ME) }.map(|v| v.0);
        unsafe { act.draw(&hook, view, own(&hook), ME, Entity::default(), false, None, Instant::now(), 0.1) };
        let got = (act, fake::DRAWN.take(), fake::TEXTS.take());
        fake::WALLS.take();
        WITH_OWN.set(None);
        got
    }

    /// 22.12, the owner's shot: a ring and a plate over the character's chest and face.
    #[test]
    fn nothing_farther_is_drawn_over_the_players_own_body_or_car() {
        let hook = fake::hook();
        for (half, at) in [(OWN_BODY, [100.0, 206.0]), (OWN_BODY, [100.3, 212.0]), (OWN_CAR, [100.0, 212.0]), (OWN_CAR, [101.0, 206.0])] {
            assert!(!drawn("atm_1", at, vec![], None).1.is_empty(), "drawn with nobody before it");
            let (_, rects, _) = drawn("atm_1", at, vec![], Some(half));
            WITH_OWN.set(Some(half));
            let me = own(&hook).unwrap();
            WITH_OWN.set(None);
            let v = unsafe { View::read(&hook, ME) }.unwrap().0;
            let over = rects.iter().filter(|b| overlap(me.on, **b)).count();
            assert!(over == 0, "{over} of {} over the player, {at:?}, {half:?}", rects.len());
            assert!(me.depth < v.depth([at[0], at[1], 10.0]));
        }
        // Beside the player it is all there; at their eyes nothing of theirs is before it.
        assert!(!drawn("atm_1", [106.0, 212.0], vec![], Some(OWN_BODY)).1.is_empty());
        let v = View { at: ME, ahead: [0.0, 1.0, 0.0] };
        assert!(unsafe { Own::read(&hook, &v, ME, v.ahead, OWN_CAR) }.is_none());
    }

    #[test]
    fn behind_a_wall_nothing_is_drawn() {
        let wall = vec![[[80.0, 208.0, 0.0], [120.0, 209.0, 40.0]]];
        for id in ["atm_1", "job"] {
            let (_, rects, texts) = drawn(id, [100.0, 215.0], wall.clone(), None);
            assert!(rects.is_empty() && texts.is_empty(), "{rects:?} {texts:?}");
            // Just behind it, too: the wall is not the badge's own.
            assert!(drawn(id, [100.0, 212.5], wall.clone(), None).1.is_empty());
        }
        // Something low before it hides nothing.
        assert_eq!(drawn("atm_1", [100.0, 212.0], vec![[[98.0, 206.0, 10.0], [102.0, 207.0, 10.6]]], None).1.len(), 1);
    }

    /// The rays go by turns: so many a pass, whatever is near.
    #[test]
    fn the_rays_of_a_pass_are_bounded() {
        let hook = fake::hook();
        let list = (0..40).map(|i| Card::new(place(&format!("p{i}"), "Место", [90.0 + (i % 8) as f32 * 3.0, 208.0 + (i / 8) as f32 * 4.0]), None, "", false)).collect();
        let mut act = PlacesAct { list, ..Default::default() };
        let view = unsafe { View::read(&hook, ME) }.map(|v| v.0);
        for i in 0..30 {
            fake::RAYS.set(0);
            unsafe { act.draw(&hook, view, None, ME, Entity::default(), false, None, Instant::now() + Duration::from_millis(i * 16), 0.016) };
            assert!(fake::RAYS.get() <= SIGHTS_A_PASS, "{}", fake::RAYS.get());
        }
    }

    /// The shift's point and its base at one spot: the key is the point's, in any order of the list.
    #[test]
    fn at_the_bases_own_spot_the_key_is_the_shifts_point() {
        let hook = fake::hook();
        let (job, base) = (place("job", "Материалы", [100.0, 200.5]), place("builder_decor", "Стройка", [100.0, 200.5]));
        for list in [[job.clone(), base.clone()], [base, job]] {
            let mut act = PlacesAct { list: list.into_iter().map(|p| Card::new(p, Some("builder"), "", false)).collect(), ..Default::default() };
            assert_eq!(passes(&mut act, &hook, 2).map(|i| i.1.id), Some("job".into()));
        }
    }

    /// The cost: however many places are near, a pass draws and asks the game only so much.
    #[test]
    fn a_pass_among_hundreds_of_places_is_bounded() {
        let hook = fake::hook();
        let list: Vec<Card> = (0..300)
            .map(|i| Card::new(place(&format!("p{i}"), &format!("Место {i}"), [70.0 + (i % 20) as f32 * 3.0, 205.0 + (i / 20) as f32 * 3.0]), None, "", false))
            .collect();
        let mut act = PlacesAct { list, ..Default::default() };
        passes(&mut act, &hook, 200);
        assert_eq!(act.cost.drawn, 1);
        let view = unsafe { View::read(&hook, ME) }.map(|v| v.0);
        fake::CALLS.set(0);
        fake::TEXTS.with_borrow_mut(Vec::clear);
        let t = Instant::now();
        for _ in 0..100 {
            unsafe { act.draw(&hook, view, None, ME, Entity::default(), false, None, Instant::now() + Duration::from_secs(70), 0.016) };
        }
        let (calls, texts) = (fake::CALLS.get() / 100, fake::TEXTS.with_borrow(Vec::len) / 100);
        println!("300 places near: {calls} natives, {texts} texts, {:.3} ms a pass", t.elapsed().as_secs_f64() * 10.0);
        // One point a place, then a handful for each drawn.
        assert!(calls <= 300 + SIGHTS_A_PASS * 2 + 20, "{calls} natives a pass");
        assert_eq!(texts, 0);
    }

    #[test]
    fn the_shifts_own_and_the_nearest_seen_are_shown_no_more() {
        let cards: Vec<Card> = ["a", "b", "c", "job"].iter().map(|id| Card::new(place(id, "Банкомат", [0.0, 0.0]), None, "", false)).collect();
        let spot = |card: usize, d: f32, x: f32, seen: bool| Spot { card, d, on: [x, 0.4, 0.02, 0.04], look: 1.0, seen, behind_own: false };
        let none = |_: &str| false;
        let list = [spot(0, 5.0, 0.1, false), spot(1, 9.0, 0.3, true), spot(2, 9.5, 0.5, true), spot(3, 20.0, 0.7, true)];
        assert_eq!(choose(&list, &cards, none), [Some(3), Some(1)], "the nearest is behind a wall");
        assert_eq!(choose(&list, &cards, |id| id == "c"), [Some(3), Some(2)], "the one shown stays while about as near");
        assert_eq!(choose(&[spot(3, 20.0, 0.5, true), spot(1, 9.0, 0.51, true)], &cards, none), [Some(0), None], "not one over the other");
        let mut shut = cards.clone();
        shut[1].standing = Standing::Shut;
        assert_eq!(choose(&list, &shut, none), [Some(3), Some(2)], "of use now before of no use");
    }

    /// An NPC of the place: the badge over its head; the key stays at the place.
    #[test]
    fn an_npc_has_the_badge_over_its_head() {
        crate::places::set_npc("guide_test_npc", Some([101.0, 231.0, 10.2]));
        let c = Card::new(place("guide_test_npc", "Гид", [100.0, 230.0]), None, "", false);
        assert_eq!((c.npc, c.p.at), (Some([101.0, 231.0, 10.2]), [100.0, 230.0]));
        crate::places::set_npc("guide_test_npc", None);
        assert_eq!(crate::places::npc_of("guide_test_npc"), None);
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
    fn a_passer_by_does_not_make_a_sign_blink() {
        let mut s = Sight::default();
        s.probed(false);
        assert!(!s.clear, "behind a wall from the start: never shown");
        s.probed(true);
        assert!(s.clear);
        s.probed(false);
        assert!(s.clear, "one ray cut on the walk");
        s.probed(true);
        s.probed(false);
        s.probed(false);
        assert!(!s.clear, "two in a row: hidden");
        s.probed(true);
        assert!(s.clear);
        // The body swaying at the badge's edge: once on it, off only when well clear.
        let (own, badge) = (Own { on: [0.45, 0.4, 0.1, 0.5], depth: 3.0 }, [0.555, 0.5, 0.03, 0.05]);
        assert!(!own.covers(badge, 7.0) && own.covers(wider(badge, OWN_LEAVE), 7.0));
        assert!(!own.covers(wider([0.57, 0.5, 0.03, 0.05], OWN_LEAVE), 7.0));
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
        // And the shift's point at its own base's sign, whichever is looked at first.
        assert!(nearer(&job, 1.0, &depot, 1.0) && !nearer(&depot, 1.0, &job, 1.0));
        assert!(!nearer(&depot, 1.0, &job, 2.0) && nearer(&job, 2.0, &depot, 1.0));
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

    /// 22.12, seen in the game: with the feet out of the frame, or the camera close behind, a ring
    /// was drawn over the hair.
    #[test]
    fn the_players_box_is_whole_when_their_feet_are_off_the_screen() {
        let hook = fake::hook();
        let v = unsafe { View::read(&hook, ME) }.unwrap().0;
        for off in [0.9, 1.1, 1.6, 2.2] {
            let own = unsafe { Own::read(&hook, &v, [100.0, fake::CAM[1] + off, 11.3], v.ahead, OWN_BODY) }.unwrap();
            assert!(own.on[1] < 0.45 && own.on[1] + own.on[3] >= 1.0, "{off} m: {own:?}");
            // A point seven metres off, behind their back.
            assert!(own.covers([0.48, 0.70, 0.04, 0.03], 7.0), "{off} m: {own:?}");
        }
    }

    #[test]
    fn a_place_by_the_water_is_on_the_pier_not_on_the_sea_bed() {
        // As logged at Vice City Marina, 22.12.
        assert_eq!(lowest_ground(&[2.0, 1.5, -5.0, 2.0], Some(3.0)), Some(1.5));
        assert_eq!(lowest_ground(&[-5.7, -5.7], Some(1.0)), Some(0.0));
        assert_eq!(lowest_ground(&[43.5, 38.0, 43.5], Some(44.5)), Some(38.0));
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
