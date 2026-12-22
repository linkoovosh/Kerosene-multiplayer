//! LinkoArts: the fiber's side of an RP server's criminal world (`crate::crime`): the weapons
//! bought at the black market.
//!
//! * A weapon of the server's list that is not on the body is given with its ammo (the game's
//!   own item give, as a kept weapon is put back): when the list comes, and looked at again each
//!   few seconds, so that one lost with a death or a first entry's clean start comes back. One
//!   that is on the body is left as it is: its ammo is the player's to spend.
//! * A weapon that left the list (taken at a search or a booking, thrown away) loses its ammo.
//!   This build has no native that takes one weapon away, so the empty gun stays on the body;
//!   a weapon of the same kind bought honestly shares that ammo and is emptied too.

use super::*;

const HAS_PED_GOT_WEAPON: u64 = 0x770B_D743_7213_4FD0;
/// How often the body is looked at for the list's weapons.
const LOOK_EVERY: Duration = Duration::from_secs(5);

#[derive(Default)]
pub(super) struct CrimeAct {
    rp: bool,
    next_look: Option<Instant>,
}

impl CrimeAct {
    pub(super) unsafe fn tick(&mut self, hook: &Hook, spawner: &mut create::Spawner, ped: Entity, now: Instant) {
        if !crate::rp::is_rp() {
            if self.rp {
                *self = CrimeAct::default();
                crate::crime::reset();
            }
            return;
        }
        self.rp = true;
        // LinkoArts: not while the save's own weapons are taken off (`crate::progress`).
        if !ped.valid() || crate::progress::cleaning() {
            return;
        }
        let [a, b] = ped.cells();
        for weapon in crate::crime::weapons_gone() {
            let kind = unsafe { cell(hook, id::GET_PED_AMMO_TYPE, &[a, b, u64::from(weapon)]) } as u32;
            if kind != 0 {
                unsafe { call(hook, id::SET_PED_AMMO, &[a, b, u64::from(kind), 0, 0]) };
            }
            log_line(hook, &format!("crime: weapon 0x{weapon:08X} is no longer the player's: its ammo taken"));
        }
        let (list, fresh) = crate::crime::weapons();
        if !fresh && self.next_look.is_some_and(|t| now < t) {
            return;
        }
        self.next_look = Some(now + LOOK_EVERY);
        for w in list {
            let had = unsafe { cell(hook, HAS_PED_GOT_WEAPON, &[a, b, u64::from(w.weapon), 0, 0]) } & 0xFF != 0;
            if had {
                continue;
            }
            if let Err(why) = spawner.give(hook, ped, w.weapon) {
                log_line(hook, &format!("crime: weapon 0x{:08X} not given ({why})", w.weapon));
                continue;
            }
            let kind = unsafe { cell(hook, id::GET_PED_AMMO_TYPE, &[a, b, u64::from(w.weapon)]) } as u32;
            if kind != 0 && w.ammo > 0 {
                unsafe { call(hook, id::SET_PED_AMMO, &[a, b, u64::from(kind), w.ammo as u64, 0]) };
            }
            log_line(hook, &format!("crime: weapon 0x{:08X} given ({} rounds)", w.weapon, w.ammo));
        }
    }
}
