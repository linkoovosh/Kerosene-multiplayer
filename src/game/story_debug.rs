//! LinkoArts: a research aid for the online start (the prologue, the story's locks): with
//! `story_debug=1` in `Multi\settings.ini` the script threads the game runs are logged as they come
//! and go (every 5 s), and `Multi\debug.txt`, when it appears, is read as orders (one a line) and
//! deleted:
//!
//! * `threads` — every thread id now, and whether it is active;
//! * `terminate <id>` — `TERMINATE_THREAD`;
//! * `missionflag <0|1>` — `SET_MISSION_FLAG`;
//! * `storyoff <0|1>` — the story kept off as on an RP server (`crate::story`);
//! * `coords` — the player's place, heading, health, and the screen's fade;
//! * `tp <x> <y> [z]` — to a place, the ground found there (`perks_act`'s teleport);
//! * `hold <x> <y> <z> [heading°]` — put as the server's held teleport puts (`indoors`,
//!   `enter_act`: into rooms, the floor waited for);
//! * `script <name>` — whether a script of that name exists (`DOES_SCRIPT_WITH_NAME_HASH_EXIST`);
//! * `money` — the game's four balances (`wallet`); `setmoney <n>` — set as the server's would be;
//!   `setmoneyraw <cash> <bank> <stash>` — each as it is (the online base's money);
//! * `exit <id>` — `_REQUEST_THREAD_EXIT` (a thread asked to end itself);
//! * `save <n>` — `_QUEUE_SAVEGAME_OPERATION(n)`; `savestatus <n>` — `_GET_STATUS_OF_SAVEGAME_OPERATION`.
//!
//! The threads are logged with their script's name hash (`_GET_HASH_OF_THREAD`).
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
const GET_HASH_OF_THREAD: u64 = 0xCA4D_7C2F_8DB3_4762;
const REQUEST_THREAD_EXIT: u64 = 0xA852_9B93_821B_9BCE;
const QUEUE_SAVEGAME_OPERATION: u64 = 0x25B9_A814_D864_F969;
const GET_STATUS_OF_SAVEGAME_OPERATION: u64 = 0x086A_C7EA_E4F9_A5D4;
const DOES_SCRIPT_WITH_NAME_HASH_EXIST: u64 = 0x609D_7D7B_5CB1_768B;
const IS_SCREEN_FADED_IN: u64 = 0x0430_B50D_C806_5BD9;
const EVERY: Duration = Duration::from_secs(5);
// The RP checks (LinkoArts-RP-игра.md, section 8): natives.h's ids.
const CUFF_PED: u64 = 0x6918_2E8B_867E_FC85;
const UNCUFF_PED: u64 = 0x7078_03B0_98BF_90D3;
const IS_PED_CUFFED: u64 = 0x436E_F97A_8B1A_A64C;
const SET_ENABLE_HANDCUFFS: u64 = 0x2A9A_BD05_20E5_074A;
const ATTACH_ENTITY_TO_ENTITY: u64 = 0x54F8_6920_9464_42C7;
const DETACH_ENTITY: u64 = 0x4071_352C_9B32_1629;
const RESURRECT_PED: u64 = 0x7463_9FCA_8E43_717C;
const NETWORK_RESURRECT_LOCAL_PLAYER: u64 = 0x557C_5304_15DC_3B61;
const SET_MAX_WANTED_LEVEL: u64 = 0x11DC_91E6_D75B_42D3;
const SET_DISABLE_PLAYER_WANTED_LEVEL: u64 = 0xC6E0_04E4_798B_2EC7;
const SET_POLICE_IGNORE_PLAYER: u64 = 0x3CDC_5451_252F_7504;
const BLIP_ADD_FOR_COORDS: u64 = 0x0969_2FFD_AAB2_62AC;
const BLIP_ADD_FOR_RADIUS: u64 = 0x15C3_45EF_BC2E_D6F4;
const DOES_BLIP_EXIST: u64 = 0xBF7F_4C4E_327D_05E8;
const TASK_START_SCENARIO_IN_PLACE_HASH: u64 = 0xEDD6_EAB0_ADB4_ABC9;

// The test camera (`cam`), as the places' audit has it (`audit_act`).
const CREATE_CAMERA: u64 = 0x15B9_93B9_A832_0786;
const SET_CAM_ACTIVE: u64 = 0x9EC7_FF37_78D6_A435;
const RENDER_SCRIPT_CAMS: u64 = 0x1B6B_D1B0_CCD7_EE98;
const SET_CAM_COORD: u64 = 0x611B_6219_0611_82BE;
const POINT_CAM_AT_COORD: u64 = 0xE3C5_BF3D_6B74_C6CB;
const SET_CAM_FOV: u64 = 0x7726_2BD6_D899_91A6;
const DESTROY_CAM: u64 = 0x2802_AEBA_B198_1F49;
const KEROSENE_CAMERA: u64 = 0x0192_86A9;

/// The folder `debug.txt` is looked for in (`Multi\`), set at start.
pub(super) static DIR: OnceLock<PathBuf> = OnceLock::new();

#[derive(Default)]
pub(super) struct StoryDebug {
    next: Option<Instant>,
    next_threads: Option<Instant>,
    threads: Vec<u64>,
    /// "off on a server with accounts" said for this session.
    said_off: bool,
    /// The ped the RP checks act on (`nearest`).
    target: Entity,
    /// The test camera: its handle, and where it is and looks from the player (forward, right, up).
    cam: Option<(u64, [f32; 6])>,
}

/// A place `[forward, right, up]` metres from a player at `p` heading `h` (radians).
fn beside(p: [f32; 3], h: f32, [f, r, u]: [f32; 3]) -> [f32; 3] {
    let (sin, cos) = h.sin_cos();
    [p[0] - sin * f + cos * r, p[1] + cos * f + sin * r, p[2] + u]
}

/// Whether `debug.txt`'s orders may be obeyed: not on a server that keeps accounts.
pub(crate) fn orders_allowed(accounts: Option<crate::account::Accounts>) -> bool {
    accounts.is_none_or(|a| a == crate::account::Accounts::Off)
}

/// Which order may run: every one where orders are allowed; only the test runs' own under the test switch.
fn order_allowed_here(order: &str, hold_only: bool) -> bool {
    !hold_only || matches!(order, "hold" | "cam" | "lie" | "talk" | "buckets")
}

impl StoryDebug {
    /// The test camera put where it is asked for, by where the player stands now.
    unsafe fn aim(&self, hook: &Hook, ped: Entity) {
        let Some((cam, w)) = self.cam else { return };
        if !ped.valid() {
            return;
        }
        let (p, h) = unsafe { (coords(hook, ped), heading(hook, ped)) };
        let at = |v: [f32; 3]| {
            let [x, y, z] = beside(p, h, v).map(|v| u64::from(v.to_bits()));
            [x | y << 32, z]
        };
        let ([xy, z], [lxy, lz]) = (at([w[0], w[1], w[2]]), at([w[3], w[4], w[5]]));
        unsafe {
            call(hook, SET_CAM_COORD, &[cam, xy, z, 0]);
            call(hook, POINT_CAM_AT_COORD, &[cam, lxy, lz]);
            call(hook, SET_CAM_FOV, &[cam, u64::from(40.0f32.to_bits())]);
        }
    }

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

    /// A thread as `id:hash` (its script's name hash).
    unsafe fn named(hook: &Hook, id: u64) -> String {
        let hash = unsafe { cell(hook, GET_HASH_OF_THREAD, &[id]) } as u32;
        format!("{id}:{hash:08X}")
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
        // Research only: under LINKOARTS_TEST_ORDERS=1 debug.txt is read even with story_debug off
        // (session 1's city runs, with or without a server, 21.12), for the held teleport alone.
        let debug_on = CONFIG.get().is_some_and(|c| c.story_debug);
        let test = crate::places::test_orders();
        if !(debug_on || test) || self.next.is_some_and(|at| now < at) {
            return;
        }
        self.next = Some(now + Duration::from_millis(500));
        unsafe { self.aim(hook, ped) };
        // The threads as they come and go.
        if debug_on && self.next_threads.is_none_or(|at| now >= at) {
            self.next_threads = Some(now + EVERY);
            let ids = unsafe { Self::thread_ids(hook) };
            let new: Vec<u64> = ids.iter().copied().filter(|i| !self.threads.contains(i)).collect();
            let gone: Vec<u64> = self.threads.iter().copied().filter(|i| !ids.contains(i)).collect();
            if !new.is_empty() || !gone.is_empty() {
                let p = if ped.valid() { unsafe { coords(hook, ped) } } else { [0.0; 3] };
                let new: Vec<String> = new.iter().map(|i| unsafe { Self::named(hook, *i) }).collect();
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
        // Research only (`LINKOARTS_TEST_ORDERS=1`, never for players): on a server with accounts,
        // the held teleport alone (a test run moves to the city by it, 21.12); no other order.
        let hold_only = test && (!debug_on || !orders_allowed(accounts));
        if !orders_allowed(accounts) && !hold_only {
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
            if !order_allowed_here(order, hold_only) {
                log_line(hook, &format!("story_debug: {order}: off on a server with accounts (test orders: hold, cam, lie, talk)"));
                continue;
            }
            let args: Vec<&str> = words.collect();
            let num = |i: usize| args.get(i).and_then(|a| a.parse::<f64>().ok());
            let said = match order {
                "threads" => {
                    let ids = unsafe { Self::thread_ids(hook) };
                    let list: Vec<String> = ids
                        .iter()
                        .map(|i| {
                            let on = unsafe { cell(hook, IS_THREAD_ACTIVE, &[*i, 0]) } & 0xFF != 0;
                            format!("{}{}", unsafe { Self::named(hook, *i) }, if on { "" } else { "(off)" })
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
                "exit" => match num(0) {
                    Some(id) => {
                        unsafe { call(hook, REQUEST_THREAD_EXIT, &[id as u64]) };
                        format!("asked thread {id} to exit")
                    }
                    None => "exit <id>".into(),
                },
                "save" => {
                    let n = num(0).unwrap_or(0.0) as i64 as u64;
                    let ok = unsafe { cell(hook, QUEUE_SAVEGAME_OPERATION, &[n]) } & 0xFF != 0;
                    format!("savegame operation {n} queued: {ok}")
                }
                "savestatus" => {
                    let n = num(0).unwrap_or(0.0) as i64 as u64;
                    let status = unsafe { cell(hook, GET_STATUS_OF_SAVEGAME_OPERATION, &[n]) } as u32 as i32;
                    format!("savegame operation {n} status {status}")
                }
                "setmoneyraw" => match (num(0), num(1), num(2)) {
                    (Some(c), Some(b), Some(t)) => {
                        let cash = unsafe { wallet.set_cash(c as i64) };
                        let bank = unsafe { wallet.set_bank(b as i64) };
                        let stash = unsafe { wallet.set_stash(t as i64) };
                        format!("cash {cash:?} bank {bank:?} stash {stash:?}; now {:?}", unsafe { wallet.balances() })
                    }
                    _ => "setmoneyraw <cash> <bank> <stash>".into(),
                },
                // The story kept off as an RP server would (`crate::story`), with no server.
                "storyoff" => {
                    let off = num(0).unwrap_or(1.0) != 0.0;
                    crate::story::force(off);
                    format!("story off {off}")
                }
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
                "hold" => match (num(0), num(1), num(2)) {
                    (Some(x), Some(y), Some(z)) => {
                        let mut payload = serde_json::json!({ "p": [x, y, z], "hold": true, "name": "debug" });
                        if let Some(h) = num(3) {
                            payload["h"] = serde_json::json!(h);
                        }
                        format!("held teleport to ({x:.1}, {y:.1}, {z:.1}): {}", crate::indoors::hold(&payload))
                    }
                    _ => "hold <x> <y> <z> [heading]".into(),
                },
                // A camera held by the player, for a test run's pictures: `cam <forward> <right> <up>`
                // and the same three of what it looks at; `cam off`.
                "cam" => {
                    let w: Vec<f32> = args.iter().filter_map(|a| a.parse().ok()).filter(|v: &f32| v.is_finite()).collect();
                    match <[f32; 6]>::try_from(w) {
                        Ok(w) => {
                            let new = self.cam.is_none();
                            let cam = self.cam.map_or_else(|| unsafe { cell(hook, CREATE_CAMERA, &[KEROSENE_CAMERA, 0]) } & 0xFFFF_FFFF, |c| c.0);
                            if (cam as u32 as i32) < 0 {
                                "cam: the game made none".into()
                            } else {
                                self.cam = Some((cam, w));
                                unsafe {
                                    call(hook, SET_CAM_ACTIVE, &[cam, 1]);
                                    self.aim(hook, ped);
                                    if new {
                                        call(hook, RENDER_SCRIPT_CAMS, &[1, 0, 0, 1, 0, 0]);
                                    }
                                }
                                format!("cam {w:?}")
                            }
                        }
                        Err(_) => {
                            if let Some((cam, _)) = self.cam.take() {
                                unsafe {
                                    call(hook, SET_CAM_ACTIVE, &[cam, 0]);
                                    call(hook, DESTROY_CAM, &[cam, 0]);
                                    call(hook, RENDER_SCRIPT_CAMS, &[0, 0, 0, 1, 0, 0]);
                                }
                            }
                            "cam off".into()
                        }
                    }
                }
                "lie" => match num(0) {
                    Some(n) => format!("the next body is laid down so: {}", rp_act::lie_first(n as usize)),
                    None => "lie <0-4>".into(),
                },
                // Everybody near is heard for ten seconds: the microphones by their names, without a voice.
                "talk" => {
                    let till = Instant::now() + Duration::from_secs(10);
                    let uids: Vec<String> = shared.peers().into_iter().map(|p| p.0).collect();
                    for uid in &uids {
                        crate::talking::heard(uid, till);
                    }
                    format!("talk: {}", uids.len())
                }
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
                // LinkoArts, 22.12: every stack of the five money buckets; one written (hex bucket).
                "buckets" => format!("buckets: {:?}; seen {:?} {:?}", unsafe { wallet.all() }.map(|b| b.text().replace('\n', " ")), unsafe { wallet.balances() }, unsafe { wallet.bank_seen() }),
                "setstack" => match (args.first().and_then(|w| u32::from_str_radix(w, 16).ok()), num(1), num(2)) {
                    (Some(b), Some(k), Some(n)) => {
                        let done = unsafe { wallet.set_stack(b, k as usize, n as i64) };
                        format!("setstack {b:08X}[{k}] = {n}: {done:?}; HUD {}", unsafe { wallet.post_hud() })
                    }
                    _ => "setstack <bucket hex> <stack> <n>".into(),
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
                // ---- RP checks (LinkoArts-RP-игра.md, section 8) ----
                "nearest" => match unsafe { scan_managed(hook, id::GET_PED_NEARBY_PEDS, ped, Some((-1i64) as u64)) } {
                    Some(list) => {
                        let here = unsafe { coords(hook, ped) };
                        let best = list
                            .into_iter()
                            .filter(|e| e.valid() && *e != ped && unsafe { exists(hook, *e) })
                            .min_by(|a, b| {
                                apart(here, unsafe { coords(hook, *a) }).total_cmp(&apart(here, unsafe { coords(hook, *b) }))
                            });
                        match best {
                            Some(e) => {
                                self.target = e;
                                format!("target ped at {:.1} m", apart(here, unsafe { coords(hook, e) }))
                            }
                            None => "no ped near".into(),
                        }
                    }
                    None => "the nearby list could not be read".into(),
                },
                "cuff" | "uncuff" | "handcuffs" => {
                    let who = if args.first() == Some(&"npc") { self.target } else { ped };
                    let [a, b] = who.cells();
                    match order {
                        "cuff" => unsafe { call(hook, CUFF_PED, &[a, b]) },
                        "uncuff" => unsafe { call(hook, UNCUFF_PED, &[a, b]) },
                        _ => {
                            let on = args.last() != Some(&"off");
                            unsafe { call(hook, SET_ENABLE_HANDCUFFS, &[a, b, u64::from(on), 0]) }
                        }
                    };
                    let cuffed = unsafe { cell(hook, IS_PED_CUFFED, &[a, b]) } & 0xFF != 0;
                    format!("{order} {}: cuffed now {cuffed}", if who == ped { "me" } else { "npc" })
                }
                "attach" => {
                    let [a, b] = self.target.cells();
                    let [p, q] = ped.cells();
                    let [oxy, oz] = pack([0.0, 0.6, 0.4]);
                    let [rxy, rz] = pack([0.0, 0.0, 0.0]);
                    unsafe { call(hook, ATTACH_ENTITY_TO_ENTITY, &[a, b, p, q, 0, oxy, oz, rxy, rz, 0, 0, 0, 0, 2]) };
                    let t = unsafe { coords(hook, self.target) };
                    format!("attached the npc; it is at ({:.1}, {:.1}, {:.1})", t[0], t[1], t[2])
                }
                "detach" => {
                    let [a, b] = self.target.cells();
                    unsafe { call(hook, DETACH_ENTITY, &[a, b, 1, 1]) };
                    "detached".into()
                }
                "die" => {
                    unsafe { set_health(hook, ped, 0) };
                    format!("health set 0; dead {}", unsafe { dead_or_dying(hook, ped) })
                }
                "resurrect" => {
                    let [a, b] = ped.cells();
                    unsafe { call(hook, RESURRECT_PED, &[a, b]) };
                    unsafe { set_health(hook, ped, 200) };
                    format!("RESURRECT_PED; dead {} health {}", unsafe { dead_or_dying(hook, ped) }, unsafe { health(hook, ped) })
                }
                "netresurrect" => {
                    let p = unsafe { coords(hook, ped) };
                    let [xy, z] = pack(p);
                    let h = unsafe { heading(hook, ped) };
                    unsafe { call(hook, NETWORK_RESURRECT_LOCAL_PLAYER, &[xy, z, u64::from(h.to_bits()), 0, 0, 0, 0, 0]) };
                    format!("NETWORK_RESURRECT_LOCAL_PLAYER; dead {} health {}", unsafe { dead_or_dying(hook, ped) }, unsafe { health(hook, ped) })
                }
                "neverwanted" => {
                    let on = args.first() != Some(&"off");
                    let [a, b] = ped.cells();
                    unsafe {
                        call(hook, SET_MAX_WANTED_LEVEL, &[if on { 0 } else { 5 }]);
                        if on {
                            call(hook, id::CLEAR_PLAYER_WANTED_LEVEL, &[a, b]);
                        }
                        call(hook, SET_DISABLE_PLAYER_WANTED_LEVEL, &[a, b, u64::from(on)]);
                        call(hook, SET_POLICE_IGNORE_PLAYER, &[a, b, u64::from(on)]);
                    }
                    format!("never wanted {on}; stars now {}", unsafe { stars(hook) })
                }
                "wanted" => {
                    let [a, b] = ped.cells();
                    unsafe { call(hook, id::VI_RAISE_PLAYER_WANTED_LEVEL, &[a, b, num(0).unwrap_or(2.0) as u64]) };
                    format!("stars now {}", unsafe { stars(hook) })
                }
                "blip" => {
                    let p = unsafe { coords(hook, ped) };
                    let [xy, z] = pack(p);
                    let style = u64::from(crate::model::joaat(args.get(1).copied().unwrap_or("blip_style_store")));
                    let id = match num(0) {
                        Some(r) if r > 0.0 => unsafe { cell(hook, BLIP_ADD_FOR_RADIUS, &[style, xy, z, u64::from((r as f32).to_bits()), 0]) },
                        _ => unsafe { cell(hook, BLIP_ADD_FOR_COORDS, &[style, xy, z]) },
                    } as u32;
                    let there = unsafe { cell(hook, DOES_BLIP_EXIST, &[u64::from(id)]) } & 0xFF != 0;
                    format!("blip {id} exists {there}")
                }
                "scenario" => match args.first() {
                    Some(name) => {
                        let who = if args.get(1) == Some(&"npc") { self.target } else { ped };
                        let [a, b] = who.cells();
                        let h = u64::from(crate::model::joaat(name));
                        unsafe { call(hook, TASK_START_SCENARIO_IN_PLACE_HASH, &[a, b, h, (-1i64) as u64, 1, 0, u64::from((-1.0f32).to_bits()), 0]) };
                        format!("scenario {name} started")
                    }
                    None => "scenario <name> [npc]".into(),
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
        // On a server with accounts under LINKOARTS_TEST_ORDERS=1: the held teleport only.
        assert!(order_allowed_here("hold", true) && order_allowed_here("cam", true) && order_allowed_here("lie", true));
        let near = |a: [f32; 3], b: [f32; 3]| a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-5);
        assert!(near(beside([1.0, 2.0, 3.0], 0.0, [2.0, 0.5, 1.0]), [1.5, 4.0, 4.0]), "north: forward is y, right is x");
        assert!(near(beside([0.0; 3], std::f32::consts::FRAC_PI_2, [2.0, 0.5, 0.0]), [-2.0, 0.5, 0.0]), "west");
        assert!(!order_allowed_here("tp", true) && !order_allowed_here("threads", true));
        assert!(order_allowed_here("tp", false));
        assert!(orders_allowed(Some(Accounts::Off)), "a host's own server");
        assert!(!orders_allowed(Some(Accounts::Optional)));
        assert!(!orders_allowed(Some(Accounts::Required)));
    }
}
