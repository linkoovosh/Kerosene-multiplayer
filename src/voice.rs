//! LinkoArts: voice on an RP server, the part without the game or the sound card (the owner, 22.12:
//! «полноценный голосовой разговор… чем дальше, то не слышно, чем ближе, тем лучше слышно»).
//!
//! The server decides who hears whom (`voice.rs` there) and sends each listener only the voices it
//! may hear; here each voice is placed: how loud at its distance ([`gain`], the server's curve),
//! from which side ([`pan`], by the camera), muffled through a wall, another room or a car
//! ([`muffle`]), «over the phone» ([`Phone`]), and played from a buffer that rides out a link's
//! jitter ([`Jitter`]). The frames on the wire are [`encode`] / [`Incoming::read`].
//!
//! The fiber hands the positions over; capture, the codec and the mixer run on threads of their own
//! (`game::voice_act`). Nothing is recorded or written to disk.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

/// The sample rate everything runs at, and one frame's length (Opus, 40 ms).
pub const RATE: u32 = 48_000;
pub const FRAME_MS: u64 = 40;
pub const FRAME: usize = (RATE as usize) * (FRAME_MS as usize) / 1000;

/// How far a voice carries.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Range {
    Whisper,
    #[default]
    Normal,
    Shout,
}

impl Range {
    /// Metres (the server's `RANGES`).
    pub fn metres(self) -> f32 {
        match self {
            Range::Whisper => 3.0,
            Range::Normal => 15.0,
            Range::Shout => 30.0,
        }
    }

    pub fn bits(self) -> u8 {
        match self {
            Range::Whisper => 0,
            Range::Normal => 1,
            Range::Shout => 2,
        }
    }

    pub fn of_bits(b: u8) -> Range {
        match b & 0b11 {
            0 => Range::Whisper,
            2 | 3 => Range::Shout,
            _ => Range::Normal,
        }
    }

    pub fn word(self) -> &'static str {
        match self {
            Range::Whisper => "whisper",
            Range::Normal => "normal",
            Range::Shout => "shout",
        }
    }

    pub fn parse(w: &str) -> Option<Range> {
        match w.trim().to_lowercase().as_str() {
            "whisper" | "шёпот" | "шепот" => Some(Range::Whisper),
            "normal" | "обычный" => Some(Range::Normal),
            "shout" | "крик" => Some(Range::Shout),
            _ => None,
        }
    }

    /// What the player sees while speaking: who hears them (the coordinator, 22.12).
    pub fn label(self) -> &'static str {
        match self {
            Range::Whisper => "Шёпот · 3 м",
            Range::Normal => "Говорите · 15 м",
            Range::Shout => "Крик · 30 м",
        }
    }
}

/// How loud a voice of `range` metres is `d` metres away, 0..1: full within 1.5 m, then as 1.5/d,
/// faded out to nothing over the last 30 % of the range. The server's `voice::loudness`.
pub fn gain(d: f32, range: f32) -> f32 {
    if !(d.is_finite() && range > 0.0) || d >= range {
        return 0.0;
    }
    let near = (1.5 / d.max(1.0e-3)).min(1.0);
    let fade = if d <= 0.7 * range { 1.0 } else { (range - d) / (0.3 * range) };
    near * fade
}

/// Left and right gains (equal power) of a voice at `them` for a listener at `me` whose camera
/// looks along `heading` (the game's: degrees, 0 to the north, counter-clockwise). Straight ahead
/// or behind: both 0.707.
pub fn pan(me: [f32; 3], heading: f32, them: [f32; 3]) -> (f32, f32) {
    let (dx, dy) = (them[0] - me[0], them[1] - me[1]);
    let len = (dx * dx + dy * dy).sqrt();
    let side = if len < 1.0e-3 {
        0.0
    } else {
        let h = heading.to_radians();
        // The camera's right: the forward (−sin h, cos h) turned a quarter clockwise.
        ((dx * h.cos() + dy * h.sin()) / len).clamp(-1.0, 1.0)
    };
    let p = (side + 1.0) * std::f32::consts::FRAC_PI_4;
    (p.cos(), p.sin())
}

/// What lies between a listener and a voice (asked of the game cheaply: one line of sight a voice
/// every 250 ms, the rooms, the cars).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Between {
    pub wall: bool,
    pub other_room: bool,
    pub other_car: bool,
    /// The listener is knocked out: it hears, muffled (the coordinator, 22.12).
    pub dazed: bool,
}

/// How a voice is muffled: a gain and the cut-off of a low-pass (none: clear).
pub fn muffle(b: Between) -> (f32, Option<f32>) {
    let k = [b.wall, b.other_room, b.other_car, b.dazed].iter().filter(|x| **x).count();
    match k {
        0 => (1.0, None),
        1 => (0.5, Some(2000.0)),
        _ => (0.3, Some(1200.0)),
    }
}

// ---- Filters ---------------------------------------------------------------------------------

/// A second-order section (RBJ's cookbook).
#[derive(Debug, Clone, Copy, Default)]
pub struct Biquad {
    b: [f32; 3],
    a: [f32; 2],
    z: [f32; 2],
}

impl Biquad {
    fn of(kind: i8, hz: f32, q: f32) -> Biquad {
        let w = std::f32::consts::TAU * hz / RATE as f32;
        let (sin, cos) = w.sin_cos();
        let alpha = sin / (2.0 * q);
        let a0 = 1.0 + alpha;
        let (b0, b1, b2) = if kind < 0 {
            ((1.0 - cos) / 2.0, 1.0 - cos, (1.0 - cos) / 2.0)
        } else {
            ((1.0 + cos) / 2.0, -(1.0 + cos), (1.0 + cos) / 2.0)
        };
        Biquad { b: [b0 / a0, b1 / a0, b2 / a0], a: [-2.0 * cos / a0, (1.0 - alpha) / a0], z: [0.0; 2] }
    }

    pub fn low_pass(hz: f32) -> Biquad {
        Biquad::of(-1, hz, std::f32::consts::FRAC_1_SQRT_2)
    }

    pub fn high_pass(hz: f32) -> Biquad {
        Biquad::of(1, hz, std::f32::consts::FRAC_1_SQRT_2)
    }

    pub fn run(&mut self, x: f32) -> f32 {
        let y = self.b[0] * x + self.z[0];
        self.z[0] = self.b[1] * x - self.a[0] * y + self.z[1];
        self.z[1] = self.b[2] * x - self.a[1] * y;
        y
    }
}

/// The voice of the one on the other end of a call: a phone's band, 300–3400 Hz, and a little
/// grit, in the middle.
#[derive(Debug, Clone, Copy)]
pub struct Phone {
    hp: [Biquad; 2],
    lp: [Biquad; 2],
}

impl Default for Phone {
    fn default() -> Self {
        Phone { hp: [Biquad::high_pass(300.0); 2], lp: [Biquad::low_pass(3400.0); 2] }
    }
}

impl Phone {
    pub fn run(&mut self, x: f32) -> f32 {
        let mut y = x;
        for f in self.hp.iter_mut().chain(self.lp.iter_mut()) {
            y = f.run(y);
        }
        // Unity gain for a quiet voice; a loud one rounds off.
        (1.6 * y).tanh() / 1.6
    }
}

// ---- The wire --------------------------------------------------------------------------------

/// A frame of this player's: `[1, seq, seq, range, opus…]`.
pub fn encode(seq: u16, range: Range, opus: &[u8], out: &mut Vec<u8>) {
    out.clear();
    out.push(1);
    out.extend_from_slice(&seq.to_be_bytes());
    out.push(range.bits());
    out.extend_from_slice(opus);
}

/// A frame from the server: `[1, slot, slot, seq, seq, flags, opus…]`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Incoming<'a> {
    pub slot: u16,
    pub seq: u16,
    pub range: Range,
    /// Through the phone (a call's other end, `voice_call.rs` on the server): no place, any distance.
    pub phone: bool,
    pub opus: &'a [u8],
}

impl<'a> Incoming<'a> {
    pub fn read(data: &'a [u8]) -> Option<Incoming<'a>> {
        if data.len() < 7 || data[0] != 1 {
            return None;
        }
        Some(Incoming {
            slot: u16::from_be_bytes([data[1], data[2]]),
            seq: u16::from_be_bytes([data[3], data[4]]),
            range: Range::of_bits(data[5]),
            phone: data[5] & 0b100 != 0,
            opus: &data[6..],
        })
    }
}

// ---- The buffer against a link's jitter --------------------------------------------------------

/// The least and the most a voice is held back before it plays.
pub const HOLD_MIN: Duration = Duration::from_millis(60);
pub const HOLD_MAX: Duration = Duration::from_millis(200);
/// A run without a gap this long lowers the hold a step.
const CALM: Duration = Duration::from_secs(10);
const STEP: Duration = Duration::from_millis(20);

/// What the mixer gets for one voice for the next frame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Pop {
    /// Its frame.
    Frame(Vec<u8>),
    /// Its frame is lost (a later one is here): the decoder fills the gap.
    Lost,
    /// Nothing to play yet (filling up, or the voice stopped).
    Wait,
}

/// One voice's frames, by their number, played in order once [`Jitter::hold`] of them is here.
#[derive(Debug)]
pub struct Jitter {
    frames: BTreeMap<u32, Vec<u8>>,
    /// The next frame to play, on a counter that does not wrap (the u16 unrolled).
    next: Option<u32>,
    /// The last number seen, unrolled.
    last: Option<u32>,
    playing: bool,
    hold: Duration,
    calm_since: Instant,
}

impl Jitter {
    pub fn new(now: Instant) -> Jitter {
        Jitter { frames: BTreeMap::new(), next: None, last: None, playing: false, hold: HOLD_MIN, calm_since: now }
    }

    pub fn hold(&self) -> Duration {
        self.hold
    }

    fn unroll(&self, seq: u16) -> u32 {
        match self.last {
            None => u32::from(seq) + (1 << 16),
            Some(last) => {
                let d = seq.wrapping_sub(last as u16) as i16;
                (last as i64 + i64::from(d)).max(0) as u32
            }
        }
    }

    fn held(&self) -> Duration {
        Duration::from_millis(FRAME_MS * self.frames.len() as u64)
    }

    /// A frame came.
    pub fn push(&mut self, seq: u16, opus: &[u8]) {
        let n = self.unroll(seq);
        if self.next.is_some_and(|next| n < next) {
            return; // too late: its turn is over
        }
        self.last = Some(self.last.map_or(n, |l| l.max(n)));
        self.frames.insert(n, opus.to_vec());
        // Far too much held (a burst after a stall): the oldest go, so the voice is not seconds late.
        while self.held() > HOLD_MAX + self.hold {
            let Some((&first, _)) = self.frames.iter().next() else { break };
            self.frames.remove(&first);
            self.next = Some(first + 1);
        }
    }

    /// The next frame to play, every [`FRAME_MS`].
    pub fn pop(&mut self, now: Instant) -> Pop {
        if !self.playing {
            if self.held() < self.hold {
                return Pop::Wait;
            }
            self.playing = true;
            self.next = self.frames.keys().next().copied();
        }
        let Some(next) = self.next else { return Pop::Wait };
        if let Some(f) = self.frames.remove(&next) {
            self.next = Some(next + 1);
            if now.duration_since(self.calm_since) >= CALM && self.hold > HOLD_MIN {
                self.hold = (self.hold - STEP).max(HOLD_MIN);
                self.calm_since = now;
            }
            return Pop::Frame(f);
        }
        if self.frames.keys().next().is_some_and(|&k| k > next) {
            self.next = Some(next + 1);
            return Pop::Lost;
        }
        // Ran dry: hold more before playing again (unless the voice simply stopped).
        self.playing = false;
        self.hold = (self.hold + STEP).min(HOLD_MAX);
        self.calm_since = now;
        Pop::Wait
    }
}

// ---- Keys ------------------------------------------------------------------------------------

/// The keys the build and the RP already use, not counting the character menu's (`editor_key`,
/// Home unless changed): F10, T, E, Y, F5 (on foot), F6 (mouse), F8 (car camera), `[` and `]`
/// (sensitivity).
pub const TAKEN: [u32; 9] = [0x79, 0x54, 0x45, 0x59, 0x74, 0x75, 0x77, 0xDB, 0xDD];

/// The key `name` as a key code for a voice key, or why not (`bad_key`, `key_taken`): neither a
/// [`TAKEN`] one, nor the character menu's `editor` key, nor one of the voice's own `others`.
pub fn talk_key(name: &str, editor: u32, others: &[u32]) -> Result<u32, &'static str> {
    match crate::config::key_code(name) {
        0 => Err("bad_key"),
        k if TAKEN.contains(&k) || k == editor || others.contains(&k) => Err("key_taken"),
        k => Ok(k),
    }
}

// ---- Settings and F10's orders ---------------------------------------------------------------

/// The player's voice settings, kept in `Multi\voice.ini`'s neighbour `voice_settings.ini` (the
/// settings only: no sound is ever written).
#[derive(Debug, Clone, PartialEq)]
pub struct Settings {
    /// The microphone: off until the player turns it on (the task).
    pub mic: bool,
    /// Always on (with a gate on the noise), else while the talk key is held.
    pub always: bool,
    pub key: String,
    pub range: Range,
    /// The devices' ids ([`device_ids`]), `default` for the system's.
    pub in_dev: String,
    pub out_dev: String,
    /// The others' voices and the microphone, %.
    pub volume: u32,
    pub mic_gain: u32,
    /// The keys that answer and decline a call over the game.
    pub answer_key: String,
    pub decline_key: String,
}

impl Default for Settings {
    fn default() -> Settings {
        Settings {
            mic: false,
            always: false,
            // U: free in the build (N is its nitro at the wheel), the mod and the game's controls.
            key: "U".into(),
            range: Range::Normal,
            in_dev: "default".into(),
            out_dev: "default".into(),
            volume: 100,
            mic_gain: 100,
            answer_key: "PageUp".into(),
            decline_key: "PageDown".into(),
        }
    }
}

impl Settings {
    pub fn to_ini(&self) -> String {
        format!(
            "[voice]\nmic={}\nmode={}\nkey={}\nrange={}\nin_dev={}\nout_dev={}\nvolume={}\nmic_gain={}\nanswer_key={}\ndecline_key={}\n",
            u8::from(self.mic),
            if self.always { "always" } else { "ptt" },
            self.key,
            self.range.word(),
            self.in_dev,
            self.out_dev,
            self.volume,
            self.mic_gain,
            self.answer_key,
            self.decline_key
        )
    }

    /// What `to_ini` wrote; anything missing or wrong keeps its default.
    pub fn from_ini(text: &str) -> Settings {
        let mut s = Settings::default();
        for line in text.lines() {
            let Some((k, v)) = line.split_once('=') else { continue };
            let v = v.trim();
            let pct = |v: &str, d: u32| v.parse::<u32>().ok().filter(|n| *n <= 200).unwrap_or(d);
            match k.trim() {
                "mic" => s.mic = v == "1",
                "mode" => s.always = v == "always",
                "key" if crate::config::key_code(v) != 0 => s.key = v.into(),
                "range" => s.range = Range::parse(v).unwrap_or_default(),
                "in_dev" if !v.is_empty() => s.in_dev = v.into(),
                "out_dev" if !v.is_empty() => s.out_dev = v.into(),
                "volume" => s.volume = pct(v, 100),
                "mic_gain" => s.mic_gain = pct(v, 100),
                "answer_key" if crate::config::key_code(v) != 0 => s.answer_key = v.into(),
                "decline_key" if crate::config::key_code(v) != 0 => s.decline_key = v.into(),
                _ => {}
            }
        }
        s
    }

    /// The voice's own keys but `skip`'s, as codes (one may not take another's).
    fn own_keys(&self, skip: &str) -> Vec<u32> {
        [("talk", &self.key), ("answer", &self.answer_key), ("decline", &self.decline_key)]
            .into_iter()
            .filter(|(w, _)| *w != skip)
            .map(|(_, k)| crate::config::key_code(k))
            .collect()
    }
}

/// A sound device as F10 lists it (`[voice_dev]`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Device {
    pub input: bool,
    /// Its name, and a number after it when two have the same (`Микрофон#2`): what is kept.
    pub id: String,
    pub name: String,
}

/// The ids of devices named `names` (in the system's order): the name, `#n` for the n-th of the same.
pub fn device_ids(names: &[String]) -> Vec<String> {
    let mut seen: std::collections::HashMap<&str, u32> = std::collections::HashMap::new();
    names
        .iter()
        .map(|n| {
            let k = seen.entry(n.as_str()).or_insert(0);
            *k += 1;
            if *k == 1 { n.clone() } else { format!("{n}#{k}") }
        })
        .collect()
}

/// What an order of F10 asks of the voice beyond its settings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Effect {
    /// The settings changed (kept).
    Saved,
    Test(bool),
    Mute(String, bool),
    Call(String),
    Answer(u64),
    Decline(u64),
    Hangup,
    CallKey,
}

/// F10's order `cmd` (`command.ini`'s fields): the settings changed in place, or why not (the
/// contract's codes). `editor` is the character menu's key; `devices`, the ones there are now.
pub fn order(
    s: &mut Settings,
    cmd: &str,
    fields: &[(String, String)],
    editor: u32,
    devices: &[Device],
) -> Result<Effect, &'static str> {
    let get = |k: &str| fields.iter().find(|(n, _)| n == k).map(|(_, v)| v.trim().to_string()).unwrap_or_default();
    let on = || match get("value").as_str() {
        "on" | "1" | "yes" | "true" => Ok(true),
        "off" | "0" | "no" | "false" => Ok(false),
        _ => Err("bad_value"),
    };
    let pct = || get("value").parse::<u32>().ok().filter(|n| *n <= 200).ok_or("bad_value");
    match cmd {
        "voice_mic" => s.mic = on()?,
        "voice_mode" => {
            s.always = match get("value").as_str() {
                "always" => true,
                "ptt" => false,
                _ => return Err("bad_value"),
            }
        }
        "voice_key" => {
            let key = get("key");
            talk_key(&key, editor, &s.own_keys("talk"))?;
            s.key = key;
        }
        "voice_range" => s.range = Range::parse(&get("value")).ok_or("bad_value")?,
        "voice_device" => {
            let (kind, id) = (get("kind"), get("id"));
            let input = match kind.as_str() {
                "in" => true,
                "out" => false,
                _ => return Err("bad_value"),
            };
            if id != "default" && !devices.iter().any(|d| d.input == input && d.id == id) {
                return Err("no_device");
            }
            if input { s.in_dev = id } else { s.out_dev = id }
        }
        "voice_volume" => s.volume = pct()?,
        "voice_mic_gain" => s.mic_gain = pct()?,
        "voice_test" => return Ok(Effect::Test(on()?)),
        "voice_mute" => {
            let uid = get("uid");
            if uid.is_empty() {
                return Err("bad_value");
            }
            return Ok(Effect::Mute(uid, on()?));
        }
        "call_key" => {
            let (which, key) = (get("which"), get("key"));
            if which != "answer" && which != "decline" {
                return Err("bad_value");
            }
            talk_key(&key, editor, &s.own_keys(&which))?;
            if which == "answer" { s.answer_key = key } else { s.decline_key = key }
            return Ok(Effect::CallKey);
        }
        "call" => {
            let number = get("number");
            if number.is_empty() || number.len() > 32 {
                return Err("no_number");
            }
            return Ok(Effect::Call(number));
        }
        "call_answer" | "call_decline" => {
            let id = get("id").parse::<u64>().map_err(|_| "no_call")?;
            return Ok(if cmd == "call_answer" { Effect::Answer(id) } else { Effect::Decline(id) });
        }
        "call_hangup" => return Ok(Effect::Hangup),
        _ => return Err("unknown command"),
    }
    Ok(Effect::Saved)
}

/// Whether F10's `command=` is the voice's.
pub fn is_order(cmd: &str) -> bool {
    cmd.starts_with("voice_") || matches!(cmd, "call" | "call_answer" | "call_decline" | "call_hangup" | "call_key")
}

// ---- A call -------------------------------------------------------------------------------------

/// The phone call as F10 sees it (`status.ini`'s `call_*`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CallState {
    /// `none`, `dialing`, `ringing_out`, `ringing_in`, `talking`, `busy`, `offline`, `no_answer`,
    /// `declined`, `ended`.
    pub state: String,
    pub id: u64,
    pub number: String,
    /// Since when it talks (for `call_s`).
    pub since: Option<Instant>,
    pub why_code: String,
}

impl CallState {
    /// A state the server told (`voice_call {id, state, number, why?}`).
    pub fn told(&mut self, id: u64, state: &str, number: &str, why: &str, now: Instant) {
        if state == "talking" && self.state != "talking" {
            self.since = Some(now);
        }
        if state != "talking" {
            self.since = None;
        }
        self.state = state.into();
        self.id = id;
        if !number.is_empty() {
            self.number = number.into();
        }
        self.why_code = why.into();
    }

    /// A call refused before it rang (`error {op: voice_call, code}`): `busy` and `offline` are
    /// states of their own, the rest an ended call with its reason.
    pub fn refused(&mut self, code: &str) {
        self.since = None;
        self.state = if matches!(code, "busy" | "offline") { code.into() } else { "ended".into() };
        self.why_code = code.into();
    }

    pub fn ringing_in(&self) -> bool {
        self.state == "ringing_in"
    }

    pub fn live(&self) -> bool {
        matches!(self.state.as_str(), "dialing" | "ringing_out" | "ringing_in" | "talking")
    }
}

/// The text a refusal's code is shown with when F10 does not know the code.
pub fn why_text(code: &str) -> &'static str {
    match code {
        "no_server" => "Голосовой чат есть только на РП-сервере.",
        "voice_off" => "На этом сервере нет голосового чата.",
        "refused" => "Голосовой чат недоступен: сервер не принял соединение голоса. Игра продолжается без голоса.",
        "ticket" => "Голосовой чат недоступен: сервер не пустил. Попробуем ещё раз.",
        "lost" => "Связь голосового чата прервалась. Переподключаемся.",
        "no_mic" => "Микрофон не найден.",
        "dev_lost" => "Устройство звука отключено: звук идёт через системное.",
        "codec" => "Голосовой чат не смог запустить кодек.",
        "busy" => "Занято.",
        "offline" => "Абонент недоступен.",
        "no_answer" => "Абонент не отвечает.",
        "declined" => "Абонент отклонил вызов.",
        "downed" => "Без сознания не позвонить.",
        "cuffed" => "В наручниках не позвонить.",
        "jailed" => "Из тюрьмы — только адвокату.",
        "in_call" => "Вы уже говорите по телефону.",
        "no_number" => "Такого номера нет.",
        "silenced" => "Администратор выключил вам голос.",
        "hangup" => "Разговор окончен.",
        _ => "",
    }
}

// ---- A sound file instead of the microphone ----------------------------------------------------

/// A WAV file's sound (16-bit PCM, any rate, mono or stereo) as mono at [`RATE`]: for a test run,
/// played instead of a microphone (`LINKOARTS_VOICE_FILE`).
pub fn wav_mono(bytes: &[u8]) -> Option<Vec<f32>> {
    if bytes.len() < 12 || &bytes[..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return None;
    }
    let (mut at, mut channels, mut rate, mut bits, mut data) = (12usize, 0u16, 0u32, 0u16, None);
    while at + 8 <= bytes.len() {
        let id = &bytes[at..at + 4];
        let len = u32::from_le_bytes(bytes[at + 4..at + 8].try_into().ok()?) as usize;
        let body = bytes.get(at + 8..(at + 8).saturating_add(len).min(bytes.len()))?;
        if id == b"fmt " && body.len() >= 16 {
            channels = u16::from_le_bytes([body[2], body[3]]);
            rate = u32::from_le_bytes(body[4..8].try_into().ok()?);
            bits = u16::from_le_bytes([body[14], body[15]]);
        } else if id == b"data" {
            data = Some(body);
        }
        at = at + 8 + len + (len & 1);
    }
    let data = data?;
    if bits != 16 || channels == 0 || rate == 0 {
        return None;
    }
    let ch = usize::from(channels);
    let mono: Vec<f32> = data
        .chunks_exact(2 * ch)
        .map(|f| f.chunks_exact(2).map(|s| f32::from(i16::from_le_bytes([s[0], s[1]]))).sum::<f32>() / (32768.0 * ch as f32))
        .collect();
    if mono.is_empty() {
        return None;
    }
    // To RATE: by straight lines between the samples (enough for a test voice).
    let n = (mono.len() as u64 * u64::from(RATE) / u64::from(rate)) as usize;
    let step = rate as f64 / f64::from(RATE);
    Some(
        (0..n)
            .map(|i| {
                let x = i as f64 * step;
                let (j, f) = (x as usize, (x.fract()) as f32);
                let a = mono[j.min(mono.len() - 1)];
                let b = mono[(j + 1).min(mono.len() - 1)];
                a + (b - a) * f
            })
            .collect(),
    )
}

/// The microphone's gate in «always» mode: open on a voice, closed on quiet, held open a little
/// after the last loud frame so words are not cut.
#[derive(Debug, Default)]
pub struct Gate {
    noise: f32,
    open_for: u32,
}

impl Gate {
    /// A frame's level (RMS, 0..1): whether to send it.
    pub fn open(&mut self, rms: f32) -> bool {
        // The noise floor follows the quiet slowly and the loud hardly at all.
        let a = if rms < self.noise || self.noise == 0.0 { 0.2 } else { 0.002 };
        self.noise += (rms - self.noise) * a;
        if rms > (self.noise * 3.0).max(0.01) {
            self.open_for = 8; // 320 ms
        } else {
            self.open_for = self.open_for.saturating_sub(1);
        }
        self.open_for > 0
    }
}

/// A frame's level, 0..1.
pub fn rms(pcm: &[f32]) -> f32 {
    if pcm.is_empty() {
        return 0.0;
    }
    (pcm.iter().map(|x| x * x).sum::<f32>() / pcm.len() as f32).sqrt()
}


#[cfg(test)]
mod tests {
    use super::*;

    /// The task's numbers: whisper 3 m, normal 15 m, shout 30 m; louder near, nothing past it.
    #[test]
    fn a_voice_is_louder_near_and_silent_past_its_range() {
        assert_eq!(Range::Normal.metres(), 15.0);
        assert_eq!(gain(1.0, 15.0), 1.0);
        assert!((gain(8.0, 15.0) - 1.5 / 8.0).abs() < 1.0e-6);
        assert!(gain(12.0, 15.0) < gain(10.0, 15.0) && gain(12.0, 15.0) > 0.0);
        assert_eq!(gain(15.0, 15.0), 0.0);
        assert_eq!(gain(20.0, 15.0), 0.0);
        assert_eq!(gain(3.0, Range::Whisper.metres()), 0.0);
        assert!(gain(25.0, Range::Shout.metres()) > 0.0);
        assert_eq!(Range::of_bits(Range::Shout.bits()), Range::Shout);
        assert_eq!(Range::parse("Крик"), Some(Range::Shout));
    }

    /// Facing north (heading 0), a voice to the east is on the right; facing south, on the left;
    /// one straight ahead is in the middle; the two sides add up to the same power.
    #[test]
    fn a_voice_comes_from_where_the_speaker_stands() {
        let me = [0.0, 0.0, 0.0];
        let (l, r) = pan(me, 0.0, [5.0, 0.0, 0.0]);
        assert!(r > 0.99 && l < 0.01, "{l} {r}");
        let (l, r) = pan(me, 180.0, [5.0, 0.0, 0.0]);
        assert!(l > 0.99 && r < 0.01, "{l} {r}");
        let (l, r) = pan(me, 0.0, [0.0, 5.0, 0.0]);
        assert!((l - r).abs() < 1.0e-5);
        // Heading 90 (looking west): north is on the right.
        let (l, r) = pan(me, 90.0, [0.0, 5.0, 0.0]);
        assert!(r > 0.99 && l < 0.01, "{l} {r}");
        let (l, r) = pan(me, 33.0, [3.0, -2.0, 0.0]);
        assert!((l * l + r * r - 1.0).abs() < 1.0e-5);
    }

    #[test]
    fn a_wall_a_room_or_a_car_muffles_and_more_of_them_more() {
        assert_eq!(muffle(Between::default()), (1.0, None));
        assert_eq!(muffle(Between { wall: true, ..Between::default() }), (0.5, Some(2000.0)));
        assert_eq!(muffle(Between { dazed: true, ..Between::default() }).1, Some(2000.0));
        assert_eq!(muffle(Between { wall: true, other_car: true, ..Between::default() }), (0.3, Some(1200.0)));
    }

    /// RMS of a sine of `hz` through `f`, after it settles.
    fn through(hz: f32, mut f: impl FnMut(f32) -> f32) -> f32 {
        let n = RATE as usize / 2;
        let mut sum = 0.0;
        for i in 0..n {
            let y = f(0.25 * (std::f32::consts::TAU * hz * i as f32 / RATE as f32).sin());
            if i > n / 2 {
                sum += y * y;
            }
        }
        (sum / (n / 2) as f32).sqrt()
    }

    /// A phone's band is 300–3400 Hz: a 1 kHz voice passes, a 100 Hz hum and an 8 kHz hiss do not.
    #[test]
    fn the_phone_keeps_a_phones_band() {
        let flat = through(1000.0, |x| x);
        let mut p = Phone::default();
        let mid = through(1000.0, |x| p.run(x));
        let mut p = Phone::default();
        let low = through(100.0, |x| p.run(x));
        let mut p = Phone::default();
        let high = through(8000.0, |x| p.run(x));
        let db = |a: f32| 20.0 * (a / flat).log10();
        assert!(db(mid).abs() < 3.0, "1 kHz {:.1} dB", db(mid));
        assert!(db(low) < -12.0, "100 Hz {:.1} dB", db(low));
        assert!(db(high) < -12.0, "8 kHz {:.1} dB", db(high));
        // A muffled voice: 2 kHz cut off, 6 kHz well below.
        let mut lp = Biquad::low_pass(2000.0);
        assert!(20.0 * (through(6000.0, |x| lp.run(x)) / flat).log10() < -15.0);
    }

    #[test]
    fn a_frame_goes_out_and_comes_back_as_the_server_lays_it() {
        let mut out = Vec::new();
        encode(0x1234, Range::Shout, &[7, 8, 9], &mut out);
        assert_eq!(out, [1, 0x12, 0x34, 2, 7, 8, 9]);
        // The server puts the speaker's slot after the kind.
        let from = [1, 0, 5, 0x12, 0x34, 2, 7, 8, 9];
        let got = Incoming::read(&from).unwrap();
        assert_eq!((got.slot, got.seq, got.range, got.opus), (5, 0x1234, Range::Shout, &[7u8, 8, 9][..]));
        assert_eq!(Incoming::read(&[2, 0, 5, 0, 1, 1, 0]), None);
        assert_eq!(Incoming::read(&[1, 0, 5]), None);
    }

    /// The buffer waits for HOLD_MIN, plays in order across a reorder and the u16's wrap, fills a
    /// lost frame, holds more after it runs dry, and drops the oldest of a burst.
    #[test]
    fn the_buffer_plays_in_order_and_rides_out_gaps() {
        let t = Instant::now();
        let mut j = Jitter::new(t);
        let f = |n: u8| vec![n];
        j.push(65534, &f(1));
        assert_eq!(j.pop(t), Pop::Wait, "60 ms not here yet");
        j.push(0, &f(3)); // overtook 65535
        j.push(65535, &f(2));
        assert_eq!(j.pop(t), Pop::Frame(f(1)));
        assert_eq!(j.pop(t), Pop::Frame(f(2)));
        assert_eq!(j.pop(t), Pop::Frame(f(3)));
        // 1 lost, 2 here: the gap is filled.
        j.push(2, &f(5));
        assert_eq!(j.pop(t), Pop::Lost);
        assert_eq!(j.pop(t), Pop::Frame(f(5)));
        // Dry: hold grows a step; a late frame of a turn gone is dropped.
        assert_eq!(j.pop(t), Pop::Wait);
        assert_eq!(j.hold(), HOLD_MIN + STEP);
        j.push(1, &f(9));
        assert!(j.frames.is_empty());
        // A burst of 20 frames (800 ms) after a stall: no more than HOLD_MAX + hold kept.
        for k in 3..23u16 {
            j.push(k, &f(k as u8));
        }
        assert!(j.held() <= HOLD_MAX + j.hold());
        // A calm run brings the hold down again.
        assert!(matches!(j.pop(t), Pop::Frame(_)));
        assert!(matches!(j.pop(t + CALM), Pop::Frame(_)));
        assert_eq!(j.hold(), HOLD_MIN);
    }

    #[test]
    fn the_talk_key_is_not_one_the_build_or_the_rp_uses() {
        let home = 0x24;
        assert_eq!(talk_key("N", home, &[]), Ok(0x4E));
        assert_eq!(talk_key("caps", home, &[]), Ok(0x14));
        for k in ["home", "F10", "T", "e", "Y", "F5", "f6", "F8", "0xDB", "0xdd"] {
            assert_eq!(talk_key(k, home, &[]), Err("key_taken"), "{k}");
        }
        // The character menu moved to F2: Home is free, F2 is not.
        assert_eq!(talk_key("home", 0x71, &[]), Ok(0x24));
        assert_eq!(talk_key("F2", 0x71, &[]), Err("key_taken"));
        // The answer key cannot be the talk key.
        assert_eq!(talk_key("pageup", home, &[0x21]), Err("key_taken"));
        assert_eq!(talk_key("nosuchkey", home, &[]), Err("bad_key"));
    }

    /// The settings come back as kept; a broken file keeps the defaults (microphone off).
    #[test]
    fn the_settings_are_kept_and_the_microphone_starts_off() {
        let d = Settings::default();
        assert!(!d.mic && !d.always && d.key == "U" && d.range == Range::Normal);
        let mut s = d.clone();
        s.mic = true;
        s.always = true;
        s.range = Range::Shout;
        s.in_dev = "USB Mic#2".into();
        s.volume = 150;
        assert_eq!(Settings::from_ini(&s.to_ini()), s);
        assert_eq!(Settings::from_ini("volume=999\nkey=nosuch\nrange=?"), d);
    }

    /// F10's orders, as the contract says: codes, devices by id, a mute by uid, a call by number.
    #[test]
    fn f10s_orders_change_the_settings_or_say_why_not() {
        let f = |kv: &[(&str, &str)]| kv.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect::<Vec<_>>();
        let devs = vec![
            Device { input: true, id: "Mic".into(), name: "Mic".into() },
            Device { input: true, id: "Mic#2".into(), name: "Mic".into() },
        ];
        let home = 0x24;
        let mut s = Settings::default();
        assert_eq!(order(&mut s, "voice_mic", &f(&[("value", "on")]), home, &devs), Ok(Effect::Saved));
        assert!(s.mic);
        assert_eq!(order(&mut s, "voice_mic", &f(&[("value", "maybe")]), home, &devs), Err("bad_value"));
        assert_eq!(order(&mut s, "voice_key", &f(&[("key", "F8")]), home, &devs), Err("key_taken"));
        assert_eq!(order(&mut s, "voice_key", &f(&[("key", "PageUp")]), home, &devs), Err("key_taken"));
        assert_eq!(order(&mut s, "voice_key", &f(&[("key", "B")]), home, &devs), Ok(Effect::Saved));
        assert_eq!(s.key, "B");
        assert_eq!(order(&mut s, "voice_device", &f(&[("kind", "in"), ("id", "Mic#2")]), home, &devs), Ok(Effect::Saved));
        assert_eq!(s.in_dev, "Mic#2");
        assert_eq!(order(&mut s, "voice_device", &f(&[("kind", "in"), ("id", "Mic#3")]), home, &devs), Err("no_device"));
        assert_eq!(order(&mut s, "voice_range", &f(&[("value", "whisper")]), home, &devs), Ok(Effect::Saved));
        assert_eq!(s.range, Range::Whisper);
        assert_eq!(order(&mut s, "voice_volume", &f(&[("value", "201")]), home, &devs), Err("bad_value"));
        assert_eq!(
            order(&mut s, "voice_mute", &f(&[("uid", "u7"), ("value", "on")]), home, &devs),
            Ok(Effect::Mute("u7".into(), true))
        );
        assert_eq!(order(&mut s, "call", &f(&[("number", "123456")]), home, &devs), Ok(Effect::Call("123456".into())));
        assert_eq!(order(&mut s, "call_answer", &f(&[("id", "x")]), home, &devs), Err("no_call"));
        assert_eq!(order(&mut s, "call_decline", &f(&[("id", "4")]), home, &devs), Ok(Effect::Decline(4)));
        assert_eq!(order(&mut s, "call_key", &f(&[("which", "answer"), ("key", "B")]), home, &devs), Err("key_taken"));
        assert!(is_order("voice_test") && is_order("call_hangup") && !is_order("rp_call"));
    }

    #[test]
    fn two_devices_of_one_name_are_told_apart() {
        let names: Vec<String> = ["Mic", "Headset", "Mic"].iter().map(|s| s.to_string()).collect();
        assert_eq!(device_ids(&names), ["Mic", "Headset", "Mic#2"]);
    }

    /// The server's states, a refusal, and the phone's mark on a frame.
    #[test]
    fn a_calls_states_and_a_phone_frame() {
        let t = Instant::now();
        let mut c = CallState::default();
        c.told(3, "ringing_in", "555", "", t);
        assert!(c.ringing_in() && c.live() && c.id == 3);
        c.told(3, "talking", "", "", t);
        assert!(c.since == Some(t) && c.number == "555");
        c.told(3, "ended", "", "hangup", t);
        assert!(!c.live() && c.since.is_none());
        c.refused("busy");
        assert_eq!(c.state, "busy");
        c.refused("jailed");
        assert_eq!((c.state.as_str(), c.why_code.as_str()), ("ended", "jailed"));
        let frame = [1, 0, 9, 0, 1, 0b101, 0xAA];
        let f = Incoming::read(&frame).unwrap();
        assert!(f.phone && f.range == Range::Normal && f.slot == 9);
    }

    /// A test file: 16-bit stereo at 24 kHz comes out mono at 48 kHz, twice as many samples.
    #[test]
    fn a_wav_file_becomes_the_microphone() {
        let mut w = Vec::new();
        let samples: Vec<i16> = vec![16384, 16384, -16384, -16384, 0, 0];
        let data: Vec<u8> = samples.iter().flat_map(|s| s.to_le_bytes()).collect();
        w.extend_from_slice(b"RIFF");
        w.extend_from_slice(&(36 + data.len() as u32).to_le_bytes());
        w.extend_from_slice(b"WAVEfmt ");
        w.extend_from_slice(&16u32.to_le_bytes());
        w.extend_from_slice(&[1, 0, 2, 0]);
        w.extend_from_slice(&24_000u32.to_le_bytes());
        w.extend_from_slice(&(24_000u32 * 4).to_le_bytes());
        w.extend_from_slice(&[4, 0, 16, 0]);
        w.extend_from_slice(b"data");
        w.extend_from_slice(&(data.len() as u32).to_le_bytes());
        w.extend_from_slice(&data);
        let m = wav_mono(&w).unwrap();
        assert_eq!(m.len(), 6);
        assert!((m[0] - 0.5).abs() < 1e-3 && (m[1] - 0.0).abs() < 1e-3 && (m[2] + 0.5).abs() < 1e-3);
        assert!(wav_mono(b"not a wav").is_none());
    }

    /// The gate opens on a voice over the room's noise, stays open a moment after, then closes.
    #[test]
    fn the_gate_lets_a_voice_through_and_not_the_room() {
        let mut g = Gate::default();
        for _ in 0..50 {
            assert!(!g.open(0.003));
        }
        assert!(g.open(0.1));
        assert!(g.open(0.003), "held a moment after");
        let closed = (0..10).map(|_| g.open(0.003)).last().unwrap();
        assert!(!closed);
    }

    /// Not a unit test: the check of opus-pure against libopus (the coordinator, 22.12), run by hand
    /// with `LINKOARTS_OPUS_CHECK=<dir>` holding `voice-test.wav`. Writes `pure.opuspk` (each
    /// packet as a u16 LE length and its bytes), `pure-dec.wav` and `pure-loss10.wav` (every tenth
    /// packet lost, the decoder filling the gap); a browser page decodes the packets with libopus
    /// and compares (`D:\claude-build\rp-voice\test\opus-check.html`).
    #[test]
    #[ignore]
    fn opus_pure_check_files() {
        let Some(dir) = std::env::var_os("LINKOARTS_OPUS_CHECK") else { return };
        let dir = std::path::PathBuf::from(dir);
        let pcm = wav_mono(&std::fs::read(dir.join("voice-test.wav")).unwrap()).unwrap();
        let mut enc = opus_pure::OpusEncoder::new(RATE as i32, 1, opus_pure::Application::Voip).unwrap();
        enc.bitrate_bps = 24_000;
        enc.use_inband_fec = true;
        enc.packet_loss_perc = 5;
        let mut packets: Vec<Vec<u8>> = Vec::new();
        let mut buf = vec![0u8; 400];
        for f in pcm.chunks_exact(FRAME) {
            let n = enc.encode(f, FRAME, &mut buf).unwrap();
            packets.push(buf[..n].to_vec());
        }
        let mut file = Vec::new();
        for p in &packets {
            file.extend_from_slice(&(p.len() as u16).to_le_bytes());
            file.extend_from_slice(p);
        }
        std::fs::write(dir.join("pure.opuspk"), file).unwrap();
        let decode = |lose: usize| {
            let mut dec = opus_pure::OpusDecoder::new(RATE as i32, 1).unwrap();
            let mut out = Vec::new();
            let mut frame = vec![0f32; FRAME];
            for (i, p) in packets.iter().enumerate() {
                let lost = lose > 0 && i % lose == lose - 1;
                let n = dec.decode(if lost { &[] } else { p }, FRAME, &mut frame).unwrap();
                out.extend_from_slice(&frame[..n]);
            }
            out
        };
        let wav = |pcm: &[f32]| {
            let data: Vec<u8> = pcm.iter().flat_map(|x| ((x.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes()).collect();
            let mut w = Vec::new();
            w.extend_from_slice(b"RIFF");
            w.extend_from_slice(&(36 + data.len() as u32).to_le_bytes());
            w.extend_from_slice(b"WAVEfmt ");
            w.extend_from_slice(&16u32.to_le_bytes());
            w.extend_from_slice(&[1, 0, 1, 0]);
            w.extend_from_slice(&RATE.to_le_bytes());
            w.extend_from_slice(&(RATE * 2).to_le_bytes());
            w.extend_from_slice(&[2, 0, 16, 0]);
            w.extend_from_slice(b"data");
            w.extend_from_slice(&(data.len() as u32).to_le_bytes());
            w.extend_from_slice(&data);
            w
        };
        std::fs::write(dir.join("pure-dec.wav"), wav(&decode(0))).unwrap();
        std::fs::write(dir.join("pure-loss10.wav"), wav(&decode(10))).unwrap();
        let bytes: usize = packets.iter().map(Vec::len).sum();
        println!("opus-pure: {} packets, {:.1} kbit/s", packets.len(), bytes as f64 * 8.0 / (packets.len() as f64 * 0.04) / 1000.0);
    }
}
