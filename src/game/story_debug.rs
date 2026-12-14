//! LinkoArts: a research aid for the online start (the prologue, the story's locks): with
//! `story_debug=1` in `Multi\settings.ini` the script threads the game runs are logged as they come
//! and go (every 5 s), and `Multi\debug.txt`, when it appears, is read as orders (one a line) and
//! deleted:
//!
//! * `threads` — every thread id now, and whether it is active;
//! * `terminate <id>` — `TERMINATE_THREAD`;
//! * `missionflag <0|1>` — `SET_MISSION_FLAG`;
//! * `coords` — the player's place, heading, health, and the screen's fade;
//! * `tp <x> <y> [z]` — to a place, the ground found there (`perks_act`'s teleport);
//! * `script <name>` — whether a script of that name exists (`DOES_SCRIPT_WITH_NAME_HASH_EXIST`);
//! * `money` — the game's four balances (`wallet`); `setmoney <n>` — set as the server's would be.
//!
//! Off by default: nothing here runs on a player's game. On a server with accounts (the official
//! one) the orders are never obeyed, whatever settings.ini says: they would get round F5's locks
//! (a free teleport) and the server's money. Only in single player and on a host's own server.

use super::*;

const SCRIPT_THREAD_ITERATOR_RESET: u64 = 0x2327_97B2_C6C7_D147;
const SCRIPT_THREAD_ITERATOR_GET_NEXT_THREAD_ID: u64 = 0x817C_8283_C31C_04E9;
const IS_THREAD_ACTIVE: u64 = 0x2705_9BE8_B916_51C9;
const TERMINATE_THREAD: u64 = 0xBF15_E5AD_7812_AD51;
const SET_MISSION_FLAG: u64 = 0xA57D_0A7C_46C5_70F5;
const DOES_SCRIPT_WITH_NAME_HASH_EXIST: u64 = 0x609D_7D7B_5CB1_768B;
const IS_SCREEN_FADED_IN: u64 = 0x0430_B50D_C806_5BD9;
const EVERY: Duration = Duration::from_secs(5);

/// The folder `debug.txt` is looked for in (`Multi\`), set at start.
pub(super) static DIR: OnceLock<PathBuf> = OnceLock::new();

#[derive(Default)]
pub(super) struct StoryDebug {
    next: Option<Instant>,
    next_threads: Option<Instant>,
    threads: Vec<u64>,
    /// "off on a server with accounts" said for this session.
    said_off: bool,
}

/// Whether `debug.txt`'s orders may be obeyed: not on a server that keeps accounts.
pub(crate) fn orders_allowed(accounts: Option<crate::account::Accounts>) -> bool {
    accounts.is_none_or(|a| a == crate::account::Accounts::Off)
}

impl StoryDebug {
    unsafe fn thread_ids(hook: &Hook) -> Vec<u64> {
        let mut ids = Vec::new();
        unsafe { call(hook, SCRIPT_THREAD_ITERATOR_RESET, &[]) };
        for _ in 0..512 {
            let id = unsafe { cell(hook, SCRIPT_THREAD_ITERATOR_GET_NEXT_THREAD_ID, &[]) } as u32 as u64;
            if id == 0 {
                break;
            }
            ids.push(id);
        }
        ids
    }

    pub(super) unsafe fn tick(
        &mut self,
        hook: &Hook,
        shared: &Shared,
        perks: &mut perks_act::PerksAct,
        wallet: &mut wallet::Wallet,
        ped: Entity,
        now: Instant,
    ) {
        if !CONFIG.get().is_some_and(|c| c.story_debug) || self.next.is_some_and(|at| now < at) {
            return;
        }
        self.next = Some(now + Duration::from_millis(500));
        // The threads as they come and go.
        if self.next_threads.is_none_or(|at| now >= at) {
            self.next_threads = Some(now + EVERY);
            let ids = unsafe { Self::thread_ids(hook) };
            let new: Vec<u64> = ids.iter().copied().filter(|i| !self.threads.contains(i)).collect();
            let gone: Vec<u64> = self.threads.iter().copied().filter(|i| !ids.contains(i)).collect();
            if !new.is_empty() || !gone.is_empty() {
                let p = if ped.valid() { unsafe { coords(hook, ped) } } else { [0.0; 3] };
                log_line(
                    hook,
                    &format!(
                        "story: {} threads; new {:?}; gone {:?}; player at ({:.0}, {:.0}, {:.0})",
                        ids.len(),
                        new,
                        gone,
                        p[0],
                        p[1],
                        p[2]
                    ),
                );
            }
            self.threads = ids;
        }
        let Some(file) = DIR.get().map(|d| d.join("debug.txt")) else { return };
        let Ok(text) = std::fs::read_to_string(&file) else { return };
        let _ = std::fs::remove_file(&file);
        let accounts = shared.status().account.welcome.as_ref().map(|w| w.accounts);
        if !orders_allowed(accounts) {
            if !self.said_off {
                self.said_off = true;
                log_line(hook, "story_debug: off on a server with accounts");
            }
            return;
        }
        self.said_off = false;
        for line in text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')) {
            let mut words = line.split_whitespace();
            let order = words.next().unwrap_or_default();
            let args: Vec<&str> = words.collect();
            let num = |i: usize| args.get(i).and_then(|a| a.parse::<f64>().ok());
            let said = match order {
                "threads" => {
                    let ids = unsafe { Self::thread_ids(hook) };
                    let list: Vec<String> = ids
                        .iter()
                        .map(|i| {
                            let on = unsafe { cell(hook, IS_THREAD_ACTIVE, &[*i, 0]) } & 0xFF != 0;
                            format!("{i}{}", if on { "" } else { "(off)" })
                        })
                        .collect();
                    format!("{} threads: {}", ids.len(), list.join(" "))
                }
                "terminate" => match num(0) {
                    Some(id) => {
                        unsafe { call(hook, TERMINATE_THREAD, &[id as u64]) };
                        format!("terminated thread {id}")
                    }
                    None => "terminate <id>".into(),
                },
                "missionflag" => {
                    let on = num(0).unwrap_or(0.0) != 0.0;
                    unsafe { call(hook, SET_MISSION_FLAG, &[u64::from(on)]) };
                    format!("mission flag {on}")
                }
                "coords" => {
                    let p = unsafe { coords(hook, ped) };
                    let faded_in = unsafe { cell(hook, IS_SCREEN_FADED_IN, &[]) } & 0xFF != 0;
                    format!(
                        "player at ({:.1}, {:.1}, {:.1}) heading {:.2} health {} dead {} faded in {faded_in}",
                        p[0],
                        p[1],
                        p[2],
                        unsafe { heading(hook, ped) },
                        unsafe { health(hook, ped) },
                        unsafe { dead_or_dying(hook, ped) }
                    )
                }
                "tp" => match (num(0), num(1)) {
                    (Some(x), Some(y)) => {
                        let z = num(2).unwrap_or(0.0) as f32;
                        let ok = unsafe { perks.restore_place(hook, ped, [x as f32, y as f32, z], z != 0.0, None, now) };
                        format!("teleport to ({x:.0}, {y:.0}): {}", if ok { "started" } else { "busy" })
                    }
                    _ => "tp <x> <y> [z]".into(),
                },
                "script" => match args.first() {
                    Some(name) => {
                        let hash = u64::from(crate::model::joaat(name));
                        let there = unsafe { cell(hook, DOES_SCRIPT_WITH_NAME_HASH_EXIST, &[hash]) } & 0xFF != 0;
                        format!("script {name} (0x{hash:08X}) exists: {there}")
                    }
                    None => "script <name>".into(),
                },
                "money" => match unsafe { wallet.balances() } {
                    Some(b) => format!("money: cash {} bank {} stash {} total {}", b.cash, b.bank, b.stash, b.total),
                    None => format!("money: no wallet ({})", wallet.why()),
                },
                "setmoney" => match num(0) {
                    Some(n) => {
                        let (pocket, _) = crate::money::split(n as i64);
                        let cash = unsafe { wallet.set_cash(pocket) };
                        let bank = cash.map(|c| unsafe { wallet.set_bank((n as i64 - c).max(0)) });
                        format!("setmoney {n}: cash {cash:?} bank {bank:?}; now {:?}", unsafe { wallet.balances() })
                    }
                    None => "setmoney <n>".into(),
                },
                other => format!("unknown order {other}"),
            };
            log_line(hook, &format!("story: {line} -> {said}"));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::account::Accounts;

    #[test]
    fn the_orders_are_never_obeyed_on_a_server_with_accounts() {
        assert!(orders_allowed(None), "single player, or a server that greets nobody");
        assert!(orders_allowed(Some(Accounts::Off)), "a host's own server");
        assert!(!orders_allowed(Some(Accounts::Optional)));
        assert!(!orders_allowed(Some(Accounts::Required)));
    }
}
