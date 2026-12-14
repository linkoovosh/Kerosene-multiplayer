//! LinkoArts: what is loaded in the game's process, for a server that lets in only our mods
//! (the owner, 14.12: «на наших серверах никаких чит-меню»). Sent as `hello.modules`:
//!
//! * `plugins` — ViceHook and everything loaded from its folder (`mods\`), and any `.asi`
//!   wherever it came from: what the server's allow list judges (`forbidden_mods`);
//! * `flagged` — known trainers and cheat menus, by their file's name, wherever they are;
//! * `other` — the rest that is not Windows' own nor the game's (overlays, drivers' layers:
//!   Discord, Steam, RivaTuner…), for the server's log only, at most [`OTHER_MOST`].
//!
//! File names only, lower case: no folder (a player's user name is in it).

use serde_json::{Value, json};
use std::path::{Path, PathBuf};

/// How many `other` modules are sent.
pub const OTHER_MOST: usize = 48;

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
    pub fn to_json(&self) -> Value {
        json!({ "plugins": self.plugins, "flagged": self.flagged, "other": self.other })
    }
}

fn file_name(p: &Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default()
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

/// The modules sorted out: `windows` is Windows' folder, `game` the game's (the runner and its
/// own DLLs), `hook` ViceHook's (the mods).
pub fn classify(paths: &[PathBuf], windows: Option<&Path>, game: Option<&Path>, hook: Option<&Path>) -> Modules {
    let mut m = Modules::default();
    for p in paths {
        let name = file_name(p);
        if name.is_empty() {
            continue;
        }
        if is_trainer(&name) {
            m.flagged.push(name.clone());
        }
        let plugin = under(p, hook) || name.ends_with(".asi") || name == "vicehook.dll";
        if plugin {
            m.plugins.push(name);
        } else if !under(p, windows) && !under(p, game) && !is_trainer(&name) {
            m.other.push(name);
        }
    }
    for list in [&mut m.plugins, &mut m.flagged, &mut m.other] {
        list.sort();
        list.dedup();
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

    /// The folder of the process's exe (the game's runner).
    pub fn game_dir() -> Option<PathBuf> {
        path_of(std::ptr::null_mut()).and_then(|p| p.parent().map(|d| d.to_path_buf()))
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

/// What this process has loaded now (nothing off Windows).
pub fn now() -> Modules {
    #[cfg(windows)]
    {
        classify(&sys::loaded(), sys::windows_dir().as_deref(), sys::game_dir().as_deref(), sys::hook_dir().as_deref())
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
            p(r"C:\Games\LA\mods\ViceHook.dll"),
            p(r"C:\Games\LA\mods\Kerosene.asi"),
            p(r"C:\Games\LA\mods\Multi.asi"),
            p(r"C:\Games\LA\mods\vise_core.dll"),
            p(r"C:\Users\Someone\Downloads\CptnTrainer.dll"),
            p(r"C:\Games\LA\runner\VImenu.asi"),
            p(r"C:\Program Files\Discord\DiscordHook64.dll"),
        ];
        let m = classify(&paths, Some(Path::new(r"C:\Windows")), Some(Path::new(r"C:\Games\LA\runner")), Some(Path::new(r"C:\Games\LA\mods\")));
        assert_eq!(m.plugins, vec!["kerosene.asi", "multi.asi", "vicehook.dll", "vimenu.asi", "vise_core.dll"]);
        assert_eq!(m.flagged, vec!["cptntrainer.dll", "vimenu.asi"]);
        assert_eq!(m.other, vec!["discordhook64.dll"], "no folder, nothing of Windows' or the game's");
        assert!(!m.to_json().to_string().contains("Someone"), "no user name goes out");
        assert!(is_trainer("Menyoo.asi") && is_trainer("my_cheat_menu.dll") && !is_trainer("modmee.asi") && !is_trainer("vicemon.asi"));
    }
}
