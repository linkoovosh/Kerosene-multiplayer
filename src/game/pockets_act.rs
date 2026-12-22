//! LinkoArts: the fiber's side of an RP player's empty pockets (`crate::pockets`): once at the first
//! entry of a start both heroes' pockets are listed and used up, one stack a pass, then looked at
//! again. Said in the log: how many there were, how many are left. Not watched in game yet.

use super::*;
use crate::pockets::{self, Record, Thing};

const INVENTORY_ID_FROM_PED: u64 = 0x5C09_919C_EC2D_CB5D;
/// (inventory, parent guid*, item, slot, guid out*).
const GUID_FROM_ITEM: u64 = 0xE7A3_7576_7792_02C1;
/// (inventory, guid*, record out*, FALSE).
const GET_ITEM: u64 = 0x3B54_6F76_68FF_1710;
/// (inventory, guid*, index, record out*).
const GET_CHILD: u64 = 0xD4C7_C4BB_3265_B7A0;
/// (inventory, request*).
const SPEND: u64 = 0x5763_0A15_EAAA_0AC4;

const NONE: u32 = u32::MAX;
/// How long the heroes' inventory is waited for, how long the game has to answer, how often tried.
const WAIT_FOR_IT: Duration = Duration::from_secs(60);
const ANSWER: Duration = Duration::from_secs(1);
const ROUNDS: u8 = 3;
/// The most of a node's records read.
const MOST: u32 = 4096;

#[derive(Default)]
pub(super) struct PocketsAct {
    since: Option<Instant>,
    next: Option<Instant>,
    round: u8,
    queue: Vec<Thing>,
}

#[repr(align(16))]
struct Guid([u32; 4]);

unsafe fn record(hook: &Hook, inv: u32, guid: [u32; 4]) -> Option<Record> {
    let (g, mut r) = (Guid(guid), Record::new());
    let ok = unsafe { cell(hook, GET_ITEM, &[u64::from(inv), g.0.as_ptr() as u64, r.0.as_mut_ptr() as u64, 0]) } & 0xFF != 0;
    ok.then_some(r)
}

unsafe fn child(hook: &Hook, inv: u32, guid: [u32; 4], i: u32) -> Option<Record> {
    let (g, mut r) = (Guid(guid), Record::new());
    let ok = unsafe { cell(hook, GET_CHILD, &[u64::from(inv), g.0.as_ptr() as u64, u64::from(i), r.0.as_mut_ptr() as u64]) } & 0xFF != 0;
    ok.then_some(r)
}

/// What is in both heroes' pockets; `None` while the inventory cannot be read.
unsafe fn things(hook: &Hook, ped: Entity) -> Option<(u32, Vec<Thing>)> {
    let [a, b] = ped.cells();
    let inv = unsafe { cell(hook, INVENTORY_ID_FROM_PED, &[a, b]) } as u32;
    if inv == NONE || inv == 0 {
        return None;
    }
    #[repr(align(16))]
    struct Out([u32; 8]);
    let (zero, mut out) = (Out([0; 8]), Out([0; 8]));
    let args = [u64::from(inv), zero.0.as_ptr() as u64, u64::from(pockets::WARDROBE), u64::from(pockets::WARDROBE_SLOT), out.0.as_mut_ptr() as u64];
    if unsafe { cell(hook, GUID_FROM_ITEM, &args) } & 0xFF == 0 {
        return None;
    }
    let mut root = unsafe { record(hook, inv, [out.0[0], out.0[1], out.0[2], out.0[3]]) }?;
    for _ in 0..8 {
        let Some(up) = root.parent() else { break };
        root = unsafe { record(hook, inv, up) }?;
    }
    let (mut found, mut heroes) = (Vec::new(), 0);
    for i in 0..root.children().min(256) {
        let Some(who) = (unsafe { child(hook, inv, root.guid(), i) }).filter(|r| r.item() == pockets::CHARACTER) else { continue };
        heroes += 1;
        for k in 0..who.children().min(MOST) {
            found.extend(unsafe { child(hook, inv, who.guid(), k) }.as_ref().and_then(pockets::to_take));
        }
    }
    (heroes > 0).then_some((inv, found))
}

impl PocketsAct {
    pub(super) unsafe fn tick(&mut self, hook: &Hook, ped: Entity, in_world: bool, now: Instant) {
        if !crate::rp::is_rp() {
            *self = PocketsAct::default();
            return;
        }
        if !in_world || !ped.valid() || unsafe { dead_or_dying(hook, ped) } {
            return;
        }
        if crate::progress::take_pockets() {
            *self = PocketsAct { since: Some(now), ..PocketsAct::default() };
        }
        let Some(since) = self.since else { return };
        if let Some(t) = self.queue.pop() {
            let [a, b] = ped.cells();
            let inv = unsafe { cell(hook, INVENTORY_ID_FROM_PED, &[a, b]) } as u32;
            // Looked at right before: only a stack that is still there, as many as it holds.
            if inv != NONE
                && let Some(t) = unsafe { record(hook, inv, t.guid) }.as_ref().and_then(pockets::to_take)
            {
                let ask = pockets::spend(&t, &raw const pockets::STAMP as u64);
                unsafe { call(hook, SPEND, &[u64::from(inv), ask.0.as_ptr() as u64]) };
            }
            self.next = Some(now + ANSWER);
            return;
        }
        if self.next.is_some_and(|t| now < t) {
            return;
        }
        self.next = Some(now + ANSWER);
        let Some((_, list)) = (unsafe { things(hook, ped) }) else {
            if now.duration_since(since) > WAIT_FOR_IT {
                log_line(hook, "pockets: the heroes' inventory could not be read: their things stay");
                self.since = None;
            }
            return;
        };
        let stacks = list.len();
        if stacks == 0 || self.round == ROUNDS {
            let left = list.iter().take(12).map(|t| format!("0x{:08X} x{}", t.item, t.count)).collect::<Vec<_>>().join(", ");
            log_line(hook, &format!("pockets: {stacks} stacks of the save's things left after {} rounds {left}", self.round));
            self.since = None;
            return;
        }
        self.round += 1;
        log_line(hook, &format!("pockets: round {}: {stacks} stacks of the save's things to take", self.round));
        self.queue = list;
    }
}
