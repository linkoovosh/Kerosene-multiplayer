//! LinkoArts: on a server whose locks include `menu` (the owner, 14.12: no cheat menus on our
//! servers) ViceHook's console (`) and its plugin reload (Insert) have no key for the session:
//! `setHookKey(which, 0)`. ViceHook keeps the keys in ViceHook.ini, so the ones taken away are
//! written to `Multi\hookkeys.ini` first and given back on leaving, or at the next start when
//! the game did not get that far.

use super::*;
use std::path::Path;

type FnGetHookKey = unsafe extern "system" fn(i32) -> i32;
type FnSetHookKey = unsafe extern "system" fn(i32, i32) -> i32;

const CONSOLE: i32 = 0;
const RELOAD: i32 = 1;
const FILE: &str = "hookkeys.ini";

pub(super) struct HookKeys {
    get: Option<FnGetHookKey>,
    set: Option<FnSetHookKey>,
    file: Option<PathBuf>,
    /// The keys taken away (console, reload), while they are.
    taken: Option<(i32, i32)>,
    said_missing: bool,
}

/// `console=<vk>`, `reload=<vk>`.
fn parse(text: &str) -> Option<(i32, i32)> {
    let get = |k: &str| text.lines().find_map(|l| l.trim().strip_prefix(&format!("{k}="))).and_then(|v| v.trim().parse::<i32>().ok());
    Some((get("console")?, get("reload")?))
}

impl HookKeys {
    /// ViceHook's exports, and the keys a session that ended badly left taken: given back.
    pub(super) unsafe fn new(hook: &Hook, folder: Option<&Path>) -> HookKeys {
        let name: Vec<u16> = "ViceHook.dll".encode_utf16().chain(Some(0)).collect();
        let module = unsafe { GetModuleHandleW(name.as_ptr()) };
        let find = |n: &str| -> *const c_void {
            if module.is_null() {
                return std::ptr::null();
            }
            let n = CString::new(n).unwrap_or_default();
            unsafe { GetProcAddress(module, n.as_ptr() as *const u8) as *const c_void }
        };
        let (g, s) = (find("getHookKey"), find("setHookKey"));
        let keys = HookKeys {
            get: (!g.is_null()).then(|| unsafe { std::mem::transmute::<*const c_void, FnGetHookKey>(g) }),
            set: (!s.is_null()).then(|| unsafe { std::mem::transmute::<*const c_void, FnSetHookKey>(s) }),
            file: folder.map(|f| f.join(FILE)),
            taken: None,
            said_missing: false,
        };
        if let (Some(file), Some(set)) = (&keys.file, keys.set)
            && let Some((console, reload)) = std::fs::read_to_string(file).ok().as_deref().and_then(parse)
        {
            unsafe {
                set(CONSOLE, console);
                set(RELOAD, reload);
            }
            let _ = std::fs::remove_file(file);
            log_line(hook, &format!("hook keys: given back from the last session (console {console}, reload {reload})"));
        }
        keys
    }

    /// Once a pass: taken away while `locked`, given back when not.
    pub(super) unsafe fn tick(&mut self, hook: &Hook, locked: bool) {
        let (Some(get), Some(set)) = (self.get, self.set) else {
            if locked && !self.said_missing {
                self.said_missing = true;
                log_line(hook, "hook keys: this ViceHook (older than 0.3.3) cannot take its console's key away");
            }
            return;
        };
        match (locked, self.taken) {
            (true, None) => {
                let (console, reload) = unsafe { (get(CONSOLE), get(RELOAD)) };
                if let Some(file) = &self.file {
                    let _ = std::fs::write(file, format!("console={console}\nreload={reload}\n"));
                }
                unsafe {
                    set(CONSOLE, 0);
                    set(RELOAD, 0);
                }
                self.taken = Some((console, reload));
                log_line(hook, "hook keys: ViceHook's console and plugin reload are off on this server");
            }
            (false, Some((console, reload))) => {
                unsafe {
                    set(CONSOLE, console);
                    set(RELOAD, reload);
                }
                if let Some(file) = &self.file {
                    let _ = std::fs::remove_file(file);
                }
                self.taken = None;
                log_line(hook, "hook keys: ViceHook's console and plugin reload are back");
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_kept_keys_are_read() {
        assert_eq!(super::parse("console=192\nreload=45\n"), Some((192, 45)));
        assert_eq!(super::parse("console=0\nreload=0"), Some((0, 0)));
        assert_eq!(super::parse("console=x\n"), None);
    }
}
