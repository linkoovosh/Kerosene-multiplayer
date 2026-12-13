//! The world's entities as the host sees them, and the puppets a client draws
//! for them.
//!
//! There are no ids on the wire: an entity reference means nothing in another
//! game, and the pool hands a freed slot to whatever is created next.  So a
//! client matches every snapshot entry to the puppet nearest to it, of the
//! same model, which is what keeps a car bound to its puppet while it drives
//! instead of respawning a new one four times a second (see [`Tracker`]).

use serde::{Deserialize, Serialize};

/// A pedestrian.
pub const PED: u8 = 0;
/// A vehicle.
pub const VEHICLE: u8 = 1;

/// One entity of the host's world, as it goes on the wire.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct Seen {
    /// The model key, as `GET_ENTITY_MODEL` returns it.  Hex text on the wire:
    /// see [`crate::proto::u64hex`] for why a number would not do.
    #[serde(with = "crate::proto::u64hex")]
    pub m: u64,
    /// Its own origin: a ped's feet, a vehicle's ground contact.
    pub p: [f32; 3],
    /// Heading, radians.
    pub h: f32,
    /// [`PED`] or [`VEHICLE`].
    #[serde(default)]
    pub k: u8,
    /// The gun a ped has in hand (`GET_CURRENT_PED_WEAPON`); `0` for a vehicle,
    /// or for a ped with nothing in its hands.
    #[serde(default)]
    pub w: u32,
    /// Health, so a copy of the host's ped is hurt and dies where the host's
    /// does; `0` for a vehicle.
    #[serde(default)]
    pub hp: i32,
    /// LinkoArts: what it is beyond its model: [`POLICE`], [`SIREN`].  Left out
    /// when nothing, and a mod without it draws the entity as any other.
    #[serde(default, skip_serializing_if = "crate::proto::is_zero8")]
    pub f: u8,
    /// LinkoArts: the model of the ped at a vehicle's wheel, so a police car is
    /// driven by an officer and not by the mod's usual driver.  `0`: none said.
    #[serde(default, skip_serializing_if = "is_zero64", with = "crate::proto::u64hex")]
    pub d: u64,
    /// LinkoArts: a vehicle's version, a preset of its kit (see
    /// [`crate::proto::Ride::pr`]): what makes a plain car a police one here.
    #[serde(default, skip_serializing_if = "crate::proto::is_zero32")]
    pub pr: u32,
}

/// LinkoArts: [`Seen::f`]: a police officer, or a police car.
pub const POLICE: u8 = 1;
/// LinkoArts: [`Seen::f`]: a vehicle whose siren is on.
pub const SIREN: u8 = 2;

fn is_zero64(v: &u64) -> bool {
    *v == 0
}

impl Seen {
    pub fn ped(m: u64, p: [f32; 3], h: f32) -> Seen {
        Seen { m, p, h, k: PED, ..Seen::default() }
    }

    pub fn vehicle(m: u64, p: [f32; 3], h: f32) -> Seen {
        Seen { m, p, h, k: VEHICLE, ..Seen::default() }
    }

    /// LinkoArts: whether this is a police officer or a police car.
    pub fn police(&self) -> bool {
        self.f & POLICE != 0
    }

    /// A ped that carries `w` and has `hp` health.
    pub fn armed(mut self, w: u32, hp: i32) -> Seen {
        self.w = w;
        self.hp = hp;
        self
    }

    /// The model the puppet needs in memory.
    pub fn model(&self) -> u64 {
        self.m
    }
}

/// How far a snapshot entry may be from the puppet it claims, in metres: no
/// entity travels further than this between two packets.
pub const MATCH_RANGE: f32 = 14.0;

/// How many packets an entity may be missing before its puppet is deleted.
pub const MISSES: u8 = 3;

/// A puppet currently drawn, and the last snapshot entry it was matched to.
#[derive(Debug, Clone, Copy)]
pub struct Slot {
    pub seen: Seen,
    pub missed: u8,
}

/// What the caller must do with its puppets after one snapshot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Change {
    /// Nothing is drawn for this slot yet: spawn it.
    Born(usize),
    /// It was seen again: move the puppet to it.
    Moved(usize),
    /// The host has not had it for [`MISSES`] packets: delete the puppet.
    Died(usize),
}

/// Matches snapshots to the puppets already drawn.  Slot indices are stable
/// for the life of a puppet, so the caller can keep its own entities in a map
/// keyed by them.
#[derive(Debug, Default)]
pub struct Tracker {
    slots: Vec<Option<Slot>>,
}

impl Tracker {
    pub fn new() -> Tracker {
        Tracker::default()
    }

    /// What is drawn for one slot.
    pub fn slot(&self, at: usize) -> Option<Slot> {
        self.slots.get(at).copied().flatten()
    }

    /// How many puppets are live.
    pub fn len(&self) -> usize {
        self.slots.iter().filter(|s| s.is_some()).count()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Forgets everything, saying which slots the caller must delete.
    pub fn clear(&mut self) -> Vec<Change> {
        let mut changes = Vec::new();
        for at in 0..self.slots.len() {
            if self.slots[at].take().is_some() {
                changes.push(Change::Died(at));
            }
        }
        changes
    }

    /// One snapshot from the host: what to spawn, move and delete.
    pub fn step(&mut self, list: &[Seen]) -> Vec<Change> {
        let mut changes = Vec::new();
        let mut claimed = vec![false; self.slots.len()];
        for want in list {
            let mut best: Option<(usize, f32)> = None;
            for (at, slot) in self.slots.iter().enumerate() {
                let Some(slot) = slot else { continue };
                if claimed[at] || slot.seen.k != want.k || slot.seen.m != want.m {
                    continue;
                }
                let d = apart(slot.seen.p, want.p);
                if d > MATCH_RANGE {
                    continue;
                }
                if best.is_none_or(|(_, best_d)| d < best_d) {
                    best = Some((at, d));
                }
            }
            match best {
                Some((at, _)) => {
                    claimed[at] = true;
                    if let Some(slot) = self.slots[at].as_mut() {
                        slot.seen = *want;
                        slot.missed = 0;
                    }
                    changes.push(Change::Moved(at));
                }
                None => {
                    let at = self.free();
                    self.slots[at] = Some(Slot { seen: *want, missed: 0 });
                    claimed.push(true);
                    changes.push(Change::Born(at));
                }
            }
        }
        for at in 0..self.slots.len() {
            let Some(slot) = self.slots[at].as_mut() else { continue };
            if claimed.get(at).copied().unwrap_or(false) {
                continue;
            }
            slot.missed += 1;
            if slot.missed >= MISSES {
                self.slots[at] = None;
                changes.push(Change::Died(at));
            }
        }
        changes
    }

    /// The first free slot, reusing the holes a deleted puppet left behind.
    fn free(&mut self) -> usize {
        if let Some(at) = self.slots.iter().position(Option::is_none) {
            return at;
        }
        self.slots.push(None);
        self.slots.len() - 1
    }
}

/// How far apart two positions are, in metres.
fn apart(a: [f32; 3], b: [f32; 3]) -> f32 {
    let (dx, dy, dz) = (a[0] - b[0], a[1] - b[1], a[2] - b[2]);
    (dx * dx + dy * dy + dz * dz).sqrt()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_world_model_key_crosses_the_relay_as_text() {
        let car = Seen::vehicle(0xAB82_B7E1_69E2_2800, [1.0, 2.0, 3.0], 0.5);
        let text = serde_json::to_string(&car).unwrap();
        assert!(text.contains("\"m\":\"AB82B7E169E22800\""), "{text}");
        let back: Seen = serde_json::from_str(&text).unwrap();
        assert_eq!(back, car);
    }

    const CAR: u64 = 0xCA_0001;
    const OTHER_CAR: u64 = 0xCA_0002;
    const MAN: u64 = 0xAA_0001;

    #[test]
    fn a_car_keeps_its_puppet_while_it_drives() {
        let mut t = Tracker::new();
        assert_eq!(t.step(&[Seen::vehicle(CAR, [0.0, 0.0, 0.0], 0.0)]), vec![Change::Born(0)]);
        // A packet later it has moved three metres: the same puppet follows it.
        assert_eq!(t.step(&[Seen::vehicle(CAR, [3.0, 0.0, 0.0], 0.2)]), vec![Change::Moved(0)]);
        assert_eq!(t.len(), 1);
        assert_eq!(t.slot(0).unwrap().seen.p, [3.0, 0.0, 0.0]);
    }

    #[test]
    fn two_cars_are_two_puppets_and_the_nearer_one_wins() {
        let mut t = Tracker::new();
        let born = t.step(&[
            Seen::vehicle(CAR, [0.0, 0.0, 0.0], 0.0),
            Seen::vehicle(CAR, [40.0, 0.0, 0.0], 0.0),
        ]);
        assert_eq!(born, vec![Change::Born(0), Change::Born(1)]);
        // Swapped in the packet, still matched by where they are.
        let moved = t.step(&[
            Seen::vehicle(CAR, [40.5, 0.0, 0.0], 0.0),
            Seen::vehicle(CAR, [0.5, 0.0, 0.0], 0.0),
        ]);
        assert_eq!(moved, vec![Change::Moved(1), Change::Moved(0)]);
        assert_eq!(t.slot(0).unwrap().seen.p, [0.5, 0.0, 0.0]);
    }

    #[test]
    fn a_new_model_is_a_new_puppet() {
        let mut t = Tracker::new();
        t.step(&[Seen::vehicle(CAR, [0.0, 0.0, 0.0], 0.0)]);
        assert_eq!(t.step(&[Seen::vehicle(OTHER_CAR, [0.0, 0.0, 0.0], 0.0)]), vec![Change::Born(1)]);
        assert_eq!(t.len(), 2);
    }

    #[test]
    fn a_ped_and_a_car_never_share_a_puppet() {
        let mut t = Tracker::new();
        t.step(&[Seen::ped(MAN, [0.0, 0.0, 0.0], 0.0)]);
        assert_eq!(t.step(&[Seen::vehicle(MAN, [0.0, 0.0, 0.0], 0.0)]), vec![Change::Born(1)]);
    }

    #[test]
    fn a_teleport_past_the_match_range_is_a_new_entity() {
        let mut t = Tracker::new();
        t.step(&[Seen::ped(MAN, [0.0, 0.0, 0.0], 0.0)]);
        assert_eq!(
            t.step(&[Seen::ped(MAN, [MATCH_RANGE + 1.0, 0.0, 0.0], 0.0)]),
            vec![Change::Born(1)]
        );
    }

    #[test]
    fn an_entity_the_host_lost_is_deleted_after_three_packets() {
        let mut t = Tracker::new();
        t.step(&[Seen::ped(MAN, [0.0, 0.0, 0.0], 0.0)]);
        assert!(t.step(&[]).is_empty()); // one miss: still drawn
        assert!(t.step(&[]).is_empty()); // two
        assert_eq!(t.step(&[]), vec![Change::Died(0)]); // three: gone
        assert!(t.is_empty());
    }

    #[test]
    fn a_slot_is_reused_and_clearing_says_what_to_delete() {
        let mut t = Tracker::new();
        t.step(&[Seen::ped(MAN, [0.0, 0.0, 0.0], 0.0)]);
        t.step(&[]);
        t.step(&[]);
        t.step(&[]); // slot 0 freed
        assert_eq!(t.step(&[Seen::vehicle(CAR, [9.0, 0.0, 0.0], 0.0)]), vec![Change::Born(0)]);
        assert_eq!(t.clear(), vec![Change::Died(0)]);
        assert!(t.is_empty());
    }

    #[test]
    fn a_snapshot_entry_survives_the_round_trip() {
        let seen = Seen::vehicle(CAR, [1.5, -2.0, 3.25], 0.75);
        let text = serde_json::to_string(&seen).unwrap();
        let back: Seen = serde_json::from_str(&text).unwrap();
        assert_eq!(back, seen);
        assert_eq!(back.k, VEHICLE);
    }

    #[test]
    fn a_ped_carries_its_gun_and_its_health() {
        let seen = Seen::ped(MAN, [0.0; 3], 0.0).armed(0x5875_B5DC, 120);
        let back: Seen = serde_json::from_str(&serde_json::to_string(&seen).unwrap()).unwrap();
        assert_eq!(back.w, 0x5875_B5DC);
        assert_eq!(back.hp, 120);
        // An armed ped is still the same model and kind on the wire.
        assert_eq!(back.m, MAN);
        assert_eq!(back.k, PED);
        assert_eq!(Seen::vehicle(CAR, [0.0; 3], 0.0).w, 0);
    }

    #[test]
    fn a_police_car_says_so_and_an_older_mod_reads_a_car() {
        let mut car = Seen::vehicle(CAR, [1.0, 2.0, 3.0], 0.5);
        car.f = POLICE | SIREN;
        car.d = 0x1C5C_A50A_A2D5_F4D8;
        car.pr = 0x5542_604E;
        let text = serde_json::to_string(&car).unwrap();
        assert!(text.contains(r#""d":"1C5CA50AA2D5F4D8""#), "{text}");
        let back: Seen = serde_json::from_str(&text).unwrap();
        assert_eq!(back, car);
        assert!(back.police());
        // A plain one spends nothing on it, and one from an older mod is plain.
        let plain = serde_json::to_string(&Seen::vehicle(CAR, [0.0; 3], 0.0)).unwrap();
        assert!(!plain.contains("\"f\"") && !plain.contains("\"d\"") && !plain.contains("pr"), "{plain}");
        let old: Seen = serde_json::from_str(r#"{"m":"CA0001","p":[0,0,0],"h":0,"k":1}"#).unwrap();
        assert!(!old.police());
        assert_eq!((old.d, old.pr), (0, 0));
    }
}
