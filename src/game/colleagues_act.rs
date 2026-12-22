//! LinkoArts: the police on duty on this officer's map (`crate::police::colleagues`), and marks that move
//! and flash in place of being put anew.
//!
//! * As the marks are known to work: a colleague's is put again where they are now once they went
//!   [`FAR`], each [`STILL_EVERY`] at most.
//! * `blips_move=1` (settings.ini; the default, its calls not seen in the game yet): the mark is moved ten
//!   times a second, by the player drawn here when they are near, and flashes red and blue while their
//!   car's bar is on. When the game does not move a mark [`REFUSED`] times running, it is as above.
//! * The game draws a near mark in the world too, a small sign at the mark's own height: while the map is
//!   closed a near colleague's lies [`SUNK`] deep, as the places' marks do.
//!
//! The calls and the two colours are VI-CopBlips' (`VI-CopBlips.cpp`, © 2026 IkBrian, MIT licence).

use super::*;

/// `(blip, place)` → moved; `(blip, modifier)`: a colour over the style's own.
const SET_BLIP_COORDS: u64 = 0x1DC2_B631_B009_8B0A;
const BLIP_ADD_MODIFIER: u64 = 0x40E9_21D0_99D2_C9B5;
const BLIP_REMOVE_MODIFIER: u64 = 0xC287_3E90_4FA6_2842;
const REMOVE_BLIP: u64 = 0xB855_5AB5_0D3C_3625;
const DOES_BLIP_EXIST: u64 = 0xBF7F_4C4E_327D_05E8;
const RED: u32 = 0x2918_94AD;
const BLUE: u32 = 0x2262_B668;

const MOVE_EVERY: Duration = Duration::from_millis(100);
const STILL_EVERY: Duration = Duration::from_secs(3);
pub(super) const FLASH_EVERY: Duration = Duration::from_millis(500);
/// Metres: a mark that is moved, and one put again.
const NEAR: f32 = 0.5;
const FAR: f32 = 25.0;
/// Marks put the moment the world began were never seen on the map (`rp_act`).
const AFTER: Duration = Duration::from_secs(5);
const REFUSED: u8 = 3;
/// A near mark's height while the map is closed, and how near: nearer than the first, up again past the second.
const SUNK: f32 = -500.0;
const SINK_WITHIN: (f32, f32) = (120.0, 150.0);

/// What a colleague's mark is called on the map.
pub(super) const MARK_NAME: &str = "Сотрудник полиции";

/// Moves marks while the game does so.
#[derive(Default)]
pub(super) struct Mover {
    refused: u8,
}

impl Mover {
    pub(super) fn works(&self, cfg: &Config) -> bool {
        cfg.blips_move && self.refused < REFUSED
    }

    /// Whether the game moved `blip` to `at`.
    pub(super) unsafe fn to(&mut self, hook: &Hook, blip: u32, at: [f32; 2]) -> bool {
        unsafe { self.to_height(hook, blip, [at[0], at[1], 0.0]) }
    }

    unsafe fn to_height(&mut self, hook: &Hook, blip: u32, at: [f32; 3]) -> bool {
        let [xy, z] = pack(at);
        let moved = unsafe { cell(hook, SET_BLIP_COORDS, &[u64::from(blip), xy, z]) } & 0xFF != 0;
        // One the game took off the map is no refusal.
        let gone = !moved && unsafe { cell(hook, DOES_BLIP_EXIST, &[u64::from(blip)]) } & 0xFF == 0;
        self.refused = if moved || gone { 0 } else { self.refused + 1 };
        if self.refused == REFUSED {
            log_line(hook, "map: the game does not move a mark: they are put again instead");
        }
        moved
    }
}

/// The mark red (`Some(true)`), blue, or as its style has it.
pub(super) unsafe fn colour(hook: &Hook, blip: u32, red: Option<bool>) {
    let b = u64::from(blip);
    unsafe {
        for (c, this) in [(RED, true), (BLUE, false)] {
            if red != Some(this) {
                call(hook, BLIP_REMOVE_MODIFIER, &[b, u64::from(c)]);
            }
        }
        if let Some(red) = red {
            call(hook, BLIP_ADD_MODIFIER, &[b, u64::from(if red { RED } else { BLUE })]);
        }
    }
}

pub(super) unsafe fn take_off(hook: &Hook, blip: u32) {
    if blip != 0 {
        let held: [u64; 2] = [u64::from(blip), 0];
        unsafe { call(hook, REMOVE_BLIP, &[held.as_ptr() as u64]) };
    }
}

struct Shown {
    blip: u32,
    at: [f32; 2],
    /// Under the ground ([`SUNK`]).
    deep: bool,
    put: Instant,
    flashing: bool,
}

#[derive(Default)]
pub(super) struct ColleaguesAct {
    shown: HashMap<String, Shown>,
    since: Option<Instant>,
    next: Option<Instant>,
    next_flash: Option<Instant>,
    red: bool,
    mover: Mover,
}

/// Whether a mark `far` metres from the player lies deep; on the game's map every one is in its place.
fn sinks(far: f32, deep: bool, map_open: bool) -> bool {
    !map_open && far < if deep { SINK_WITHIN.1 } else { SINK_WITHIN.0 }
}

/// What is to be done with a mark `far` metres from who it is of (`turned`: also up or down), put `ago`: moved, put again, or nothing.
#[derive(Debug, PartialEq)]
enum Do {
    Nothing,
    Move,
    Put,
}
fn step(moves: bool, far: f32, turned: bool, ago: Duration) -> Do {
    match (moves, far) {
        (true, d) if d > NEAR || turned => Do::Move,
        (false, d) if d > FAR && ago >= STILL_EVERY => Do::Put,
        _ => Do::Nothing,
    }
}

impl ColleaguesAct {
    pub(super) unsafe fn tick(&mut self, hook: &Hook, cfg: &Config, puppets: &HashMap<String, Puppet>, now: Instant) {
        if self.next.is_some_and(|t| now < t) {
            return;
        }
        self.next = Some(now + MOVE_EVERY);
        let on = crate::rp::is_rp() && crate::rpcity::service_on_duty() && rp_act::place_blips_on();
        let list = if on { crate::police::colleagues(now) } else { Vec::new() };
        if list.is_empty() {
            for s in std::mem::take(&mut self.shown).into_values() {
                unsafe { take_off(hook, s.blip) };
            }
            self.since = None;
            return;
        }
        if now < *self.since.get_or_insert(now) + AFTER {
            return;
        }
        self.shown.retain(|uid, s| {
            let there = list.iter().any(|c| c.uid == *uid);
            if !there {
                unsafe { take_off(hook, s.blip) };
            }
            there
        });
        let flash = self.next_flash.is_none_or(|t| now >= t);
        if flash {
            self.next_flash = Some(now + FLASH_EVERY);
            self.red = !self.red;
        }
        let (me, map_open) = (crate::places::me(), crate::cover::bits() & crate::cover::MAP != 0);
        for c in &list {
            // The player drawn here is where they are now; the server's word is up to two seconds old.
            let drawn = puppets.get(&c.uid).map(|p| p.entity).filter(|e| e.valid() && unsafe { exists(hook, *e) });
            let at = drawn.map(|e| unsafe { coords(hook, e) }).filter(|p| *p != [0.0; 3]).map_or(c.at, |p| [p[0], p[1]]);
            let mut put = !self.shown.contains_key(&c.uid);
            if let Some(s) = self.shown.get_mut(&c.uid) {
                let deep = me.is_some_and(|m| sinks((m[0] - at[0]).hypot(m[1] - at[1]), s.deep, map_open));
                let far = (s.at[0] - at[0]).hypot(s.at[1] - at[1]);
                match step(self.mover.works(cfg), far, deep != s.deep, now.duration_since(s.put)) {
                    Do::Nothing => {}
                    Do::Move if s.blip != 0 && unsafe { self.mover.to_height(hook, s.blip, [at[0], at[1], if deep { SUNK } else { 0.0 }]) } => {
                        (s.at, s.deep) = (at, deep);
                    }
                    // Not put yet, or gone from the map: no more often than the marks are put again.
                    Do::Move => put = now.duration_since(s.put) >= STILL_EVERY,
                    Do::Put => put = true,
                }
                if put {
                    unsafe { take_off(hook, s.blip) };
                }
            }
            if put {
                let blip = unsafe { rp_act::put_mark(hook, &("colleague", at, MARK_NAME.to_string())) };
                self.shown.insert(c.uid.clone(), Shown { blip, at, deep: false, put: now, flashing: false });
            }
            if let Some(s) = self.shown.get_mut(&c.uid).filter(|s| s.blip != 0 && self.mover.works(cfg)) {
                if c.lit && (flash || !s.flashing) {
                    s.flashing = true;
                    unsafe { colour(hook, s.blip, Some(self.red)) };
                } else if !c.lit && s.flashing {
                    s.flashing = false;
                    unsafe { colour(hook, s.blip, None) };
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_mark_is_moved_at_once_or_put_again_far_off_and_not_too_often() {
        let (soon, late) = (Duration::from_millis(200), Duration::from_secs(4));
        assert_eq!(step(true, 0.2, false, late), Do::Nothing);
        assert_eq!(step(true, 3.0, false, soon), Do::Move);
        assert_eq!(step(false, 3.0, false, late), Do::Nothing);
        assert_eq!(step(false, 30.0, false, soon), Do::Nothing);
        assert_eq!(step(false, 30.0, false, late), Do::Put);
    }

    #[test]
    fn a_near_colleagues_mark_lies_deep_till_the_map_opens_and_follows_them_there() {
        assert!(sinks(5.0, false, false) && !sinks(130.0, false, false));
        assert!(sinks(130.0, true, false) && !sinks(160.0, true, false), "no flicker at the edge");
        assert!(!sinks(5.0, true, true), "on the map in its place");
        // Down, and up again, at once though nobody walked; not where marks are not moved.
        let soon = Duration::from_millis(100);
        assert_eq!(step(true, 0.0, true, soon), Do::Move);
        assert_eq!(step(false, 0.0, true, soon), Do::Nothing);
    }

    #[test]
    fn a_mover_the_game_refused_thrice_is_not_used_and_one_not_asked_for_neither() {
        let (on, off) = (Config::default(), Config { blips_move: false, ..Config::default() });
        assert!(!Mover::default().works(&off));
        assert!(Mover { refused: REFUSED - 1 }.works(&on) && !Mover { refused: REFUSED }.works(&on));
    }
}
