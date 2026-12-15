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

use super::*;
use crate::places::{Place, SIGN_FULL, SIGN_RANGE};

/// The game's waypoint at a place: three plain floats and a flag (VISE's notes: not a packed
/// vector on 1.0.2.1).
const SET_NEW_WAYPOINT_AT_COORD: u64 = 0x43D5_F41A_ED04_7FF0;
const LIST_EVERY: Duration = Duration::from_millis(250);
const GROUND_EVERY: Duration = Duration::from_secs(1);
const RING_RANGE: f32 = 45.0;
const RING_POINTS: usize = 28;
/// After a key held to its end: no second one for this long (and the key let go first).
const AGAIN_AFTER: Duration = Duration::from_secs(2);
/// The sign's height over the ground.
const SIGN_HEIGHT: f32 = 2.6;

#[derive(Default)]
pub(super) struct PlacesAct {
    list: Vec<Place>,
    next_list: Option<Instant>,
    /// The ground under each place, by id, and when it was last asked for where not found.
    ground: HashMap<String, f32>,
    asked: HashMap<String, Instant>,
    /// The key held: at which place, since when; and whether it must be let go first.
    hold: Option<(String, Instant)>,
    let_go: bool,
    again: Option<Instant>,
    /// The shift's point the waypoint was put on, and the one arrived at (told once).
    routed: Option<[f32; 2]>,
    arrived: Option<[f32; 2]>,
}

/// A colour by the place's kind (`0xRRGGBBAA`, the alpha given apart).
fn tint(kind: &str) -> u32 {
    match crate::places::map_kind(kind) {
        "job" => 0xF0_6E_B4_00,
        "rent" | "property" => 0x3F_D1_C2_00,
        "ems" => 0x6E_C6_FF_00,
        "police" | "jail" => 0x5C_86_FF_00,
        "taxi" => 0xFF_D2_3F_00,
        "bank" | "shop" | "garage" => 0x7B_E0_7B_00,
        "place" => 0xC8_A8_FF_00,
        _ => 0xE9_EE_F7_00,
    }
}

/// The sign's size and opacity `d` metres away: whole up to [`SIGN_FULL`], fading out to
/// [`SIGN_RANGE`], smaller the farther.
fn sign_look(d: f32) -> (f32, u32) {
    let size = (0.024 - d * 0.00012).clamp(0.0135, 0.024);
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

impl PlacesAct {
    fn clear(&mut self) {
        *self = PlacesAct::default();
    }

    /// The place's height: the server's, else the ground found under it.
    unsafe fn height(&mut self, hook: &Hook, p: &Place, now: Instant) -> Option<f32> {
        if let Some(z) = p.z {
            return Some(z);
        }
        if let Some(z) = self.ground.get(&p.id) {
            return Some(*z);
        }
        if self.asked.get(&p.id).is_some_and(|t| now < *t + GROUND_EVERY) {
            return None;
        }
        self.asked.insert(p.id.clone(), now);
        let z = unsafe { ground_from(hook, [p.at[0], p.at[1], 0.0], SKY) }?;
        self.ground.insert(p.id.clone(), z);
        Some(z)
    }

    pub(super) unsafe fn tick(&mut self, hook: &Hook, ped: Entity, now: Instant) {
        if !crate::rp::is_rp() || !ped.valid() {
            if !self.list.is_empty() || self.routed.is_some() {
                self.clear();
            }
            return;
        }
        if self.next_list.is_none_or(|t| now >= t) {
            self.next_list = Some(now + LIST_EVERY);
            self.list = crate::places::all();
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
            let what = j.use_.as_ref().map_or("ждите оплату".to_string(), crate::places::prompt_line);
            unsafe { say(hook, &format!("Вы на месте. {what}")) };
        }

        // The signs and the rings, the far ones first (the near drawn over them).
        let mut near: Vec<(f32, Place)> = self.list.iter().map(|p| (flat2(p.at, me), p.clone())).filter(|(d, _)| *d <= SIGN_RANGE).collect();
        near.sort_by(|a, b| b.0.total_cmp(&a.0));
        let mut inside: Option<(f32, Place)> = None;
        for (d, p) in &near {
            let Some(z) = (unsafe { self.height(hook, p, now) }) else { continue };
            let (size, alpha) = sign_look(*d);
            let colour = tint(&p.kind);
            if *d <= RING_RANGE {
                unsafe { ring(hook, p.at, z, p.radius, colour | (alpha * 3 / 4)) };
            }
            let lift = SIGN_HEIGHT + d * 0.012;
            if let Some((x, y)) = unsafe { screen_of(hook, [p.at[0], p.at[1], z + lift]) } {
                let small = size * 0.72;
                unsafe {
                    text(hook, &p.name, x + 0.0012, y + 0.0016, size, alpha.min(0xB0), 1);
                    text(hook, &p.name, x, y, size, colour | alpha, 1);
                    if !p.sign.is_empty() {
                        let y2 = y + size * 1.25;
                        text(hook, &p.sign, x + 0.0010, y2 + 0.0014, small, alpha.min(0xB0), 1);
                        text(hook, &p.sign, x, y2, small, (ink::TEXT & 0xFFFF_FF00) | alpha, 1);
                    }
                }
            }
            if p.use_.is_some() && *d <= p.radius && (me[2] - z).abs() < 6.0 && inside.as_ref().is_none_or(|(dd, _)| d < dd) {
                inside = Some((*d, p.clone()));
            }
        }

        // The key to hold, in the ring of a place with something to do.
        let Some((_, p)) = inside else {
            self.hold = None;
            self.let_go = false;
            return;
        };
        let Some(u) = p.use_.as_ref() else { return };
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
        unsafe { prompt(hook, &u.key, &crate::places::prompt_line(u), progress, waiting || self.let_go) };
    }
}

/// A ring of dots on the ground around `at`, `r` metres.
unsafe fn ring(hook: &Hook, at: [f32; 2], z: f32, r: f32, rgba: u32) {
    for i in 0..RING_POINTS {
        let a = i as f32 / RING_POINTS as f32 * std::f32::consts::TAU;
        let w = [at[0] + r * a.cos(), at[1] + r * a.sin(), z + 0.08];
        if let Some((x, y)) = unsafe { screen_of(hook, w) } {
            unsafe { rect(hook, x - 0.0022, y - 0.0035, 0.0044, 0.0070, rgba) };
        }
    }
    // The middle, a beam's foot.
    if let Some((x, y)) = unsafe { screen_of(hook, [at[0], at[1], z + 0.08]) } {
        unsafe { rect(hook, x - 0.0035, y - 0.0055, 0.0070, 0.0110, rgba) };
    }
}

/// The corner's prompt: the key in its cap, what holding it does, and how far along it is.
unsafe fn prompt(hook: &Hook, key: &str, what: &str, progress: f32, done: bool) {
    let (left, top, width, height) = (0.735, 0.115, 0.25, 0.058);
    unsafe {
        rect(hook, left, top, width, height, ink::GLASS);
        rect(hook, left, top, 0.0032, height, ink::ACCENT);
        // The key's cap.
        let (kx, ky, kw, kh) = (left + 0.014, top + 0.011, 0.024, 0.036);
        rect(hook, kx, ky, kw, kh, 0xE9EEF7F0);
        text(hook, key, kx + kw * 0.5, ky + 0.004, 0.024, 0x080B12FF, 1);
        let line = if done { "Готово".to_string() } else { what.to_string() };
        text(hook, &line, kx + kw + 0.012, top + 0.017, 0.0175, ink::TEXT, 0);
        // How long it is held.
        let (bx, by, bw) = (left + 0.014, top + height - 0.008, width - 0.028);
        rect(hook, bx, by, bw, 0.0035, ink::LINE);
        let fill = if done { bw } else { bw * progress };
        rect(hook, bx, by, fill, 0.0035, if done { ink::OK } else { ink::ACCENT });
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
}
