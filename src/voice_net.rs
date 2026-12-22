//! LinkoArts: the RP voice at work (the owner, 22.12): its connection to the server, the
//! microphone, the codec and the mix, on threads of their own; the fiber only hands over where the
//! voices are (`game::voice_act`) and draws.
//!
//! - The game connection asks for a ticket (`voice_ticket`); the server's `voice {ticket}` opens a
//!   second WebSocket, `<node>/voice?t=…`, binary frames only for the sound (`crate::voice`). If it
//!   is refused, the game goes on without voice and F10 says why (`why_code`).
//! - The microphone (or, for a test run, `LINKOARTS_VOICE_FILE`, a WAV file) is read in 40 ms
//!   frames, sent as Opus at 24 kbit/s while the talk key is held (or, in «always» mode, while the
//!   gate hears a voice). Off until the player turns it on. Not while knocked out.
//! - Each voice heard plays from its own buffer, placed where its player stands (`Place`), or
//!   through the phone.
//! - Nothing is recorded or written to disk but the settings (`voice_settings.ini`) and F10's
//!   quick file (`voice.ini`: the level and who talks).

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::mpsc::{Receiver, SyncSender, TrySendError, sync_channel};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::voice::{self, CallState, Device, Effect, FRAME, Gate, Incoming, Jitter, Pop, Range, Settings};

/// Where a voice is for this player: loudness, the two sides, the muffle (`crate::voice::muffle`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Place {
    pub gain: f32,
    pub l: f32,
    pub r: f32,
    pub low_pass: Option<f32>,
}

impl Default for Place {
    /// A voice whose player is not drawn here (too far for the game to stream them): the server
    /// sent it, so it is in range; played softly from the front.
    fn default() -> Place {
        Place { gain: 0.35, l: std::f32::consts::FRAC_1_SQRT_2, r: std::f32::consts::FRAC_1_SQRT_2, low_pass: None }
    }
}

struct Slot {
    uid: String,
    name: String,
    jitter: Jitter,
    phone: bool,
    last: Instant,
}

#[derive(Default)]
struct Rt {
    dir: Option<PathBuf>,
    settings: Settings,
    /// `off`, `connecting`, `ready`, `refused`, `error`.
    state: &'static str,
    why_code: String,
    node: String,
    /// The ticket last asked for, and how many tries failed in a row (they wait longer each time).
    asked: Option<Instant>,
    failures: u32,
    /// Each connection's number: an older one's thread sees it is not current and ends.
    epoch: u64,
    up: Option<SyncSender<Vec<u8>>>,
    slots: HashMap<u16, Slot>,
    /// The test of «hear yourself»: Opus frames straight from the microphone.
    test: bool,
    echo: VecDeque<Vec<u8>>,
    names: HashMap<String, String>,
    places: HashMap<String, Place>,
    muted: HashSet<String>,
    down: bool,
    talking: bool,
    level: f32,
    call: CallState,
    devices: Vec<Device>,
    in_missing: bool,
    out_missing: bool,
    threads: bool,
    /// The server has no voice (`welcome.rp.parts_off`, or `voice_off` to a ticket): no ticket is
    /// asked for again until the next connection to a server.
    disabled: bool,
    /// When `voice.ini` was last written, and whether its last write was the quiet one.
    ini_at: Option<Instant>,
    ini_quiet: bool,
}

static RT: Mutex<Option<Rt>> = Mutex::new(None);

fn rt<T>(f: impl FnOnce(&mut Rt) -> T) -> T {
    let mut lock = RT.lock().unwrap_or_else(|e| e.into_inner());
    let r = lock.get_or_insert_with(|| Rt { state: "off", ..Default::default() });
    f(r)
}

/// How long the slot of a voice that stopped is kept (its buffer and name).
const SLOT_LIFE: Duration = Duration::from_secs(10);

// ---- From the rest of the mod --------------------------------------------------------------------

/// The `Multi` folder (from `crate::live`): the settings are read from it once.
pub fn set_dir(dir: &std::path::Path) {
    rt(|r| {
        if r.dir.is_none() {
            r.dir = Some(dir.to_path_buf());
            if let Ok(text) = std::fs::read_to_string(dir.join("voice_settings.ini")) {
                r.settings = Settings::from_ini(&text);
            }
        }
    });
}

/// The node the game connection is to (`crate::net`): the voice's is beside it.
pub fn set_node(url: &str) {
    rt(|r| {
        if r.node != url {
            r.node = url.trim_end_matches('/').to_string();
            r.failures = 0;
        }
        r.disabled = false;
    });
}

/// Not on an RP server (any more): no voice connection, no call.
pub fn off() {
    rt(|r| {
        if r.state != "off" || r.call.live() {
            r.epoch += 1;
            r.state = "off";
            r.why_code = "no_server".into();
            r.up = None;
            r.slots.clear();
            r.call = CallState::default();
            r.asked = None;
            r.failures = 0;
        }
    });
}

/// Asks the server for a ticket when there is no voice connection (each failure waits longer:
/// 5 s, 10 s … at most a minute).
pub fn ask_ticket(now: Instant) {
    if rt(|r| r.wants_ticket(now)) {
        crate::rp::send_soon("voice_ticket", json!({}));
    }
}

/// The server's `voice {ticket, path}`: the voice connection opens.
pub fn ticket(payload: &Value) {
    let t = payload.get("ticket").and_then(Value::as_str).unwrap_or_default().to_string();
    let path = payload.get("path").and_then(Value::as_str).unwrap_or("/voice").to_string();
    let start = rt(|r| {
        if r.node.is_empty() || t.is_empty() {
            return None;
        }
        r.epoch += 1;
        r.state = "connecting";
        r.why_code.clear();
        Some((r.epoch, format!("{}{}?t={}", r.node, path, t)))
    });
    if let Some((epoch, url)) = start {
        start_threads();
        std::thread::Builder::new().name("linkoarts-voice-net".into()).spawn(move || net(epoch, url)).ok();
    }
}

/// The server's greeting: `rp.parts_off` with `voice` turns the voice off for this connection.
pub fn welcome(payload: &Value) {
    rt(|r| r.welcome(payload));
}

impl Rt {
    fn wants_ticket(&mut self, now: Instant) -> bool {
        if self.disabled || matches!(self.state, "connecting" | "ready") {
            return false;
        }
        let wait = Duration::from_secs((5u64 << self.failures.min(4)).min(60));
        if self.asked.is_some_and(|t| now.saturating_duration_since(t) < wait) {
            return false;
        }
        self.asked = Some(now);
        true
    }

    fn welcome(&mut self, payload: &Value) {
        let off = payload
            .pointer("/rp/parts_off")
            .and_then(Value::as_array)
            .is_some_and(|a| a.iter().any(|p| p.as_str() == Some("voice")));
        self.disabled = off;
        if off {
            self.epoch += 1;
            self.state = "off";
            self.why_code = "voice_off".into();
            self.up = None;
            self.slots.clear();
        }
    }

    fn ticket_refused(&mut self, code: &str) {
        if code == "voice_off" {
            // Turned off on this server: not asked again, no error, `why_code=voice_off`.
            self.disabled = true;
            self.state = "off";
        } else {
            self.state = "refused";
            self.failures += 1;
        }
        self.why_code = code.to_string();
    }
}

/// A refusal of the server's to an op of the voice's (`error {op, code}`); whether it was one.
pub fn refused(payload: &Value) -> bool {
    let op = payload.get("op").and_then(Value::as_str).unwrap_or_default();
    let code = payload.get("code").and_then(Value::as_str).unwrap_or_default();
    match op {
        "voice_ticket" => rt(|r| r.ticket_refused(code)),
        "voice_call" => rt(|r| r.call.refused(code)),
        "voice_call_answer" | "voice_call_decline" | "voice_call_hangup" => {}
        _ => return false,
    }
    true
}

/// The server's `voice_call {id, state, number, why?}`.
pub fn call_told(payload: &Value) {
    let id = payload.get("id").and_then(Value::as_u64).unwrap_or(0);
    let text = |k: &str| payload.get(k).and_then(Value::as_str).unwrap_or_default().to_string();
    rt(|r| r.call.told(id, &text("state"), &text("number"), &text("why"), Instant::now()));
}

/// F10's order (`command.ini`): done at once, without the server; a call goes on in `call_state`.
pub fn order(cmd: &str, fields: &[(String, String)]) -> Result<(), String> {
    let editor = fields
        .iter()
        .find(|(k, _)| k == "editor")
        .map(|(_, v)| crate::config::key_code(v))
        .filter(|k| *k != 0)
        .unwrap_or(0x24);
    let effect = rt(|r| {
        let mut s = r.settings.clone();
        let e = voice::order(&mut s, cmd, fields, editor, &r.devices)?;
        if s != r.settings {
            r.settings = s;
            if let Some(dir) = &r.dir {
                let _ = std::fs::write(dir.join("voice_settings.ini"), r.settings.to_ini());
            }
        }
        Ok::<Effect, &'static str>(e)
    })
    .map_err(str::to_string)?;
    let answer = matches!(effect, Effect::Answer(_));
    match effect {
        Effect::Saved | Effect::CallKey => {}
        Effect::Test(on) => {
            rt(|r| {
                r.test = on;
                r.echo.clear();
            });
            // «Hear yourself» works without a server: the sound's threads start for it.
            if on {
                start_threads();
            }
        }
        Effect::Mute(uid, on) => rt(|r| {
            if on {
                r.muted.insert(uid);
            } else {
                r.muted.remove(&uid);
            }
        }),
        Effect::Call(number) => {
            if !crate::rp::is_rp() || rt(|r| r.disabled) {
                return Err("voice_off".into());
            }
            rt(|r| {
                r.call = CallState::default();
                r.call.state = "dialing".into();
                r.call.number = number.clone();
            });
            crate::rp::send_soon("voice_call", json!({ "number": number }));
        }
        Effect::Answer(id) | Effect::Decline(id) => {
            if rt(|r| !(r.call.ringing_in() && r.call.id == id)) {
                return Err("no_call".into());
            }
            let op = if answer { "voice_call_answer" } else { "voice_call_decline" };
            crate::rp::send_soon(op, json!({ "id": id }));
        }
        Effect::Hangup => {
            if !rt(|r| r.call.live()) {
                return Err("no_call".into());
            }
            crate::rp::send_soon("voice_call_hangup", json!({}));
        }
    }
    Ok(())
}

// ---- For the fiber (`game::voice_act`) -----------------------------------------------------------

/// The uids of the voices heard now (their places are wanted) and of the players by their names.
pub fn heard_uids() -> Vec<String> {
    rt(|r| r.slots.values().filter(|s| !s.phone && !s.uid.is_empty()).map(|s| s.uid.clone()).collect())
}

pub fn set_places(places: HashMap<String, Place>) {
    rt(|r| r.places = places);
}

/// The lobby's players as the game draws them: a uid for each name (`status.ini`'s `[player]`).
pub fn set_names(names: impl Iterator<Item = (String, String)>) {
    rt(|r| {
        for (uid, name) in names {
            r.names.insert(uid, name);
        }
    });
}

pub fn uid_of(name: &str) -> Option<String> {
    rt(|r| r.names.iter().find(|(_, n)| n.as_str() == name).map(|(u, _)| u.clone()))
}

pub fn set_down(down: bool) {
    rt(|r| r.down = down);
}

/// What the player says now, if they talk (for the line on the screen).
pub fn talking() -> Option<Range> {
    rt(|r| (r.talking && r.state == "ready").then_some(r.settings.range))
}

/// The call as the screen shows it: its state, number, id, seconds in it.
pub fn call() -> CallState {
    rt(|r| r.call.clone())
}

/// The keys that answer and decline a call over the game.
pub fn call_keys() -> (u32, u32) {
    rt(|r| (crate::config::key_code(&r.settings.answer_key), crate::config::key_code(&r.settings.decline_key)))
}

// ---- For F10 -------------------------------------------------------------------------------------

/// `status.ini`'s `[voice]` and `[voice_dev]` sections (none off an RP server).
pub fn status_text(now: Instant) -> String {
    let rp = crate::rp::is_rp();
    rt(|r| {
        if !rp && r.state == "off" {
            return String::new();
        }
        let s = &r.settings;
        let why = r.why_code.clone();
        let mut t = format!(
            "[voice]\nstate={}\nwhy_code={why}\nwhy={}\nmic={}\nmode={}\nkey={}\nrange={}\nin_dev={}\nout_dev={}\nin_dev_missing={}\nout_dev_missing={}\nvolume={}\nmic_gain={}\ntest={}\nmuted={}\nanswer_key={}\ndecline_key={}\n",
            r.state,
            voice::why_text(&why),
            u8::from(s.mic),
            if s.always { "always" } else { "ptt" },
            s.key,
            s.range.word(),
            s.in_dev,
            s.out_dev,
            u8::from(r.in_missing),
            u8::from(r.out_missing),
            s.volume,
            s.mic_gain,
            u8::from(r.test),
            r.muted.iter().cloned().collect::<Vec<_>>().join("|"),
            s.answer_key,
            s.decline_key,
        );
        let c = &r.call;
        let state = if c.state.is_empty() { "none" } else { c.state.as_str() };
        // `call_name` stays empty: the name is the phone's contacts', which F10 has.
        t.push_str(&format!(
            "call_state={state}\ncall_id={}\ncall_number={}\ncall_name=\ncall_s={}\ncall_why_code={}\ncall_why={}\n",
            c.id,
            c.number,
            c.since.map_or(0, |t| now.saturating_duration_since(t).as_secs()),
            c.why_code,
            voice::why_text(&c.why_code),
        ));
        for d in &r.devices {
            t.push_str(&format!(
                "[voice_dev]\nkind={}\nid={}\nname={}\n",
                if d.input { "in" } else { "out" },
                d.id,
                d.name
            ));
        }
        t
    })
}

/// F10's quick file, `voice.ini`: written each 100 ms while the test is on or anyone talks, once
/// more with nothing when it goes quiet.
fn write_quick(now: Instant) {
    let job = rt(|r| {
        let dir = r.dir.clone()?;
        let heard: Vec<String> = r
            .slots
            .values()
            .filter(|s| now.saturating_duration_since(s.last) < Duration::from_millis(300) && !s.uid.is_empty())
            .map(|s| s.uid.clone())
            .collect();
        let busy = r.test || r.talking || !heard.is_empty();
        if !busy && r.ini_quiet {
            return None;
        }
        if busy && r.ini_at.is_some_and(|t| now.saturating_duration_since(t) < Duration::from_millis(100)) {
            return None;
        }
        r.ini_at = Some(now);
        r.ini_quiet = !busy;
        let level = if busy { (r.level * 400.0).min(100.0) as u32 } else { 0 };
        let text = format!("[voice]\nlevel={level}\ntalking={}\ntalkers={}\n", u8::from(r.talking && busy), heard.join("|"));
        Some((dir.join("voice.ini"), text))
    });
    if let Some((path, text)) = job {
        let _ = std::fs::write(path, text);
    }
}

// ---- The connection ------------------------------------------------------------------------------

fn net(epoch: u64, url: String) {
    let current = || rt(|r| r.epoch == epoch);
    let fail = |code: &str| {
        rt(|r| {
            if r.epoch == epoch {
                r.state = if code == "lost" { "error" } else { "refused" };
                r.why_code = code.into();
                r.failures += 1;
                r.up = None;
                r.slots.clear();
            }
        })
    };
    let parsed = match crate::netio::Url::parse(&url) {
        Ok(u) => u,
        Err(_) => return fail("refused"),
    };
    let mut ws = match crate::ws::Ws::connect(&parsed) {
        Ok(ws) => ws,
        Err(e) => return fail(if e.contains(" 403") { "ticket" } else { "refused" }),
    };
    ws.keep_binary();
    let (tx, rx): (SyncSender<Vec<u8>>, Receiver<Vec<u8>>) = sync_channel(16);
    rt(|r| {
        if r.epoch == epoch {
            r.up = Some(tx);
        }
    });
    loop {
        if !current() {
            return;
        }
        match ws.next(Duration::from_millis(10)) {
            Ok(Some(crate::ws::Event::Text(t))) => text(&t),
            Ok(Some(crate::ws::Event::Closed)) | Err(_) => return fail("lost"),
            Ok(None) => {}
        }
        let now = Instant::now();
        while let Some(b) = ws.take_binary() {
            frame(&b, now);
        }
        while let Ok(f) = rx.try_recv() {
            if ws.send_binary(&f).is_err() {
                return fail("lost");
            }
        }
    }
}

fn text(t: &str) {
    let Ok(v) = serde_json::from_str::<Value>(t) else { return };
    match v.get("op").and_then(Value::as_str) {
        Some("voice_ready") => rt(|r| {
            r.state = "ready";
            r.why_code.clear();
            r.failures = 0;
        }),
        Some("voice_who") => {
            let slot = v.get("slot").and_then(Value::as_u64).unwrap_or(0) as u16;
            let uid = v.get("uid").and_then(Value::as_str).unwrap_or_default().to_string();
            let name = v.get("name").and_then(Value::as_str).unwrap_or_default().to_string();
            rt(|r| {
                let now = Instant::now();
                let s = r.slots.entry(slot).or_insert_with(|| Slot {
                    uid: String::new(),
                    name: String::new(),
                    jitter: Jitter::new(now),
                    phone: false,
                    last: now,
                });
                s.uid = uid.clone();
                s.name = name.clone();
                if !uid.is_empty() {
                    r.names.insert(uid, name);
                }
            });
        }
        _ => {}
    }
}

fn frame(data: &[u8], now: Instant) {
    let Some(f) = Incoming::read(data) else { return };
    rt(|r| {
        let s = r.slots.entry(f.slot).or_insert_with(|| Slot {
            uid: String::new(),
            name: String::new(),
            jitter: Jitter::new(now),
            phone: false,
            last: now,
        });
        if r.muted.contains(&s.uid) {
            return;
        }
        s.jitter.push(f.seq, f.opus);
        s.phone = f.phone;
        s.last = now;
    });
}

// ---- The microphone and the speakers -------------------------------------------------------------

fn start_threads() {
    let start = rt(|r| !std::mem::replace(&mut r.threads, true));
    if start {
        std::thread::Builder::new().name("linkoarts-voice-mic".into()).spawn(mic_thread).ok();
        std::thread::Builder::new().name("linkoarts-voice-out".into()).spawn(out_thread).ok();
    }
}

/// The microphone: a device or the test file.
enum Source {
    #[cfg(windows)]
    Device(crate::voice_io::Mic),
    File { pcm: Vec<f32>, at: usize, next: Instant },
}

impl Source {
    fn read(&mut self, out: &mut [f32]) -> Result<bool, ()> {
        match self {
            #[cfg(windows)]
            Source::Device(m) => m.read(out, Duration::from_millis(60)).map_err(|_| ()),
            Source::File { pcm, at, next } => {
                let now = Instant::now();
                if now < *next {
                    std::thread::sleep(*next - now);
                }
                *next += Duration::from_millis(voice::FRAME_MS);
                for o in out.iter_mut() {
                    *o = pcm[*at];
                    *at = (*at + 1) % pcm.len();
                }
                Ok(true)
            }
        }
    }
}

fn open_source(in_dev: &str) -> Result<(Source, bool), ()> {
    if let Some(path) = std::env::var_os("LINKOARTS_VOICE_FILE") {
        let pcm = std::fs::read(path).ok().and_then(|b| voice::wav_mono(&b)).ok_or(())?;
        return Ok((Source::File { pcm, at: 0, next: Instant::now() }, false));
    }
    #[cfg(windows)]
    {
        let ids = voice::device_ids(&crate::voice_io::inputs());
        let (dev, missing) = crate::voice_io::pick(&ids, in_dev);
        crate::voice_io::Mic::open(dev).map(|m| (Source::Device(m), missing)).map_err(|_| ())
    }
    #[cfg(not(windows))]
    {
        let _ = in_dev;
        Err(())
    }
}

/// Down now, for the game's window alone or held by a test run's order (`crate::keys`).
pub(crate) fn key_held(key: u32) -> bool {
    key != 0 && (crate::keys::state(key as i32) as u16) & 0x8000 != 0
}

fn refresh_devices() {
    #[cfg(windows)]
    {
        let ins = crate::voice_io::inputs();
        let outs = crate::voice_io::outputs();
        let mut list: Vec<Device> = voice::device_ids(&ins)
            .into_iter()
            .zip(ins)
            .map(|(id, name)| Device { input: true, id, name })
            .collect();
        list.extend(voice::device_ids(&outs).into_iter().zip(outs).map(|(id, name)| Device { input: false, id, name }));
        rt(|r| r.devices = list);
    }
}

fn mic_thread() {
    let mut src: Option<(Source, String)> = None;
    let mut enc: Option<opus_pure::OpusEncoder> = None;
    let mut gate = Gate::default();
    let mut pcm = vec![0f32; FRAME];
    let mut packet = vec![0u8; 400];
    let mut wire = Vec::with_capacity(512);
    let mut seq: u16 = 0;
    let mut devices_at: Option<Instant> = None;
    let mut retry_at: Option<Instant> = None;
    loop {
        let now = Instant::now();
        if devices_at.is_none_or(|t| now.saturating_duration_since(t) > Duration::from_secs(3)) {
            devices_at = Some(now);
            refresh_devices();
        }
        write_quick(now);
        let (s, test, ready, down, up) = rt(|r| (r.settings.clone(), r.test, r.state == "ready", r.down, r.up.clone()));
        let wanted = (s.mic && ready) || test;
        if !wanted {
            src = None;
            rt(|r| {
                r.talking = false;
                r.level = 0.0;
            });
            std::thread::sleep(Duration::from_millis(100));
            continue;
        }
        // The device asked for, open (again, if it changed or failed).
        if src.as_ref().is_none_or(|(_, d)| *d != s.in_dev) {
            src = None;
            if retry_at.is_some_and(|t| now < t) {
                std::thread::sleep(Duration::from_millis(100));
                continue;
            }
            match open_source(&s.in_dev) {
                Ok((source, missing)) => {
                    src = Some((source, s.in_dev.clone()));
                    rt(|r| r.in_missing = missing);
                }
                Err(()) => {
                    retry_at = Some(now + Duration::from_secs(2));
                    rt(|r| {
                        if r.state == "ready" {
                            r.why_code = "no_mic".into();
                        }
                    });
                    continue;
                }
            }
        }
        if enc.is_none() {
            match opus_pure::OpusEncoder::new(voice::RATE as i32, 1, opus_pure::Application::Voip) {
                Ok(mut e) => {
                    e.bitrate_bps = 24_000;
                    e.use_inband_fec = true;
                    e.packet_loss_perc = 5;
                    enc = Some(e);
                }
                Err(_) => {
                    rt(|r| r.why_code = "codec".into());
                    std::thread::sleep(Duration::from_secs(1));
                    continue;
                }
            }
        }
        let Some((source, _)) = src.as_mut() else { continue };
        match source.read(&mut pcm) {
            Ok(true) => {}
            Ok(false) => continue,
            Err(()) => {
                // Unplugged: the system's default next time, and F10 is told.
                src = None;
                retry_at = Some(now + Duration::from_secs(1));
                rt(|r| r.in_missing = true);
                continue;
            }
        }
        let g = s.mic_gain as f32 / 100.0;
        for x in pcm.iter_mut() {
            *x = (*x * g).clamp(-1.0, 1.0);
        }
        let level = voice::rms(&pcm);
        let open = gate.open(level);
        let speaks = if s.always { open } else { key_held(crate::config::key_code(&s.key)) };
        let talking = s.mic && ready && speaks && !down && !crate::rp::is_down();
        rt(|r| {
            r.talking = talking;
            r.level = level;
        });
        if !(talking || (test && speaks)) {
            continue;
        }
        let Some(e) = enc.as_mut() else { continue };
        let Ok(n) = e.encode(&pcm, FRAME, &mut packet) else { continue };
        if test {
            rt(|r| {
                if r.echo.len() < 10 {
                    r.echo.push_back(packet[..n].to_vec());
                }
            });
        }
        if talking && let Some(up) = up {
            voice::encode(seq, s.range, &packet[..n], &mut wire);
            seq = seq.wrapping_add(1);
            // A full queue (the link stalls): this frame is dropped, the game is never held up.
            if let Err(TrySendError::Disconnected(_)) = up.try_send(wire.clone()) {
                rt(|r| r.up = None);
            }
        }
    }
}

/// A voice as the mixer plays it.
struct Playing {
    dec: opus_pure::OpusDecoder,
    pcm: VecDeque<f32>,
    gain: f32,
    lp: (voice::Biquad, Option<f32>),
    phone: voice::Phone,
}

impl Playing {
    fn new() -> Option<Playing> {
        Some(Playing {
            dec: opus_pure::OpusDecoder::new(voice::RATE as i32, 1).ok()?,
            pcm: VecDeque::with_capacity(FRAME * 2),
            gain: 0.0,
            lp: (voice::Biquad::default(), None),
            phone: voice::Phone::default(),
        })
    }

    fn decode(&mut self, opus: &[u8]) {
        let mut out = vec![0f32; FRAME];
        if let Ok(n) = self.dec.decode(opus, FRAME, &mut out) {
            self.pcm.extend(out[..n.min(FRAME)].iter().copied());
        }
    }
}

/// The slot the «hear yourself» test plays in.
const ECHO: u16 = u16::MAX;

fn out_thread() {
    #[cfg(windows)]
    {
        use crate::voice_io::{OUT_FRAMES, Speakers};
        let mut out: Option<(Speakers, String)> = None;
        let mut voices: HashMap<u16, Playing> = HashMap::new();
        let mut quiet_since = Instant::now();
        let mut retry_at: Option<Instant> = None;
        let mut block = vec![0f32; OUT_FRAMES * 2];
        loop {
            let now = Instant::now();
            // What there is to play: each voice's next frames, taken out under the lock.
            let need: Vec<u16> = voices.iter().filter(|(_, v)| v.pcm.len() < OUT_FRAMES).map(|(k, _)| *k).collect();
            let (got, out_dev, volume, places) = rt(|r| {
                r.slots.retain(|_, s| now.saturating_duration_since(s.last) < SLOT_LIFE);
                let mut got: Vec<(u16, String, bool, Pop)> = Vec::new();
                for (k, s) in r.slots.iter_mut() {
                    if !voices.contains_key(k) || need.contains(k) {
                        got.push((*k, s.uid.clone(), s.phone, s.jitter.pop(now)));
                    }
                }
                if let Some(f) = r.echo.pop_front() {
                    got.push((ECHO, String::new(), false, Pop::Frame(f)));
                }
                let places: Vec<(u16, Place, bool)> = r
                    .slots
                    .iter()
                    .map(|(k, s)| (*k, r.places.get(&s.uid).copied().unwrap_or_default(), s.phone))
                    .collect();
                (got, r.settings.out_dev.clone(), r.settings.volume, places)
            });
            voices.retain(|k, _| *k == ECHO || places.iter().any(|(p, _, _)| p == k));
            let mut sound = false;
            for (k, uid, phone, pop) in got {
                if !voices.contains_key(&k) {
                    match Playing::new() {
                        Some(p) => voices.insert(k, p),
                        None => continue,
                    };
                }
                let Some(v) = voices.get_mut(&k) else { continue };
                match pop {
                    Pop::Frame(f) => v.decode(&f),
                    Pop::Lost => v.decode(&[]),
                    Pop::Wait => continue,
                }
                sound = true;
                if !uid.is_empty() && !phone {
                    crate::talking::heard(&uid, now);
                }
            }
            let playing = sound || voices.values().any(|v| !v.pcm.is_empty());
            if playing {
                quiet_since = now;
            }
            // Nothing to play for a while: the device is let go.
            if !playing && now.saturating_duration_since(quiet_since) > Duration::from_secs(5) {
                out = None;
                std::thread::sleep(Duration::from_millis(20));
                continue;
            }
            if out.as_ref().is_none_or(|(_, d)| *d != out_dev) {
                out = None;
                if retry_at.is_some_and(|t| now < t) {
                    std::thread::sleep(Duration::from_millis(20));
                    continue;
                }
                let ids = voice::device_ids(&crate::voice_io::outputs());
                let (dev, missing) = crate::voice_io::pick(&ids, &out_dev);
                match Speakers::open(dev) {
                    Ok(s) => {
                        out = Some((s, out_dev.to_string()));
                        rt(|r| r.out_missing = missing);
                    }
                    Err(_) => {
                        retry_at = Some(now + Duration::from_secs(2));
                        continue;
                    }
                }
            }
            let Some((speakers, _)) = out.as_mut() else { continue };
            if !speakers.free() {
                std::thread::sleep(Duration::from_millis(3));
                continue;
            }
            // The mix: each voice where it stands, or through the phone; the volume; a soft clip.
            block.iter_mut().for_each(|x| *x = 0.0);
            let master = volume as f32 / 100.0;
            for (k, v) in voices.iter_mut() {
                let (place, phone) = if *k == ECHO {
                    (Place { gain: 1.0, ..Place::default() }, false)
                } else {
                    places.iter().find(|(p, _, _)| p == k).map(|(_, pl, ph)| (*pl, *ph)).unwrap_or_default()
                };
                let (target, l, r, lp) = if phone {
                    (1.0, std::f32::consts::FRAC_1_SQRT_2, std::f32::consts::FRAC_1_SQRT_2, None)
                } else {
                    (place.gain, place.l, place.r, place.low_pass)
                };
                if v.lp.1 != lp {
                    v.lp = (lp.map(voice::Biquad::low_pass).unwrap_or_default(), lp);
                }
                for i in 0..OUT_FRAMES {
                    let Some(mut x) = v.pcm.pop_front() else { break };
                    if phone {
                        x = v.phone.run(x);
                    } else if lp.is_some() {
                        x = v.lp.0.run(x);
                    }
                    // The loudness moves smoothly to where it should be (no clicks as one walks).
                    v.gain += (target - v.gain) * 0.002;
                    let y = x * v.gain * master;
                    block[2 * i] += y * l * std::f32::consts::SQRT_2;
                    block[2 * i + 1] += y * r * std::f32::consts::SQRT_2;
                }
            }
            for x in block.iter_mut() {
                *x = x.tanh();
            }
            if speakers.write(&block).is_err() {
                // The device went away: the system's default next time, and F10 is told.
                out = None;
                retry_at = Some(now + Duration::from_secs(1));
                rt(|r| r.out_missing = true);
            }
        }
    }
    #[cfg(not(windows))]
    loop {
        std::thread::sleep(Duration::from_secs(60));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Voice off on the server (`[parts] voice = false`): by the greeting or by a refused ticket,
    /// no ticket is asked again till the next server; any other refusal is tried again later.
    #[test]
    fn voice_off_on_the_server_is_not_asked_again() {
        let t = Instant::now();
        let mut r = Rt { state: "off", ..Default::default() };
        assert!(r.wants_ticket(t));
        r.ticket_refused("refused");
        assert_eq!(r.state, "refused");
        assert!(!r.wants_ticket(t + Duration::from_secs(1)), "waits");
        assert!(r.wants_ticket(t + Duration::from_secs(11)), "then again");
        r.ticket_refused("voice_off");
        assert_eq!((r.state, r.why_code.as_str()), ("off", "voice_off"));
        assert!(!r.wants_ticket(t + Duration::from_secs(600)));

        let mut r = Rt { state: "off", ..Default::default() };
        r.welcome(&json!({ "mode": "rp", "rp": { "parts_off": ["halls", "voice"] } }));
        assert!(r.disabled && !r.wants_ticket(t));
        r.welcome(&json!({ "mode": "rp", "rp": { "parts_off": ["halls"] } }));
        assert!(!r.disabled && r.wants_ticket(t));
    }
}
