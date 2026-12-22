//! `Multi/settings.ini` and `Multi/status.ini`, next to the `.asi`.
//!
//! The settings are the mod's own: LinkoArts' F10 menu (through
//! `Multi/command.ini`, see [`crate::control`]) and LinkoArts Launcher change
//! them while the game runs, and the file can be edited by hand, so it is
//! re-read here rather than trusted once at startup, and a change bumps
//! [`Live::version`] so a live session can drop and redial with it.
//!
//! The status file goes the other way: what the mod is doing, rewritten once a
//! second for anything outside the game to read (state, node, code, players,
//! ping, last event, the last command's outcome).  LinkoArts: so does
//! `Multi/lobbies.ini`, the public lobby list, written each time it is fetched.

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::config::Config;
use crate::share::{Room, Status};

pub struct Live {
    settings: PathBuf,
    status: PathBuf,
    /// LinkoArts: `command.ini` and `lobbies.ini`, in the settings' folder.
    command: PathBuf,
    lobbies: PathBuf,
    cfg: Mutex<Config>,
    text: Mutex<String>,
    version: AtomicU64,
}

impl Live {
    /// `settings` and `status` may be empty: then the file is never read or
    /// written and the settings stay what they were at startup (`multiprobe`).
    /// `command.ini` and `lobbies.ini` are in the settings' folder, and are
    /// left alone without one.
    pub fn new(settings: PathBuf, status: PathBuf, cfg: Config) -> Live {
        let beside = |name: &str| match settings.parent() {
            Some(folder) if !settings.as_os_str().is_empty() => folder.join(name),
            _ => PathBuf::new(),
        };
        let (command, lobbies) = (beside("command.ini"), beside("lobbies.ini"));
        Live {
            settings,
            status,
            command,
            lobbies,
            cfg: Mutex::new(cfg),
            text: Mutex::new(String::new()),
            version: AtomicU64::new(0),
        }
    }

    /// The settings as last read.
    pub fn config(&self) -> Config {
        self.cfg.lock().map(|c| c.clone()).unwrap_or_default()
    }

    /// A number that changes whenever the file does.
    pub fn version(&self) -> u64 {
        self.version.load(Ordering::Relaxed)
    }

    /// Re-reads the file. `true` when it said something new.
    pub fn reload(&self) -> bool {
        if self.settings.as_os_str().is_empty() {
            return false;
        }
        // LinkoArts: read under the lock `save` writes under, so a save in
        // progress is never read back half-done or mistaken for an old file.
        let text = {
            let Ok(mut last) = self.text.lock() else {
                return false;
            };
            let Ok(text) = std::fs::read_to_string(&self.settings) else {
                return false;
            };
            // LinkoArts: F10 and the launcher write the file in place, so a read
            // can land between its truncation and its text.  An empty file is
            // that moment, not new settings (it would switch the mod off and on).
            if text.trim().is_empty() {
                return false;
            }
            if *last == text {
                return false;
            }
            *last = text.clone();
            text
        };
        let cfg = Config::parse(&text);
        if let Ok(mut slot) = self.cfg.lock() {
            *slot = cfg;
        }
        self.version.fetch_add(1, Ordering::Relaxed);
        true
    }

    /// Writes the settings back: the page's own edits (the switch, a name)
    /// and anything else it changed.  This copy is kept in step and the version
    /// is left alone, so our own write is not mistaken for someone else's and
    /// does not drop the session by itself.
    pub fn save(&self, cfg: &Config) {
        if let Ok(mut slot) = self.cfg.lock() {
            *slot = cfg.clone();
        }
        if self.settings.as_os_str().is_empty() {
            return;
        }
        let text = cfg.to_text();
        if let Ok(mut last) = self.text.lock() {
            *last = text.clone();
            let _ = std::fs::write(&self.settings, text);
        }
    }

    /// Writes what the mod is doing, for anything outside the game to read.
    pub fn publish(&self, status: &Status, peers: usize) {
        self.publish_with(status, peers, &[], &[]);
    }

    /// [`Live::publish`] with each player of the lobby and where they are (LinkoArts: F10's
    /// party list reads it): `ages` the seconds since each other player's last packet, by name,
    /// and `left` who left in the last minute.
    pub fn publish_with(&self, status: &Status, peers: usize, ages: &[(String, f32)], left: &[String]) {
        if self.status.as_os_str().is_empty() {
            return;
        }
        let state = if !status.enabled {
            "off"
        } else if status.connected {
            "connected"
        } else if status.error.is_empty() {
            "connecting"
        } else {
            "error"
        };
        let players = if status.connected { peers.max(1) } else { 0 };
        let text = format!(
            "# Kerosene Multi: what the mod is doing.  Rewritten once a second; Kerosene's\n\
             # F10 menu and LinkoArts Launcher read it; the mod itself never does.\n\
             state={state}\n\
             role={}\n\
             node={}\n\
             code={}\n\
             players={players}\n\
             ping={}\n\
             note={}\n\
             command={}\n\
             in_world={}\n",
            one_line(&status.role),
            one_line(&status.node),
            one_line(&status.code),
            status.ping_ms,
            one_line(&status.note),
            one_line(&status.command),
            u8::from(status.in_world),
        );
        let mut text = text;
        // LinkoArts: a public lobby has no code; its room and node let LinkoArts Launcher
        // invite friends into it through MurCHAT.
        if status.connected && status.code.is_empty() && !status.room.is_empty() {
            text.push_str(&format!(
                "room={}\nnode_id={}\n",
                one_line(&status.room),
                one_line(&status.node_id)
            ));
        }
        if status.connected {
            text.push_str(&format!("me={}\n", one_line(&status.name)));
            // LinkoArts: the lobby's places as its node said them (0: it said none).
            text.push_str(&format!("max_players={}\n", status.max_players));
            for (name, state) in members(&status.name, &status.players, ages, left) {
                text.push_str(&format!("[player]\nname={}\nstate={state}\n", one_line(&name)));
                // LinkoArts: the uid the RP voice names a player by (`talkers`, `muted`).
                if let Some(uid) = crate::voice_net::uid_of(&name) {
                    text.push_str(&format!("uid={}\n", one_line(&uid)));
                }
            }
        }
        // LinkoArts: a LinkoArts server's greeting, the sign-in and the shop, last, in sections
        // of their own (an F10 that does not know them reads past them).
        text.push_str(&crate::account::status_text(&status.account));
        // LinkoArts: the RP voice (`crate::voice_net`): its settings, devices and a call.
        if let Some(dir) = self.status.parent() {
            crate::voice_net::set_dir(dir);
        }
        text.push_str(&crate::voice_net::status_text(std::time::Instant::now()));
        // LinkoArts: the lobby chat and the notices (`crate::chat`), last.
        text.push_str(&crate::chat::status_text(status.connected));
        text.push_str(&crate::rp::status_text(std::time::Instant::now()));
        // LinkoArts: an admin's panel (`crate::admin`), for an admin or a moderator only.
        let admin = status.connected && status.account.signed.as_ref().is_some_and(crate::account::Signed::staff);
        text.push_str(&crate::admin::status_text(admin));
        let _ = std::fs::write(&self.status, text);
    }

    /// LinkoArts: `Multi/command.ini`, where F10 leaves an order; empty without
    /// a folder.
    pub fn command_file(&self) -> &Path {
        &self.command
    }

    /// LinkoArts: whether there is a folder for `lobbies.ini` at all (not in
    /// `multiprobe`).
    pub fn has_lobbies_file(&self) -> bool {
        !self.lobbies.as_os_str().is_empty()
    }

    /// LinkoArts: writes `Multi/lobbies.ini` for F10, whole or not at all (a
    /// temporary file renamed over it).  `state` is `loading`, `ok` or
    /// `error:<reason>`; `rooms` is the last list fetched.
    pub fn write_lobbies(&self, state: &str, rooms: &[Room]) {
        if self.lobbies.as_os_str().is_empty() {
            return;
        }
        let text = lobbies_text(state, unix_seconds(), rooms);
        let _ = write_whole(&self.lobbies, &text);
    }
}

/// `Multi/lobbies.ini`: a `[list]` section, then one `[lobby]` section per
/// listed lobby, in the order the service listed them.
pub fn lobbies_text(state: &str, updated: u64, rooms: &[Room]) -> String {
    let mut text = format!(
        "[list]\nstate={}\nupdated={updated}\ncount={}\n",
        one_line(state),
        rooms.len()
    );
    for room in rooms {
        text.push_str(&format!(
            "[lobby]\nroom={}\nnode={}\nplayers={}\nmax={}\nopen={}\nname={}\nclass={}\nregion={}\nstatus={}\n",
            one_line(&room.id),
            one_line(&room.node),
            room.players,
            room.max,
            u8::from(!room.full),
            one_line(&room.label()),
            one_line(&room.class),
            one_line(&room.region),
            one_line(&room.status),
        ));
    }
    text
}

/// Writes `path` through `<path>.tmp` and a rename, so a reader sees the old
/// file or the new one, never half of one.  A reader holding the file open can
/// make the rename fail for a moment: it is tried a few times.
pub fn write_whole(path: &Path, text: &str) -> std::io::Result<()> {
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    let tmp = PathBuf::from(tmp);
    std::fs::write(&tmp, text)?;
    let mut last = Ok(());
    for _ in 0..5 {
        last = std::fs::rename(&tmp, path);
        if last.is_ok() {
            return Ok(());
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    let _ = std::fs::remove_file(&tmp);
    last
}

/// Seconds since 1970, for `updated=`.
pub fn unix_seconds() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// The lobby's other players and where each is: `playing` (packets come), `lost` (none for
/// three seconds), `connecting` (in the lobby, no packet yet: still loading), `left`.
pub fn members(me: &str, players: &[String], ages: &[(String, f32)], left: &[String]) -> Vec<(String, &'static str)> {
    let mut out: Vec<(String, &'static str)> = Vec::new();
    for name in players.iter().filter(|n| n.as_str() != me) {
        let age = ages.iter().filter(|(n, _)| n == name).map(|(_, a)| *a).reduce(f32::min);
        let state = match age {
            Some(a) if a < 3.0 => "playing",
            Some(_) => "lost",
            None => "connecting",
        };
        out.push((name.clone(), state));
    }
    // Packets from someone the lobby list does not have yet: in the game all the same.
    for (name, age) in ages {
        if name != me && *age < 3.0 && !out.iter().any(|(n, _)| n == name) && !left.contains(name) {
            out.push((name.clone(), "playing"));
        }
    }
    for name in left {
        if name != me && !out.iter().any(|(n, _)| n == name) {
            out.push((name.clone(), "left"));
        }
    }
    out
}

/// A value that stays on its line: the tab reads this file a line at a time.
fn one_line(value: &str) -> String {
    value
        .chars()
        .map(|c| if c == '\r' || c == '\n' { ' ' } else { c })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("kerosene-multi-live-{}-{name}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        dir
    }

    #[test]
    fn a_changed_file_is_noticed_once() {
        let dir = temp("reload");
        let settings = dir.join("settings.ini");
        std::fs::write(&settings, "enabled=1\nlobby_code=ABC234\n").unwrap();
        let live = Live::new(settings.clone(), dir.join("status.ini"), Config::default());
        assert!(live.reload());
        assert_eq!(live.config().lobby_code, "ABC234");
        let version = live.version();
        assert!(!live.reload()); // the same text is not a change
        assert_eq!(live.version(), version);

        std::fs::write(&settings, "enabled=0\n").unwrap();
        assert!(live.reload());
        assert!(!live.config().enabled);
        assert_ne!(live.version(), version);
    }

    #[test]
    fn a_file_caught_empty_mid_write_is_not_new_settings() {
        let dir = temp("empty");
        let settings = dir.join("settings.ini");
        std::fs::write(&settings, "enabled=1\nlobby_code=ABC234\n").unwrap();
        let live = Live::new(settings.clone(), dir.join("status.ini"), Config::default());
        assert!(live.reload());
        let version = live.version();
        std::fs::write(&settings, "").unwrap();
        assert!(!live.reload());
        assert_eq!(live.version(), version);
        assert!(live.config().enabled);
    }

    #[test]
    fn saving_is_not_someone_else_editing_the_file() {
        let dir = temp("save");
        let settings = dir.join("settings.ini");
        std::fs::write(&settings, "enabled=0\n").unwrap();
        let live = Live::new(settings.clone(), dir.join("status.ini"), Config::default());
        assert!(live.reload());
        let version = live.version();

        let cfg = Config { enabled: true, name: "satanas".into(), ..live.config() };
        live.save(&cfg);
        assert!(!live.reload()); // our own write is already known
        assert_eq!(live.version(), version);
        assert_eq!(live.config().name, "satanas");
        let text = std::fs::read_to_string(&settings).unwrap();
        assert!(text.contains("\nname=satanas\n"));
        assert!(text.contains("\nenabled=1\n"));
        assert_eq!(Config::parse(&text), cfg);
    }

    #[test]
    fn no_file_is_no_change_and_no_write() {
        let live = Live::new(PathBuf::new(), PathBuf::new(), Config::default());
        assert!(!live.reload());
        assert_eq!(live.version(), 0);
        live.publish(&Status::default(), 0);
    }

    #[test]
    fn the_status_file_says_what_the_tab_shows() {
        let dir = temp("publish");
        let status = dir.join("status.ini");
        let live = Live::new(dir.join("settings.ini"), status.clone(), Config::default());
        let connected = Status {
            enabled: true,
            connected: true,
            node: "ROCKNITE EU-FR 1".into(),
            code: "ABC234".into(),
            role: "host".into(),
            ping_ms: 48,
            note: "Multi: lobby ABC234\nsecond line".into(),
            ..Status::default()
        };
        live.publish(&connected, 2);
        let text = std::fs::read_to_string(&status).unwrap();
        assert!(text.contains("state=connected\n"));
        assert!(text.contains("role=host\n"));
        assert!(text.contains("node=ROCKNITE EU-FR 1\n"));
        assert!(text.contains("code=ABC234\n"));
        assert!(!text.contains("room="));
        // A public lobby (no code): its room and node, for LinkoArts Launcher's invites.
        let public = Status {
            code: String::new(),
            room: "public::abc".into(),
            node_id: "rs-eu-fr-one".into(),
            ..connected.clone()
        };
        live.publish(&public, 2);
        let text = std::fs::read_to_string(&status).unwrap();
        assert!(text.contains("room=public::abc\nnode_id=rs-eu-fr-one\n"));
        live.publish(&connected, 2);
        assert!(text.contains("players=2\n"));
        assert!(text.contains("ping=48\n"));
        assert!(text.contains("note=Multi: lobby ABC234 second line\n"));
        // LinkoArts: the last command's outcome, empty before the first one.
        assert!(text.contains("command=\n"));
        live.publish(&Status { command: "17:error:bad code".into(), ..connected.clone() }, 2);
        let text = std::fs::read_to_string(&status).unwrap();
        assert!(text.contains("\ncommand=17:error:bad code\n"));
        // Before the first [player] section, so it is not read as one of its keys.
        assert!(text.find("command=").unwrap() < text.find("[player]").unwrap_or(usize::MAX));

        live.publish(&Status { enabled: false, ..Status::default() }, 0);
        let text = std::fs::read_to_string(&status).unwrap();
        assert!(text.contains("state=off\n"));
        assert!(text.contains("players=0\n"));
        assert!(text.contains("node=\n"));
    }

    fn room(id: &str, players: u32, full: bool) -> Room {
        Room {
            id: id.into(),
            node: "rs-eu-fr-one".into(),
            class: "crack".into(),
            status: "open".into(),
            players,
            max: 8,
            full,
            region: "eu-fr".into(),
        }
    }

    #[test]
    fn the_lobby_list_is_written_for_f10() {
        let text = lobbies_text("ok", 1_733_850_000, &[room("public::abcdef1234", 3, false), room("public::z", 8, true)]);
        assert_eq!(
            text,
            "[list]\nstate=ok\nupdated=1733850000\ncount=2\n\
             [lobby]\nroom=public::abcdef1234\nnode=rs-eu-fr-one\nplayers=3\nmax=8\nopen=1\n\
             name=abcdef12   3/8   open   crack\nclass=crack\nregion=eu-fr\nstatus=open\n\
             [lobby]\nroom=public::z\nnode=rs-eu-fr-one\nplayers=8\nmax=8\nopen=0\n\
             name=z   8/8   full   crack\nclass=crack\nregion=eu-fr\nstatus=open\n"
        );
        // An error stays on its line, and an empty list is just the header.
        assert_eq!(
            lobbies_text("error:the lobby list: timed out\nagain", 5, &[]),
            "[list]\nstate=error:the lobby list: timed out again\nupdated=5\ncount=0\n"
        );
    }

    #[test]
    fn the_lobby_file_is_replaced_whole_beside_the_settings() {
        let dir = temp("lobbies");
        let live = Live::new(dir.join("settings.ini"), dir.join("status.ini"), Config::default());
        assert!(live.has_lobbies_file());
        assert_eq!(live.command_file(), dir.join("command.ini"));
        live.write_lobbies("loading", &[]);
        let file = dir.join("lobbies.ini");
        assert!(std::fs::read_to_string(&file).unwrap().contains("state=loading\n"));
        live.write_lobbies("ok", &[room("public::a", 1, false)]);
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(text.starts_with("[list]\nstate=ok\nupdated="));
        assert!(text.contains("[lobby]\nroom=public::a\n"));
        assert!(!dir.join("lobbies.ini.tmp").exists());
        // No folder (multiprobe): nothing is written.
        let none = Live::new(PathBuf::new(), PathBuf::new(), Config::default());
        assert!(!none.has_lobbies_file());
        none.write_lobbies("ok", &[]);
    }

    #[test]
    fn each_player_of_the_lobby_has_a_state() {
        let players: Vec<String> = ["Me", "Ann", "Bob", "Cid"].map(String::from).to_vec();
        let ages = vec![("Ann".to_owned(), 0.4), ("Bob".to_owned(), 7.0), ("Eve".to_owned(), 0.2)];
        let left = vec!["Dan".to_owned()];
        let got = members("Me", &players, &ages, &left);
        assert_eq!(
            got,
            [
                ("Ann".to_owned(), "playing"),
                ("Bob".to_owned(), "lost"),
                ("Cid".to_owned(), "connecting"),
                ("Eve".to_owned(), "playing"),
                ("Dan".to_owned(), "left"),
            ]
        );
    }
}
