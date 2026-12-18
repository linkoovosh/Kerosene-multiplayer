//! LinkoArts: the game's own story kept off on an RP server (the owner, 19.12: «вырезать все
//! активные сюжетные триггеры… полностью удалить дом Джейсона и Люсии»). The base save is the game
//! finished to 100 % (the story cannot be cut out of the game, so it is played to its end), and
//! what is left of it is kept quiet here.
//!
//! The server says `welcome.story`: `"off"` or `"on"`; without the field it is off on an RP server
//! (`mode: "rp"`) and on elsewhere. While it is off:
//! - the swap between the two heroes is refused (`crate::lead::order`: `story_off`).
//!
//! The script threads of the heroes' house ([`HOUSE`]) are NOT ended for players: tried in the game
//! on 19.12 with the 100 % save, `TERMINATE_THREAD` on them crashed the game 47 s later (the game's
//! own abort with `DF844FC3` starting again), and a thread asked to exit (`_REQUEST_THREAD_EXIT`) is
//! started again at once. Ending them stays a research order (`story_debug`'s `storyoff 1`).
//!
//! No natives here: what the net thread and the game's fiber share. `status.ini` `[account]`:
//! `story=on|off`.

use serde_json::Value;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

static OFF: AtomicBool = AtomicBool::new(false);
static ENDED: AtomicU32 = AtomicU32::new(0);
/// Research only: the house's threads ended (crashes the game, see above).
static END_THREADS: AtomicBool = AtomicBool::new(false);

/// The script name hashes (`_GET_HASH_OF_THREAD`) of the heroes' house, seen in the game with the
/// 100 % save on 19.12 at (-2352, -5530) and gone away from it. `6853100B` runs there too but is
/// the game's own everywhere (seen on 15.12 «всегда»), so it is left.
pub const HOUSE: [u32; 3] = [0xDF84_4FC3, 0x77ED_AB43, 0x44B0_B194];

/// Whether a thread of this script is ended while the story is off.
pub fn doomed(hash: u32) -> bool {
    HOUSE.contains(&hash)
}

/// What a greeting says of the story: off or not.
pub fn off_in(payload: Option<&Value>) -> bool {
    let Some(w) = payload else { return false };
    match w.get("story").and_then(Value::as_str).map(str::trim) {
        Some(s) if s.eq_ignore_ascii_case("off") => true,
        Some(s) if s.eq_ignore_ascii_case("on") => false,
        _ => w.get("mode").and_then(Value::as_str) == Some("rp"),
    }
}

/// The server's greeting (none: left, or no greeting).
pub fn welcome(payload: Option<&Value>) {
    OFF.store(off_in(payload), Ordering::Relaxed);
    END_THREADS.store(false, Ordering::Relaxed);
    ENDED.store(0, Ordering::Relaxed);
}

/// Research only (`story_debug`'s `storyoff`): off or on with no server.
pub fn force(off: bool) {
    OFF.store(off, Ordering::Relaxed);
    END_THREADS.store(off, Ordering::Relaxed);
}

/// Whether the fiber ends the house's threads: never by a server's word.
pub fn ends_threads() -> bool {
    is_off() && END_THREADS.load(Ordering::Relaxed)
}

pub fn is_off() -> bool {
    OFF.load(Ordering::Relaxed)
}

/// The fiber ended a thread of the house.
pub fn ended() {
    ENDED.fetch_add(1, Ordering::Relaxed);
}

pub fn status_keys() -> Vec<(&'static str, String)> {
    vec![
        ("story", if is_off() { "off" } else { "on" }.to_string()),
        ("story_ended", ENDED.load(Ordering::Relaxed).to_string()),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_story_is_off_when_said_or_on_an_rp_server_that_says_nothing() {
        assert!(off_in(Some(&json!({ "story": "off" }))));
        assert!(off_in(Some(&json!({ "mode": "rp" }))));
        assert!(off_in(Some(&json!({ "mode": "rp", "story": " OFF " }))));
        assert!(!off_in(Some(&json!({ "mode": "rp", "story": "on" }))));
        assert!(!off_in(Some(&json!({ "server": "S" }))));
        assert!(!off_in(None));
    }

    #[test]
    fn only_the_houses_threads_are_ended() {
        assert!(doomed(0xDF84_4FC3) && doomed(0x77ED_AB43) && doomed(0x44B0_B194));
        // The game's own, everywhere and by the clock.
        assert!(!doomed(0x5B5E_EFFE) && !doomed(0x6853_100B) && !doomed(0x71BD_9CF7));
    }

    #[test]
    fn the_swap_between_the_heroes_is_refused_while_it_is_off() {
        // The swap's own tests and net's greetings read and set this: the same locks, the same order.
        let _perks = crate::perks::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _rp = crate::rp::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _lead = crate::lead::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        welcome(Some(&json!({ "mode": "rp" })));
        assert_eq!(crate::lead::order("7"), Err("story_off".to_string()));
        welcome(None);
        assert_ne!(crate::lead::order("8"), Err("story_off".to_string()));
        crate::lead::reset();
    }

    #[test]
    fn leaving_turns_it_on_again_and_the_count_starts_over() {
        // The swap's own tests and net's greetings read and set this: the same locks, the same order.
        let _perks = crate::perks::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _rp = crate::rp::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _lead = crate::lead::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        welcome(Some(&json!({ "mode": "rp" })));
        ended();
        assert!(is_off() && !ends_threads(), "a server never has the threads ended");
        assert_eq!(
            status_keys(),
            vec![
                ("story", "off".to_string()),
                ("story_ended", "1".to_string())
            ]
        );
        welcome(None);
        assert_eq!(
            status_keys(),
            vec![
                ("story", "on".to_string()),
                ("story_ended", "0".to_string())
            ]
        );
    }
}
