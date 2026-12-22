//! LinkoArts, the owner (22.12): an RP player has nothing of the finished save's. The heroes' small
//! things (food, medicine, cards, loot) are records of the game's one inventory tree: root > a node
//! for each hero > the pockets. Here are the shapes of those records and what is left alone; the
//! fiber's side is `game::pockets_act`.
//!
//! How the tree is walked and a thing used up was learned from Deep Pockets (tv7, MIT) and Kerosene
//! (MIT), see `THIRD_PARTY.md`; the code is our own. No natives here.

/// The items and slots of the tree (hashes of this build).
pub const CHARACTER: u32 = 0x4F31_C2D3;
pub const WARDROBE: u32 = 0x350B_CC77;
pub const WARDROBE_SLOT: u32 = 0x3DAB_BFA7;
pub const POCKETS: u32 = 0xDFB3_5A06;
pub const CASH: u32 = 0x7C40_7083;

/// The story's own items: never touched (the story's scripts look for them).
const STORY: [u32; 27] = [
    0x0092_C032, 0x04A2_759B, 0x0B16_134B, 0x32EF_3DDB, 0x36E0_394F, 0x3996_C5BA, 0x3ADC_AB33, 0x548E_BF93, 0x5847_7DF4,
    0x5AD3_A3C9, 0x5D89_4813, 0x5F1F_5AE2, 0x708F_EF72, 0x7C17_85F6, 0xA059_B91C, 0xB12A_1B9D, 0xB15E_672F, 0xB813_89FE,
    0xBD6E_8542, 0xC8F1_C812, 0xCC30_7E0F, 0xCE97_E188, 0xDBEA_E94F, 0xDDA6_B549, 0xEC34_DD35, 0xED87_D6DF, 0xFBAB_E0BC,
];

/// A record as the game writes it out.
#[repr(C, align(16))]
#[derive(Clone, Copy)]
pub struct Record(pub [u32; 64]);

impl Record {
    pub fn new() -> Record {
        Record([0; 64])
    }
    /// Its own guid, as the natives take it.
    pub fn guid(&self) -> [u32; 4] {
        [self.0[0], self.0[1], self.0[2], self.0[3]]
    }
    pub fn item(&self) -> u32 {
        self.0[4]
    }
    /// The guid of what it is in; `None` for the root.
    pub fn parent(&self) -> Option<[u32; 4]> {
        let p = [self.0[5], self.0[6], self.0[7], self.0[8]];
        (p != [0; 4]).then_some(p)
    }
    pub fn slot(&self) -> u32 {
        self.0[9]
    }
    pub fn count(&self) -> i32 {
        self.0[12] as i32
    }
    pub fn children(&self) -> u32 {
        self.0[14]
    }
}

/// A thing in a pocket.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Thing {
    pub guid: [u32; 4],
    pub item: u32,
    pub count: i32,
}

/// A thing to be used up: in a pocket, not money (the server's own part), not the story's.
pub fn to_take(r: &Record) -> Option<Thing> {
    let ok = r.slot() == POCKETS && r.item() != CASH && !STORY.contains(&r.item()) && (1..=1_000_000).contains(&r.count());
    ok.then(|| Thing { guid: r.guid(), item: r.item(), count: r.count() })
}

/// The game's request to use up `count` of a stack, 0x40 bytes; `stamp` is the address of the
/// request's kind ([`STAMP`]), which must stay where it is.
#[repr(C, align(16))]
pub struct Spend(pub [u32; 16]);

pub static STAMP: Stamp = Stamp([0, 0, 0x5C1D_1191_FBC3_6CF7, 0]);

#[repr(C, align(16))]
pub struct Stamp(pub [u64; 4]);

pub fn spend(t: &Thing, stamp: u64) -> Spend {
    let mut s = [0u32; 16];
    s[0] = stamp as u32;
    s[1] = (stamp >> 32) as u32;
    s[2] = 0x518E_5C1C;
    s[4] = 0xA20A_BAC2;
    s[5] = t.item;
    s[6..10].copy_from_slice(&t.guid);
    s[10] = t.count as u32;
    Spend(s)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(item: u32, slot: u32, count: i32) -> Record {
        let mut r = Record::new();
        r.0[..4].copy_from_slice(&[1, 2, 3, 4]);
        r.0[4] = item;
        r.0[9] = slot;
        r.0[12] = count as u32;
        r
    }

    #[test]
    fn the_pockets_are_emptied_of_all_but_money_and_the_storys_things() {
        let thing = record(0x016F_1802, POCKETS, 3);
        assert_eq!(to_take(&thing), Some(Thing { guid: [1, 2, 3, 4], item: 0x016F_1802, count: 3 }));
        assert_eq!(to_take(&record(CASH, POCKETS, 500)), None);
        assert_eq!(to_take(&record(STORY[0], POCKETS, 1)), None);
        assert_eq!(to_take(&record(0x016F_1802, WARDROBE_SLOT, 1)), None, "clothes and tools stay");
        assert_eq!(to_take(&record(0x016F_1802, POCKETS, 0)), None);
        assert_eq!(to_take(&record(0x016F_1802, POCKETS, -1)), None);
    }

    #[test]
    fn the_records_and_the_request_are_laid_out_as_the_game_has_them() {
        let bytes = |o: usize| o / 4;
        let mut r = Record::new();
        r.0[bytes(0x14)] = 7;
        r.0[bytes(0x38)] = 9;
        assert_eq!((r.parent(), r.children()), (Some([7, 0, 0, 0]), 9));
        assert_eq!(record(1, 2, 3).parent(), None, "the root");
        assert_eq!((std::mem::size_of::<Record>(), std::mem::size_of::<Spend>()), (256, 0x40));
        let s = spend(&Thing { guid: [1, 2, 3, 4], item: 5, count: 6 }, 0x1122_3344_5566_7788).0;
        assert_eq!((s[0], s[1]), (0x5566_7788, 0x1122_3344));
        assert_eq!((s[bytes(0x14)], &s[bytes(0x18)..bytes(0x28)], s[bytes(0x28)]), (5, &[1, 2, 3, 4][..], 6));
    }
}
