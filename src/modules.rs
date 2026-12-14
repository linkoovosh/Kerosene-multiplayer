//! LinkoArts: what is loaded in the game's process, for a server that lets in only our mods
//! (the owner, 14.12: «на наших серверах никаких чит-меню»). Sent as `hello.modules`, a list
//! of file names (server-core's format, 14.12), what the server's allow list judges
//! (`forbidden_mods`):
//!
//! * `plugins` — ViceHook, everything loaded from its folder, from any `mods` or `plugins`
//!   folder (larp's own mod loader: `<exe>\mods`, `%LOCALAPPDATA%\larp\mods`; VISE's
//!   `runner\plugins`), and any `.asi` wherever it came from;
//! * `flagged` — known trainers and cheat menus, by their file's name, wherever they are;
//! * VISE's live Luau scripts (`scripts\*.luau` beside `vise_core.dll`, run by `vise-luau.asi`;
//!   not modules of the process, so not seen otherwise): their file names, as plugins.
//!
//! * `other` — the rest that is not Windows' own, the game's folder included (a proxy
//!   `version.dll` or `dinput8.dll` with a menu in it is there): judged by the server's deny
//!   list only, at most [`OTHER_MOST`].
//!
//! Sent as the op `modules` once a LinkoArts server has greeted us (never in `hello`: another's
//! nodes are never told), before any lobby and every two minutes. File names only, as on disk:
//! no folder (a player's user name is in it).

use serde_json::{Value, json};
use std::path::{Path, PathBuf};

/// How many `other` modules are sent.
pub const OTHER_MOST: usize = 96;

/// Known trainers and cheat menus for the game (the launcher's catalogue and PortWatch's
/// list, 14.12, and the coordinator's CptnTrainer), as the stems of their files.
const TRAINERS: [&str; 9] = ["cptntrainer", "menyoodx12", "menyoo", "vimenu", "vise-menu", "larp-trainer", "larptrainer", "simpletrainer", "enhancednativetrainer"];
/// Words that make any file's name a trainer's.
const TRAINER_WORDS: [&str; 4] = ["trainer", "cheat", "modmenu", "mod_menu"];

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Modules {
    pub plugins: Vec<String>,
    pub flagged: Vec<String>,
    pub other: Vec<String>,
}

impl Modules {
    /// `modules`: `{plugins, flagged, other}` (server-core 61185d4 reads it so).
    pub fn to_json(&self) -> Value {
        json!({ "plugins": self.plugins, "flagged": self.flagged, "other": self.other })
    }
}

fn file_name(p: &Path) -> String {
    let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    live_copy_of(p, &name).unwrap_or(name)
}

/// Modmee's loader runs its core from a copy, `modmee_core\live_<number>.dll` (so that the core
/// can be rebuilt while the game runs): such a copy, byte for byte the `modmee_core.dll` beside
/// it, is told as that. Anything else of that name stays as it is (a menu put there is seen).
fn live_copy_of(p: &Path, name: &str) -> Option<String> {
    let lower = name.to_lowercase();
    let number = lower.strip_prefix("live_")?.strip_suffix(".dll")?;
    if number.is_empty() || !number.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let dir = p.parent()?;
    let original = dir.join("modmee_core.dll");
    let (copy, core) = (std::fs::read(p).ok()?, std::fs::read(&original).ok()?);
    (copy == core).then(|| "modmee_core.dll".to_owned())
}

/// In a `mods` or `plugins` folder, at any depth.
fn in_mods_folder(p: &Path) -> bool {
    p.parent().is_some_and(|d| d.components().any(|c| matches!(c.as_os_str().to_string_lossy().to_lowercase().as_str(), "mods" | "plugins")))
}

fn under(p: &Path, dir: Option<&Path>) -> bool {
    let Some(dir) = dir else { return false };
    let (p, dir) = (p.to_string_lossy().to_lowercase().replace('/', "\\"), dir.to_string_lossy().to_lowercase().replace('/', "\\"));
    let dir = dir.trim_end_matches('\\');
    !dir.is_empty() && p.starts_with(&format!("{dir}\\"))
}

/// Whether a file's name is a known trainer's or a cheat menu's.
pub fn is_trainer(name: &str) -> bool {
    let name = name.to_lowercase();
    let stem = name.rsplit_once('.').map_or(name.as_str(), |(s, _)| s);
    TRAINERS.contains(&stem) || TRAINER_WORDS.iter().any(|w| stem.contains(w))
}

/// The modules sorted out: `windows` is Windows' folder, `hook` ViceHook's (the mods).
pub fn classify(paths: &[PathBuf], windows: Option<&Path>, hook: Option<&Path>) -> Modules {
    let mut m = Modules::default();
    for p in paths {
        let name = file_name(p);
        if name.is_empty() {
            continue;
        }
        if is_trainer(&name) {
            m.flagged.push(name.clone());
        }
        let lower = name.to_lowercase();
        let plugin = under(p, hook) || in_mods_folder(p) || lower.ends_with(".asi") || lower == "vicehook.dll";
        if plugin {
            m.plugins.push(name);
        } else if !under(p, windows) && !is_trainer(&name) {
            // The game's folder too: a proxy DLL beside the exe is where a menu hides.
            m.other.push(name);
        }
    }
    for list in [&mut m.plugins, &mut m.flagged, &mut m.other] {
        list.sort_by_key(|n| n.to_lowercase());
        list.dedup_by_key(|n| n.to_lowercase());
    }
    m.other.truncate(OTHER_MOST);
    m
}

#[cfg(windows)]
mod sys {
    use std::ffi::c_void;
    use std::path::PathBuf;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetCurrentProcess() -> *mut c_void;
        fn K32EnumProcessModules(process: *mut c_void, out: *mut *mut c_void, size: u32, needed: *mut u32) -> i32;
        fn GetModuleFileNameW(module: *mut c_void, out: *mut u16, size: u32) -> u32;
        fn GetModuleHandleW(name: *const u16) -> *mut c_void;
        fn GetWindowsDirectoryW(out: *mut u16, size: u32) -> u32;
    }

    fn path_of(module: *mut c_void) -> Option<PathBuf> {
        let mut buf = vec![0u16; 1024];
        let len = unsafe { GetModuleFileNameW(module, buf.as_mut_ptr(), buf.len() as u32) } as usize;
        (len > 0 && len < buf.len()).then(|| PathBuf::from(String::from_utf16_lossy(&buf[..len])))
    }

    pub fn loaded() -> Vec<PathBuf> {
        let process = unsafe { GetCurrentProcess() };
        let mut mods: Vec<*mut c_void> = vec![std::ptr::null_mut(); 1024];
        let mut needed = 0u32;
        let size = (mods.len() * std::mem::size_of::<*mut c_void>()) as u32;
        if unsafe { K32EnumProcessModules(process, mods.as_mut_ptr(), size, &mut needed) } == 0 {
            return Vec::new();
        }
        let n = (needed as usize / std::mem::size_of::<*mut c_void>()).min(mods.len());
        mods[..n].iter().filter_map(|&m| path_of(m)).collect()
    }

    pub fn windows_dir() -> Option<PathBuf> {
        let mut buf = vec![0u16; 512];
        let len = unsafe { GetWindowsDirectoryW(buf.as_mut_ptr(), buf.len() as u32) } as usize;
        (len > 0 && len < buf.len()).then(|| PathBuf::from(String::from_utf16_lossy(&buf[..len])))
    }

    pub fn hook_dir() -> Option<PathBuf> {
        let name: Vec<u16> = "ViceHook.dll".encode_utf16().chain(Some(0)).collect();
        let m = unsafe { GetModuleHandleW(name.as_ptr()) };
        if m.is_null() {
            return None;
        }
        path_of(m).and_then(|p| p.parent().map(|d| d.to_path_buf()))
    }
}

/// VISE's live Luau scripts: `scripts\*.luau` beside `vise_core.dll` when `vise-luau.asi` runs
/// them (`scripts\lib`, `examples` and `.disabled` are not run).
pub fn luau_scripts(paths: &[PathBuf]) -> Vec<String> {
    let named = |n: &str| paths.iter().find(|p| file_name(p).eq_ignore_ascii_case(n));
    let (Some(core), Some(_)) = (named("vise_core.dll"), named("vise-luau.asi")) else { return Vec::new() };
    let Some(dir) = core.parent().map(|d| d.join("scripts")) else { return Vec::new() };
    let Ok(read) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut out: Vec<String> = read
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.to_lowercase().ends_with(".luau"))
        .collect();
    out.sort_by_key(|n| n.to_lowercase());
    out.truncate(32);
    out
}

/// A list said instead of what is loaded: multiprobe's (a probe has no game, no mods), never the
/// game's.
static STAND_IN: std::sync::OnceLock<Modules> = std::sync::OnceLock::new();

/// multiprobe: what it says is loaded (`--modules`, else the launcher's plain set).
pub fn stand_in(plugins: Vec<String>) {
    let _ = STAND_IN.set(Modules { plugins, ..Modules::default() });
}

/// What this process has loaded now (nothing off Windows).
pub fn now() -> Modules {
    if let Some(m) = STAND_IN.get() {
        return m.clone();
    }
    #[cfg(windows)]
    {
        let loaded = sys::loaded();
        let mut m = classify(&loaded, sys::windows_dir().as_deref(), sys::hook_dir().as_deref());
        for script in luau_scripts(&loaded) {
            if is_trainer(&script) {
                m.flagged.push(script.clone());
            }
            m.plugins.push(script);
        }
        m
    }
    #[cfg(not(windows))]
    {
        Modules::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plugins_trainers_and_the_rest_are_told_apart() {
        let p = |s: &str| PathBuf::from(s);
        let paths = [
            p(r"C:\Windows\System32\KERNEL32.DLL"),
            p(r"C:\Windows\System32\DriverStore\FileRepository\nv\nvwgf2umx.dll"),
            p(r"C:\Games\LA\runner\LinkoArts-VI.exe"),
            p(r"C:\Games\LA\runner\larp-image-b99f.dll"),
            p(r"C:\Games\LA\runner\winmm.dll"),
            p(r"C:\Games\LA\runner\mods\Achievements.dll"),
            p(r"C:\Games\LA\runner\plugins\vise-menu.asi"),
            p(r"C:\Games\LA\mods\ViceHook.dll"),
            p(r"C:\Games\LA\mods\Kerosene.asi"),
            p(r"C:\Games\LA\mods\Multi.asi"),
            p(r"C:\Games\LA\mods\MenyooDX12.dll"),
            p(r"C:\Users\Someone\AppData\Local\larp\mods\worldsmith.dll"),
            p(r"C:\Users\Someone\Downloads\CptnTrainer.dll"),
            p(r"C:\Program Files\Discord\DiscordHook64.dll"),
        ];
        let m = classify(&paths, Some(Path::new(r"C:\Windows")), Some(Path::new(r"C:\Games\LA\mods\")));
        assert_eq!(m.plugins, vec!["Achievements.dll", "Kerosene.asi", "MenyooDX12.dll", "Multi.asi", "ViceHook.dll", "vise-menu.asi", "worldsmith.dll"]);
        assert_eq!(m.flagged, vec!["CptnTrainer.dll", "MenyooDX12.dll", "vise-menu.asi"]);
        assert_eq!(
            m.other,
            vec!["DiscordHook64.dll", "larp-image-b99f.dll", "LinkoArts-VI.exe", "winmm.dll"],
            "the game's folder too (a proxy DLL there), nothing of Windows'"
        );
        let sent = m.to_json().to_string();
        assert!(sent.starts_with(r#"{"flagged":["CptnTrainer.dll","MenyooDX12.dll","vise-menu.asi"],"other":["#), "{sent}");
        assert!(!sent.contains("Someone") && !sent.contains("Windows"), "no folder");
        assert!(is_trainer("Menyoo.asi") && is_trainer("my_cheat_menu.dll") && !is_trainer("modmee.asi") && !is_trainer("vicemon.asi"));
    }

    #[test]
    fn modmees_live_copy_of_its_core_is_its_core() {
        let dir = std::env::temp_dir().join(format!("modmee-live-{}", std::process::id())).join("plugins").join("modmee_core");
        let _ = std::fs::create_dir_all(&dir);
        std::fs::write(dir.join("modmee_core.dll"), b"core").unwrap();
        std::fs::write(dir.join("live_161291203.dll"), b"core").unwrap();
        std::fs::write(dir.join("live_42.dll"), b"a menu").unwrap();
        let m = classify(&[dir.join("live_161291203.dll"), dir.join("live_42.dll")], None, None);
        assert_eq!(m.plugins, vec!["live_42.dll", "modmee_core.dll"], "the copy is the core, another file of that name is itself");
        let _ = std::fs::remove_dir_all(dir.parent().unwrap().parent().unwrap());
    }

    #[test]
    fn vises_live_luau_scripts_are_listed() {
        let root = std::env::temp_dir().join(format!("vise-scripts-{}", std::process::id()));
        let scripts = root.join("scripts");
        let _ = std::fs::create_dir_all(scripts.join("lib"));
        let _ = std::fs::create_dir_all(scripts.join(".disabled"));
        for f in ["freecam.luau", "perf_hud.luau", "notes.txt", "lib/game_ui.luau", ".disabled/god.luau"] {
            std::fs::write(scripts.join(f), "").unwrap();
        }
        let core = root.join("vise_core.dll");
        let luau = root.join("plugins").join("vise-luau.asi");
        assert_eq!(luau_scripts(&[core.clone(), luau]), vec!["freecam.luau", "perf_hud.luau"]);
        assert!(luau_scripts(&[core]).is_empty(), "no vise-luau: none run");
        let _ = std::fs::remove_dir_all(&root);
    }
}
