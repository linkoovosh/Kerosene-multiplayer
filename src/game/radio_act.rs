//! LinkoArts: the fiber's side of the car's radio across a character swap (`crate::radio`): every
//! frame who the player is and, in a car, its radio; after a swap in the same car the radio from
//! before is set again (`_CHANGE_ENTITY_RADIO_STATION`, as VISE's «Turn Vehicle Radio Off» does)
//! and each step goes to `ViceHook.log` as `radio:`. Solo and online alike.

use super::*;
use crate::radio::{Keeper, Radio, Step, name};

/// `AUDIO::_GET_ENTITY_RADIO_STATION (Entity) -> u32` (VISE's 1.0.2.1 natives, the signature read
/// from the executable).
const GET_ENTITY_RADIO_STATION: u64 = 0x3834_62BD_52AD_0E50;
/// `AUDIO::_GET_PLAYER_RADIO_STATION_HASH () -> u32` (VISE's trainer reads the radio with it).
const GET_PLAYER_RADIO_STATION_HASH: u64 = 0x0329_D4DB_2FC4_C2D5;
/// `AUDIO::_CHANGE_ENTITY_RADIO_STATION (Entity, u32 station, bool, bool) -> bool`, called as
/// VISE's trainer does: `(car, station, true, false)`; [`crate::radio::OFF`] turns it off.
const CHANGE_ENTITY_RADIO_STATION: u64 = 0xBB47_85FF_35F1_69D8;
/// `AUDIO::_GET_ENTITY_RADIO_LOUDNESS (Entity) -> f32`: logged beside a swap only. Nothing sets a
/// car radio's volume here: the player's radio volume is the game's audio setting.
const GET_ENTITY_RADIO_LOUDNESS: u64 = 0x93D7_D93C_9651_8E53;

#[derive(Default)]
pub(super) struct RadioAct {
    keeper: Keeper,
    /// The player's handle and model, the model read again only for another handle.
    who: Option<(Entity, u64)>,
}

impl RadioAct {
    pub(super) unsafe fn tick(&mut self, hook: &Hook, now: Instant) {
        let ped = unsafe { entity_of(hook, id::PLAYER_PED_ID, &[]) };
        let who = if ped.valid() {
            let model = match self.who {
                Some((p, m)) if p == ped => m,
                _ => unsafe { cell(hook, id::GET_ENTITY_MODEL, &ped.cells()) },
            };
            self.who = Some((ped, model));
            Some((ped.cells(), model))
        } else {
            self.who = None;
            None
        };
        let car = if ped.valid() { unsafe { vehicle_in(hook, ped) } } else { None };
        let radio = car.map(|c| (c.cells(), unsafe { radio_of(hook, c) }));
        match self.keeper.feed(now, who, radio) {
            Step::Nothing => {}
            Step::Swapped { from_model, to_model, kept, seen, set } => {
                let Some(car) = car else { return };
                let seat = match unsafe { seat_of(hook, ped, car) } {
                    Some(DRIVER_SEAT) => "the driver".to_string(),
                    Some(s) => format!("a passenger (seat {s})"),
                    None => "a seat not found".to_string(),
                };
                let [a, b] = car.cells();
                let loud = f32::from_bits(unsafe { cell(hook, GET_ENTITY_RADIO_LOUDNESS, &[a, b]) } as u32);
                log_line(
                    hook,
                    &format!(
                        "radio: {} -> {} in the same car, now {seat}: before the swap car {} / player {}, after it car {} / player {} (loudness {loud:.2}); {}",
                        lead_word(from_model),
                        lead_word(to_model),
                        name(kept.car),
                        name(kept.player),
                        name(seen.car),
                        name(seen.player),
                        if set { "set back as it was" } else { "as it was, nothing to do" },
                    ),
                );
                if set {
                    unsafe { set_radio(hook, car, kept) };
                }
            }
            Step::SetBack { kept, seen } => {
                let Some(car) = car else { return };
                log_line(
                    hook,
                    &format!(
                        "radio: changed after the swap (car {} / player {}), set back to {}",
                        name(seen.car),
                        name(seen.player),
                        name(kept.station()),
                    ),
                );
                unsafe { set_radio(hook, car, kept) };
            }
            Step::Over { kept, seen, times } => {
                let loud = match car {
                    Some(c) => {
                        let [a, b] = c.cells();
                        format!("{:.2}", f32::from_bits(unsafe { cell(hook, GET_ENTITY_RADIO_LOUDNESS, &[a, b]) } as u32))
                    }
                    None => "-".into(),
                };
                log_line(
                    hook,
                    &format!(
                        "radio: kept {} after the swap, set {times} time(s); now car {} / player {} (loudness {loud}){}",
                        name(kept.station()),
                        name(seen.car),
                        name(seen.player),
                        if car.is_none() { ", out of the car" } else { "" },
                    ),
                );
            }
        }
    }
}

/// The car's radio as the game says it.
unsafe fn radio_of(hook: &Hook, car: Entity) -> Radio {
    let [a, b] = car.cells();
    Radio {
        car: unsafe { cell(hook, GET_ENTITY_RADIO_STATION, &[a, b]) } as u32,
        player: unsafe { cell(hook, GET_PLAYER_RADIO_STATION_HASH, &[]) } as u32,
    }
}

unsafe fn set_radio(hook: &Hook, car: Entity, radio: Radio) {
    let [a, b] = car.cells();
    unsafe { call(hook, CHANGE_ENTITY_RADIO_STATION, &[a, b, u64::from(radio.station()), 1, 0]) };
}

fn lead_word(model: u64) -> &'static str {
    crate::lead::Lead::of_model(model).map_or("another model", |l| l.word())
}
