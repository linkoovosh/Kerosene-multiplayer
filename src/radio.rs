//! LinkoArts: the car's radio across a character swap (the owner, 15.12: «при нажатии Q для смены
//! протагониста в машине на фоне включается радио»). The game swaps Jason and Lucia in a car
//! itself (D-pad Left at the wheel: Q or 3 in Classic PC, the left arrow or 3 in Modern PC);
//! Home's and Kerosene's swap refuse a vehicle. The radio of the car was on after the swap
//! whatever it was before.
//!
//! The fiber reads, every frame, who the player is and, in a car, the car's station and the
//! player's ([`Keeper::feed`]). When the player becomes another lead in the same car, the radio
//! as it was before the swap is set again, and kept so for [`KEEP`]: what the game or a key
//! changes meanwhile is put back ([`Step`]). "Before" is the radio that had held [`SETTLED`]:
//! one the game turned on while the swap key was down is not kept.
//!
//! The fiber does the game calls (`game::radio_act`); no game calls here.

use std::time::{Duration, Instant};

/// `joaat("OFF")`: the station of a radio turned off (VISE's «Turn Vehicle Radio Off»).
pub const OFF: u32 = 0x077E_9145;

/// How long a radio must have held to be the one kept across a swap.
pub const SETTLED: Duration = Duration::from_millis(1500);
/// How long after a swap the radio is kept as it was.
pub const KEEP: Duration = Duration::from_secs(4);
/// The least time between two settings of the radio while it is kept.
pub const RETRY: Duration = Duration::from_millis(250);

/// A game handle: the two cells of an entity.
pub type Id = [u64; 2];

/// A car's radio, as the game says it: the car's station and the player's (0: not said).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Radio {
    pub car: u32,
    pub player: u32,
}

impl Radio {
    /// The same radio: the same station, or off both (0 and [`OFF`] are both off).
    pub fn same(self, other: Radio) -> bool {
        same_station(self.car, other.car) && same_station(self.player, other.player)
    }

    /// The station to set the car to for this radio: [`OFF`] for one turned off.
    pub fn station(self) -> u32 {
        let s = if self.car != 0 { self.car } else { self.player };
        if is_off(s) { OFF } else { s }
    }
}

pub fn is_off(station: u32) -> bool {
    station == 0 || station == OFF
}

fn same_station(a: u32, b: u32) -> bool {
    a == b || (is_off(a) && is_off(b))
}

/// For the log: `off` or the station's hash.
pub fn name(station: u32) -> String {
    if is_off(station) { "off".into() } else { format!("0x{station:08X}") }
}

/// What the fiber does for a frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Nothing,
    /// The player became `to_model` from `from_model` in the same car: the radio was `kept`
    /// before, is `seen` now; `set`: set it to `kept` now.
    Swapped { from_model: u64, to_model: u64, kept: Radio, seen: Radio, set: bool },
    /// The radio is `seen`, not `kept`, while kept: set it to `kept`.
    SetBack { kept: Radio, seen: Radio },
    /// The time to keep it is over: set back `times` in all, `seen` now.
    Over { kept: Radio, seen: Radio, times: u32 },
}

struct Keep {
    car: Id,
    radio: Radio,
    until: Instant,
    next: Instant,
    times: u32,
}

/// The fiber's: the player and the radio, frame to frame.
#[derive(Default)]
pub struct Keeper {
    /// The player last frame: their handle and model.
    who: Option<(Id, u64)>,
    /// The car they sat in last frame.
    car: Option<Id>,
    /// The radio last frame, and since when it is so.
    now: Option<(Radio, Instant)>,
    /// The radio that last held [`SETTLED`] in this car with this player.
    settled: Option<Radio>,
    keep: Option<Keep>,
}

impl Keeper {
    /// A frame: the player (none: not in the world) and, in a car, the car and its radio.
    pub fn feed(&mut self, at: Instant, who: Option<(Id, u64)>, car: Option<(Id, Radio)>) -> Step {
        let was_who = self.who;
        let was_car = self.car;
        self.who = who;
        self.car = car.map(|(c, _)| c);
        let (Some((ped, model)), Some((car, radio))) = (who, car) else {
            self.forget();
            return self.over(at, None);
        };
        let swapped = was_car == Some(car)
            && was_who.is_some_and(|(p, m)| p != ped && m != model);
        if swapped {
            let from_model = was_who.map_or(0, |(_, m)| m);
            let kept = match &self.keep {
                // A swap back while kept: still the radio from before the first.
                Some(k) if k.car == car => k.radio,
                _ => self.settled.or(self.now.map(|(r, _)| r)).unwrap_or(radio),
            };
            let set = !kept.same(radio);
            self.keep = Some(Keep {
                car,
                radio: kept,
                until: at + KEEP,
                next: at + RETRY,
                times: u32::from(set),
            });
            self.now = Some((kept, at));
            self.settled = Some(kept);
            return Step::Swapped { from_model, to_model: model, kept, seen: radio, set };
        }
        if was_car != Some(car) || was_who.is_some_and(|(p, _)| p != ped) {
            // Into another car, or another player in it without a swap: start over.
            self.keep = None;
            self.settled = None;
            self.now = Some((radio, at));
            return Step::Nothing;
        }
        if let Some(k) = &mut self.keep {
            if at >= k.until {
                return self.over(at, Some(radio));
            }
            if !k.radio.same(radio) && at >= k.next {
                k.next = at + RETRY;
                k.times += 1;
                return Step::SetBack { kept: k.radio, seen: radio };
            }
            return Step::Nothing;
        }
        match self.now {
            Some((r, since)) if r.same(radio) => {
                if at.duration_since(since) >= SETTLED {
                    self.settled = Some(r);
                }
            }
            _ => self.now = Some((radio, at)),
        }
        Step::Nothing
    }

    fn forget(&mut self) {
        self.now = None;
        self.settled = None;
    }

    fn over(&mut self, at: Instant, seen: Option<Radio>) -> Step {
        let Some(k) = self.keep.take() else { return Step::Nothing };
        if let Some(radio) = seen {
            self.now = Some((radio, at));
            self.settled = Some(radio);
        }
        Step::Over { kept: k.radio, seen: seen.unwrap_or_default(), times: k.times }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const JASON: (Id, u64) = ([0x10, 0x1], 0x0A);
    const LUCIA: (Id, u64) = ([0x20, 0x2], 0x0B);
    const CAR: Id = [0x99, 0x9];
    const OTHER_CAR: Id = [0x98, 0x9];
    const ROCK: u32 = 0x1234_5678;
    const POP: u32 = 0x0BAD_F00D;

    fn off() -> Radio {
        Radio { car: OFF, player: OFF }
    }

    fn on(s: u32) -> Radio {
        Radio { car: s, player: s }
    }

    fn ms(t0: Instant, ms: u64) -> Instant {
        t0 + Duration::from_millis(ms)
    }

    /// Jason drives with the radio off; Q swaps into Lucia beside him; the game turns the radio
    /// on with the swap: it is turned off again, and kept off for KEEP.
    #[test]
    fn a_radio_off_before_the_swap_is_off_after_it() {
        let t0 = Instant::now();
        let mut k = Keeper::default();
        for t in (0..3000).step_by(16) {
            assert_eq!(k.feed(ms(t0, t), Some(JASON), Some((CAR, off()))), Step::Nothing);
        }
        // The game turns the radio on while Q is down, a frame before the swap: not kept.
        assert_eq!(k.feed(ms(t0, 3016), Some(JASON), Some((CAR, on(ROCK)))), Step::Nothing);
        let step = k.feed(ms(t0, 3032), Some(LUCIA), Some((CAR, on(ROCK))));
        assert_eq!(
            step,
            Step::Swapped { from_model: JASON.1, to_model: LUCIA.1, kept: off(), seen: on(ROCK), set: true }
        );
        // Set off: nothing more to do.
        assert_eq!(k.feed(ms(t0, 3048), Some(LUCIA), Some((CAR, off()))), Step::Nothing);
        // The game turns it on again a second later: set back, not more often than RETRY.
        assert_eq!(
            k.feed(ms(t0, 4000), Some(LUCIA), Some((CAR, on(ROCK)))),
            Step::SetBack { kept: off(), seen: on(ROCK) }
        );
        assert_eq!(k.feed(ms(t0, 4016), Some(LUCIA), Some((CAR, on(ROCK)))), Step::Nothing);
        assert_eq!(
            k.feed(ms(t0, 4300), Some(LUCIA), Some((CAR, on(ROCK)))),
            Step::SetBack { kept: off(), seen: on(ROCK) }
        );
        // KEEP over: said once, with how many times; after it the player's own radio is theirs.
        assert_eq!(
            k.feed(ms(t0, 7100), Some(LUCIA), Some((CAR, off()))),
            Step::Over { kept: off(), seen: off(), times: 3 }
        );
        assert_eq!(k.feed(ms(t0, 7200), Some(LUCIA), Some((CAR, on(POP)))), Step::Nothing);
        assert_eq!(k.feed(ms(t0, 9000), Some(LUCIA), Some((CAR, on(POP)))), Step::Nothing);
    }

    /// A station that played before the swap plays after it (the game tuned the new lead's own).
    #[test]
    fn the_station_before_the_swap_is_the_one_after_it() {
        let t0 = Instant::now();
        let mut k = Keeper::default();
        for t in (0..2000).step_by(16) {
            k.feed(ms(t0, t), Some(LUCIA), Some((CAR, on(POP))));
        }
        let step = k.feed(ms(t0, 2016), Some(JASON), Some((CAR, on(ROCK))));
        assert_eq!(
            step,
            Step::Swapped { from_model: LUCIA.1, to_model: JASON.1, kept: on(POP), seen: on(ROCK), set: true }
        );
        assert_eq!(on(POP).station(), POP);
        assert_eq!(off().station(), OFF);
        // Already the same after the swap: nothing set.
        let mut k = Keeper::default();
        for t in (0..2000).step_by(16) {
            k.feed(ms(t0, t), Some(LUCIA), Some((CAR, on(POP))));
        }
        let step = k.feed(ms(t0, 2016), Some(JASON), Some((CAR, on(POP))));
        assert!(matches!(step, Step::Swapped { set: false, .. }));
    }

    /// Swapped there and back while kept: still the radio from before the first swap.
    #[test]
    fn a_swap_back_while_kept_keeps_the_first_radio() {
        let t0 = Instant::now();
        let mut k = Keeper::default();
        for t in (0..2000).step_by(16) {
            k.feed(ms(t0, t), Some(JASON), Some((CAR, off())));
        }
        assert!(matches!(k.feed(ms(t0, 2016), Some(LUCIA), Some((CAR, on(ROCK)))), Step::Swapped { set: true, .. }));
        let step = k.feed(ms(t0, 2500), Some(JASON), Some((CAR, on(POP))));
        assert_eq!(
            step,
            Step::Swapped { from_model: LUCIA.1, to_model: JASON.1, kept: off(), seen: on(POP), set: true }
        );
    }

    /// Not a swap in the car: getting in, another car, the same ped read again, a ped handle
    /// read anew with the same model, out of the world: nothing set.
    #[test]
    fn only_a_swap_in_the_same_car_keeps_the_radio() {
        let t0 = Instant::now();
        let mut k = Keeper::default();
        // On foot, then into a car whose radio plays: the game's, not set.
        assert_eq!(k.feed(ms(t0, 0), Some(JASON), None), Step::Nothing);
        assert_eq!(k.feed(ms(t0, 16), Some(JASON), Some((CAR, on(ROCK)))), Step::Nothing);
        // Lucia now, in another car (the game's own switch elsewhere): not kept.
        assert_eq!(k.feed(ms(t0, 32), Some(LUCIA), Some((OTHER_CAR, on(POP)))), Step::Nothing);
        // Another handle, same model (a handle read anew): not a swap.
        let lucia_again = ([0x21, 0x2], LUCIA.1);
        assert_eq!(k.feed(ms(t0, 48), Some(lucia_again), Some((OTHER_CAR, off()))), Step::Nothing);
        // Out of the world for a frame, then Jason in that car: nothing to keep across it.
        assert_eq!(k.feed(ms(t0, 64), None, None), Step::Nothing);
        assert_eq!(k.feed(ms(t0, 80), Some(JASON), Some((OTHER_CAR, on(ROCK)))), Step::Nothing);
    }

    /// Out of the car while kept: the keeping ends at once, said.
    #[test]
    fn leaving_the_car_ends_the_keeping() {
        let t0 = Instant::now();
        let mut k = Keeper::default();
        for t in (0..2000).step_by(16) {
            k.feed(ms(t0, t), Some(JASON), Some((CAR, off())));
        }
        assert!(matches!(k.feed(ms(t0, 2016), Some(LUCIA), Some((CAR, on(ROCK)))), Step::Swapped { .. }));
        assert_eq!(k.feed(ms(t0, 2100), Some(LUCIA), None), Step::Over { kept: off(), seen: Radio::default(), times: 1 });
        assert_eq!(k.feed(ms(t0, 2200), Some(LUCIA), None), Step::Nothing);
    }

    /// Got in and swapped before the radio settled: the radio before the swap frame is kept.
    #[test]
    fn a_swap_right_after_getting_in_keeps_the_last_radio() {
        let t0 = Instant::now();
        let mut k = Keeper::default();
        k.feed(ms(t0, 0), Some(JASON), Some((CAR, off())));
        k.feed(ms(t0, 300), Some(JASON), Some((CAR, off())));
        let step = k.feed(ms(t0, 316), Some(LUCIA), Some((CAR, on(ROCK))));
        assert!(matches!(step, Step::Swapped { kept, set: true, .. } if kept == off()));
    }

    #[test]
    fn off_is_off_whichever_way_the_game_says_it() {
        assert!(Radio { car: 0, player: OFF }.same(Radio { car: OFF, player: 0 }));
        assert!(!on(ROCK).same(off()));
        assert_eq!(Radio { car: 0, player: ROCK }.station(), ROCK);
        assert_eq!(name(0), "off");
        assert_eq!(name(ROCK), "0x12345678");
    }
}
