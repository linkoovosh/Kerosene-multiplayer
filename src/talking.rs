//! LinkoArts, 22.12: who is talking now, for the microphone by a name over a head
//! (`game/tags_act.rs`). The voice (`claude/rp-voice`) says `heard` at every frame of sound it plays
//! of a player; the mark goes out by itself `HOLD` after the last. Nothing else writes here.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// (Longer than a late frame, so that the mark does not blink within a word.)
const HOLD: Duration = Duration::from_millis(300);

static HEARD: Mutex<Option<HashMap<String, Instant>>> = Mutex::new(None);

/// A frame of `uid`'s voice was heard at `now`. From any thread.
pub fn heard(uid: &str, now: Instant) {
    let mut lock = HEARD.lock().unwrap_or_else(|e| e.into_inner());
    let all = lock.get_or_insert_default();
    all.retain(|_, at| now.saturating_duration_since(*at) < HOLD);
    all.insert(uid.to_string(), now);
}

/// Those talking at `now`.
pub fn now_talking(now: Instant) -> Vec<String> {
    let lock = HEARD.lock().unwrap_or_else(|e| e.into_inner());
    let Some(all) = lock.as_ref() else { return Vec::new() };
    all.iter().filter(|(_, at)| now.saturating_duration_since(**at) < HOLD).map(|(uid, _)| uid.clone()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_voice_is_marked_till_a_moment_after_its_last_frame() {
        let t = Instant::now();
        let ms = Duration::from_millis;
        let talks = |at: Instant| now_talking(at).iter().any(|u| u == "talk-test");
        assert!(!talks(t));
        heard("talk-test", t);
        heard("talk-test", t + ms(40));
        assert!(talks(t + ms(330)) && !talks(t + ms(350)));
    }
}
