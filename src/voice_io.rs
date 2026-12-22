//! LinkoArts: the sound card for the RP voice (`crate::voice_net`), through Windows' own waveIn and
//! waveOut (winmm: in every Windows and in Wine, no library to ship). 48 kHz, 16 bit; the microphone
//! mono in 40 ms blocks, the speakers stereo in 20 ms blocks. A device that goes away gives an error
//! here, never a crash: the caller closes it and opens the system's default again.
//!
//! The buffers are polled for their done flag (no callback thread of winmm's): each side is one
//! thread of the voice's own.

use std::time::Duration;

use crate::voice::{FRAME, RATE};

const WAVE_MAPPER: u32 = 0xFFFF_FFFF;
const WHDR_DONE: u32 = 1;
const BUFFERS: usize = 4;
/// The speakers' block: 20 ms of stereo.
pub const OUT_FRAMES: usize = (RATE as usize) / 50;

#[repr(C)]
struct WaveFormat {
    tag: u16,
    channels: u16,
    rate: u32,
    bytes_per_sec: u32,
    align: u16,
    bits: u16,
    extra: u16,
}

#[repr(C)]
struct WaveHdr {
    data: *mut u8,
    len: u32,
    recorded: u32,
    user: usize,
    flags: u32,
    loops: u32,
    next: *mut WaveHdr,
    reserved: usize,
}

#[repr(C)]
struct InCaps {
    mid: u16,
    pid: u16,
    driver: u32,
    name: [u16; 32],
    formats: u32,
    channels: u16,
    reserved: u16,
}

#[repr(C)]
struct OutCaps {
    mid: u16,
    pid: u16,
    driver: u32,
    name: [u16; 32],
    formats: u32,
    channels: u16,
    reserved: u16,
    support: u32,
}

#[link(name = "winmm")]
unsafe extern "system" {
    fn waveInGetNumDevs() -> u32;
    fn waveInGetDevCapsW(id: usize, caps: *mut InCaps, size: u32) -> u32;
    fn waveInOpen(h: *mut isize, id: u32, fmt: *const WaveFormat, cb: usize, inst: usize, flags: u32) -> u32;
    fn waveInPrepareHeader(h: isize, hdr: *mut WaveHdr, size: u32) -> u32;
    fn waveInUnprepareHeader(h: isize, hdr: *mut WaveHdr, size: u32) -> u32;
    fn waveInAddBuffer(h: isize, hdr: *mut WaveHdr, size: u32) -> u32;
    fn waveInStart(h: isize) -> u32;
    fn waveInReset(h: isize) -> u32;
    fn waveInClose(h: isize) -> u32;
    fn waveOutGetNumDevs() -> u32;
    fn waveOutGetDevCapsW(id: usize, caps: *mut OutCaps, size: u32) -> u32;
    fn waveOutOpen(h: *mut isize, id: u32, fmt: *const WaveFormat, cb: usize, inst: usize, flags: u32) -> u32;
    fn waveOutPrepareHeader(h: isize, hdr: *mut WaveHdr, size: u32) -> u32;
    fn waveOutUnprepareHeader(h: isize, hdr: *mut WaveHdr, size: u32) -> u32;
    fn waveOutWrite(h: isize, hdr: *mut WaveHdr, size: u32) -> u32;
    fn waveOutReset(h: isize) -> u32;
    fn waveOutClose(h: isize) -> u32;
}

fn format(channels: u16) -> WaveFormat {
    WaveFormat {
        tag: 1,
        channels,
        rate: RATE,
        bytes_per_sec: RATE * 2 * u32::from(channels),
        align: 2 * channels,
        bits: 16,
        extra: 0,
    }
}

fn name_of(raw: &[u16; 32]) -> String {
    let end = raw.iter().position(|c| *c == 0).unwrap_or(raw.len());
    String::from_utf16_lossy(&raw[..end]).replace(['\r', '\n'], " ")
}

/// The devices' names, in the system's order (their index is winmm's id).
pub fn inputs() -> Vec<String> {
    let n = unsafe { waveInGetNumDevs() };
    (0..n)
        .map(|i| {
            let mut c: InCaps = unsafe { std::mem::zeroed() };
            let ok = unsafe { waveInGetDevCapsW(i as usize, &mut c, std::mem::size_of::<InCaps>() as u32) } == 0;
            if ok { name_of(&c.name) } else { format!("#{i}") }
        })
        .collect()
}

pub fn outputs() -> Vec<String> {
    let n = unsafe { waveOutGetNumDevs() };
    (0..n)
        .map(|i| {
            let mut c: OutCaps = unsafe { std::mem::zeroed() };
            let ok = unsafe { waveOutGetDevCapsW(i as usize, &mut c, std::mem::size_of::<OutCaps>() as u32) } == 0;
            if ok { name_of(&c.name) } else { format!("#{i}") }
        })
        .collect()
}

/// winmm's id of the device kept as `id` among `ids` (the system's default when `default` or gone).
pub fn pick(ids: &[String], id: &str) -> (u32, bool) {
    if id == "default" {
        return (WAVE_MAPPER, false);
    }
    match ids.iter().position(|d| d == id) {
        Some(i) => (i as u32, false),
        None => (WAVE_MAPPER, true),
    }
}

struct Blocks {
    hdrs: Vec<Box<WaveHdr>>,
    data: Vec<Vec<u8>>,
}

impl Blocks {
    fn new(bytes: usize) -> Blocks {
        let mut data: Vec<Vec<u8>> = (0..BUFFERS).map(|_| vec![0u8; bytes]).collect();
        let hdrs = data
            .iter_mut()
            .map(|d| {
                Box::new(WaveHdr {
                    data: d.as_mut_ptr(),
                    len: bytes as u32,
                    recorded: 0,
                    user: 0,
                    flags: 0,
                    loops: 0,
                    next: std::ptr::null_mut(),
                    reserved: 0,
                })
            })
            .collect();
        Blocks { hdrs, data }
    }
}

const HDR: u32 = std::mem::size_of::<WaveHdr>() as u32;

/// The microphone, open.
pub struct Mic {
    h: isize,
    blocks: Blocks,
    next: usize,
}

// The handle and the buffers are only touched by the thread that owns the Mic.
unsafe impl Send for Mic {}

impl Mic {
    pub fn open(device: u32) -> Result<Mic, u32> {
        let fmt = format(1);
        let mut h: isize = 0;
        let r = unsafe { waveInOpen(&mut h, device, &fmt, 0, 0, 0) };
        if r != 0 {
            return Err(r);
        }
        let mut m = Mic { h, blocks: Blocks::new(FRAME * 2), next: 0 };
        for i in 0..BUFFERS {
            let hdr: *mut WaveHdr = &mut *m.blocks.hdrs[i];
            let r = unsafe { waveInPrepareHeader(h, hdr, HDR) };
            let r = if r == 0 { unsafe { waveInAddBuffer(h, hdr, HDR) } } else { r };
            if r != 0 {
                return Err(r);
            }
        }
        let r = unsafe { waveInStart(h) };
        if r != 0 {
            return Err(r);
        }
        Ok(m)
    }

    /// The next 40 ms, waiting for it at most `wait`; `Ok(None)` if not yet, `Err` when the device
    /// failed (unplugged).
    pub fn read(&mut self, out: &mut [f32], wait: Duration) -> Result<bool, u32> {
        let until = std::time::Instant::now() + wait;
        let i = self.next;
        loop {
            // The driver sets the flag from its own thread: read it as it is in memory now.
            let flags = unsafe { std::ptr::read_volatile(&self.blocks.hdrs[i].flags) };
            if flags & WHDR_DONE != 0 {
                break;
            }
            if std::time::Instant::now() >= until {
                return Ok(false);
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        let got = (self.blocks.hdrs[i].recorded as usize).min(FRAME * 2);
        let data = &self.blocks.data[i];
        for (k, o) in out.iter_mut().enumerate().take(FRAME) {
            *o = if 2 * k + 1 < got { f32::from(i16::from_le_bytes([data[2 * k], data[2 * k + 1]])) / 32768.0 } else { 0.0 };
        }
        let hdr: *mut WaveHdr = &mut *self.blocks.hdrs[i];
        unsafe { (*hdr).flags &= !WHDR_DONE };
        let r = unsafe { waveInAddBuffer(self.h, hdr, HDR) };
        self.next = (i + 1) % BUFFERS;
        if r != 0 { Err(r) } else { Ok(true) }
    }
}

impl Drop for Mic {
    fn drop(&mut self) {
        unsafe {
            waveInReset(self.h);
            for hdr in &mut self.blocks.hdrs {
                waveInUnprepareHeader(self.h, &mut **hdr, HDR);
            }
            waveInClose(self.h);
        }
    }
}

/// The speakers, open.
pub struct Speakers {
    h: isize,
    blocks: Blocks,
    next: usize,
    started: usize,
}

unsafe impl Send for Speakers {}

impl Speakers {
    pub fn open(device: u32) -> Result<Speakers, u32> {
        let fmt = format(2);
        let mut h: isize = 0;
        let r = unsafe { waveOutOpen(&mut h, device, &fmt, 0, 0, 0) };
        if r != 0 {
            return Err(r);
        }
        let mut s = Speakers { h, blocks: Blocks::new(OUT_FRAMES * 4), next: 0, started: 0 };
        for i in 0..BUFFERS {
            let hdr: *mut WaveHdr = &mut *s.blocks.hdrs[i];
            let r = unsafe { waveOutPrepareHeader(h, hdr, HDR) };
            if r != 0 {
                return Err(r);
            }
        }
        Ok(s)
    }

    /// Whether the next block may be written now (a free one).
    pub fn free(&self) -> bool {
        self.started < BUFFERS || unsafe { std::ptr::read_volatile(&self.blocks.hdrs[self.next].flags) } & WHDR_DONE != 0
    }

    /// 20 ms of stereo (`l, r` interleaved, ±1) played after what is queued.
    pub fn write(&mut self, block: &[f32]) -> Result<(), u32> {
        let i = self.next;
        let data = &mut self.blocks.data[i];
        for (k, x) in block.iter().take(OUT_FRAMES * 2).enumerate() {
            let v = (x.clamp(-1.0, 1.0) * 32767.0) as i16;
            data[2 * k..2 * k + 2].copy_from_slice(&v.to_le_bytes());
        }
        let hdr: *mut WaveHdr = &mut *self.blocks.hdrs[i];
        unsafe { (*hdr).flags &= !WHDR_DONE };
        let r = unsafe { waveOutWrite(self.h, hdr, HDR) };
        self.next = (i + 1) % BUFFERS;
        self.started = (self.started + 1).min(BUFFERS);
        if r != 0 { Err(r) } else { Ok(()) }
    }
}

impl Drop for Speakers {
    fn drop(&mut self) {
        unsafe {
            waveOutReset(self.h);
            for hdr in &mut self.blocks.hdrs {
                waveOutUnprepareHeader(self.h, &mut **hdr, HDR);
            }
            waveOutClose(self.h);
        }
    }
}
