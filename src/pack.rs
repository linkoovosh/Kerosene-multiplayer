//! LinkoArts: the server's RP pack (`LinkoArts-Online-план.md`, «РП-пак в welcome»).
//!
//! * The server names the pack it wants in `welcome.pack {id, version, url, sha256, size, sig}`,
//!   and again in the `pack` op when it changes (`pack {}`: no pack any more).
//! * LinkoArts Launcher downloads it and leaves its manifest in `mods\Multi\rp\pack.json`
//!   (`{"id", "version"}`); this mod only reads which version is on disk.
//! * `status.ini`'s `[account]`: `pack_id`, `pack_need`, `pack_have`, `pack_ok` ([`status_keys`]);
//!   a mismatch is a notice: «Перезапустите игру из лаунчера: нужен новый РП-пак».
//! * `hello.pack {id, version}` ([`hello`]) lets a strict server refuse an old pack
//!   (`pack_outdated`).

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde_json::{Value, json};

/// A pack: its id and version.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pack {
    pub id: String,
    pub version: u64,
}

impl Pack {
    /// `{id, version}` as the server or the manifest gives it; `None` for nothing or junk.
    pub fn parse(v: Option<&Value>) -> Option<Pack> {
        let v = v?;
        let id = v.get("id").and_then(Value::as_str)?.trim();
        let version = v.get("version").and_then(Value::as_u64).filter(|n| *n >= 1)?;
        let ok = !id.is_empty() && id.len() <= 40 && id.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"-_.".contains(&b));
        ok.then(|| Pack { id: id.to_string(), version })
    }
}

#[derive(Default)]
struct State {
    dir: Option<PathBuf>,
    /// What the server wants (`None`: no pack).
    need: Option<Pack>,
    /// The notice said for this need (so it is said once).
    told: Option<Pack>,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);

fn state<T>(f: impl FnOnce(&mut State) -> T) -> T {
    let mut guard = STATE.lock().unwrap_or_else(|e| e.into_inner());
    f(guard.get_or_insert_with(State::default))
}

/// Where `rp\pack.json` is looked for: `mods\Multi\`, set at start.
pub fn set_dir(dir: &Path) {
    let dir = dir.to_path_buf();
    state(|s| s.dir = Some(dir));
}

/// The pack on disk, from its manifest.
pub fn on_disk() -> Option<Pack> {
    read_manifest(&state(|s| s.dir.clone())?.join("rp").join("pack.json"))
}

/// A manifest as the launcher leaves it: the pack's own `pack.json`
/// (`{"id", "version", "roots": [...], ...}`); only `id` and `version` are read.
pub fn read_manifest(file: &Path) -> Option<Pack> {
    let text = std::fs::read_to_string(file).ok()?;
    let v: Value = serde_json::from_str(text.trim_start_matches('\u{feff}')).ok()?;
    Pack::parse(Some(&v))
}

/// Whether what is on disk will do for `need`.
fn fits(need: Option<&Pack>, have: Option<&Pack>) -> bool {
    match (need, have) {
        (None, _) => true,
        (Some(n), Some(h)) => n.id == h.id && h.version >= n.version,
        (Some(_), None) => false,
    }
}

/// The server's `welcome.pack` or a `pack` op (`{}`: none): what it wants now.
pub fn wanted(v: Option<&Value>) {
    let need = Pack::parse(v);
    let have = on_disk();
    state(|s| {
        if !fits(need.as_ref(), have.as_ref()) && s.told != need {
            s.told = need.clone();
            crate::chat::local("warn", "РП-пак", "Перезапустите игру из лаунчера: нужен новый РП-пак.");
        }
        s.need = need;
    });
}

/// A lobby joined (its notices start empty): the mismatch said again, when there is one.
pub fn remind() {
    let have = on_disk();
    state(|s| {
        if !fits(s.need.as_ref(), have.as_ref()) {
            s.told = s.need.clone();
            crate::chat::local("warn", "РП-пак", "Перезапустите игру из лаунчера: нужен новый РП-пак.");
        }
    });
}

/// `hello.pack`: the pack on disk, when there is one.
pub fn hello() -> Option<Value> {
    on_disk().map(|p| json!({ "id": p.id, "version": p.version }))
}

/// `status.ini`'s `[account]`: `pack_id`, `pack_need`, `pack_have`, `pack_ok`.
pub fn status_keys() -> Vec<(&'static str, String)> {
    keys(state(|s| s.need.clone()).as_ref(), on_disk().as_ref())
}

fn keys(need: Option<&Pack>, have: Option<&Pack>) -> Vec<(&'static str, String)> {
    let (need, have) = (need.cloned(), have.cloned());
    let have_version = match (&need, &have) {
        (Some(n), Some(h)) if n.id == h.id => h.version,
        (None, Some(h)) => h.version,
        _ => 0,
    };
    vec![
        ("pack_id", need.as_ref().map_or(String::new(), |p| p.id.clone())),
        ("pack_need", need.as_ref().map_or(String::new(), |p| p.version.to_string())),
        ("pack_have", have_version.to_string()),
        ("pack_ok", if fits(need.as_ref(), have.as_ref()) { "1" } else { "0" }.to_string()),
    ]
}

/// The session is over: the next server says what it wants.
pub fn reset() {
    state(|s| {
        s.need = None;
        s.told = None;
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pack(id: &str, version: u64) -> Pack {
        Pack { id: id.into(), version }
    }

    fn key(keys: &[(&'static str, String)], k: &str) -> String {
        keys.iter().find(|(n, _)| *n == k).map(|(_, v)| v.clone()).unwrap()
    }

    #[test]
    fn the_server_and_the_disk_are_compared() {
        // No pack on the server: fine, whatever is on disk.
        let k = keys(None, Some(&pack("linkoarts-rp", 2)));
        assert_eq!((key(&k, "pack_id"), key(&k, "pack_have"), key(&k, "pack_ok")), (String::new(), "2".into(), "1".into()));
        // The server wants v3: none, v2, another pack, v3, v4 on disk.
        let need = pack("linkoarts-rp", 3);
        let k = keys(Some(&need), None);
        assert_eq!((key(&k, "pack_need"), key(&k, "pack_have"), key(&k, "pack_ok")), ("3".into(), "0".into(), "0".into()));
        assert_eq!(key(&keys(Some(&need), Some(&pack("linkoarts-rp", 2))), "pack_ok"), "0");
        assert_eq!(key(&keys(Some(&need), Some(&pack("other", 9))), "pack_have"), "0");
        assert_eq!(key(&keys(Some(&need), Some(&pack("linkoarts-rp", 3))), "pack_ok"), "1");
        assert_eq!(key(&keys(Some(&need), Some(&pack("linkoarts-rp", 4))), "pack_ok"), "1");
        // `pack {}`, and junk, are no pack.
        assert_eq!(Pack::parse(Some(&json!({}))), None);
        assert_eq!(Pack::parse(Some(&json!({ "id": "Bad Id", "version": 1 }))), None);
        assert_eq!(Pack::parse(Some(&json!({ "id": "ok", "version": 0 }))), None);
        assert_eq!(Pack::parse(Some(&json!({ "id": "linkoarts-rp", "version": 3, "url": "https://x/rp-3.zip" }))), Some(need));
    }

    #[test]
    fn the_launchers_manifest_is_read_with_its_other_fields() {
        let dir = std::env::temp_dir().join(format!("pack-manifest-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let file = dir.join("pack.json");
        // As LinkoArts Launcher leaves it (rp-pack e8945c01): the pack's own pack.json, a BOM or not.
        std::fs::write(&file, "\u{feff}{\"id\":\"linkoarts-rp\",\"version\":4,\"roots\":[\"mods/Multi/rp\",\"runner/plugins\"],\"title\":\"РП-0\"}").unwrap();
        assert_eq!(read_manifest(&file), Some(pack("linkoarts-rp", 4)));
        std::fs::write(&file, "not json").unwrap();
        assert_eq!(read_manifest(&file), None);
        assert_eq!(read_manifest(&dir.join("missing.json")), None);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
