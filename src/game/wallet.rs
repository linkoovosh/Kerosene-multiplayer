//! LinkoArts: the player's money in the game, read and set through the game's own inventory code
//! (`crate::money` decides what it should be: the server's $).
//!
//! Kerosene's `src/wallet.cpp` and `research/cash/NOTES.md`, checked in game 2026-12-05 (larp):
//! GTA VI keeps money as inventory items of type `currency_cash` (0x7C407083) in three buckets —
//! the wallet (pocket cash, at most $20 000: above it the shops stop selling), the bank (BuckMe,
//! which big purchases are charged to; Kerosene set it to 999 999 999 and the game took it) and the
//! stash. The item's int64 quantity at +0x18 is the balance. The item is reached by walking the
//! player's inventory with the game's own functions (KillianG/gta6-mod-sdk and letilav0/VISE, MIT,
//! for this build), never by scanning memory.
//!
//! What keeps it from hurting anything (Kerosene's rules): nothing is called unless the image is
//! build 1.0.2.1 by its stamp and size AND the first 12 bytes of every game function used are the
//! ones recorded; every item is checked (its definition's type is the cash item, the quantity is
//! plausible) before its quantity is written, and the write lands only on a writable page. This
//! mod has no SEH: the byte checks are what stands in for it. Nothing here is saved by the game
//! until the game saves on its own.

use super::*;

const IMAGE_SIZE: u32 = 0x0B06_D000;
const BUILD: u32 = 1_794_606_036;
/// `joaat("currency_cash")`: the item's type.
const MONEY_ITEM: u32 = 0x7C40_7083;
/// The wallet and the bank (BuckMe) buckets (VISE's PATHSET_PLAYER_CURRENCY[_BANK]).
const WALLET_BUCKET: u32 = 0x96F2_DE61;
const BANK_BUCKET: u32 = 0x545A_A73A;
/// LinkoArts: the stash's bucket (Kerosene's research/cash/NOTES.md).
const STASH_BUCKET: u32 = 0xA176_8710;
/// LinkoArts, 22.12 (read in the game's code): the game's bank getter (0x00B7C940) adds this bucket
/// to the bank's, while its map's inventory page (0x02ECAE5B) and its total (0x00B7CAA0) add the
/// other one instead. In this build neither has a definition, so both are empty: they are NOT where
/// the map's $997 000 004 (with a bank of $4) came from: that was 665 more stacks in the bank's own
/// bucket. The getter counts only the first in each list, the map every one.
const BANK_GETTER_BUCKET: u32 = 0x3CC9_BCDC;
const BANK_MAP_BUCKET: u32 = 0x0606_76CB;
const EVERY_BUCKET: [u32; 5] = [WALLET_BUCKET, BANK_BUCKET, BANK_GETTER_BUCKET, BANK_MAP_BUCKET, STASH_BUCKET];
const QTY_OFF: u64 = 0x18;
const DEF_OFF: u64 = 0x38;
const DEF_HASH_OFF: u64 = 0x08;
const INFO_RVA: u64 = 0x0AB5_6E38;
const PED_HANDLE_OFF: u64 = 0x9C;
const ENTITY_FROM_HANDLE_RVA: u64 = 0x050A_B0D0;
const BANK_RVA: u64 = 0x00B7_C910;
const STASH_RVA: u64 = 0x00B7_C990;
const CASH_RVA: u64 = 0x00B7_C9E0;
const TOTAL_RVA: u64 = 0x00B7_CA30;
const READY_RVA: u64 = 0x0012_9270;
const CURRENCY_DEF_RVA: u64 = 0x0333_8D40;
const FOR_EACH_RVA: u64 = 0x02EB_7360;
const ITEM_LOOKUP_RVA: u64 = 0x02EB_6CA0;
const COPY16_RVA: u64 = 0x008D_04C0;
const NOOP_RVA: u64 = 0x0000_4380;
/// The HUD's "wallet updated" message (int64 total, cash, stash, bank): what the game's own
/// wallet-changed handler (0x00B7C840) posts after reading the four getters (Kerosene's
/// `kHudRva`, posted for the wallet only: after a bank change the screens showed about double).
const HUD_RVA: u64 = 0x00B7_CA60;

/// The interface's manager, and the byte that says the interface runs (read in 0x01158AE0, which every
/// message goes through): a message sent while `+0x1C` or `+0x68` is 0 is dropped, and nothing is
/// said about it. LinkoArts, 22.12.
const UI_RVA: u64 = 0x0A92_2F98;
const UI_RUNS_RVA: u64 = 0x0856_87C0;
/// What the game calls beside the HUD's message when it changes money itself (0x03325950, 0x00B7CCA0,
/// 0x03326040): the owner's bank and its limit told to the interface. LinkoArts, 22.12.
const BANK_TOLD_RVA: u64 = 0x05A8_20C0;
/// "This item changed" (the inventory's owner, the item): the game's own notice.
const ITEM_CHANGED_RVA: u64 = 0x0053_11D0;
/// The manager of the inventories' owners: how many at +0x14, the owners from +0x20, 0x530 each.
const OWNERS_RVA: u64 = 0x0A92_2BD8;
const OWNER_SIZE: u64 = 0x530;

/// The pocket's limit: above it the game's shops stop selling (Kerosene, in game).
pub(super) const WALLET_CAP: i64 = 20_000;
/// BuckMe's (VISE's figure; Kerosene set it, the game took it).
pub(super) const BANK_CAP: i64 = 999_999_999;

/// The first 12 bytes of every function used, as Kerosene recorded them for this build.
const SIGS: [(u64, [u8; 12]); 12] = [
    (HUD_RVA, [0x48, 0x83, 0xEC, 0x48, 0x48, 0x8D, 0x44, 0x24, 0x40, 0x4C, 0x8D, 0x5C]),
    (BANK_RVA, [0x48, 0x83, 0xEC, 0x28, 0x48, 0x8B, 0x05, 0x1D, 0xA5, 0xFD, 0x09, 0x48]),
    (STASH_RVA, [0x48, 0x83, 0xEC, 0x28, 0x48, 0x8B, 0x05, 0x9D, 0xA4, 0xFD, 0x09, 0x48]),
    (CASH_RVA, [0x48, 0x83, 0xEC, 0x28, 0x48, 0x8B, 0x05, 0x4D, 0xA4, 0xFD, 0x09, 0x48]),
    (TOTAL_RVA, [0x48, 0x83, 0xEC, 0x28, 0x48, 0x8B, 0x05, 0xFD, 0xA3, 0xFD, 0x09, 0x48]),
    (READY_RVA, [0x48, 0x89, 0xD0, 0x48, 0x85, 0xD2, 0x74, 0x0A, 0x89, 0xCA, 0x48, 0x89]),
    (CURRENCY_DEF_RVA, [0x56, 0x48, 0x8B, 0x05, 0x58, 0xE8, 0x87, 0x07, 0x48, 0x85, 0xC0, 0x74]),
    (FOR_EACH_RVA, [0x41, 0x56, 0x56, 0x57, 0x53, 0x48, 0x81, 0xEC, 0xF8, 0x00, 0x00, 0x00]),
    (ITEM_LOOKUP_RVA, [0x56, 0x57, 0x66, 0x85, 0xD2, 0x74, 0x6D, 0x0F, 0xB7, 0xD2, 0xC1, 0xE2]),
    (COPY16_RVA, [0x48, 0x85, 0xC9, 0x74, 0x08, 0xC5, 0xF8, 0x10, 0x02, 0xC5, 0xF8, 0x11]),
    (NOOP_RVA, [0xC3, 0xCC, 0xCC, 0xCC, 0xCC, 0xCC, 0xCC, 0xCC, 0xCC, 0xCC, 0xCC, 0xCC]),
    (ENTITY_FROM_HANDLE_RVA, [0x48, 0x83, 0xEC, 0x28, 0xE8, 0x17, 0x00, 0x00, 0x00, 0x48, 0x85, 0xC0]),
];

type BalanceFn = unsafe extern "system" fn() -> i64;
type HudFn = unsafe extern "system" fn(i64, i64, i64, i64);
type ReadyFn = unsafe extern "system" fn(u32, u64) -> u32;
type CurrencyDefFn = unsafe extern "system" fn(u32) -> *mut c_void;
type ForEachFn = unsafe extern "system" fn(u64, *mut c_void, *mut c_void);
type ItemLookupFn = unsafe extern "system" fn(u64, u16, u32, u32) -> u64;
type EntityFn = unsafe extern "system" fn(u32) -> u64;

/// The game's in-place callback object: a 0x50-byte payload, then invoke / copy / destroy.
#[repr(C, align(16))]
struct Callback {
    payload: [usize; 10],
    invoke: usize,
    copy: usize,
    destroy: usize,
}

/// What the walk collects: the cash items of one bucket.
#[repr(C)]
struct Scan {
    lookup: ItemLookupFn,
    count: u32,
    items: [u64; 8],
    /// The money items behind the first in each list, which the game's getters do not count.
    extra: Vec<u64>,
}

unsafe extern "system" fn collect(payload: *mut c_void, element: u64, variant: u32) -> u32 {
    unsafe {
        let scan = *(payload as *const *mut Scan);
        if scan.is_null() || !readable(element + 0x08, 10) {
            return 1;
        }
        let list = ((element + 0x08) as *const u64).read_unaligned();
        let count = ((element + 0x10) as *const u16).read_unaligned();
        let item = ((*scan).lookup)(list, count, MONEY_ITEM, variant);
        if item != 0 && (*scan).count < 8 {
            (*scan).items[(*scan).count as usize] = item;
            (*scan).count += 1;
        }
        if item != 0 && readable(list, usize::from(count) * 8) {
            for k in 0..u64::from(count) {
                let other = rd64(list + k * 8);
                if other == 0 || other == item || !readable(other, 0x48) || (*scan).extra.len() >= 20_000 {
                    continue;
                }
                let def = rd64(other + DEF_OFF);
                if def != 0 && readable(def + DEF_HASH_OFF, 4) && rd32(def + DEF_HASH_OFF) == MONEY_ITEM {
                    (*scan).extra.push(other);
                }
            }
        }
    }
    1
}

/// Whether every page of `p..p+n` can be written.
unsafe fn writable(p: u64, n: usize) -> bool {
    const MEM_COMMIT: u32 = 0x1000;
    const PAGE_GUARD: u32 = 0x100;
    const PAGE_NOACCESS: u32 = 0x01;
    /// PAGE_READWRITE | PAGE_WRITECOPY | PAGE_EXECUTE_READWRITE | PAGE_EXECUTE_WRITECOPY.
    const WRITABLE: u32 = 0xCC;
    if p < 0x1_0000 {
        return false;
    }
    // LinkoArts: the working set first (`VirtualQuery` walks the game's region of gigabytes: 13-45 ms).
    if let Some(protect) = unsafe { working_set_protect(p, n) } {
        return protect.iter().all(|pr| pr & (PAGE_GUARD | PAGE_NOACCESS) == 0 && pr & WRITABLE != 0);
    }
    let mut info = std::mem::MaybeUninit::<MemoryBasicInformation>::zeroed();
    let got = unsafe { VirtualQuery(p as *const c_void, info.as_mut_ptr(), std::mem::size_of::<MemoryBasicInformation>()) };
    let info = unsafe { info.assume_init() };
    let end_ok = (info.base as u64).saturating_add(info.region_size as u64) >= p + n as u64;
    got != 0 && end_ok && info.state == MEM_COMMIT && info.protect & (PAGE_GUARD | PAGE_NOACCESS) == 0 && info.protect & WRITABLE != 0
}

/// The game's balances: (cash, bank, stash, total).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) struct Balances {
    pub cash: i64,
    pub bank: i64,
    pub stash: i64,
    pub total: i64,
}

#[derive(Default)]
pub(super) struct Wallet {
    /// The image's base once it was found to be the expected build with the expected code.
    base: Option<u64>,
    /// Checked (and why not, when not).
    checked: bool,
    why: String,
}

impl Wallet {
    /// Whether this game is the build the addresses are for, with the expected code.
    pub(super) unsafe fn usable(&mut self) -> bool {
        if self.checked {
            return self.base.is_some();
        }
        self.checked = true;
        let base = unsafe { create::game_base() };
        if base == 0 || !unsafe { readable(base, 0x400) } {
            self.why = "the game image cannot be read".into();
            return false;
        }
        let pe = unsafe { rd32(base + 0x3C) } as u64;
        let (stamp, size) = (unsafe { rd32(base + pe + 8) }, unsafe { rd32(base + pe + 0x18 + 0x38) });
        if stamp != BUILD || size != IMAGE_SIZE {
            self.why = format!("game build {stamp:08X}, not 1.0.2.1");
            return false;
        }
        for (rva, want) in SIGS {
            if !unsafe { readable(base + rva, 12) } {
                self.why = format!("the code at {rva:08X} cannot be read");
                return false;
            }
            let have = unsafe { std::slice::from_raw_parts((base + rva) as *const u8, 12) };
            if have != want {
                self.why = format!("the code at {rva:08X} is not the expected one");
                return false;
            }
        }
        self.base = Some(base);
        true
    }

    pub(super) fn why(&self) -> &str {
        &self.why
    }

    /// The game's own four balances.
    pub(super) unsafe fn balances(&mut self) -> Option<Balances> {
        if !unsafe { self.usable() } {
            return None;
        }
        let base = self.base?;
        let get = |rva: u64| unsafe { std::mem::transmute::<u64, BalanceFn>(base + rva)() };
        Some(Balances { cash: get(CASH_RVA), bank: get(BANK_RVA), stash: get(STASH_RVA), total: get(TOTAL_RVA) })
    }

    /// The HUD told the wallet changed, as the game's own handler tells it (the four getters read
    /// again). Whether it was posted.
    pub(super) unsafe fn post_hud(&mut self) -> bool {
        let Some(b) = (unsafe { self.balances() }) else { return false };
        let Some(base) = self.base else { return false };
        let hud = unsafe { std::mem::transmute::<u64, HudFn>(base + HUD_RVA) };
        unsafe { hud(b.total, b.cash, b.stash, b.bank) };
        true
    }

    /// Whether the interface takes a message now (else it is dropped unsaid): the running byte, the
    /// two counts it asks for, and what is queued.
    pub(super) unsafe fn ui(&mut self) -> Option<(bool, u32, u32, u32)> {
        if !unsafe { self.usable() } {
            return None;
        }
        let base = self.base?;
        let ui = unsafe { rd64(base + UI_RVA) };
        if ui == 0 || !unsafe { readable(ui, 0x70) && readable(ui + 0x2008, 4) } {
            return None;
        }
        let runs = unsafe { ((base + UI_RUNS_RVA) as *const u8).read_volatile() } != 0;
        Some((runs, unsafe { rd32(ui + 0x1C) }, unsafe { rd32(ui + 0x68) }, unsafe { rd32(ui + 0x2008) }))
    }

    /// The bank and its limit told to the interface, as the game does before its HUD's message.
    pub(super) unsafe fn tell_bank(&mut self) -> bool {
        if !unsafe { self.usable() } {
            return false;
        }
        let Some(base) = self.base else { return false };
        let Some(ped) = (unsafe { self.ped(base) }) else { return false };
        let told: unsafe extern "system" fn(u64) = unsafe { std::mem::transmute::<u64, _>(base + BANK_TOLD_RVA) };
        unsafe { told(ped) };
        true
    }

    /// The sums told to the interface if it takes them now: `false`, to be told again later.
    pub(super) unsafe fn tell(&mut self) -> bool {
        match unsafe { self.ui() } {
            Some((true, a, b, _)) if a != 0 && b != 0 => unsafe { self.tell_bank() && self.post_hud() },
            _ => false,
        }
    }

    /// The local player's ped object, through the game's player info.
    unsafe fn ped(&self, base: u64) -> Option<u64> {
        let info = unsafe { rd64(base + INFO_RVA) };
        if info == 0 {
            return None;
        }
        let handle = unsafe { rd32(info + PED_HANDLE_OFF) };
        if handle == 0 {
            return None;
        }
        let entity: EntityFn = unsafe { std::mem::transmute::<u64, EntityFn>(base + ENTITY_FROM_HANDLE_RVA) };
        let ped = unsafe { entity(handle) };
        (ped != 0 && unsafe { readable(ped, 0x18) }).then_some(ped)
    }

    /// Whose wallet the getters read now (the ped's handle and its lead), and whether it holds a cash
    /// item (`crate::money::wallet_is`).
    pub(super) unsafe fn holder(&mut self) -> Option<(u64, bool)> {
        let base = self.base?;
        let ped = unsafe { self.ped(base) }?;
        let handle = unsafe { rd32(rd64(base + INFO_RVA) + PED_HANDLE_OFF) };
        let lead = unsafe { rd32(ped + 0x0C) };
        let there = unsafe { self.stacks(WALLET_BUCKET) }.is_ok_and(|s| !s.is_empty());
        Some((u64::from(handle) << 32 | u64::from(lead), there))
    }

    /// The cash items of a bucket, each checked, with their quantities.
    unsafe fn stacks(&mut self, bucket: u32) -> Result<Vec<(u64, i64)>, &'static str> {
        if !unsafe { self.usable() } {
            return Err("unsupported");
        }
        let base = self.base.ok_or("unsupported")?;
        let ped = unsafe { self.ped(base) }.ok_or("no_player")?;
        Ok(unsafe { self.stacks_of(base, ped, bucket) }?.0)
    }

    /// An owner's money items of a bucket: the ones the game's getters count (the first of each
    /// list), and the rest, which only its map adds.
    #[allow(clippy::type_complexity)]
    unsafe fn stacks_of(&self, base: u64, ped: u64, bucket: u32) -> Result<(Vec<(u64, i64)>, Vec<(u64, i64)>), &'static str> {
        let ready: ReadyFn = unsafe { std::mem::transmute::<u64, ReadyFn>(base + READY_RVA) };
        let id = unsafe { rd32(ped + 0x0C) };
        let storage = unsafe { rd64(ped + 0x10) };
        if unsafe { ready(id, storage) } == 0 {
            return Err("not_ready");
        }
        let def_of: CurrencyDefFn = unsafe { std::mem::transmute::<u64, CurrencyDefFn>(base + CURRENCY_DEF_RVA) };
        let def = unsafe { def_of(bucket) };
        // A bucket this game has no definition for holds nothing (the game's own reader says 0 too).
        if def.is_null() {
            return Ok((Vec::new(), Vec::new()));
        }
        let mut scan = Scan {
            lookup: unsafe { std::mem::transmute::<u64, ItemLookupFn>(base + ITEM_LOOKUP_RVA) },
            count: 0,
            items: [0; 8],
            extra: Vec::new(),
        };
        let mut cb = Callback { payload: [0; 10], invoke: collect as *const () as usize, copy: (base + COPY16_RVA) as usize, destroy: (base + NOOP_RVA) as usize };
        cb.payload[0] = &mut scan as *mut Scan as usize;
        let for_each: ForEachFn = unsafe { std::mem::transmute::<u64, ForEachFn>(base + FOR_EACH_RVA) };
        unsafe { for_each(ped, def, &mut cb as *mut Callback as *mut c_void) };
        let read = |items: &[u64]| -> Result<Vec<(u64, i64)>, &'static str> {
            let mut out = Vec::new();
            for &item in items {
                if !unsafe { readable(item + QTY_OFF, 8) && readable(item + DEF_OFF, 8) } {
                    return Err("bad_item");
                }
                let def = unsafe { rd64(item + DEF_OFF) };
                if def == 0 || unsafe { rd32(def + DEF_HASH_OFF) } != MONEY_ITEM {
                    return Err("bad_item");
                }
                let qty = unsafe { ((item + QTY_OFF) as *const i64).read_unaligned() };
                if !(0..=1_000_000_000_000).contains(&qty) {
                    return Err("bad_item");
                }
                out.push((item, qty));
            }
            Ok(out)
        };
        let first = read(&scan.items[..scan.count as usize])?;
        // The callback can meet an item under two lists: each counts once.
        let mut extra: Vec<u64> = scan.extra.into_iter().filter(|e| !scan.items[..scan.count as usize].contains(e)).collect();
        extra.sort_unstable();
        extra.dedup();
        Ok((first, read(&extra)?))
    }

    /// The leads whose inventories are kept with the player's: (owner, its id), the player's first.
    /// The map copies the sums when one becomes the player, so each is given the server's.
    unsafe fn leads(&mut self) -> Result<Vec<(u64, u32)>, &'static str> {
        if !unsafe { self.usable() } {
            return Err("unsupported");
        }
        let base = self.base.ok_or("unsupported")?;
        let me = unsafe { self.ped(base) }.ok_or("no_player")?;
        let (id, storage) = unsafe { (rd32(me + 0x0C), rd64(me + 0x10)) };
        let mut out = vec![(me, id)];
        let mgr = unsafe { rd64(base + OWNERS_RVA) };
        if mgr != 0 && unsafe { readable(mgr, 0x40) } {
            for k in 0..u64::from(unsafe { rd32(mgr + 0x14) }.min(64)) {
                let o = mgr + 0x20 + k * OWNER_SIZE;
                if !unsafe { readable(o, 0x20) } {
                    break;
                }
                let (other, of) = unsafe { (rd32(o + 0x0C), rd64(o + 0x10)) };
                if of == storage && out.iter().all(|l| l.1 != other) && unsafe { self.stacks_of(base, o, WALLET_BUCKET) }.is_ok_and(|s| !s.0.is_empty()) {
                    out.push((o, other));
                }
            }
        }
        Ok(out)
    }

    /// The game told that the money of a bucket changed, as it tells itself after its own changes:
    /// every lead's inventory hears it (the map's copy of the sums is made again from it).
    unsafe fn changed(&mut self, bucket: u32) {
        let (Ok(leads), Some(base)) = (unsafe { self.leads() }, self.base) else { return };
        let told: unsafe extern "system" fn(u64, u64) = unsafe { std::mem::transmute::<u64, _>(base + ITEM_CHANGED_RVA) };
        for (owner, _) in leads {
            if let Ok((first, _)) = unsafe { self.stacks_of(base, owner, bucket) } {
                for (item, _) in first {
                    unsafe { told(owner, item) };
                }
            }
        }
    }

    unsafe fn write(&self, item: u64, qty: i64) -> Result<(), &'static str> {
        if !unsafe { writable(item + QTY_OFF, 8) } {
            return Err("not_writable");
        }
        unsafe { ((item + QTY_OFF) as *mut i64).write_volatile(qty) };
        Ok(())
    }

    /// The pocket cash made `target` (1..=20 000) by changing its first stack: the game removes an
    /// emptied cash item and it cannot be given back this way, so never 0.
    pub(super) unsafe fn set_cash(&mut self, target: i64) -> Result<i64, &'static str> {
        let target = target.clamp(1, WALLET_CAP);
        let stacks = unsafe { self.stacks(WALLET_BUCKET) }?;
        let Some(&(first, qty)) = stacks.first() else { return Err("no_cash_item") };
        let now = unsafe { self.balances() }.ok_or("unsupported")?.cash;
        let new = qty + (target - now);
        if new < 1 {
            return Err("too_low");
        }
        if new != qty {
            unsafe { self.write(first, new) }?;
        }
        Ok(unsafe { self.balances() }.map_or(target, |b| b.cash))
    }

    /// BuckMe made `target` as the game's bank getter counts it (every bank stack, plus a little no
    /// stack holds): the first stack up, or every stack down (each keeps 1) when the target is
    /// lower. What cannot go (the part in no stack, 1 a stack) stays; the bank reached is returned.
    pub(super) unsafe fn set_bank(&mut self, target: i64) -> Result<i64, &'static str> {
        unsafe { self.set_bucket(BANK_BUCKET, target, "no_bank_item", |b| b.bank) }
    }

    /// LinkoArts: the stash made `target` (at most 1 a stack stays), as the bank is.
    pub(super) unsafe fn set_stash(&mut self, target: i64) -> Result<i64, &'static str> {
        unsafe { self.set_bucket(STASH_BUCKET, target, "no_stash_item", |b| b.stash) }
    }

    unsafe fn set_bucket(&mut self, bucket: u32, target: i64, none: &'static str, of: fn(&Balances) -> i64) -> Result<i64, &'static str> {
        let target = target.clamp(0, BANK_CAP);
        let stacks = unsafe { self.stacks(bucket) }?;
        if stacks.is_empty() {
            return Err(none);
        }
        let now = of(&unsafe { self.balances() }.ok_or("unsupported")?);
        let mut qty: Vec<i64> = stacks.iter().map(|s| s.1).collect();
        let delta = target - now;
        if delta >= 0 {
            qty[0] += delta;
        } else {
            let mut cut = -delta;
            for q in qty.iter_mut().rev() {
                let take = (*q - 1).min(cut).max(0);
                *q -= take;
                cut -= take;
            }
        }
        for (k, &(item, old)) in stacks.iter().enumerate() {
            if qty[k] != old {
                unsafe { self.write(item, qty[k]) }?;
            }
        }
        Ok(unsafe { self.balances() }.map_or(target, |b| of(&b)))
    }

    /// LinkoArts: an RP character's cash in the pocket, whole (`crate::money::rp_pocket` minds the
    /// shops' limit); the rest as [`Self::set_cash`].
    pub(super) unsafe fn set_pocket(&mut self, target: i64) -> Result<i64, &'static str> {
        let base = self.base.ok_or("unsupported")?;
        for (n, (owner, _)) in unsafe { self.leads() }?.into_iter().enumerate() {
            let (first, extra) = unsafe { self.stacks_of(base, owner, WALLET_BUCKET) }?;
            if first.is_empty() {
                if n == 0 {
                    return Err("no_cash_item");
                }
                continue;
            }
            let new = crate::money::one_sum(first.len(), target);
            unsafe { self.write_all(&first, &new) }?;
            unsafe { self.write_all(&extra, &vec![0; extra.len()]) }?;
        }
        unsafe { self.changed(WALLET_BUCKET) };
        Ok(unsafe { self.balances() }.map_or(target, |b| b.cash))
    }

    unsafe fn write_all(&self, have: &[(u64, i64)], new: &[i64]) -> Result<(), &'static str> {
        for (&(item, old), &new) in have.iter().zip(new) {
            if new != old {
                unsafe { self.write(item, new) }?;
            }
        }
        Ok(())
    }

    /// LinkoArts: an RP character's account as the game's bank, the same in its getter and on its
    /// map ([`crate::money::rp_plan`]). (The getter's bank, the map's.)
    pub(super) unsafe fn set_account(&mut self, target: i64) -> Result<(i64, i64), &'static str> {
        let base = self.base.ok_or("unsupported")?;
        let ped = unsafe { self.ped(base) }.ok_or("no_player")?;
        // One bank for both leads.
        let (main, extra) = unsafe { self.stacks_of(base, ped, BANK_BUCKET) }?;
        let getter = unsafe { self.stacks(BANK_GETTER_BUCKET) }?;
        let map = unsafe { self.stacks(BANK_MAP_BUCKET) }?;
        if main.is_empty() {
            return Err("no_bank_item");
        }
        let want = crate::money::rp_plan(main.len(), getter.len(), map.len(), target.clamp(0, BANK_CAP));
        unsafe { self.write_all(&main, &want.main) }?;
        unsafe { self.write_all(&getter, &want.getter) }?;
        unsafe { self.write_all(&map, &want.map) }?;
        // What only the map adds holds nothing here.
        unsafe { self.write_all(&extra, &vec![0; extra.len()]) }?;
        unsafe { self.changed(BANK_BUCKET) };
        unsafe { self.bank_seen() }.ok_or("unsupported")
    }

    /// The bank as the game's getter says it, and as its map does (every stack).
    pub(super) unsafe fn bank_seen(&mut self) -> Option<(i64, i64)> {
        let b = unsafe { self.balances() }?;
        let base = self.base?;
        let ped = unsafe { self.ped(base) }?;
        let extra: i64 = unsafe { self.stacks_of(base, ped, BANK_BUCKET) }.ok()?.1.iter().map(|s| s.1).sum();
        // The total is cash + stash + the bank's own + the map's bucket.
        Some((b.bank, b.total - b.cash - b.stash + extra))
    }

    /// Every stack of the five buckets as they are now, the wallets of both leads each on its own.
    pub(super) unsafe fn all(&mut self) -> Result<crate::money::Before, &'static str> {
        use crate::money::key;
        let base = self.base.ok_or("unsupported")?;
        let leads = unsafe { self.leads() }?;
        let sums = |v: Vec<(u64, i64)>| v.into_iter().map(|s| s.1).collect::<Vec<_>>();
        let mut out = Vec::new();
        for (n, &(owner, id)) in leads.iter().enumerate() {
            for bucket in EVERY_BUCKET {
                // Only the wallet is a lead's own.
                if n > 0 && bucket != WALLET_BUCKET {
                    continue;
                }
                let of = if bucket == WALLET_BUCKET { id } else { 0 };
                let (first, extra) = unsafe { self.stacks_of(base, owner, bucket) }?;
                out.push((key(of, bucket, false), sums(first)));
                if !extra.is_empty() {
                    out.push((key(of, bucket, true), sums(extra)));
                }
            }
        }
        Ok(crate::money::Before(out))
    }

    /// The stacks put back as they were ([`crate::money::as_before`]).
    pub(super) unsafe fn put_back(&mut self, before: &crate::money::Before) -> Result<Balances, &'static str> {
        use crate::money::{as_before, key};
        let base = self.base.ok_or("unsupported")?;
        for (n, (owner, id)) in unsafe { self.leads() }?.into_iter().enumerate() {
            for bucket in EVERY_BUCKET {
                if n > 0 && bucket != WALLET_BUCKET {
                    continue;
                }
                let of = if bucket == WALLET_BUCKET { id } else { 0 };
                let Some(old) = before.get(&key(of, bucket, false)) else { continue };
                let old_extra = before.get(&key(of, bucket, true)).unwrap_or(&[]);
                let (first, extra) = unsafe { self.stacks_of(base, owner, bucket) }?;
                let (a, b) = as_before(old, old_extra, first.len(), extra.len());
                unsafe { self.write_all(&first, &a) }?;
                unsafe { self.write_all(&extra, &b) }?;
            }
        }
        unsafe { self.changed(WALLET_BUCKET) };
        unsafe { self.changed(BANK_BUCKET) };
        unsafe { self.balances() }.ok_or("unsupported")
    }

    /// Research (`setstack`): one stack of a bucket written as asked, 0 too.
    pub(super) unsafe fn set_stack(&mut self, bucket: u32, k: usize, qty: i64) -> Result<(), &'static str> {
        let stacks = unsafe { self.stacks(bucket) }?;
        let &(item, _) = stacks.get(k).ok_or("no_stack")?;
        unsafe { self.write(item, qty.clamp(0, BANK_CAP)) }
    }
}
