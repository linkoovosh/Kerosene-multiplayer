//! LinkoArts: the game's saves of this start, and which servers may be played on them (the
//! coordinator's analysis of 15.12: «персонаж переносится»).
//!
//! On a server with accounts the mod puts the server's money, weapons, place and look on the
//! player, and the game's autosave writes them wherever its saves go. The build keeps them apart
//! by a saves profile chosen once, at the start: `LARP_SAVES_PROFILE` (LinkoArts Launcher sets it
//! as `VICTORY_SAVES_PROFILE`, the build copies that over): `rp` for LinkoArts' RP server,
//! `online` for another server with accounts, none for single player (`saves`). The build's F10
//! «Online» tab joins another server in the game (`join_server`), so:
//!
//! * the RP server only on the profile `rp`, any other server only on `online`; else no join and
//!   [`REFUSED`] said;
//! * no such variable at all (an older launcher, a start without it): online is not refused, but
//!   [`OLD_LAUNCHER`] is said once; the RP server is refused (the owner's decision of 19.12: a
//!   single-player save never touches RP, and RP never writes into one).

use std::sync::atomic::{AtomicBool, Ordering};

/// The variables the profile is read from, the build's own name first (the build copies the
/// launcher's `VICTORY_` and `DARNER_` names to it, `DARNER_` winning).
const NAMES: [&str; 3] = ["LARP_SAVES_PROFILE", "DARNER_SAVES_PROFILE", "VICTORY_SAVES_PROFILE"];

/// The RP server's profile, and the other servers' with accounts.
pub const RP_PROFILE: &str = "rp";
pub const ONLINE_PROFILE: &str = "online";

pub const REFUSED: &str = "Чтобы играть на этом сервере, запустите его из лаунчера (у него свои сохранения).";
pub const OLD_LAUNCHER: &str = "Обновите лаунчер, иначе онлайн запишется в сюжетные сохранения.";

/// This start's saves profile: `None` when no variable is set at all, `Some("")` for the
/// single-player saves, else its name (lower case).
pub fn profile() -> Option<String> {
    profile_of(|name| std::env::var(name).ok())
}

fn profile_of(get: impl Fn(&str) -> Option<String>) -> Option<String> {
    NAMES.iter().find_map(|n| get(n)).map(|v| v.trim().to_ascii_lowercase())
}

/// What a join of `server_address` (an address as `crate::account::server_address` gives it) is
/// on a start with `profile`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Join {
    Allowed,
    /// Allowed, but the game's saves are not kept apart: [`OLD_LAUNCHER`].
    Unguarded,
    /// The profile is another server's (or single player's): [`REFUSED`].
    Refused,
}

pub fn join(profile: Option<&str>, server_address: &str) -> Join {
    let rp = server_address.trim().trim_end_matches('/').eq_ignore_ascii_case(crate::account::RP);
    // No profile at all: the saves would be the story's. Never on RP.
    let Some(profile) = profile else { return if rp { Join::Refused } else { Join::Unguarded } };
    let want = if rp { RP_PROFILE } else { ONLINE_PROFILE };
    if profile == want { Join::Allowed } else { Join::Refused }
}

/// The same rule for the server the file names at the start. A test run (`LINKOARTS_TEST_ORDERS=1`)
/// may play a server of this PC on the RP profile: the test kit's RP server is at 127.0.0.x, and its
/// launch sets that profile for a profile folder of its own.
pub fn join_at_start(profile: Option<&str>, server_address: &str, test: bool) -> Join {
    let host = server_address.trim().rsplit_once("://").map_or(server_address.trim(), |(_, r)| r);
    if test && profile == Some(RP_PROFILE) && host.starts_with("127.") {
        return Join::Allowed;
    }
    join(profile, server_address)
}

/// LinkoArts: a single-player start (the launcher sets the profile empty, 0.8.22): the mod is
/// there for Home (Jason or Lucia through Kerosene) and nothing of the online is done: no server,
/// no lobby, no reading of bodies. The variable is read once: the launcher sets it at the start.
pub fn solo() -> bool {
    static SOLO: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *SOLO.get_or_init(|| is_solo(profile().as_deref()))
}

/// The profile set, and empty: the single-player saves.
pub fn is_solo(profile: Option<&str>) -> bool {
    profile == Some("")
}

/// What F10 is told when it asks for the online in a single-player start.
pub const SOLO: &str = "Онлайн — из лаунчера: эта игра запущена как одиночная.";

static WARNED: AtomicBool = AtomicBool::new(false);

/// [`OLD_LAUNCHER`] in the game's chat, once a start.
pub fn warn_once() {
    if !WARNED.swap(true, Ordering::Relaxed) {
        crate::chat::local("warn", "Сохранения", OLD_LAUNCHER);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_server_is_joined_in_the_game_only_on_its_own_saves() {
        let rp = crate::account::RP;
        let official = crate::account::OFFICIAL;
        assert_eq!(join(Some("rp"), rp), Join::Allowed);
        assert_eq!(join(Some("rp"), &format!("{rp}/")), Join::Allowed);
        assert_eq!(join(Some("online"), official), Join::Allowed);
        assert_eq!(join(Some("online"), "95.12.34.56:7790"), Join::Allowed, "any other server on `online`");
        assert_eq!(join(Some("online"), rp), Join::Refused, "started on the official one, F10 to RP");
        assert_eq!(join(Some("rp"), official), Join::Refused, "and back");
        assert_eq!(join(Some(""), rp), Join::Refused, "single player's saves");
        assert_eq!(join(Some(""), official), Join::Refused);
        assert_eq!(join(None, official), Join::Unguarded, "no variable at all: an older launcher");
        assert_eq!(join(None, rp), Join::Refused, "but never RP on the story's saves");
        // The test kit's own RP server, only in a test run and only on this PC.
        assert_eq!(join_at_start(Some("rp"), "127.0.0.20:7795", true), Join::Allowed);
        assert_eq!(join_at_start(Some("rp"), "127.0.0.20:7795", false), Join::Refused);
        assert_eq!(join_at_start(Some("rp"), "192.168.1.5:7795", true), Join::Refused);
        assert_eq!(join_at_start(None, rp, true), Join::Refused);
        assert_eq!(join_at_start(Some("rp"), rp, false), Join::Allowed);
    }

    #[test]
    fn an_empty_profile_is_a_single_player_start() {
        assert!(is_solo(Some("")));
        assert!(!is_solo(None), "no variable: an older launcher, online as before");
        assert!(!is_solo(Some("online")) && !is_solo(Some("rp")));
    }

    #[test]
    fn the_profile_is_the_builds_name_first_then_the_launchers() {
        let env = |pairs: &'static [(&'static str, &'static str)]| move |n: &str| pairs.iter().find(|(k, _)| *k == n).map(|(_, v)| v.to_string());
        assert_eq!(profile_of(env(&[])), None);
        assert_eq!(profile_of(env(&[("VICTORY_SAVES_PROFILE", "RP ")])), Some("rp".into()));
        assert_eq!(profile_of(env(&[("VICTORY_SAVES_PROFILE", "rp"), ("LARP_SAVES_PROFILE", "online")])), Some("online".into()));
        assert_eq!(profile_of(env(&[("LARP_SAVES_PROFILE", "")])), Some(String::new()), "set and empty: single player");
    }
}
