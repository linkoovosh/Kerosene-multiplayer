//! LinkoArts: the fiber's side of the story kept off (`crate::story`): every two seconds the script
//! threads are walked and those of the heroes' house are ended (`TERMINATE_THREAD`), each said once
//! in the log. Research only (`storyoff 1` in `Multi\debug.txt`): in the game on 19.12 this crashed
//! it within a minute, so no server's word turns it on.

use super::*;

const SCRIPT_THREAD_ITERATOR_RESET: u64 = 0x2327_97B2_C6C7_D147;
const SCRIPT_THREAD_ITERATOR_GET_NEXT_THREAD_ID: u64 = 0x817C_8283_C31C_04E9;
const TERMINATE_THREAD: u64 = 0xBF15_E5AD_7812_AD51;
const GET_HASH_OF_THREAD: u64 = 0xCA4D_7C2F_8DB3_4762;
const EVERY: Duration = Duration::from_secs(2);

#[derive(Default)]
pub(super) struct StoryOff {
    next: Option<Instant>,
}

impl StoryOff {
    pub(super) unsafe fn tick(&mut self, hook: &Hook, now: Instant) {
        if !crate::story::ends_threads() || self.next.is_some_and(|at| now < at) {
            return;
        }
        self.next = Some(now + EVERY);
        let mut ids = Vec::new();
        unsafe { call(hook, SCRIPT_THREAD_ITERATOR_RESET, &[]) };
        for _ in 0..512 {
            let id =
                unsafe { cell(hook, SCRIPT_THREAD_ITERATOR_GET_NEXT_THREAD_ID, &[]) } as u32 as u64;
            if id == 0 {
                break;
            }
            ids.push(id);
        }
        // Ended after the walk: the iterator is not ours to change under.
        for id in ids {
            let hash = unsafe { cell(hook, GET_HASH_OF_THREAD, &[id]) } as u32;
            if crate::story::doomed(hash) {
                unsafe { call(hook, TERMINATE_THREAD, &[id]) };
                crate::story::ended();
                log_line(
                    hook,
                    &format!("story off: the house's thread {id}:{hash:08X} ended"),
                );
            }
        }
    }
}
