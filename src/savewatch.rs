//! LinkoArts: when the game's autosave last wrote, seen from its file, so that Kerosene's wardrobe
//! is not asked to change the player's clothes while the game may be saving (0.49.7, 21.12: the
//! courier's uniform asked for piece after piece before the first autosave of the entry, and that
//! autosave failed, the game's scripts stopped on «Автосохранение не удалось»).
//!
//! The game autosaves about once a minute; larp writes it to `SARC0015~…` in the saves profile's
//! folder under `LARP_DATA_DIR` (`…\saves-<profile>\…`). A piece is put on only:
//!
//! * once an autosave was written after the player came into the world (the entry's first), and
//! * in the quiet part of the minute: [`QUIET_FROM`] to [`QUIET_TO`] after the last one;
//! * [`GAP`] after the last piece asked for.
//!
//! Without the file (no `LARP_DATA_DIR`, another layout) the first [`NO_FILE_WAIT`] in the world
//! are waited instead.

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime};

/// After an autosave, this long before a piece is asked for (its write is over).
pub const QUIET_FROM: Duration = Duration::from_secs(5);
/// After an autosave, this long at most: the next one comes about a minute after the last.
pub const QUIET_TO: Duration = Duration::from_secs(40);
/// Between two pieces.
pub const GAP: Duration = Duration::from_secs(2);
/// Without the save's file: this long in the world first.
pub const NO_FILE_WAIT: Duration = Duration::from_secs(90);
/// How often the file is looked at.
const LOOK_EVERY: Duration = Duration::from_secs(2);
/// How deep the file is looked for under the data folder.
const DEPTH: usize = 6;

/// Whether a piece may be asked for now. `save_age`: since the save's file was last written
/// (`None`: no file found); `world_for`: since the player came into the world; `since_piece`: since
/// the last piece was asked for (`None`: none yet).
pub fn may_dress(save_age: Option<Duration>, world_for: Duration, since_piece: Option<Duration>) -> bool {
    if since_piece.is_some_and(|d| d < GAP) {
        return false;
    }
    match save_age {
        // Written before the entry (the profile's own file, or the last game's): no save yet.
        Some(age) if age >= world_for => false,
        Some(age) => (QUIET_FROM..=QUIET_TO).contains(&age),
        None => world_for >= NO_FILE_WAIT,
    }
}

#[derive(Default)]
struct State {
    file: Option<PathBuf>,
    looked: Option<Instant>,
    written: Option<SystemTime>,
    world_since: Option<Instant>,
    piece_at: Option<Instant>,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);

fn state<R>(f: impl FnOnce(&mut State) -> R) -> R {
    let mut g = STATE.lock().unwrap_or_else(|e| e.into_inner());
    f(g.get_or_insert_with(State::default))
}

/// The newest `SARC0015~…` under `dir` (at most [`DEPTH`] deep), in a `saves-<profile>` folder when
/// a profile is named.
fn find(dir: &Path, profile: Option<&str>) -> Option<PathBuf> {
    fn walk(dir: &Path, depth: usize, want: &str, best: &mut Option<(SystemTime, PathBuf)>) {
        let Ok(list) = std::fs::read_dir(dir) else { return };
        for e in list.flatten() {
            let p = e.path();
            let Ok(t) = e.file_type() else { continue };
            if t.is_dir() {
                if depth > 0 {
                    walk(&p, depth - 1, want, best);
                }
            } else if e.file_name().to_string_lossy().starts_with("SARC0015~")
                && (want.is_empty() || p.to_string_lossy().to_lowercase().contains(want))
                && let Ok(m) = e.metadata().and_then(|m| m.modified())
                && best.as_ref().is_none_or(|(b, _)| m > *b)
            {
                *best = Some((m, p));
            }
        }
    }
    let want = profile.filter(|p| !p.is_empty()).map(|p| format!("saves-{}", p.to_lowercase())).unwrap_or_default();
    let mut best = None;
    walk(dir, DEPTH, &want, &mut best);
    best.map(|(_, p)| p)
}

/// The fiber, each pass it may dress the player: whether the player is in the world (`placed`) and
/// whether a piece may be asked for now.
pub fn dress_now(placed: bool, now: Instant) -> bool {
    state(|s| {
        if !placed {
            s.world_since = None;
            return false;
        }
        let since = *s.world_since.get_or_insert(now);
        if s.looked.is_none_or(|t| now.duration_since(t) >= LOOK_EVERY) {
            s.looked = Some(now);
            if s.file.is_none()
                && let Ok(dir) = std::env::var("LARP_DATA_DIR")
            {
                s.file = find(Path::new(&dir), crate::saves::profile().as_deref());
            }
            s.written = s.file.as_ref().and_then(|f| std::fs::metadata(f).and_then(|m| m.modified()).ok());
        }
        let age = s.written.map(|w| SystemTime::now().duration_since(w).unwrap_or_default());
        may_dress(age, now.duration_since(since), s.piece_at.map(|t| now.duration_since(t)))
    })
}

/// The fiber: a piece was just asked for.
pub fn dressed(now: Instant) {
    state(|s| s.piece_at = Some(now));
}

#[cfg(test)]
mod tests {
    use super::*;

    const S: fn(u64) -> Duration = Duration::from_secs;

    #[test]
    fn a_piece_waits_for_the_entrys_first_autosave_and_the_quiet_of_the_minute() {
        // In the world 40 s, the file from before the entry: no autosave yet.
        assert!(!may_dress(Some(S(300)), S(40), None));
        // The entry's first autosave 3 s ago: still writing.
        assert!(!may_dress(Some(S(3)), S(60), None));
        assert!(may_dress(Some(S(6)), S(60), None));
        assert!(may_dress(Some(S(40)), S(90), None));
        // Near the next one: wait for it.
        assert!(!may_dress(Some(S(45)), S(120), None));
        // A piece a second ago: the gap.
        assert!(!may_dress(Some(S(10)), S(60), Some(S(1))));
        assert!(may_dress(Some(S(10)), S(60), Some(S(2))));
        // No file: the first 90 s in the world.
        assert!(!may_dress(None, S(80), None));
        assert!(may_dress(None, S(90), None));
    }

    #[test]
    fn the_save_file_is_found_in_its_profiles_folder() {
        let root = std::env::temp_dir().join(format!("savewatch-{}", std::process::id()));
        let rp = root.join("7952987A").join("saves-rp").join("0009").join("uuid");
        let other = root.join("7952987A").join("saves").join("0009").join("uuid");
        std::fs::create_dir_all(&rp).unwrap();
        std::fs::create_dir_all(&other).unwrap();
        std::fs::write(rp.join("SARC0015~f3ad35e1a05a7da0"), b"x").unwrap();
        std::fs::write(other.join("SARC0015~f3ad35e1a05a7da0"), b"x").unwrap();
        std::fs::write(rp.join("Player~333dc56ddffd8ea0"), b"x").unwrap();
        let found = find(&root, Some("rp")).unwrap();
        assert!(found.starts_with(&rp), "{found:?}");
        assert!(find(&root, None).is_some());
        assert!(find(&root.join("none"), Some("rp")).is_none());
        let _ = std::fs::remove_dir_all(&root);
    }
}
