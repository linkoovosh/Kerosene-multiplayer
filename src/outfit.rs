//! LinkoArts: what a player wears, the same on every screen.
//!
//! The local player's worn items are read about once a second (the game's own list of what a
//! ped wears, `game`'s `worn`); when the list changes it goes to the lobby on a packet of its own
//! (`t` = "w"), and again every few seconds for whoever joined since. Each other player's copy is
//! then dressed in that list with the game's outfit commands, one copy at a time (`game`'s
//! `Dresser`). Off unless `outfit_sync=1` in `Multi/settings.ini`.
//!
//! The way the game is asked was found by others: the worn-list command and its array layout by
//! vimp (Geckomacabre/vimp, `look.rs`), the outfit commands and the outfit request by VI:MP
//! (bcortezf/VI-MP, `outfitsync.h`), after ReVIved-MP and viper. This file and `game`'s use of it
//! are our own code; their names are kept here as credit.
//!
//! Only the wire format and the checks that need no game are here, so they can be tested.

/// The most items a list carries (a dressed ped wears about 20 to 40).
pub const MAX_ITEMS: usize = 64;

/// The worn list's array: its header, the element size, where the elements start.
pub const ARRAY_HEADER: usize = 0x28;
pub const ELEMENT: usize = 16;

/// One worn item: its key (item | variant << 32), and the slot the game says it takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Worn {
    pub key: u64,
    pub slot: u32,
}

impl Worn {
    /// The item's own hash, the low half of the key.
    pub fn item(&self) -> u32 {
        self.key as u32
    }
}

/// The worn list from its array's header and elements, or why not: a list shaped otherwise is
/// not read (a game the layout was not found for).
pub fn parse(header: &[u8], data: &[u8]) -> Result<Vec<Worn>, String> {
    if header.len() < ARRAY_HEADER {
        return Err("short header".into());
    }
    let u32_at = |b: &[u8], o: usize| u32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]]);
    let (count, stride, flags) = (u32_at(header, 8) as usize, u32_at(header, 0x10) as usize, u32_at(header, 0x14));
    if count > MAX_ITEMS {
        return Err(format!("{count} items"));
    }
    if stride != ELEMENT {
        return Err(format!("element size {stride}"));
    }
    if flags & 1 != 0 {
        return Err(format!("an array of references (flags {flags:#x})"));
    }
    if data.len() < count * ELEMENT {
        return Err("short data".into());
    }
    Ok(data[..count * ELEMENT]
        .chunks_exact(ELEMENT)
        .map(|e| Worn {
            key: u64::from_le_bytes([e[0], e[1], e[2], e[3], e[4], e[5], e[6], e[7]]),
            slot: u32_at(e, 8),
        })
        .collect())
}

/// How many elements of the array at the given header are to be read (0 when it is not one).
pub fn count(header: &[u8]) -> usize {
    if header.len() < ARRAY_HEADER {
        return 0;
    }
    (u32::from_le_bytes([header[8], header[9], header[10], header[11]]) as usize).min(MAX_ITEMS)
}

/// A fingerprint of a list (FNV-1a over its keys, in order): two lists with the same one are the
/// same clothes. Never 0, which stands for "none yet".
pub fn fold(keys: &[u64]) -> u64 {
    let mut h: u64 = 0xCBF2_9CE4_8422_2325;
    for k in keys {
        for b in k.to_le_bytes() {
            h ^= u64::from(b);
            h = h.wrapping_mul(0x0100_0000_01B3);
        }
    }
    h.max(1)
}

/// The keys as they cross the relay: hex text (a JSON number is rounded to 53 bits there).
pub fn to_wire(keys: &[u64]) -> Vec<String> {
    keys.iter().take(MAX_ITEMS).map(|k| format!("{k:016X}")).collect()
}

/// The keys of a packet; anything that is not a key is left out.
pub fn from_wire(words: &[String]) -> Vec<u64> {
    words
        .iter()
        .take(MAX_ITEMS)
        .filter_map(|w| u64::from_str_radix(w.trim(), 16).ok())
        .filter(|k| *k != 0)
        .collect()
}

/// Of the keys `wanted`, how many the ped's worn list `have` is missing.
pub fn missing(wanted: &[u64], have: &[u64]) -> usize {
    wanted.iter().filter(|k| !have.contains(k)).count()
}

/// How a list is going onto a ped: the failed tries, and the times it was put on again because
/// pieces were missing. They are of one list: another begins anew.
///
/// The list they were of was noted at a failed try only, so a list that went on well (with pieces
/// missing) always looked new, and the ped was dressed again without end (23.12).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Rounds {
    fold: u64,
    pub tries: u8,
    pub passes: u8,
    /// How many times this player's own clothes were looked at later on ([`Rounds::later`]).
    late: u8,
}

impl Rounds {
    pub fn new(fold: u64) -> Rounds {
        Rounds { fold, tries: 0, passes: 0, late: 0 }
    }

    /// Whether they are of the list `fold`.
    pub fn of(&self, fold: u64) -> bool {
        self.fold == fold
    }

    pub fn failed(&mut self) {
        self.tries = self.tries.saturating_add(1);
    }

    /// This player's own clothes are on: whether to look again later, once, and once more if they had
    /// to be put on again. Kerosene's
    /// watcher puts the base look on again whole a few seconds after the clothes changed, and what
    /// was over it is gone (23.12, a shift's end). The passes begin anew.
    pub fn later(&mut self) -> bool {
        let may = self.late == 0 || (self.late == 1 && self.passes > 0);
        self.late += u8::from(may);
        self.passes = 0;
        may
    }

    /// Whether this is such a later look.
    pub fn is_late(&self) -> bool {
        self.late > 0
    }

    /// Whether the list may go on once more, of `most` times in all; counted when it may.
    pub fn again(&mut self, most: u8) -> bool {
        let may = self.passes + 1 < most;
        self.passes += u8::from(may);
        may
    }
}

/// Of the keys `asked` for an outfit (each with the game's word), those it would not take. It says no
/// to one that is in the outfit already too, copied off the ped with its body: `on`, what it wears.
pub fn refused(asked: &[(u64, bool)], on: &[u64]) -> Vec<u64> {
    asked.iter().filter(|(k, took)| !took && !on.contains(k)).map(|(k, _)| *k).collect()
}

/// Whether `miss` of `of` pieces gone are a whole look put on over them, not a piece or two the
/// player changed.
pub fn undone(miss: usize, of: usize) -> bool {
    miss * 3 >= of && miss > 0
}

/// A few of `keys` for the log.
pub fn some(keys: &[u64]) -> String {
    let mut text = keys.iter().take(8).map(|k| format!("{k:016X}")).collect::<Vec<_>>().join(" ");
    if keys.len() > 8 {
        text.push_str(&format!(" and {} more", keys.len() - 8));
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 23.12, a shift's end: the clothes went back on, and a second later Kerosene put the base look
    /// on whole over them (26 of 41 pieces gone, as at the entry of 01:26:39).
    #[test]
    fn our_own_clothes_are_looked_at_again_later() {
        let mut r = Rounds::new(7);
        assert!(r.again(3) && r.again(3) && !r.again(3), "the passes are used up");
        assert!(!r.is_late());
        assert!(r.later(), "on: looked at again");
        assert!(r.is_late());
        assert!(r.again(3), "taken off meanwhile: put on again");
        assert!(r.later());
        assert!(!r.later(), "not for ever");
        let mut r = Rounds::new(7);
        assert!(r.later() && !r.later(), "still on later: done");
        assert!(undone(26, 41));
        assert!(!undone(3, 41), "the player's own change stays");
        assert!(!undone(0, 0));
    }

    fn array(items: &[(u64, u32)], stride: u32, flags: u32) -> (Vec<u8>, Vec<u8>) {
        let mut h = vec![0u8; ARRAY_HEADER];
        h[8..12].copy_from_slice(&(items.len() as u32).to_le_bytes());
        h[0x10..0x14].copy_from_slice(&stride.to_le_bytes());
        h[0x14..0x18].copy_from_slice(&flags.to_le_bytes());
        let mut d = Vec::new();
        for (key, slot) in items {
            d.extend_from_slice(&key.to_le_bytes());
            d.extend_from_slice(&slot.to_le_bytes());
            d.extend_from_slice(&[0; 4]);
        }
        (h, d)
    }

    #[test]
    fn a_worn_list_reads_its_keys_and_slots() {
        let (h, d) = array(&[(0x0000_0001_AAAA_BBBB, 7), (0x44E2_1C90_1234_5678, 0x864B_03AE)], 16, 0);
        assert_eq!(count(&h), 2);
        let got = parse(&h, &d).unwrap();
        assert_eq!(got[0], Worn { key: 0x0000_0001_AAAA_BBBB, slot: 7 });
        assert_eq!(got[0].item(), 0xAAAA_BBBB);
        assert_eq!(got[1].slot, 0x864B_03AE);
    }

    #[test]
    fn a_list_shaped_otherwise_is_not_read() {
        let (h, d) = array(&[(1, 1)], 24, 0);
        assert!(parse(&h, &d).is_err());
        let (h, d) = array(&[(1, 1)], 16, 1);
        assert!(parse(&h, &d).is_err());
        let mut h = array(&[], 16, 0).0;
        h[8..12].copy_from_slice(&500u32.to_le_bytes());
        assert!(parse(&h, &[]).is_err());
    }

    #[test]
    fn keys_cross_the_relay_as_hex_and_the_fingerprint_tells_lists_apart() {
        let keys = vec![0x4892_BE1F_9E76_DE37, 0x0000_0002_0000_0001];
        let wire = to_wire(&keys);
        assert_eq!(wire[0], "4892BE1F9E76DE37");
        assert_eq!(from_wire(&wire), keys);
        assert_eq!(from_wire(&["nope".into(), "0".into(), "FF".into()]), vec![0xFF]);
        assert_eq!(fold(&keys), fold(&keys.clone()));
        assert_ne!(fold(&keys), fold(&[keys[1], keys[0]]));
        assert_ne!(fold(&[]), 0);
        assert_eq!(missing(&keys, &[keys[0]]), 1);
    }

    #[test]
    fn a_list_with_pieces_missing_is_put_on_a_few_times_not_for_ever() {
        // As the dresser goes: before each dressing the rounds are looked at, after it the ped is read.
        let mut rounds = Rounds::default();
        let mut dress = |fold: u64| {
            let mut times = 0;
            loop {
                if !rounds.of(fold) {
                    rounds = Rounds::new(fold);
                }
                times += 1;
                assert!(times < 50, "without end");
                if !rounds.again(3) {
                    return times;
                }
            }
        };
        assert_eq!(dress(7), 3);
        assert_eq!(dress(8), 3, "another list: its own passes");
    }

    #[test]
    fn the_tries_are_of_one_list() {
        let mut rounds = Rounds::new(7);
        rounds.failed();
        rounds.failed();
        assert_eq!((rounds.of(7), rounds.of(8), rounds.tries), (true, false, 2));
        for _ in 0..300 {
            rounds.failed();
        }
        assert_eq!(rounds.tries, u8::MAX);
    }

    #[test]
    fn a_piece_the_game_would_not_take_is_told_from_one_already_on() {
        let asked = [(1, true), (2, false), (3, false)];
        assert_eq!(refused(&asked, &[2, 9]), vec![3]);
        assert_eq!(refused(&asked[..1], &[]), Vec::<u64>::new());
        assert_eq!(some(&[0xAB]), "00000000000000AB");
        assert!(some(&[1; 29]).ends_with(" and 21 more"));
    }
}
