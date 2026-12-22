//! LinkoArts: the badges of the RP places in the world (`places_act`): a dark disc with a thin light
//! rim and the place's icon in it, one picture each (`place_icons/*.png`, our own drawing), put into
//! `mods\\Multi\\signs` and loaded by ViceHook when first needed.

use super::*;

macro_rules! pictures {
    ($($name:literal),* $(,)?) => {
        const PICTURES: &[(&str, &[u8])] = &[$(($name, include_bytes!(concat!("place_icons/", $name, ".png")))),*];
    };
}
pictures!(
    "anchor", "atm", "bag", "bin", "bolt", "box", "bus", "camera", "car", "cash", "crest", "cuff", "cup", "doc", "flame", "gun",
    "hammer", "hook", "hosp", "house", "id", "info", "mask", "pin", "plane", "pump", "ring", "scales", "shop", "star", "talk",
    "tree", "truck", "wheat", "wrench",
    // Beside the names over heads (`tags_act`): theirs are white or coloured, without the disc.
    "tag_police", "tag_ems", "tag_fire", "tag_rangers", "tag_other", "tag_help", "tag_star", "tag_talk",
);

/// The badge's icon by the place's kind (`crate::places::mark_kind`, `business_kind`).
pub(super) fn icon_of(kind: &str) -> &'static str {
    match kind {
        "guide" => "info",
        "courier" | "supply" => "box",
        "trucker" => "truck",
        "bus" | "station" => "bus",
        "garbage" => "bin",
        "builder" => "hammer",
        "electrician" => "bolt",
        "fisher" => "hook",
        "lumberjack" | "ranger" | "ranger_station" | "park" => "tree",
        "farmer" => "wheat",
        "pilot" | "spawn" => "plane",
        "collector" | "bank" | "crime_money" => "bag",
        "atm" => "atm",
        "mechanic" => "wrench",
        "event" => "star",
        "hospital" | "ems" => "hosp",
        "home" | "rent" | "property" | "shack" | "hotel" => "house",
        "dealer" | "garage" | "taxi" | "taxi_call" => "car",
        "license" | "exam" => "id",
        "shop" | "business" | "store" | "clothes" | "food" | "barber" | "gym" => "shop",
        "bar" | "club" => "cup",
        "fuel" => "pump",
        "gunshop" => "gun",
        "pawn" => "ring",
        "fire" | "fire_station" => "flame",
        "marina" | "police_dock" => "anchor",
        "police" | "police_parking" => "crest",
        "jail" => "cuff",
        "court" | "courthouse" | "lawyer" => "scales",
        "apply" => "doc",
        "news" | "studio" => "camera",
        "crime" | "heist" => "mask",
        _ => "pin",
    }
}

const SLOW: Duration = Duration::from_millis(5);

/// Whether the pictures are in `signs`. Put there once by a thread of its own: 22.12 the first pass
/// near a place took 86.67 and 44.58 ms on the runs with new pictures, 2-9 ms on the others.
fn written() -> bool {
    use std::sync::atomic::{AtomicBool, Ordering};
    static DONE: AtomicBool = AtomicBool::new(false);
    static BEGUN: std::sync::Once = std::sync::Once::new();
    if let Some(dir) = super::story_debug::DIR.get() {
        BEGUN.call_once(|| {
            let dir = dir.join("signs");
            let work = move || {
                let _ = put_all(&dir);
                DONE.store(true, Ordering::Release);
            };
            if std::thread::Builder::new().name("place-pictures".into()).spawn(work).is_err() {
                DONE.store(true, Ordering::Release);
            }
        });
    }
    DONE.load(Ordering::Acquire)
}

/// Every picture in `dir`, those already there left as they are; how many were written.
fn put_all(dir: &std::path::Path) -> std::io::Result<usize> {
    std::fs::create_dir_all(dir)?;
    let mut put = 0;
    for (name, bytes) in PICTURES {
        let file = dir.join(format!("{name}.png"));
        if std::fs::read(&file).ok().as_deref() != Some(*bytes) {
            std::fs::write(&file, bytes)?;
            put += 1;
        }
    }
    Ok(put)
}

#[derive(Default)]
pub(super) struct Art {
    /// Each picture asked for: ViceHook's number for it, `None` when it could not be loaded.
    loaded: HashMap<&'static str, Option<i32>>,
}

impl Art {
    /// Loads the first of the pictures `wanted` that is not yet: one a pass.
    pub(super) fn load_one(&mut self, hook: &Hook, mut wanted: impl Iterator<Item = &'static str>) {
        let Some(name) = wanted.find(|n| !self.loaded.contains_key(n)) else { return };
        if !written() {
            return;
        }
        let from = Instant::now();
        let id = Self::load(hook, name);
        let took = from.elapsed();
        if took >= SLOW {
            log_line(hook, &format!("places: the picture {name} took {:.1} ms to load", took.as_secs_f64() * 1000.0));
        }
        if id.is_none() {
            log_line(hook, &format!("places: the picture {name} is not loaded: drawn without it"));
        }
        self.loaded.insert(name, id);
    }

    fn load(hook: &Hook, name: &str) -> Option<i32> {
        let create = hook.create_texture.filter(|_| hook.draw_image.is_some())?;
        let file = super::story_debug::DIR.get()?.join("signs").join(format!("{name}.png"));
        let path = CString::new(file.to_str()?).ok()?;
        let id = unsafe { create(path.as_ptr() as *const u8) };
        (id >= 0).then_some(id)
    }

    fn get(&self, name: &str) -> Option<i32> {
        self.loaded.get(name).copied().flatten()
    }

    pub(super) fn has(&self, name: &str) -> bool {
        self.get(name).is_some()
    }

    pub(super) unsafe fn icon(&self, hook: &Hook, name: &str, x: f32, y: f32, w: f32, h: f32, alpha: f32) {
        if let (Some(id), Some(draw)) = (self.get(name), hook.draw_image) {
            unsafe { draw(id, x, y, w, h, alpha) };
        }
    }

    /// The badge in the box `x`, `y`, `w`, `h`; without pictures a small dark square.
    #[allow(clippy::too_many_arguments)]
    pub(super) unsafe fn badge(&self, hook: &Hook, name: &str, [x, y, w, h]: [f32; 4], alpha: f32) {
        match (self.get(name), hook.draw_image) {
            (Some(id), Some(draw)) => unsafe { draw(id, x, y, w, h, alpha) },
            _ => unsafe { rect(hook, x + w * 0.2, y + h * 0.2, w * 0.6, h * 0.6, 0x1111_1300 | (alpha.clamp(0.0, 1.0) * 205.0) as u32) },
        }
    }
}

/// Whether that picture is in the mod.
#[cfg(test)]
pub(super) fn there(name: &str) -> bool {
    PICTURES.iter().any(|(p, b)| *p == name && b.starts_with(b"\x89PNG"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pictures_are_put_once_and_a_changed_one_again() {
        let dir = std::env::temp_dir().join(format!("kerosene-signs-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(put_all(&dir).unwrap(), PICTURES.len());
        assert_eq!(put_all(&dir).unwrap(), 0);
        std::fs::write(dir.join("atm.png"), b"old").unwrap();
        assert_eq!(put_all(&dir).unwrap(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn every_icon_named_is_in_the_mod_and_each_is_its_own() {
        let of = |n: &str| PICTURES.iter().find(|(p, b)| *p == n && b.starts_with(b"\x89PNG")).map(|p| p.1);
        for k in crate::places::tests::SERVER_KINDS {
            assert!(of(icon_of(crate::places::mark_kind(k))).is_some(), "{k}");
            assert_ne!(icon_of(crate::places::mark_kind(k)), "pin", "{k} has no icon of its own in the world");
        }
        // 22.12: from «shop» on each file held the next one's picture (a tree for the guide), the last
        // one none.
        for (i, (n, b)) in PICTURES.iter().enumerate() {
            assert!(PICTURES[..i].iter().all(|(_, o)| o != b), "{n} is another's picture");
        }
        assert_eq!((icon_of("guide"), icon_of("farmer"), icon_of("mechanic")), ("info", "wheat", "wrench"));
    }
}
