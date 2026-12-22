//! LinkoArts: the RP places' audit (16.12, the owner: «метки в зданиях, на крышах и под
//! текстурами»). A research build only (`--features audit`): nothing of it is in a release.
//!
//! `Multi\audit\run.txt`, when it appears, is read as the order (`key=value` a line) and renamed
//! `running.txt`, then `done.txt`; `Multi\audit\stop.txt` ends a run. The points are
//! `Multi\audit\<points>` (`id x y [z] [heading] [radius]`, `-` for none; `#` a comment).
//!
//! * `mode=scan` — for each point: the player is held over it until the ground's collision is in
//!   (Kerosene's steps), then a grid round it (`step`, `radius`) is measured: the topmost surface
//!   of every cell (`GET_GROUND_Z` from the sky), and the surface a player on foot reaches from the
//!   street — a walk from the nearest road node (and the lowest cell of the rim), a cell to the
//!   next when the ground there is within `rise` up and `drop` down and two lines between them
//!   (shin and head) hit nothing of the map. Each reached cell: its height, the steps from the
//!   street, the interior there (`GET_INTERIOR_AT_COORDS`), whether its collision is marked
//!   outside, whether the head room is low, whether an object or a car was in the way. Written as
//!   `out\<id>.json` (the point, the column of surfaces under it, the node, the interiors met)
//!   and `out\<id>.bin` (the grid's arrays, little-endian: `top` f32, `walk` f32, `dist` f32,
//!   `interior` i32, `flags` u8, each `(2n+1)²`).
//! * `mode=verify` — for each point (with z and a heading): the player is put there as the
//!   server's teleport would, let go, and after a moment what became of them is written to
//!   `verify.tsv` (the feet, the ground, the water, the interior, the room).
//! * `census=<n>` — before the points: the first n interior handles (1, 129, 257, ...) that the game says are valid, with where
//!   they are and their names' hashes (`interiors.tsv`).
//!
//! A picture of each point: `log.txt` gets `shot <name>`; a script outside the game takes the
//! window and writes `shots\<name>.jpg`, which the run waits for (not longer than 2.5 s).

use super::*;
use std::collections::VecDeque;
use std::io::Write;

const REQUEST_COLLISION_AT_COORD: u64 = 0x9D5F_CC36_F5C8_DF0E;
const HAS_COLLISION_LOADED_AROUND_ENTITY: u64 = 0xAD46_30A3_414E_9FF6;
const GET_INTERIOR_AT_COORDS: u64 = 0xA3B9_6F8F_322C_9361;
const GET_INTERIOR_FROM_COLLISION: u64 = 0xDE70_5969_AFAB_2E5A;
const IS_COLLISION_MARKED_OUTSIDE: u64 = 0xAE81_DA4D_0D6E_C694;
const IS_VALID_INTERIOR: u64 = 0xA608_6093_FE83_E4CE;
const IS_INTERIOR_READY: u64 = 0x2BA2_4037_6BEA_9F2D;
const GET_INTERIOR_LOCATION_AND_NAMEHASH: u64 = 0xC3D4_FD79_7BAE_1782;
const GET_INTERIOR_FROM_ENTITY: u64 = 0xA89B_909E_4BE8_9767;
const GET_ROOM_KEY_FROM_ENTITY: u64 = 0x14AD_5039_F891_B91F;
const GET_CLOSEST_VEHICLE_NODE_WITH_HEADING: u64 = 0x34DB_CCAB_DC30_02B3;
const GET_SAFE_COORD_FOR_PED: u64 = 0x75BE_6635_49E3_7178;
const IS_ENTITY_IN_WATER: u64 = 0x53BB_98DC_221A_3EDA;
const CREATE_CAMERA: u64 = 0x15B9_93B9_A832_0786;
const SET_CAM_ACTIVE: u64 = 0x9EC7_FF37_78D6_A435;
const RENDER_SCRIPT_CAMS: u64 = 0x1B6B_D1B0_CCD7_EE98;
const SET_CAM_COORD: u64 = 0x611B_6219_0611_82BE;
const SET_CAM_ROT: u64 = 0xF528_78E6_9C20_597E;
const POINT_CAM_AT_COORD: u64 = 0xE3C5_BF3D_6B74_C6CB;
const SET_CAM_FOV: u64 = 0x7726_2BD6_D899_91A6;
const IS_CAM_RENDERING: u64 = 0x3AC9_2C60_BBEA_0759;
const DESTROY_CAM: u64 = 0x2802_AEBA_B198_1F49;
/// The camera type Kerosene's freecam renders with on this build.
const KEROSENE_CAMERA: u32 = 0x0192_86A9;

/// Kerosene's hold heights (m) and times (ms) while the ground's collision streams in.
const STEPS: [(f32, u64); 7] = [(40.0, 1400), (140.0, 700), (8.0, 700), (280.0, 600), (450.0, 600), (650.0, 600), (850.0, 600)];
const GROUND_BUDGET: Duration = Duration::from_secs(10);
/// The shape test's flags the calibration rays are cast with.
const RAY_FLAGS: [i64; 11] = [1, 2, 4, 8, 16, 32, 64, 128, 256, 511, -1];
const RAY_REACH: f32 = 30.0;

/// A cell's bits in `flags`.
const REACHED: u8 = 1;
const OUTSIDE: u8 = 2;
const THROUGH_OBJECT: u8 = 4;
const THROUGH_CAR: u8 = 8;
const LOW_CEILING: u8 = 16;
/// The seed a cell was reached from, in the top bits: 1 the road node, 2 the safe spot, 3 the rim.
const SEED_SHIFT: u8 = 5;
/// A site of whose surfaces fewer than this many in a hundred were walked is measured again,
/// `WIDE` times wider (not wider than `WIDE_MAX_M`).
const LITTLE_PCT: usize = 15;
/// Verify: the walk from the street's side is given this long, s.
const WALK_S: u64 = 15;
/// How far behind a player the camera's room is measured, m.
const BEHIND_M: f32 = 3.5;
const WIDE: f32 = 2.5;
const WIDE_MAX_M: f32 = 110.0;
/// A rim cell at least this high is dry land (the sea lies at zero, its bed below).
const DRY_Z: f32 = 0.3;
const GET_SCENARIO_POINTS_IN_AREA: u64 = 0x1421_E34A_CBA1_3C48;
const GET_SCENARIO_POINT_TYPE: u64 = 0x5197_8550_56DB_AF4A;
const GET_SCENARIO_POINT_COORDS: u64 = 0xDE9F_8FD6_57BA_D22C;
const GET_SCENARIO_POINT_HEADING: u64 = 0xB455_7A3C_46C1_58E7;
const GET_CLOSEST_OBJECT_OF_TYPE: u64 = 0xB6C9_BC96_1EBC_05DD;
const IS_POINT_ON_ROAD: u64 = 0x03AC_94F6_EDA4_0B54;
/// The survey's square: this many cells of 1 m each way from the point, row by row from the
/// south-west; and a cell's bits: the game's road; a wall or an object within `TIGHT_M`; no straight
/// way from the point; a car there.
const SURVEY_N: i32 = 12;
const S_ROAD: u8 = 1;
const S_TIGHT: u8 = 2;
const S_BLOCKED: u8 = 4;
const S_CAR: u8 = 8;
const TIGHT_M: f32 = 0.6;
/// The ground is waited for this long at a point.
const SURVEY_WAIT: Duration = Duration::from_secs(9);

#[repr(C, align(16))]
struct Cells([f32; 4]);
#[repr(C, align(16))]
struct Wide([u64; 2]);

#[derive(Clone, Copy, PartialEq, Debug)]
enum Mode {
    Scan,
    Verify,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum CamWay {
    Off,
    Point,
    RotDeg,
    RotRad,
}

#[derive(Clone, Debug)]
struct Params {
    mode: Mode,
    points: String,
    step: f32,
    radius: f32,
    flags: i64,
    rise: f32,
    drop: f32,
    only: Vec<String>,
    shots: bool,
    shot_ms: u64,
    node: bool,
    safe: bool,
    rays: bool,
    census: u32,
    budget_ms: u64,
    settle_ms: u64,
    cam: CamWay,
    redo: bool,
    stand_ms: u64,
    /// Verify: after the picture, `use <id>` in the log and this long waited: a script outside the
    /// game holds the place's key meanwhile (its prompt is there or not, the op is sent or not).
    use_key: bool,
    use_ms: u64,
    /// Scan: the game's scenario points round each site to `audit/scenarios.tsv` (an ATM's
    /// `prop_atm_withdrawal` among them): an experiment, off unless asked.
    scen: bool,
    /// Scan: the ATMs round each site to `audit/atms.tsv` (`atm_census`); `atm_only`: that and
    /// nothing else (no grid), a quick pass over many sites.
    atm: bool,
    atm_only: bool,
    /// Scan: the nearest road node of each point to `audit/roads.tsv` and nothing else (no grid).
    road_only: bool,
    /// Scan: round each point (with its z) where the road is, the kerb, walls, objects and cars, to
    /// `audit/survey.jsonl`, and a picture of the player standing there (22.12, the coordinator: a
    /// guide on the carriageway, an ATM's point at the kerb with no ATM by it). No grid of the site.
    survey: bool,
}

impl Params {
    fn parse(text: &str) -> Params {
        let mut p = Params {
            mode: Mode::Scan,
            points: "points.tsv".into(),
            step: 0.75,
            radius: 36.0,
            flags: 1,
            rise: 0.6,
            drop: 1.2,
            only: Vec::new(),
            shots: true,
            shot_ms: 1200,
            node: true,
            safe: false,
            rays: true,
            census: 0,
            budget_ms: 8,
            settle_ms: 1500,
            cam: CamWay::Point,
            redo: false,
            stand_ms: 1500,
            use_key: false,
            use_ms: 3500,
            scen: false,
            atm: false,
            atm_only: false,
            road_only: false,
            survey: false,
        };
        for line in text.lines() {
            let Some((k, v)) = line.split_once('=') else { continue };
            let (k, v) = (k.trim(), v.trim());
            let num = v.replace(',', ".").parse::<f32>().ok().filter(|n| n.is_finite());
            let on = matches!(v, "1" | "true" | "yes" | "on");
            match k {
                "mode" => p.mode = if v == "verify" { Mode::Verify } else { Mode::Scan },
                "points" if !v.is_empty() && !v.contains(['/', '\\', ':']) => p.points = v.into(),
                "step" => p.step = num.unwrap_or(p.step).clamp(0.25, 5.0),
                "radius" => p.radius = num.unwrap_or(p.radius).clamp(4.0, 120.0),
                "flags" => p.flags = v.parse().unwrap_or(p.flags),
                "rise" => p.rise = num.unwrap_or(p.rise).clamp(0.1, 2.0),
                "drop" => p.drop = num.unwrap_or(p.drop).clamp(0.1, 6.0),
                "only" => p.only = v.split(';').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect(),
                "shots" => p.shots = on,
                "shot_ms" => p.shot_ms = v.parse().unwrap_or(p.shot_ms).clamp(100, 20_000),
                "node" => p.node = on,
                "safe" => p.safe = on,
                "rays" => p.rays = on,
                "census" => p.census = v.parse().unwrap_or(0),
                "budget_ms" => p.budget_ms = v.parse().unwrap_or(p.budget_ms).clamp(1, 200),
                "settle_ms" => p.settle_ms = v.parse().unwrap_or(p.settle_ms).clamp(200, 20_000),
                "stand_ms" => p.stand_ms = v.parse().unwrap_or(p.stand_ms).clamp(200, 20_000),
                "redo" => p.redo = on,
                "use" => p.use_key = on,
                "scen" => p.scen = on,
                "atm" => p.atm = on,
                "atm_only" => p.atm_only = on,
                "road_only" => p.road_only = on,
                "survey" => p.survey = on,
                "use_ms" => p.use_ms = v.parse().unwrap_or(p.use_ms).clamp(500, 20_000),
                "cam" => {
                    p.cam = match v {
                        "off" | "0" => CamWay::Off,
                        "rot_deg" => CamWay::RotDeg,
                        "rot_rad" => CamWay::RotRad,
                        _ => CamWay::Point,
                    }
                }
                _ => {}
            }
        }
        p
    }
}

#[derive(Clone, Debug, PartialEq)]
struct Site {
    id: String,
    x: f32,
    y: f32,
    z: Option<f32>,
    h: Option<f32>,
    radius: Option<f32>,
    /// Verify: where the player is put first, on the street's side, to walk to the point from.
    from: Option<[f32; 3]>,
}

/// The points file: `id x y [z] [heading] [radius] [from_x from_y from_z]`, `-` for none.
fn sites_of(text: &str) -> Vec<Site> {
    let mut out = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut it = line.split_whitespace();
        let Some(id) = it.next() else { continue };
        let mut num = || it.next().and_then(|s| s.replace(',', ".").parse::<f32>().ok()).filter(|n| n.is_finite());
        let (Some(x), Some(y)) = (num(), num()) else { continue };
        let (z, h, radius) = (num(), num(), num());
        let from = match (num(), num(), num()) {
            (Some(a), Some(b), Some(c)) => Some([a, b, c]),
            _ => None,
        };
        let id: String = id.chars().map(|c| if c.is_ascii_alphanumeric() || c == '_' || c == '-' { c } else { '_' }).take(80).collect();
        out.push(Site { id, x, y, z, h, radius, from });
    }
    out
}

/// The ids `verify.tsv` has a row of (its first column; the head row's `id` is no place's).
fn verified_ids(text: &str) -> std::collections::HashSet<String> {
    text.lines().skip(1).filter_map(|l| l.split('\t').next()).filter(|id| !id.is_empty()).map(str::to_owned).collect()
}

/// The grid round a point: cell `(i, j)` is `step * (i, j)` from its middle, `i, j` in `-n..=n`.
struct Grid {
    n: i32,
    step: f32,
    cx: f32,
    cy: f32,
    top: Vec<f32>,
    walk: Vec<f32>,
    dist: Vec<f32>,
    inter: Vec<i32>,
    flag: Vec<u8>,
    queue: VecDeque<(i32, i32)>,
    reached: usize,
    probes: u64,
}

impl Grid {
    fn new(cx: f32, cy: f32, radius: f32, step: f32) -> Grid {
        let n = (radius / step).ceil().clamp(1.0, 400.0) as i32;
        let cells = ((2 * n + 1) * (2 * n + 1)) as usize;
        Grid {
            n,
            step,
            cx,
            cy,
            top: vec![f32::NAN; cells],
            walk: vec![f32::NAN; cells],
            dist: vec![f32::NAN; cells],
            inter: vec![0; cells],
            flag: vec![0; cells],
            queue: VecDeque::new(),
            reached: 0,
            probes: 0,
        }
    }

    fn side(&self) -> i32 {
        2 * self.n + 1
    }

    fn idx(&self, i: i32, j: i32) -> usize {
        ((j + self.n) * self.side() + (i + self.n)) as usize
    }

    fn inside(&self, i: i32, j: i32) -> bool {
        i * i + j * j <= self.n * self.n
    }

    fn at(&self, i: i32, j: i32) -> [f32; 2] {
        [self.cx + i as f32 * self.step, self.cy + j as f32 * self.step]
    }

    /// The cell a point is in, when it is on the grid.
    fn cell_of(&self, x: f32, y: f32) -> Option<(i32, i32)> {
        let (i, j) = (((x - self.cx) / self.step).round() as i32, ((y - self.cy) / self.step).round() as i32);
        self.inside(i, j).then_some((i, j))
    }

    /// The k-th cell, row by row.
    fn nth(&self, k: usize) -> (i32, i32) {
        let side = self.side() as usize;
        ((k % side) as i32 - self.n, (k / side) as i32 - self.n)
    }

    fn seed(&mut self, i: i32, j: i32, z: f32, kind: u8) -> bool {
        if !self.inside(i, j) || !z.is_finite() {
            return false;
        }
        let k = self.idx(i, j);
        if self.flag[k] & REACHED != 0 {
            return false;
        }
        self.walk[k] = z;
        self.dist[k] = 0.0;
        self.flag[k] |= REACHED | (kind << SEED_SHIFT);
        self.reached += 1;
        self.queue.push_back((i, j));
        true
    }

    /// The arrays as the file holds them.
    fn bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.top.len() * 17);
        for a in [&self.top, &self.walk, &self.dist] {
            for v in a.iter() {
                out.extend_from_slice(&v.to_le_bytes());
            }
        }
        for v in &self.inter {
            out.extend_from_slice(&v.to_le_bytes());
        }
        out.extend_from_slice(&self.flag);
        out
    }

    /// The reached cell nearest the middle, open to the sky first: `(i, j, z, roofed)`.
    fn nearest_reached(&self) -> Option<(i32, i32, f32, bool)> {
        let mut best: Option<(f32, i32, i32, f32, bool)> = None;
        for k in 0..self.flag.len() {
            if self.flag[k] & REACHED == 0 {
                continue;
            }
            let (i, j) = self.nth(k);
            let open = self.top[k] - self.walk[k] < 0.6;
            let d = ((i * i + j * j) as f32).sqrt() * self.step + if open { 0.0 } else { 6.0 };
            if best.is_none_or(|b| d < b.0) {
                best = Some((d, i, j, self.walk[k], !open));
            }
        }
        best.map(|b| (b.1, b.2, b.3, b.4))
    }
}

enum Phase {
    /// `good`: since when the ground is in all round; then the cells, from `k` on: (height, bits).
    Survey { since: Instant, good: Option<Instant>, k: usize, cells: Vec<(Option<f32>, u8)> },
    Census { next: u32, rows: Vec<String> },
    Begin,
    Find { step: usize, step_since: Instant, since: Instant },
    Settle { ground: f32, since: Instant, same_since: Instant },
    Tops { g: Box<Grid>, k: usize, meta: serde_json::Value },
    Warm { g: Box<Grid>, meta: serde_json::Value, until: Instant, hold: [f32; 3] },
    Walk { g: Box<Grid>, meta: serde_json::Value, since: Instant },
    Shot { since: Instant, asked: Option<Instant>, name: String },
    VPlace { since: Instant, probe_since: Option<Instant> },
    VWalk { since: Instant },
    VStand { since: Instant },
    Use { since: Instant },
    Next,
    Done,
}

#[derive(Default)]
struct Cam {
    handle: Option<i32>,
    left: Vec<u32>,
    verify_at: Option<Instant>,
    dead: bool,
    aimed: Option<([f32; 3], [f32; 3])>,
}

struct Run {
    dir: PathBuf,
    p: Params,
    sites: Vec<Site>,
    at: usize,
    phase: Phase,
    cam: Cam,
    home: Option<[f32; 3]>,
    started: Instant,
    /// Verify: the walk from the street's side, (metres left to the point, ms it took).
    walked: Option<(f32, u64)>,
    site_since: Instant,
    /// The site's grid is this many times wider than asked: a second go at a site little of which
    /// was walked (a pier whose way ashore lies beyond the grid).
    wide: f32,
    next_stop_look: Instant,
    done: usize,
}

#[derive(Default)]
pub(super) struct Audit {
    next_look: Option<Instant>,
    run: Option<Run>,
}

fn r2(v: f32) -> serde_json::Value {
    if v.is_finite() { serde_json::json!((f64::from(v) * 100.0).round() / 100.0) } else { serde_json::Value::Null }
}

fn p3(p: [f32; 3]) -> serde_json::Value {
    serde_json::json!([r2(p[0]), r2(p[1]), r2(p[2])])
}

unsafe fn freeze(hook: &Hook, e: Entity, on: bool) {
    let [a, b] = e.cells();
    unsafe { call(hook, id::FREEZE_ENTITY_POSITION, &[a, b, u64::from(on)]) };
}

unsafe fn request_collision(hook: &Hook, p: [f32; 3]) {
    let [xy, z] = pack(p);
    unsafe { call(hook, REQUEST_COLLISION_AT_COORD, &[xy, z]) };
}

unsafe fn collision_loaded(hook: &Hook, e: Entity) -> bool {
    (unsafe { cell(hook, HAS_COLLISION_LOADED_AROUND_ENTITY, &e.cells()) }) & 0xFF != 0
}

unsafe fn face(hook: &Hook, e: Entity, h: f32) {
    let [a, b] = e.cells();
    unsafe { call(hook, id::SET_ENTITY_HEADING, &[a, b, u64::from(h.to_bits())]) };
}

/// Where a line first hits something of `flags`, and what entity that is (none: the map).
/// The game's scenario points within `r` of `at`: (type, where, heading). The natives are those of
/// the game's own list (`natives.h`: `GET_SCENARIO_POINTS_IN_AREA`, `_GET_SCENARIO_POINT_TYPE`,
/// `_COORDS`, `_HEADING`); the area's points come in a buffer of 8-byte cells, its size passed after it.
unsafe fn scenario_points(hook: &Hook, at: [f32; 3], r: f32) -> Vec<(u32, [f32; 3], f32)> {
    const MOST: usize = 96;
    let mut buf = [0u64; MOST + 2];
    let [xy, z] = pack(at);
    let n = unsafe { cell(hook, GET_SCENARIO_POINTS_IN_AREA, &[xy, z, u64::from(r.to_bits()), buf.as_mut_ptr() as u64, MOST as u64]) } as u32 as i32;
    let n = n.clamp(0, MOST as i32) as usize;
    let mut out = Vec::new();
    for &h in &buf[..n] {
        let point = h & 0xFFFF_FFFF;
        if point == 0 {
            continue;
        }
        let t = unsafe { cell(hook, GET_SCENARIO_POINT_TYPE, &[point, 0]) } as u32;
        let ret = unsafe { call(hook, GET_SCENARIO_POINT_COORDS, &[point, 1]) };
        if ret.is_null() {
            continue;
        }
        let (xy, z) = unsafe { (*ret, *ret.add(1)) };
        let p = [f32::from_bits(xy as u32), f32::from_bits((xy >> 32) as u32), f32::from_bits(z as u32)];
        let hd = f32::from_bits(unsafe { cell(hook, GET_SCENARIO_POINT_HEADING, &[point, 1]) } as u32);
        out.push((t, p, hd));
    }
    out
}

/// The game's ATMs by model (the coordinator, 21.12, from the game's own list of names; the
/// receipt box is no ATM): outside on the street, the drive-through, the convenience stores', the
/// banks' halls (`int_`).
const ATM_MODELS: [&str; 25] = [
    "prop_am_atm_03a",
    "prop_am_atm_05a",
    "prop_am_atm_05b",
    "prop_am_atm_bankofliberty_01a",
    "prop_am_atm_bluecourt_01a",
    "prop_am_atm_conv_01a",
    "prop_am_atm_drivethru_03a",
    "prop_am_atm_fircroft_01a",
    "prop_am_atm_fleeca_01a",
    "prop_am_atm_fleeca_02a",
    "prop_am_atm_generic_01a",
    "prop_am_atm_generic_02a",
    "prop_am_atm_heath_01a",
    "prop_am_atm_hobbsmilford_01a",
    "prop_am_atm_int_06a",
    "prop_am_atm_int_bankofliberty_01a",
    "prop_am_atm_int_fleeca_01a",
    "prop_am_atm_int_lombank_01a",
    "prop_am_atm_int_mazebank_01a",
    "prop_am_atm_int_shorefront_01a",
    "prop_am_atm_int_snb_01a",
    "prop_am_atm_leonida_01a",
    "prop_am_atm_lombank_01a",
    "prop_am_atm_mazebank_01a",
    "prop_am_atm_shorefront_01a",
];

/// The ATMs within `r` of the site, to `audit/atms.tsv` (`site model x y z heading`, an ATM seen from
/// two sites twice: merged outside the game): the game's nearest object of each model, from the
/// site's middle and from four points half `r` off it (the nearest only is told, so two of one
/// model side by side need two places to be asked from).
unsafe fn atm_census(hook: &Hook, dir: &std::path::Path, s: &Site, ground: f32, r: f32) -> usize {
    let mut seen: Vec<(String, [f32; 3], f32)> = Vec::new();
    let half = r * 0.5;
    let from = [[s.x, s.y], [s.x + half, s.y], [s.x - half, s.y], [s.x, s.y + half], [s.x, s.y - half]];
    for name in ATM_MODELS {
        let model = u64::from(joaat(name));
        for f in from {
            let [xy, z] = pack([f[0], f[1], ground]);
            let e = unsafe { entity_of(hook, GET_CLOSEST_OBJECT_OF_TYPE, &[xy, z, u64::from(r.to_bits()), model, 0, 0, 0]) };
            if !e.valid() {
                continue;
            }
            let [a, b] = e.cells();
            if unsafe { cell(hook, id::DOES_ENTITY_EXIST, &[a, b]) } & 0xFF == 0 {
                continue;
            }
            let p = unsafe { coords(hook, e) };
            if seen.iter().any(|(_, q, _)| flat(*q, p) < 0.5 && (q[2] - p[2]).abs() < 1.0) {
                continue;
            }
            let h = f32::from_bits(unsafe { cell(hook, id::GET_ENTITY_HEADING, &[a, b]) } as u32);
            seen.push((name.to_string(), p, h));
        }
    }
    // The site is done whatever was found (a chunked pass goes on after it).
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(dir.join("atm-sites.txt")) {
        let _ = writeln!(f, "{}\t{}", s.id, seen.len());
    }
    let file = dir.join("atms.tsv");
    let head = !file.exists();
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&file) {
        if head {
            let _ = writeln!(f, "site\tmodel\tx\ty\tz\theading");
        }
        for (m, p, h) in &seen {
            let _ = writeln!(f, "{}\t{m}\t{:.2}\t{:.2}\t{:.2}\t{h:.1}", s.id, p[0], p[1], p[2]);
        }
    }
    seen.len()
}

unsafe fn los(hook: &Hook, from: [f32; 3], to: [f32; 3], flags: i64, ignore: Entity) -> Option<([f32; 3], Entity)> {
    let [fxy, fz] = pack(from);
    let [txy, tz] = pack(to);
    let [ia, ib] = ignore.cells();
    let handle = unsafe { cell(hook, id::START_SHAPE_TEST_LOS, &[fxy, fz, txy, tz, flags as u64, ia, ib, 7]) };
    if handle == 0 {
        return None;
    }
    let (mut hit, mut end, mut normal, mut entity) = (Wide([0; 2]), Wide([0; 2]), Wide([0; 2]), Wide([0; 2]));
    let status = unsafe {
        cell(
            hook,
            id::GET_SHAPE_TEST_RESULT,
            &[
                handle,
                &mut hit as *mut Wide as u64,
                &mut end as *mut Wide as u64,
                &mut normal as *mut Wide as u64,
                &mut entity as *mut Wide as u64,
                0,
            ],
        )
    };
    if status as u32 != 2 || hit.0[0] & 0xFF == 0 {
        return None;
    }
    Some((unpack(end.0), Entity { a: entity.0[0], b: entity.0[1] }))
}

/// What was hit: 0 the map, 1 a ped, 2 a vehicle, 3 another entity (an object: a door, a prop).
unsafe fn kind_of(hook: &Hook, e: Entity) -> u8 {
    if !e.valid() {
        return 0;
    }
    let [a, b] = e.cells();
    if unsafe { cell(hook, id::IS_ENTITY_A_PED, &[a, b]) } & 0xFF != 0 {
        1
    } else if unsafe { cell(hook, id::IS_ENTITY_A_VEHICLE, &[a, b]) } & 0xFF != 0 {
        2
    } else {
        3
    }
}

unsafe fn interior_at(hook: &Hook, p: [f32; 3]) -> i32 {
    let [xy, z] = pack(p);
    (unsafe { cell(hook, GET_INTERIOR_AT_COORDS, &[xy, z]) }) as u32 as i32
}

unsafe fn interior_of_collision(hook: &Hook, p: [f32; 3]) -> i32 {
    let [xy, z] = pack(p);
    (unsafe { cell(hook, GET_INTERIOR_FROM_COLLISION, &[xy, z]) }) as u32 as i32
}

unsafe fn marked_outside(hook: &Hook, p: [f32; 3]) -> bool {
    let [xy, z] = pack(p);
    (unsafe { cell(hook, IS_COLLISION_MARKED_OUTSIDE, &[xy, z]) }) & 0xFF != 0
}

unsafe fn interior_valid(hook: &Hook, id: i32) -> bool {
    (unsafe { cell(hook, IS_VALID_INTERIOR, &[id as u32 as u64]) }) & 0xFF != 0
}

/// Where an interior is, its name's hash (64 bits on this build), whether it is ready.
unsafe fn interior_info(hook: &Hook, id: i32) -> ([f32; 3], u64, bool) {
    let mut pos = Cells([0.0; 4]);
    let mut name = Wide([0; 2]);
    unsafe {
        call(
            hook,
            GET_INTERIOR_LOCATION_AND_NAMEHASH,
            &[id as u32 as u64, &mut pos as *mut Cells as u64, &mut name as *mut Wide as u64],
        )
    };
    let ready = (unsafe { cell(hook, IS_INTERIOR_READY, &[id as u32 as u64]) }) & 0xFF != 0;
    ([pos.0[0], pos.0[1], pos.0[2]], name.0[0], ready)
}

/// The nearest road node and the way the road runs there (Kerosene's call).
unsafe fn road_node(hook: &Hook, at: [f32; 3]) -> Option<([f32; 3], f32)> {
    unsafe { road_node_of(hook, at, 1) }
}

/// The nearest node of the game's road net to `at` of `node_type` (0: main roads only, 1: any).
unsafe fn road_node_of(hook: &Hook, at: [f32; 3], node_type: u64) -> Option<([f32; 3], f32)> {
    #[repr(C, align(16))]
    struct Pos([f32; 8]);
    let mut pos = Pos([f32::NAN; 8]);
    let mut hdg = Cells([f32::NAN, 0.0, 0.0, 0.0]);
    let [xy, z] = pack(at);
    let ok = unsafe {
        cell(
            hook,
            GET_CLOSEST_VEHICLE_NODE_WITH_HEADING,
            &[xy, z, &mut pos as *mut Pos as u64, &mut hdg as *mut Cells as u64, node_type, u64::from(3.0f32.to_bits()), 0],
        )
    } & 0xFF
        != 0;
    let p = [pos.0[0], pos.0[1], pos.0[2]];
    (ok && p.iter().all(|v| v.is_finite()) && (p[0] != 0.0 || p[1] != 0.0)).then_some((p, hdg.0[0]))
}

/// The game's own safe spot for a ped near a point (on a pavement).
unsafe fn safe_spot(hook: &Hook, at: [f32; 3]) -> Option<[f32; 3]> {
    let mut pos = Cells([f32::NAN; 4]);
    let [xy, z] = pack(at);
    let ok = unsafe { cell(hook, GET_SAFE_COORD_FOR_PED, &[xy, z, 1, &mut pos as *mut Cells as u64, 16]) } & 0xFF != 0;
    let p = [pos.0[0], pos.0[1], pos.0[2]];
    (ok && p.iter().all(|v| v.is_finite()) && (p[0] != 0.0 || p[1] != 0.0)).then_some(p)
}

/// The surfaces under a point, top down: a line cast again from under each hit.
unsafe fn column(hook: &Hook, me: Entity, x: f32, y: f32, from: f32, flags: i64) -> Vec<f32> {
    let mut out = Vec::new();
    let mut from = from;
    for _ in 0..16 {
        let Some((p, _)) = (unsafe { los(hook, [x, y, from], [x, y, -80.0], flags, me) }) else { break };
        out.push(p[2]);
        from = p[2] - 0.3;
        if from < -79.0 {
            break;
        }
    }
    out
}

/// The same by the game's ground: asked again from under each answer.
unsafe fn ground_column(hook: &Hook, x: f32, y: f32) -> Vec<f32> {
    let mut out: Vec<f32> = Vec::new();
    let mut from = SKY;
    for _ in 0..16 {
        let Some(z) = (unsafe { ground_from(hook, [x, y, 0.0], from) }) else { break };
        if out.last().is_some_and(|last| (*last - z).abs() < 0.05) {
            break;
        }
        out.push(z);
        from = z - 0.5;
    }
    out
}

/// One step of the walk: from `a` (a cell's ground) to the cell at `b`: its ground and what was
/// crossed, or `None` when a player on foot does not get there this way.
unsafe fn step_to(hook: &Hook, me: Entity, p: &Params, a: [f32; 3], b: [f32; 2], probes: &mut u64) -> Option<(f32, u8)> {
    *probes += 1;
    let zb = unsafe { ground_from(hook, [b[0], b[1], 0.0], a[2] + 1.0) }?;
    if zb > a[2] + p.rise || zb < a[2] - p.drop {
        return None;
    }
    for up in [0.45, 1.4] {
        *probes += 1;
        if unsafe { los(hook, [a[0], a[1], a[2] + up], [b[0], b[1], zb + up], p.flags, me) }.is_some() {
            return None;
        }
    }
    let mut bits = 0;
    if p.flags != -1 {
        *probes += 1;
        if let Some((_, e)) = unsafe { los(hook, [a[0], a[1], a[2] + 0.9], [b[0], b[1], zb + 0.9], -1, me) } {
            bits |= match unsafe { kind_of(hook, e) } {
                1 | 2 => THROUGH_CAR,
                _ => THROUGH_OBJECT,
            };
        }
    }
    Some((zb, bits))
}

impl Cam {
    /// The camera at `at` looking at `look`; made when there is none (Kerosene's way: a type
    /// known to render first, each kept only if the game says it renders).
    unsafe fn aim(&mut self, hook: &Hook, way: CamWay, at: [f32; 3], look: [f32; 3], now: Instant) {
        self.aimed = Some((at, look));
        if way == CamWay::Off || self.dead {
            return;
        }
        match (self.handle, self.verify_at) {
            (None, _) => {
                if self.left.is_empty() {
                    self.left = vec![joaat("DEFAULT_SCRIPTED_CAMERA"), KEROSENE_CAMERA];
                }
                let Some(kind) = self.left.pop() else { return };
                let handle = unsafe { cell(hook, CREATE_CAMERA, &[u64::from(kind), 0]) } as u32 as i32;
                if handle < 0 {
                    if self.left.is_empty() {
                        self.dead = true;
                    }
                    return;
                }
                unsafe {
                    call(hook, SET_CAM_ACTIVE, &[handle as u64, 1]);
                    Self::put(hook, way, handle, at, look);
                    call(hook, RENDER_SCRIPT_CAMS, &[1, 0, 0, 1, 0, 0]);
                }
                log_line(hook, &format!("audit: camera type 0x{kind:08X} (handle {handle})"));
                self.handle = Some(handle);
                self.verify_at = Some(now + Duration::from_millis(400));
            }
            (Some(handle), Some(when)) if now >= when => {
                if unsafe { cell(hook, IS_CAM_RENDERING, &[handle as u64]) } & 0xFF != 0 {
                    self.verify_at = None;
                } else {
                    log_line(hook, "audit: that camera does not render; trying the next");
                    let last = self.left.is_empty();
                    unsafe { self.drop_cam(hook) };
                    self.dead = last;
                }
            }
            (Some(handle), _) => unsafe { Self::put(hook, way, handle, at, look) },
        }
    }

    unsafe fn put(hook: &Hook, way: CamWay, handle: i32, at: [f32; 3], look: [f32; 3]) {
        let [xy, z] = pack(at);
        unsafe { call(hook, SET_CAM_COORD, &[handle as u64, xy, z, 0]) };
        match way {
            CamWay::Point => {
                let [lxy, lz] = pack(look);
                unsafe { call(hook, POINT_CAM_AT_COORD, &[handle as u64, lxy, lz]) };
            }
            CamWay::RotDeg | CamWay::RotRad => {
                let d = [look[0] - at[0], look[1] - at[1], look[2] - at[2]];
                let flat = (d[0] * d[0] + d[1] * d[1]).sqrt().max(0.001);
                let (mut pitch, mut yaw) = (d[2].atan2(flat), (-d[0]).atan2(d[1]));
                if way == CamWay::RotDeg {
                    (pitch, yaw) = (pitch.to_degrees(), yaw.to_degrees());
                }
                let [rxy, rz] = pack([pitch, 0.0, yaw]);
                unsafe { call(hook, SET_CAM_ROT, &[handle as u64, rxy, rz, 2, 0]) };
            }
            CamWay::Off => {}
        }
        unsafe { call(hook, SET_CAM_FOV, &[handle as u64, u64::from(60.0f32.to_bits())]) };
    }

    /// The camera gone, and the game's own back.
    unsafe fn drop_cam(&mut self, hook: &Hook) {
        if let Some(handle) = self.handle.take() {
            unsafe {
                call(hook, SET_CAM_ACTIVE, &[handle as u64, 0]);
                call(hook, DESTROY_CAM, &[handle as u64, 0]);
                call(hook, RENDER_SCRIPT_CAMS, &[0, 0, 0, 1, 0, 0]);
            }
        }
        self.verify_at = None;
    }

    fn renders(&self) -> bool {
        self.handle.is_some() && self.verify_at.is_none()
    }
}

impl Run {
    fn say(&self, hook: &Hook, line: &str) {
        log_line(hook, &format!("audit: {line}"));
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(self.dir.join("log.txt")) {
            let _ = writeln!(f, "{}\t{line}", self.started.elapsed().as_millis());
        }
    }

    fn site(&self) -> &Site {
        &self.sites[self.at]
    }

    fn start(hook: &Hook, dir: PathBuf, text: &str, now: Instant) -> Result<Run, String> {
        let p = Params::parse(text);
        let points = std::fs::read_to_string(dir.join(&p.points)).map_err(|e| format!("{}: {e}", p.points))?;
        let mut sites = sites_of(&points);
        if !p.only.is_empty() {
            sites.retain(|s| p.only.contains(&s.id));
        }
        // The ATMs' and the roads' passes in chunks too: the points their files have are done.
        if p.mode == Mode::Scan && !p.redo && (p.atm_only || p.road_only || p.survey) {
            let file = if p.survey { "survey-done.txt" } else if p.atm_only { "atm-sites.txt" } else { "roads.tsv" };
            let done = verified_ids(&format!("id\n{}", std::fs::read_to_string(dir.join(file)).unwrap_or_default()));
            sites.retain(|s| !done.contains(&s.id) && (!p.survey || s.z.is_some()));
        }
        if p.mode == Mode::Verify {
            sites.retain(|s| s.z.is_some());
            // A run in chunks (a fresh game every 40 points): the points `verify.tsv` has are done.
            if !p.redo {
                let done = std::fs::read_to_string(dir.join("verify.tsv")).unwrap_or_default();
                let done = verified_ids(&done);
                sites.retain(|s| !done.contains(&s.id));
            }
        }
        let _ = std::fs::create_dir_all(dir.join("out"));
        let _ = std::fs::create_dir_all(dir.join("shots"));
        let phase = if p.census > 0 { Phase::Census { next: 0, rows: Vec::new() } } else { Phase::Next };
        let run = Run {
            dir,
            p,
            sites,
            // `Next` steps on to the first point.
            at: usize::MAX,
            phase,
            cam: Cam::default(),
            home: None,
            started: now,
            walked: None,
            site_since: now,
            wide: 1.0,
            next_stop_look: now,
            done: 0,
        };
        run.say(hook, &format!("start: {:?}, {} points; {:?}", run.p.mode, run.sites.len(), run.p));
        Ok(run)
    }

    /// One frame of the run; `true` when it is over.
    unsafe fn step(&mut self, hook: &Hook, me: Entity, now: Instant) -> bool {
        if now >= self.next_stop_look {
            self.next_stop_look = now + Duration::from_secs(1);
            if self.dir.join("stop.txt").exists() {
                let _ = std::fs::remove_file(self.dir.join("stop.txt"));
                self.say(hook, "stopped (stop.txt)");
                self.phase = Phase::Done;
            }
        }
        if self.home.is_none() {
            self.home = Some(unsafe { coords(hook, me) });
        }
        // The camera is kept where it was put (a camera not yet said to render is checked).
        if let Some((at, look)) = self.cam.aimed
            && self.cam.handle.is_some()
        {
            unsafe { self.cam.aim(hook, self.p.cam, at, look, now) };
        }
        let phase = std::mem::replace(&mut self.phase, Phase::Next);
        let next = match phase {
            Phase::Census { next, rows } => unsafe { self.census(hook, next, rows) },
            Phase::Next => self.next_site(now),
            Phase::Begin => unsafe { self.begin(hook, me, now) },
            Phase::Find { step, step_since, since } => unsafe { self.find(hook, me, now, step, step_since, since) },
            Phase::Settle { ground, since, same_since } => unsafe { self.settle(hook, me, now, ground, since, same_since) },
            Phase::Tops { g, k, meta } => unsafe { self.tops(hook, me, now, g, k, meta) },
            Phase::Warm { g, meta, until, hold } => {
                unsafe {
                    place(hook, me, hold);
                    request_collision(hook, hold);
                }
                if now >= until { Phase::Walk { g, meta, since: now } } else { Phase::Warm { g, meta, until, hold } }
            }
            Phase::Walk { g, meta, since } => unsafe { self.walk(hook, me, now, g, meta, since) },
            Phase::Survey { since, good, k, cells } => unsafe { self.survey(hook, me, now, since, good, k, cells) },
            Phase::Shot { since, asked, name } => self.shot(hook, now, since, asked, name),
            Phase::VPlace { since, probe_since } => unsafe { self.vplace(hook, me, now, since, probe_since) },
            Phase::VWalk { since } => unsafe { self.vwalk(hook, me, now, since) },
            Phase::VStand { since } => unsafe { self.vstand(hook, me, now, since) },
            Phase::Use { since } => {
                if now.duration_since(since) >= Duration::from_millis(self.p.use_ms) {
                    Phase::Next
                } else {
                    Phase::Use { since }
                }
            }
            Phase::Done => {
                unsafe {
                    self.cam.drop_cam(hook);
                    if let Some(home) = self.home {
                        place(hook, me, home);
                    }
                    freeze(hook, me, false);
                    call(hook, id::SET_ENTITY_INVINCIBLE, &[me.a, me.b, 0]);
                }
                let _ = std::fs::remove_file(self.dir.join("done.txt"));
                let _ = std::fs::rename(self.dir.join("running.txt"), self.dir.join("done.txt"));
                self.say(hook, &format!("done: {} points in {} s", self.done, self.started.elapsed().as_secs()));
                return true;
            }
        };
        self.phase = next;
        false
    }

    /// The survey of one point: the player held there till the ground is in, the cells round it, the
    /// road, the ATMs of an `atm…` point; then the camera behind the player and the picture.
    #[allow(clippy::too_many_arguments)]
    unsafe fn survey(&mut self, hook: &Hook, me: Entity, now: Instant, since: Instant, mut good: Option<Instant>, mut k: usize, mut cells: Vec<(Option<f32>, u8)>) -> Phase {
        let s = self.site().clone();
        let z = s.z.unwrap_or(0.0);
        let from = z + 1.5;
        let under = |x: f32, y: f32| unsafe { ground_from(hook, [x, y, 0.0], from) }.filter(|g| *g > z - 8.0);
        let ground = under(s.x, s.y);
        if k == 0 {
            let feet = ground.filter(|g| (g - z).abs() < 2.5).unwrap_or(z);
            unsafe {
                place(hook, me, [s.x, s.y, feet + 1.0]);
                face(hook, me, s.h.unwrap_or(0.0).to_radians());
                request_collision(hook, [s.x, s.y, z]);
            }
            let rim = (0..8)
                .filter(|a| {
                    let a = *a as f32 * std::f32::consts::FRAC_PI_4;
                    under(s.x + a.cos() * 9.0, s.y + a.sin() * 9.0).is_some()
                })
                .count();
            let waited = now.duration_since(since);
            if ground.is_some() && (rim >= 6 || waited > SURVEY_WAIT / 2) && unsafe { collision_loaded(hook, me) } {
                good.get_or_insert(now);
            }
            if waited < SURVEY_WAIT && good.is_none_or(|g| now.duration_since(g) < Duration::from_millis(self.p.settle_ms)) {
                return Phase::Survey { since, good, k, cells };
            }
        }
        let feet = ground.unwrap_or(z);
        let side = (2 * SURVEY_N + 1) as usize;
        let until = Instant::now() + Duration::from_millis(self.p.budget_ms);
        // What a line meets that stays: the map or an object; a car apart.
        let meets = |a: [f32; 3], b: [f32; 3], bits: &mut u8, bit: u8| {
            if let Some((_, e)) = unsafe { los(hook, a, b, -1, me) } {
                match unsafe { kind_of(hook, e) } {
                    1 => {}
                    2 => *bits |= S_CAR,
                    _ => *bits |= bit,
                }
            }
        };
        while k < side * side {
            let (x, y) = (s.x + (k % side) as f32 - SURVEY_N as f32, s.y + (k / side) as f32 - SURVEY_N as f32);
            let g = under(x, y);
            let mut bits = 0u8;
            if let Some(g) = g {
                let [xy, zc] = pack([x, y, g]);
                if unsafe { cell(hook, IS_POINT_ON_ROAD, &[xy, zc, 0, 0]) } & 0xFF != 0 {
                    bits |= S_ROAD;
                }
                for up in [0.45, 1.4] {
                    let c = [x, y, g + up];
                    for (dx, dy) in [(TIGHT_M, 0.0), (-TIGHT_M, 0.0), (0.0, TIGHT_M), (0.0, -TIGHT_M)] {
                        meets(c, [x + dx, y + dy, g + up], &mut bits, S_TIGHT);
                    }
                }
                meets([s.x, s.y, feet + 1.2], [x, y, g + 1.2], &mut bits, S_BLOCKED);
            }
            cells.push((g, bits));
            k += 1;
            if Instant::now() >= until {
                return Phase::Survey { since, good, k, cells };
            }
        }
        let node = unsafe { road_node(hook, [s.x, s.y, feet]) };
        let safe = unsafe { safe_spot(hook, [s.x, s.y, feet]) };
        let water = unsafe { perks_act::water_at(hook, s.x, s.y, feet) };
        let row = serde_json::json!({
            "id": s.id, "x": s.x, "y": s.y, "z": z, "h": s.h, "ground": ground.map(r2), "in_time": good.is_some(),
            "ms": now.duration_since(since).as_millis() as u64, "n": SURVEY_N,
            "node": node.map(|(p, h)| serde_json::json!({ "pos": p3(p), "heading": r2(h) })), "safe": safe.map(p3), "water": water.map(r2),
            "column": unsafe { ground_column(hook, s.x, s.y) }.iter().map(|z| r2(*z)).collect::<Vec<_>>(),
            "inside": !unsafe { marked_outside(hook, [s.x, s.y, feet + 1.0]) },
            "cells_z": cells.iter().map(|c| c.0.map(r2)).collect::<Vec<_>>(),
            "cells": cells.iter().map(|c| c.1).collect::<Vec<_>>(),
        });
        if s.id.starts_with("atm") {
            unsafe { atm_census(hook, &self.dir, &s, feet, s.radius.unwrap_or(60.0)) };
        }
        for (file, line) in [("survey.jsonl", row.to_string()), ("survey-done.txt", s.id.clone())] {
            if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(self.dir.join(file)) {
                let _ = writeln!(f, "{line}");
            }
        }
        self.done += 1;
        if !self.p.shots {
            return Phase::Next;
        }
        // Behind the player, over the head, before whatever is there.
        let (h, eye) = (s.h.unwrap_or(0.0).to_radians(), [s.x, s.y, feet + 1.7]);
        let mut back = [s.x + h.sin() * 5.5, s.y - h.cos() * 5.5, feet + 3.0];
        if let Some((p, _)) = unsafe { los(hook, eye, back, -1, me) } {
            back = std::array::from_fn(|i| eye[i] + (p[i] - eye[i]) * 0.85);
        }
        let look = [s.x - h.sin() * 3.0, s.y + h.cos() * 3.0, feet + 0.8];
        unsafe { self.cam.aim(hook, self.p.cam, back, look, now) };
        Phase::Shot { since: now, asked: None, name: format!("s-{}", s.id) }
    }

    /// Interiors `next..` the game says are valid, a few thousand a frame.
    unsafe fn census(&mut self, hook: &Hook, mut next: u32, mut rows: Vec<String>) -> Phase {
        if next == 0 {
            self.say(hook, &format!("census: interior handles 1, 129, ... {} of them", self.p.census));
        }
        let until = Instant::now() + Duration::from_millis(self.p.budget_ms);
        while next < self.p.census {
            for _ in 0..256 {
                if next >= self.p.census {
                    break;
                }
                // The game's interior handles run 1, 129, 257, ... (seen in a scan: every one met was
                // 128 k + 1); the numbers between answer "valid" with no name and no place.
                let id = (next * 128 + 1) as i32;
                if unsafe { interior_valid(hook, id) } && rows.len() < 20_000 {
                    let (pos, name, ready) = unsafe { interior_info(hook, id) };
                    let row = format!("{:.2}\t{:.2}\t{:.2}\t{name:016X}\t{}", pos[0], pos[1], pos[2], u8::from(ready));
                    if name != 0 && rows.last().is_none_or(|l: &String| l.split_once('\t').map(|x| x.1) != Some(row.as_str())) {
                        rows.push(format!("{id}\t{row}"));
                    }
                }
                next += 1;
            }
            if Instant::now() >= until {
                return Phase::Census { next, rows };
            }
        }
        let text = format!("id\tx\ty\tz\tname\tready\n{}\n", rows.join("\n"));
        let _ = std::fs::write(self.dir.join("interiors.tsv"), text);
        self.say(hook, &format!("census: {} interiors valid of {} asked (interiors.tsv)", rows.len(), self.p.census));
        Phase::Next
    }

    fn next_site(&mut self, now: Instant) -> Phase {
        loop {
            self.at = self.at.wrapping_add(1);
            if self.at >= self.sites.len() {
                return Phase::Done;
            }
            let out = self.dir.join("out").join(format!("{}.json", self.site().id));
            // (the ATMs' and the roads' passes go by their own lists, not by the scan's files)
            if self.p.mode == Mode::Scan && !self.p.redo && !self.p.atm_only && !self.p.road_only && !self.p.survey && out.exists() {
                continue;
            }
            break;
        }
        self.site_since = now;
        self.wide = 1.0;
        Phase::Begin
    }

    unsafe fn begin(&mut self, hook: &Hook, me: Entity, now: Instant) -> Phase {
        let s = self.site().clone();
        self.say(hook, &format!("point {}/{} {} at {:.1} {:.1}", self.at + 1, self.sites.len(), s.id, s.x, s.y));
        unsafe {
            if riding(hook, me) {
                clear_now(hook, me);
            }
            freeze(hook, me, true);
            call(hook, id::SET_ENTITY_INVINCIBLE, &[me.a, me.b, 1]);
        }
        match self.p.mode {
            Mode::Scan if self.p.survey => Phase::Survey { since: now, good: None, k: 0, cells: Vec::new() },
            Mode::Scan => Phase::Find { step: 0, step_since: now, since: now },
            Mode::Verify => Phase::VPlace { since: now, probe_since: None },
        }
    }

    unsafe fn find(&mut self, hook: &Hook, me: Entity, now: Instant, mut step: usize, mut step_since: Instant, since: Instant) -> Phase {
        let s = self.site().clone();
        let (h, ms) = STEPS[step % STEPS.len()];
        let at = [s.x, s.y, s.z.unwrap_or(0.0).max(0.0) + h];
        unsafe {
            place(hook, me, at);
            request_collision(hook, at);
            request_collision(hook, [s.x, s.y, s.z.unwrap_or(20.0)]);
        }
        if let Some(ground) = unsafe { ground_from(hook, [s.x, s.y, 0.0], SKY) } {
            return Phase::Settle { ground, since: now, same_since: now };
        }
        if now.duration_since(since) >= GROUND_BUDGET {
            let water = unsafe { perks_act::water_at(hook, s.x, s.y, -30.0) };
            let meta = serde_json::json!({ "id": s.id, "x": s.x, "y": s.y, "error": "no_ground", "water": water.map(r2) });
            let _ = std::fs::write(self.dir.join("out").join(format!("{}.json", s.id)), meta.to_string());
            self.say(hook, &format!("{}: no ground here (water {water:?})", s.id));
            self.done += 1;
            return Phase::Next;
        }
        if now.duration_since(step_since) >= Duration::from_millis(ms) {
            step += 1;
            step_since = now;
        }
        Phase::Find { step, step_since, since }
    }

    unsafe fn settle(&mut self, hook: &Hook, me: Entity, now: Instant, mut ground: f32, since: Instant, mut same_since: Instant) -> Phase {
        let s = self.site().clone();
        let hold = [s.x, s.y, ground + 2.0];
        unsafe {
            place(hook, me, hold);
            request_collision(hook, [s.x, s.y, ground]);
        }
        if let Some(again) = unsafe { ground_from(hook, [s.x, s.y, 0.0], SKY) }
            && (again - ground).abs() > 0.3
        {
            ground = again;
            same_since = now;
        }
        let total = now.duration_since(since);
        let radius = (s.radius.unwrap_or(self.p.radius) * self.wide).min(WIDE_MAX_M.max(s.radius.unwrap_or(self.p.radius)));
        // The rim has ground too: the collision is in out to the grid's edge.
        let rim = (0..8)
            .filter(|k| {
                let a = *k as f32 * std::f32::consts::FRAC_PI_4;
                unsafe { ground_from(hook, [s.x + a.cos() * radius * 0.9, s.y + a.sin() * radius * 0.9, 0.0], SKY) }.is_some()
            })
            .count();
        let loaded = unsafe { collision_loaded(hook, me) };
        let enough = now.duration_since(same_since) >= Duration::from_millis(300)
            && total >= Duration::from_millis(self.p.settle_ms)
            && (loaded && rim >= 6 || total >= Duration::from_millis(self.p.settle_ms * 3));
        if !enough {
            return Phase::Settle { ground, since, same_since };
        }
        // The ATMs round the site, by their models (the census of 21.12); with `atm_only` nothing else.
        if self.p.atm || self.p.atm_only {
            let n = unsafe { atm_census(hook, &self.dir, &s, ground, radius.max(40.0)) };
            self.say(hook, &format!("{}: {n} ATMs", s.id));
            if self.p.atm_only {
                self.done += 1;
                return Phase::Next;
            }
        }
        // `road_only` (21.12, Старт РП: a courier's van stood 70 m off its drop, behind a wall): the road
        // a vehicle reaches the point by, its nearest node asked of any road and of the main ones,
        // from the point and from where the player stands, again each frame until one answers or
        // the settle's time runs out thrice more; to `audit/roads.tsv`.
        if self.p.road_only {
            let at = [s.x, s.y, s.z.unwrap_or(ground)];
            let feet = unsafe { coords(hook, me) };
            let found = unsafe { road_node_of(hook, at, 1) }
                .map(|n| (n, "any"))
                .or_else(|| unsafe { road_node_of(hook, at, 0) }.map(|n| (n, "main")))
                .or_else(|| unsafe { road_node_of(hook, feet, 1) }.map(|n| (n, "feet")));
            if found.is_none() && total < Duration::from_millis(self.p.settle_ms * 6) {
                return Phase::Settle { ground, since, same_since };
            }
            let file = self.dir.join("roads.tsv");
            let head = !file.exists();
            if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&file) {
                if head {
                    let _ = writeln!(f, "id\tx\ty\tz\tnode_x\tnode_y\tnode_z\theading\tdist\tasked\tms");
                }
                let ms = total.as_millis();
                match found {
                    Some(((p, h), how)) => {
                        let d = flat(p, at);
                        let _ = writeln!(f, "{}\t{:.2}\t{:.2}\t{:.2}\t{:.2}\t{:.2}\t{:.2}\t{h:.2}\t{d:.1}\t{how}\t{ms}", s.id, at[0], at[1], at[2], p[0], p[1], p[2]);
                    }
                    None => {
                        let _ = writeln!(f, "{}\t{:.2}\t{:.2}\t{:.2}\t-\t-\t-\t-\t-\tnone\t{ms}", s.id, at[0], at[1], at[2]);
                    }
                }
            }
            self.say(hook, &format!("{}: road {}", s.id, found.map_or("none".to_string(), |((p, _), how)| format!("{:.1} m ({how})", flat(p, at)))));
            self.done += 1;
            return Phase::Next;
        }
        // The point itself: the surfaces under it, the road, the water.
        let col_all = unsafe { column(hook, me, s.x, s.y, ground + 3.0, -1) };
        let col_map = unsafe { column(hook, me, s.x, s.y, ground + 3.0, self.p.flags) };
        let col_ground = unsafe { ground_column(hook, s.x, s.y) };
        let node = if self.p.node { unsafe { road_node(hook, [s.x, s.y, s.z.unwrap_or(ground)]) } } else { None };
        let safe = if self.p.safe { unsafe { safe_spot(hook, [s.x, s.y, s.z.unwrap_or(ground)]) } } else { None };
        let water = unsafe { perks_act::water_at(hook, s.x, s.y, col_ground.last().copied().unwrap_or(ground)) };
        let inter: Vec<serde_json::Value> = col_ground
            .iter()
            .map(|z| {
                let at = [s.x, s.y, z + 1.0];
                serde_json::json!({
                    "z": r2(*z),
                    "interior": unsafe { interior_at(hook, at) },
                    "collision": unsafe { interior_of_collision(hook, at) },
                    "outside": unsafe { marked_outside(hook, at) },
                })
            })
            .collect();
        let meta = serde_json::json!({
            "id": s.id, "x": s.x, "y": s.y, "hint_z": s.z,
            "top": r2(ground), "rim": rim, "loaded": loaded, "settle_ms": total.as_millis() as u64,
            "column_all": col_all.iter().map(|z| r2(*z)).collect::<Vec<_>>(),
            "column_map": col_map.iter().map(|z| r2(*z)).collect::<Vec<_>>(),
            "column_ground": col_ground.iter().map(|z| r2(*z)).collect::<Vec<_>>(),
            "at_levels": inter,
            "node": node.map(|(p, h)| serde_json::json!({ "pos": p3(p), "heading": r2(h), "dist": r2(flat(p, [s.x, s.y, 0.0])) })),
            "safe": safe.map(p3),
            "water": water.map(r2),
            "flags": self.p.flags, "rise": self.p.rise, "drop": self.p.drop,
        });
        // The grid reaches the road when that is not far beyond it.
        let mut reach = radius;
        if let Some((p, _)) = node {
            let d = flat(p, [s.x, s.y, 0.0]);
            if d + 6.0 > reach && d <= 90.0 {
                reach = d + 6.0;
            }
        }
        let g = Box::new(Grid::new(s.x, s.y, reach, self.p.step));
        Phase::Tops { g, k: 0, meta }
    }

    /// The topmost surface of every cell; then the seeds of the walk.
    unsafe fn tops(&mut self, hook: &Hook, me: Entity, now: Instant, mut g: Box<Grid>, mut k: usize, mut meta: serde_json::Value) -> Phase {
        let until = Instant::now() + Duration::from_millis(self.p.budget_ms);
        let cells = g.top.len();
        while k < cells {
            for _ in 0..64 {
                if k >= cells {
                    break;
                }
                let (i, j) = g.nth(k);
                if g.inside(i, j) {
                    let [x, y] = g.at(i, j);
                    g.top[k] = unsafe { ground_from(hook, [x, y, 0.0], SKY) }.unwrap_or(f32::NAN);
                    g.probes += 1;
                }
                k += 1;
            }
            if Instant::now() >= until {
                return Phase::Tops { g, k, meta };
            }
        }
        // The seeds: the road node, the game's safe spot, the lowest cell of the rim.
        let pos_of = |v: &serde_json::Value| -> Option<[f32; 3]> {
            let a = v.as_array()?;
            Some([a.first()?.as_f64()? as f32, a.get(1)?.as_f64()? as f32, a.get(2)?.as_f64()? as f32])
        };
        let mut wanted: Vec<(u8, [f32; 3])> = Vec::new();
        if let Some(p) = pos_of(&meta["node"]["pos"]) {
            wanted.push((1, p));
        }
        if let Some(p) = pos_of(&meta["safe"]) {
            wanted.push((2, p));
        }
        // The rim: the lowest dry cell of each quarter (on an island the lowest of all is the sea bed,
        // and the walk from there may never climb ashore); the lowest of all only when none is dry.
        let mut low: [Option<(f32, i32, i32)>; 4] = [None; 4];
        let mut lowest: Option<(f32, i32, i32)> = None;
        for k in 0..cells {
            let (i, j) = g.nth(k);
            let d2 = i * i + j * j;
            if d2 <= g.n * g.n && d2 >= (g.n - 3).max(0).pow(2) && g.top[k].is_finite() {
                if lowest.is_none_or(|l| g.top[k] < l.0) {
                    lowest = Some((g.top[k], i, j));
                }
                let q = usize::from(i >= 0) + 2 * usize::from(j >= 0);
                if g.top[k] >= DRY_Z && low[q].is_none_or(|l| g.top[k] < l.0) {
                    low[q] = Some((g.top[k], i, j));
                }
            }
        }
        let dry: Vec<(f32, i32, i32)> = low.iter().flatten().copied().collect();
        for (z, i, j) in if dry.is_empty() { lowest.into_iter().collect() } else { dry } {
            let [x, y] = g.at(i, j);
            wanted.push((3, [x, y, z]));
        }
        let mut seeds = Vec::new();
        for (kind, p) in wanted {
            let Some((i, j)) = g.cell_of(p[0], p[1]) else { continue };
            let [x, y] = g.at(i, j);
            let z = unsafe { ground_from(hook, [x, y, 0.0], p[2] + 1.5) }.filter(|z| (z - p[2]).abs() < 3.0).unwrap_or(p[2]);
            if g.seed(i, j, z, kind) {
                seeds.push(serde_json::json!({ "kind": kind, "i": i, "j": j, "z": r2(z) }));
            }
        }
        meta["seeds"] = serde_json::json!(seeds);
        meta["radius"] = r2(g.n as f32 * g.step);
        meta["step"] = r2(g.step);
        meta["n"] = serde_json::json!(g.n);
        // Held at the street while the walk is made: what a player there has loaded is in.
        let s = self.site().clone();
        let hold = match g.queue.front().copied() {
            Some((i, j)) => {
                let [x, y] = g.at(i, j);
                [x, y, g.walk[g.idx(i, j)] + 1.0]
            }
            None => [s.x, s.y, meta["top"].as_f64().unwrap_or(0.0) as f32 + 2.0],
        };
        if self.p.rays {
            let mut rays = Vec::new();
            for flags in RAY_FLAGS {
                let row: Vec<serde_json::Value> = (0..16)
                    .map(|k| {
                        let a = k as f32 * std::f32::consts::FRAC_PI_8;
                        let to = [hold[0] + a.cos() * RAY_REACH, hold[1] + a.sin() * RAY_REACH, hold[2]];
                        match unsafe { los(hook, hold, to, flags, me) } {
                            Some((p, e)) => serde_json::json!([r2(flat(p, hold)), unsafe { kind_of(hook, e) }]),
                            None => serde_json::Value::Null,
                        }
                    })
                    .collect();
                rays.push(serde_json::json!({ "flags": flags, "hits": row }));
            }
            meta["rays"] = serde_json::json!({ "from": p3(hold), "reach": RAY_REACH, "rows": rays });
        }
        unsafe {
            place(hook, me, hold);
            request_collision(hook, hold);
        }
        Phase::Warm { g, meta, until: now + Duration::from_millis(700), hold }
    }

    /// The walk from the seeds, a few milliseconds a frame; then the files.
    unsafe fn walk(&mut self, hook: &Hook, me: Entity, now: Instant, mut g: Box<Grid>, mut meta: serde_json::Value, since: Instant) -> Phase {
        let until = Instant::now() + Duration::from_millis(self.p.budget_ms);
        let mut turns = 0;
        while let Some((i, j)) = g.queue.pop_front() {
            let k = g.idx(i, j);
            let [x, y] = g.at(i, j);
            let a = [x, y, g.walk[k]];
            // The cell itself: the interior there, its collision's mark, the head room.
            let up = [x, y, a[2] + 1.0];
            g.inter[k] = unsafe { interior_at(hook, up) };
            if unsafe { marked_outside(hook, up) } {
                g.flag[k] |= OUTSIDE;
            }
            if unsafe { los(hook, [x, y, a[2] + 0.4], [x, y, a[2] + 1.9], self.p.flags, me) }.is_some() {
                g.flag[k] |= LOW_CEILING;
            }
            g.probes += 3;
            let seed = g.flag[k] >> SEED_SHIFT;
            for (di, dj) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
                let (ni, nj) = (i + di, j + dj);
                if !g.inside(ni, nj) {
                    continue;
                }
                let nk = g.idx(ni, nj);
                if g.flag[nk] & REACHED != 0 {
                    continue;
                }
                let b = g.at(ni, nj);
                let mut probes = 0;
                let got = unsafe { step_to(hook, me, &self.p, a, b, &mut probes) };
                g.probes += probes;
                if let Some((zb, bits)) = got {
                    g.walk[nk] = zb;
                    g.dist[nk] = g.dist[k] + g.step;
                    g.flag[nk] |= REACHED | bits | (seed << SEED_SHIFT);
                    g.reached += 1;
                    g.queue.push_back((ni, nj));
                }
            }
            turns += 1;
            if turns % 8 == 0 && Instant::now() >= until {
                return Phase::Walk { g, meta, since };
            }
        }
        // Done: what was met, and the files.
        let s = self.site().clone();
        let surfaces = g.top.iter().filter(|v| v.is_finite()).count();
        if self.wide == 1.0 && g.reached * 100 < surfaces * LITTLE_PCT {
            self.say(hook, &format!("{}: reached {} of {surfaces} cells, again {WIDE}x wider", s.id, g.reached));
            self.wide = WIDE;
            return Phase::Find { step: 0, step_since: now, since: now };
        }
        let mut met: Vec<i32> = g.inter.iter().copied().filter(|v| *v != 0).collect();
        met.sort_unstable();
        met.dedup();
        let interiors: Vec<serde_json::Value> = met
            .iter()
            .take(64)
            .map(|id| {
                let (pos, name, ready) = unsafe { interior_info(hook, *id) };
                let cells = g.inter.iter().filter(|v| *v == id).count();
                serde_json::json!({ "id": id, "pos": p3(pos), "name": format!("{name:016X}"), "ready": ready, "cells": cells })
            })
            .collect();
        let best = g.nearest_reached();
        meta["interiors"] = serde_json::json!(interiors);
        meta["reached"] = serde_json::json!(g.reached);
        meta["wide"] = serde_json::json!(self.wide);
        meta["probes"] = serde_json::json!(g.probes);
        meta["walk_ms"] = serde_json::json!(now.duration_since(since).as_millis() as u64);
        meta["total_ms"] = serde_json::json!(now.duration_since(self.site_since).as_millis() as u64);
        meta["best"] = match best {
            Some((i, j, z, roofed)) => {
                let [x, y] = g.at(i, j);
                serde_json::json!({ "pos": p3([x, y, z]), "roofed": roofed, "dist": r2(flat([x, y, 0.0], [s.x, s.y, 0.0])) })
            }
            None => serde_json::Value::Null,
        };
        let out = self.dir.join("out");
        let _ = std::fs::write(out.join(format!("{}.bin", s.id)), g.bytes());
        let _ = std::fs::write(out.join(format!("{}.json", s.id)), meta.to_string());
        self.say(
            hook,
            &format!(
                "{}: top {:.1}, reached {} of {} cells, {} probes, {} interiors, {} ms",
                s.id,
                meta["top"].as_f64().unwrap_or(f64::NAN),
                g.reached,
                g.top.iter().filter(|v| v.is_finite()).count(),
                g.probes,
                met.len(),
                now.duration_since(self.site_since).as_millis()
            ),
        );
        self.done += 1;
        if !self.p.shots {
            return Phase::Next;
        }
        // The picture: the player where one can stand nearest the point, the camera over the place.
        let ground = best.map_or(meta["top"].as_f64().unwrap_or(0.0) as f32, |b| b.2);
        if let Some((i, j, z, _)) = best {
            let [x, y] = g.at(i, j);
            unsafe {
                place(hook, me, [x, y, z + 1.0]);
                face(hook, me, (-(s.x - x)).atan2(s.y - y));
            }
        }
        if self.p.scen {
            let found = unsafe { scenario_points(hook, [s.x, s.y, ground], (g.n as f32 * g.step).max(30.0)) };
            let file = self.dir.join("scenarios.tsv");
            let head = !file.exists();
            if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&file) {
                if head {
                    let _ = writeln!(f, "site\ttype\tx\ty\tz\theading");
                }
                for (t, p, h) in &found {
                    let _ = writeln!(f, "{}\t{t:08X}\t{:.2}\t{:.2}\t{:.2}\t{h:.1}", s.id, p[0], p[1], p[2]);
                }
            }
            self.say(hook, &format!("{}: {} scenario points", s.id, found.len()));
        }
        let back = (g.n as f32 * g.step * 0.55).clamp(10.0, 40.0);
        let at = [s.x - back, s.y - back, ground + back * 1.5];
        unsafe { self.cam.aim(hook, self.p.cam, at, [s.x, s.y, ground], now) };
        Phase::Shot { since: now, asked: None, name: format!("scan-{}", s.id) }
    }

    /// The picture asked for once the scene has had its moment, then waited for.
    fn shot(&mut self, hook: &Hook, now: Instant, since: Instant, asked: Option<Instant>, name: String) -> Phase {
        match asked {
            None => {
                // A camera still being tried gets its time.
                let ready = self.cam.renders() || self.cam.dead || self.p.cam == CamWay::Off || self.cam.handle.is_none();
                if now.duration_since(since) >= Duration::from_millis(self.p.shot_ms) && (ready || now.duration_since(since) >= Duration::from_secs(4)) {
                    let _ = std::fs::remove_file(self.dir.join("shots").join(format!("{name}.jpg")));
                    self.say(hook, &format!("shot {name}"));
                    return Phase::Shot { since, asked: Some(now), name };
                }
                Phase::Shot { since, asked, name }
            }
            Some(when) => {
                let there = self.dir.join("shots").join(format!("{name}.jpg")).exists();
                if there || now.duration_since(when) >= Duration::from_millis(2500) {
                    if self.p.mode == Mode::Verify && self.p.use_key {
                        let id = self.site().id.clone();
                        // The place whose prompt is shown where the walk ended, and its key done as the
                        // build's «Взаимодействие» does (`use_here`): no key pressed, so the owner's
                        // own window keeps the keyboard (the game runs on display 2 meanwhile).
                        // (The branch of 21.12 has the prompt's place told by `places`; not here.)
                        let (here, done) = (None::<String>, "not_in_this_build");
                        let file = self.dir.join("use.tsv");
                        let head = !file.exists();
                        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&file) {
                            if head {
                                let _ = writeln!(f, "id\there\tsame\tdone");
                            }
                            let here = here.unwrap_or_default();
                            let _ = writeln!(f, "{id}\t{here}\t{}\t{done}", here == id);
                        }
                        self.say(hook, &format!("use {id}"));
                        return Phase::Use { since: now };
                    }
                    return Phase::Next;
                }
                Phase::Shot { since, asked, name }
            }
        }
    }

    /// Verify: put where the server would put a player, the collision waited for as a teleport does.
    unsafe fn vplace(&mut self, hook: &Hook, me: Entity, now: Instant, since: Instant, mut probe_since: Option<Instant>) -> Phase {
        let s = self.site().clone();
        let z = s.z.unwrap_or(0.0);
        // From the street's side when the point has it (the walk to it is then measured), else on it.
        let (at, z) = match s.from {
            Some(f) => ([f[0], f[1], f[2] + 1.0], f[2]),
            None => ([s.x, s.y, z + 1.0], z),
        };
        if now == since {
            self.walked = None;
        }
        unsafe {
            place(hook, me, at);
            request_collision(hook, at);
            request_collision(hook, [s.x, s.y, s.z.unwrap_or(z) + 1.0]);
        }
        if unsafe { ground_from(hook, at, z + 1.5) }.is_some() {
            probe_since.get_or_insert(now);
        } else {
            probe_since = None;
        }
        let loaded = unsafe { collision_loaded(hook, me) };
        let probed = probe_since.is_some_and(|at| now.duration_since(at) >= Duration::from_millis(600));
        let total = now.duration_since(since);
        if (total >= Duration::from_millis(400) && loaded && probed) || total >= Duration::from_secs(6) {
            unsafe {
                match s.from {
                    Some(f) => face(hook, me, (-(s.x - f[0])).atan2(s.y - f[1])),
                    None => {
                        if let Some(h) = s.h {
                            face(hook, me, h);
                        }
                    }
                }
                freeze(hook, me, false);
                call(hook, id::SET_ENTITY_VELOCITY, &[me.a, me.b, 0, 0]);
            }
            if s.from.is_some() {
                let to = [s.x, s.y, s.z.unwrap_or(z)];
                unsafe { task_stride(hook, me, to, 1.0, walk_cells(7)) };
                return Phase::VWalk { since: now };
            }
            return Phase::VStand { since: now };
        }
        Phase::VPlace { since, probe_since }
    }

    /// Verify: the walk from the street's side to the point, the game's own walk on its own feet.
    unsafe fn vwalk(&mut self, hook: &Hook, me: Entity, now: Instant, since: Instant) -> Phase {
        let s = self.site().clone();
        let p = unsafe { coords(hook, me) };
        let left = flat(p, [s.x, s.y, 0.0]);
        let took = now.duration_since(since);
        // Arrived, or it stopped (a wall, a fence, a step too high), or the time is out.
        let still = took >= Duration::from_millis(1500) && unsafe { walk_status(hook, me) } == 7;
        if left <= 0.7 || still || took >= Duration::from_secs(WALK_S) {
            self.walked = Some((left, took.as_millis() as u64));
            unsafe {
                call(hook, id::CLEAR_PED_TASKS_IMMEDIATELY, &[me.a, me.b, 0, 0]);
                if let Some(h) = s.h {
                    face(hook, me, h);
                }
            }
            return Phase::VStand { since: now };
        }
        Phase::VWalk { since }
    }

    unsafe fn vstand(&mut self, hook: &Hook, me: Entity, now: Instant, since: Instant) -> Phase {
        if now.duration_since(since) < Duration::from_millis(self.p.stand_ms) {
            return Phase::VStand { since };
        }
        let s = self.site().clone();
        let z = s.z.unwrap_or(0.0);
        let p = unsafe { coords(hook, me) };
        let feet = p[2] - 1.0;
        let under = unsafe { ground_from(hook, p, p[2] + 0.5) };
        let top = unsafe { ground_from(hook, p, SKY) };
        let wet = unsafe { cell(hook, IS_ENTITY_IN_WATER, &me.cells()) } & 0xFF != 0;
        let interior = unsafe { cell(hook, GET_INTERIOR_FROM_ENTITY, &me.cells()) } as u32 as i32;
        let room = unsafe { cell(hook, GET_ROOM_KEY_FROM_ENTITY, &me.cells()) } as u32;
        let stands = unsafe { standing(hook, me) };
        let moved = flat(p, [s.x, s.y, 0.0]);
        // Room for the camera behind the player (the F10 run of 19.12: after a hospital the camera
        // was in a wall): the free metres back from the head along the heading, up to BEHIND_M;
        // the least of three lines (straight back and 30 degrees to either side).
        let h = s.h.unwrap_or_else(|| unsafe { heading(hook, me) }); // radians on this build (hold 90 read back 1.57)
        let head = [p[0], p[1], p[2] + 0.6];
        let behind = [-0.52f32, 0.0, 0.52]
            .iter()
            .map(|da| {
                let a = h + da;
                let to = [head[0] + a.sin() * BEHIND_M, head[1] - a.cos() * BEHIND_M, head[2] + 0.8];
                unsafe { los(hook, head, to, -1, me) }.map_or(BEHIND_M, |(hit, _)| flat(hit, head))
            })
            .fold(BEHIND_M, f32::min);
        let walk_left = self.walked.map(|w| w.0);
        let verdict = if walk_left.is_some_and(|l| l > 1.5) {
            "no_walk"
        } else if (feet - z).abs() <= 0.6 && moved <= 1.5 && stands && !wet {
            "ok"
        } else if feet < z - 0.6 {
            "fell"
        } else if wet {
            "water"
        } else {
            "moved"
        };
        let file = self.dir.join("verify.tsv");
        let head = !file.exists();
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&file) {
            if head {
                let _ = writeln!(f, "id\tverdict\tx\ty\tz\tfeet\tmoved\tunder\ttop\twater\tstands\tinterior\troom\tbehind\twalk_left\twalk_ms");
            }
            let n = |v: Option<f32>| v.map_or("-".to_string(), |v| format!("{v:.2}"));
            let _ = writeln!(
                f,
                "{}\t{verdict}\t{:.2}\t{:.2}\t{z:.2}\t{feet:.2}\t{moved:.2}\t{}\t{}\t{}\t{}\t{interior}\t{room:08X}\t{behind:.2}\t{}\t{}",
                s.id,
                s.x,
                s.y,
                n(under),
                n(top),
                u8::from(wet),
                u8::from(stands),
                n(walk_left),
                self.walked.map_or("-".to_string(), |w| w.1.to_string())
            );
        }
        self.say(hook, &format!("{}: {verdict} (feet {feet:.2}, asked {z:.2}, moved {moved:.2}, interior {interior}, behind {behind:.1} m)", s.id));
        self.done += 1;
        if !self.p.shots {
            return Phase::Next;
        }
        // The picture: from behind the player and a little up, looking where they face.
        let (fx, fy) = (-h.sin(), h.cos());
        let at = [p[0] - fx * 5.5, p[1] - fy * 5.5, p[2] + 2.2];
        let look = [p[0] + fx * 4.0, p[1] + fy * 4.0, p[2] + 0.3];
        unsafe {
            freeze(hook, me, true);
            self.cam.aim(hook, self.p.cam, at, look, now);
        }
        Phase::Shot { since: now, asked: None, name: format!("verify-{}", s.id) }
    }
}

impl Audit {
    /// Every frame: an order looked for once a second; a run's step.
    pub(super) unsafe fn tick(&mut self, hook: &Hook, now: Instant) {
        if self.run.is_none() {
            if self.next_look.is_some_and(|at| now < at) {
                return;
            }
            self.next_look = Some(now + Duration::from_secs(1));
            let Some(dir) = story_debug::DIR.get() else { return };
            let dir = dir.join("audit");
            let order = dir.join("run.txt");
            let Ok(order_text) = std::fs::read_to_string(&order) else { return };
            let _ = std::fs::remove_file(dir.join("running.txt"));
            let _ = std::fs::rename(&order, dir.join("running.txt"));
            match Run::start(hook, dir, &order_text, now) {
                Ok(run) => self.run = Some(run),
                Err(why) => log_line(hook, &format!("audit: not started: {why}")),
            }
            return;
        }
        let me = unsafe { entity_of(hook, id::PLAYER_PED_ID, &[]) };
        if !me.valid() {
            return;
        }
        let Some(run) = self.run.as_mut() else { return };
        // What the run is at, on the screen (and so in the pictures).
        let line = match run.sites.get(run.at) {
            Some(s) => format!("audit {}/{} {}", run.at + 1, run.sites.len(), s.id),
            None => "audit".to_string(),
        };
        unsafe { text(hook, &line, 0.02, 0.02, 0.02, 0xFFFF_FFFF, 0) };
        if unsafe { run.step(hook, me, now) } {
            self.run = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_order_and_the_points_are_read() {
        let p = Params::parse("mode=verify\nstep=1,5\nradius=20\nflags=-1\nonly=a; b\nshots=0\ncam=rot_rad\npoints=..\\x.tsv\n");
        assert_eq!((p.mode, p.step, p.radius, p.flags, p.shots, p.cam), (Mode::Verify, 1.5, 20.0, -1, false, CamWay::RotRad));
        assert_eq!(p.only, ["a", "b"]);
        // A path is not a name of a file beside the order.
        assert_eq!(p.points, "points.tsv");
        let s = sites_of("# c\nhouse_d -2302.7 -5468.0\nx/y 1 2 3,5 - 40 7 8 3\nbad one\n");
        assert_eq!(s.len(), 2);
        assert_eq!(s[0], Site { id: "house_d".into(), x: -2302.7, y: -5468.0, z: None, h: None, radius: None, from: None });
        assert_eq!((s[1].id.as_str(), s[1].z, s[1].h, s[1].radius), ("x_y", Some(3.5), None, Some(40.0)));
        assert_eq!(s[1].from, Some([7.0, 8.0, 3.0]));
        assert!(Params::parse("mode=verify\nuse=1\n").use_key);
        let atm = Params::parse("mode=scan\natm_only=1\n");
        assert!(atm.atm_only && !atm.atm && Params::parse("atm=1\n").atm);
        assert!(Params::parse("road_only=1\n").road_only && !atm.road_only);
        assert!(Params::parse("survey=1\n").survey && !atm.survey);
        assert_eq!(super::joaat("prop_am_atm_fleeca_01a"), super::joaat("PROP_AM_ATM_FLEECA_01A"));
        let done = verified_ids("id\tverdict\tx\nbus_0\tok\t1\ncourier_17\tmoved\t2\n\n");
        assert!(done.contains("bus_0") && done.contains("courier_17") && !done.contains("id") && done.len() == 2);
    }

    #[test]
    fn a_grid_keeps_its_cells_and_its_file() {
        let mut g = Grid::new(100.0, 200.0, 3.0, 0.75);
        assert_eq!((g.n, g.side(), g.top.len()), (4, 9, 81));
        assert_eq!(g.at(-4, 4), [97.0, 203.0]);
        assert_eq!(g.cell_of(100.8, 199.2), Some((1, -1)));
        assert_eq!(g.cell_of(110.0, 200.0), None);
        for k in 0..81 {
            let (i, j) = g.nth(k);
            assert_eq!(g.idx(i, j), k);
        }
        assert!(g.seed(1, 0, 5.0, 1) && !g.seed(1, 0, 6.0, 3) && !g.seed(4, 4, 5.0, 1));
        let k = g.idx(1, 0);
        g.top[k] = 5.1;
        assert_eq!(g.flag[k], REACHED | (1 << SEED_SHIFT));
        assert_eq!(g.nearest_reached(), Some((1, 0, 5.0, false)));
        // A roofed cell nearer the middle loses to an open one a little farther.
        assert!(g.seed(0, 0, 5.0, 1));
        let middle = g.idx(0, 0);
        g.top[middle] = 12.0;
        assert_eq!(g.nearest_reached(), Some((1, 0, 5.0, false)));
        assert_eq!(g.bytes().len(), 81 * 17);
    }
}
