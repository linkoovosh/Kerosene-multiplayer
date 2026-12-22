//! LinkoArts: what a thing bought at an RP business does in the game (`crate::rpbiz`, the server's
//! `item_effect`): a first-aid kit's health, a vest's armour, a workshop's repair, a gun shop's
//! weapon and ammunition.
//!
//! * `heal`: the health up by the amount, to the ped's whole at most.
//! * `armor`: the armour vital at the amount (never less than is worn), put on as `progress_act`
//!   puts it back; a look the game gives no armour to gets none, and is told so.
//! * `repair`: the car the player sits in, else their own car out (the last bought or taken out of
//!   the garage, `perks_act`) within [`REPAIR_NEAR`]: Kerosene's «Instant Repair» and «Fix Tyres»
//!   (`vehicles.cpp`).
//! * `weapon`: one of Kerosene's list (`weapons.txt`, the progress' own), by the game's own item
//!   give (as the progress' weapons are put back), its ammunition added to what is carried.
//! * `ammo`: for the weapon in hand; with empty hands it waits [`AMMO_WAIT`] for one to be drawn.
//!
//! The mod has no fuel and no drunkenness: `refuel` and `drunk` are only said (`crate::rpbiz`).
//! Natives: this build's (`natives.h`). Nothing here has been watched in game yet.

use super::*;
use crate::rpbiz::Effect;

mod nid {
    /// (ped): as `rp_act`'s heal reads it.
    pub const GET_PED_MAX_HEALTH: u64 = 0x17CD_B10C_B8FF_5BE9;
    /// (vehicle): Kerosene's «Instant Repair», with the three healths after it.
    pub const SET_VEHICLE_FIXED: u64 = 0x562E_51A9_867E_ED7D;
    /// (vehicle, float).
    pub const SET_VEHICLE_ENGINE_HEALTH: u64 = 0x74B9_AB10_7423_A466;
    pub const SET_VEHICLE_BODY_HEALTH: u64 = 0x0D73_985F_AA33_551B;
    pub const SET_VEHICLE_PETROL_TANK_HEALTH: u64 = 0x1C41_36B3_954D_6E71;
    /// (vehicle, tyre): Kerosene's «Fix Tyres», tyres 0 to 7.
    pub const SET_VEHICLE_TYRE_FIXED: u64 = 0xE96D_F8FD_94B9_3678;
    /// (ped, weapon, 0, FALSE): Kerosene's `weapons.cpp`.
    pub const HAS_PED_GOT_WEAPON: u64 = 0x770B_D743_7213_4FD0;
    /// (ped, ammo type).
    pub const GET_PED_AMMO_BY_TYPE: u64 = 0xAA86_B93E_C62D_DFCE;
    /// (ped, ammo type, amount, 0).
    pub const SET_PED_AMMO_BY_TYPE: u64 = 0xEE18_9281_A02E_1E0F;
}

/// The empty hands (`weapons.txt`).
const UNARMED: u32 = 0x5595_784F;
/// How near one's own car is repaired when the player sits in none, metres.
const REPAIR_NEAR: f32 = 25.0;
/// How long ammunition bought with empty hands waits for a weapon to be drawn.
const AMMO_WAIT: Duration = Duration::from_secs(60);
/// The most ammunition of one type a purchase leaves.
const AMMO_MOST: i32 = 9999;
/// A car's health whole.
const WHOLE: f32 = 1000.0;
const TYRES: u64 = 8;

#[derive(Default)]
struct BizAct {
    /// Ammunition bought with empty hands: how much, and until when a weapon is waited for.
    ammo: Option<(i32, Instant)>,
    /// The weapons there are (`weapons.txt`), read when the first is bought.
    known: Vec<u32>,
}

static ACT: Mutex<Option<BizAct>> = Mutex::new(None);

/// Once a pass of the fiber: the next effect of a thing bought or used, done.
pub(super) unsafe fn tick(hook: &Hook, spawner: &mut create::Spawner, perks: &perks_act::PerksAct, ped: Entity, now: Instant) {
    if let Ok(mut act) = ACT.lock() {
        unsafe { act.get_or_insert_with(Default::default).tick(hook, spawner, perks, ped, now) };
    }
}

/// The health after `add` more: the whole at most, never less than it was.
fn healed(was: i32, add: i32, max: i32) -> i32 {
    was.saturating_add(add.max(0)).min(max).max(was)
}

/// The ammunition after a purchase of `add`.
fn loaded(had: i32, add: i32) -> i32 {
    had.max(0).saturating_add(add.max(0)).min(AMMO_MOST)
}

/// `add` more ammunition for `weapon`, of its type; `false`: it takes none (a knife, bare hands).
unsafe fn add_ammo(hook: &Hook, ped: Entity, weapon: u32, add: i32) -> bool {
    let [a, b] = ped.cells();
    let kind = unsafe { cell(hook, id::GET_PED_AMMO_TYPE, &[a, b, u64::from(weapon)]) } as u32;
    if kind == 0 {
        return false;
    }
    let had = unsafe { cell(hook, nid::GET_PED_AMMO_BY_TYPE, &[a, b, u64::from(kind)]) } as u32 as i32;
    unsafe { call(hook, nid::SET_PED_AMMO_BY_TYPE, &[a, b, u64::from(kind), loaded(had, add) as u64, 0]) };
    true
}

impl BizAct {
    unsafe fn tick(&mut self, hook: &Hook, spawner: &mut create::Spawner, perks: &perks_act::PerksAct, ped: Entity, now: Instant) {
        if !crate::rp::is_rp() {
            self.ammo = None;
            return;
        }
        // A dead player's purchase waits for them, an admin's heal for the raise it came with.
        if !ped.valid() || unsafe { dead_or_dying(hook, ped) } || crate::rp::raise_waits() {
            return;
        }
        if let Some((n, until)) = self.ammo {
            let held = unsafe { weapon_of(hook, ped) };
            if held != 0 && held != UNARMED && unsafe { add_ammo(hook, ped, held, n) } {
                self.ammo = None;
                log_line(hook, &format!("biz: {n} rounds for the weapon drawn (0x{held:08X})"));
            } else if now >= until {
                self.ammo = None;
                unsafe { tell(hook, "Патроны не выданы: в руках не было оружия") };
                log_line(hook, &format!("biz: {n} rounds not given (no weapon was drawn)"));
            }
        }
        // One effect a pass.
        let Some(effect) = crate::rpbiz::take_effect() else { return };
        let [a, b] = ped.cells();
        match effect {
            Effect::Heal(n) => {
                let max = unsafe { cell(hook, nid::GET_PED_MAX_HEALTH, &[a, b]) } as u32 as i32;
                let max = if max > 0 { max } else { 200 };
                let was = unsafe { health(hook, ped) };
                let to = healed(was, n, max);
                unsafe { set_health(hook, ped, to) };
                log_line(hook, &format!("biz: healed by {n}: health {was} -> {to} of {max}"));
            }
            Effect::Armor(n) => {
                let was = unsafe { progress_act::armour(hook, ped) };
                unsafe { progress_act::set_armour(hook, ped, n.max(was)) };
                let got = unsafe { progress_act::armour(hook, ped) };
                if got <= 0 {
                    unsafe { tell(hook, "Броня не надета: этому облику нужен жилет") };
                }
                log_line(hook, &format!("biz: armour {n}: {was} -> {got}"));
            }
            Effect::Repair => {
                let me = unsafe { coords(hook, ped) };
                let own = || perks.bought().filter(|c| c.valid() && unsafe { exists(hook, *c) } && distance(unsafe { coords(hook, *c) }, me) <= REPAIR_NEAR);
                match unsafe { vehicle_in(hook, ped) }.or_else(own) {
                    Some(car) => {
                        let [v, w] = car.cells();
                        let whole = u64::from(WHOLE.to_bits());
                        unsafe {
                            call(hook, nid::SET_VEHICLE_FIXED, &[v, w]);
                            call(hook, nid::SET_VEHICLE_ENGINE_HEALTH, &[v, w, whole]);
                            call(hook, nid::SET_VEHICLE_BODY_HEALTH, &[v, w, whole]);
                            call(hook, nid::SET_VEHICLE_PETROL_TANK_HEALTH, &[v, w, whole]);
                            for tyre in 0..TYRES {
                                call(hook, nid::SET_VEHICLE_TYRE_FIXED, &[v, w, tyre]);
                            }
                        }
                        log_line(hook, "biz: the car repaired (body, engine, tank, tyres)");
                    }
                    None => {
                        unsafe { tell(hook, "Ремонт: рядом нет вашей машины") };
                        log_line(hook, "biz: a repair with no car to repair");
                    }
                }
            }
            Effect::Weapon { hash, ammo } => {
                if self.known.is_empty() {
                    self.known = progress_act::weapon_hashes();
                }
                if !self.known.contains(&hash) {
                    unsafe { tell(hook, "Оружие не выдано: скажите администратору") };
                    log_line(hook, &format!("biz: 0x{hash:08X} is no weapon of weapons.txt: not given"));
                    return;
                }
                let had = unsafe { cell(hook, nid::HAS_PED_GOT_WEAPON, &[a, b, u64::from(hash), 0, 0]) } & 0xFF != 0;
                if !had && let Err(why) = spawner.give(hook, ped, hash) {
                    unsafe { tell(hook, "Оружие не выдано: скажите администратору") };
                    log_line(hook, &format!("biz: weapon 0x{hash:08X} not given ({why})"));
                    return;
                }
                let loaded = ammo > 0 && unsafe { add_ammo(hook, ped, hash, ammo) };
                log_line(hook, &format!("biz: weapon 0x{hash:08X} {}, {} rounds added", if had { "carried already" } else { "given" }, if loaded { ammo } else { 0 }));
            }
            Effect::Ammo(n) => {
                let held = unsafe { weapon_of(hook, ped) };
                if held != 0 && held != UNARMED && unsafe { add_ammo(hook, ped, held, n) } {
                    log_line(hook, &format!("biz: {n} rounds for the weapon in hand (0x{held:08X})"));
                } else {
                    // More bought while some waits: all of it for the weapon drawn next.
                    let waiting = self.ammo.map_or(0, |(m, _)| m);
                    self.ammo = Some((loaded(waiting, n), now + AMMO_WAIT));
                    unsafe { tell(hook, "Патроны: возьмите в руки оружие, к которому они нужны") };
                    log_line(hook, &format!("biz: {n} rounds wait for a weapon to be drawn"));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_first_aid_kit_heals_to_the_whole_at_most() {
        assert_eq!(healed(120, 50, 200), 170);
        assert_eq!(healed(180, 50, 200), 200);
        assert_eq!(healed(230, 50, 200), 230, "more than the whole already: never less");
        assert_eq!(healed(120, -5, 200), 120);
    }

    #[test]
    fn ammunition_bought_is_added_to_what_is_carried() {
        assert_eq!(loaded(40, 60), 100);
        assert_eq!(loaded(-1, 30), 30);
        assert_eq!(loaded(9990, 60), AMMO_MOST);
    }
}
