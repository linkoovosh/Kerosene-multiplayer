//! LinkoArts: looks a player may not take on our servers (the owner, 14.12: «в редакторе
//! персонажа … любого NPC», except animals and children): `forbidden_peds.txt`, from Kerosene's
//! `data/peds.txt`. Such a model is neither shown to the others (the state packet's `pm` is left
//! out: they draw the lead) nor saved as the character, and the player is told once.

use std::collections::HashSet;
use std::sync::OnceLock;

const LIST: &str = include_str!("forbidden_peds.txt");

/// What the player is told.
pub const REFUSED: &str = "Этот облик нельзя использовать на сервере.";

fn keys() -> &'static HashSet<u64> {
    static KEYS: OnceLock<HashSet<u64>> = OnceLock::new();
    KEYS.get_or_init(|| LIST.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')).map(crate::model::key).collect())
}

/// Whether the model (its 64-bit key) is an animal's or a child's.
pub fn forbidden(model: u64) -> bool {
    model != 0 && keys().contains(&model)
}

/// The names, for the server's own check.
pub fn names() -> impl Iterator<Item = &'static str> {
    LIST.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn animals_and_children_are_refused_and_adults_are_not() {
        assert!(names().count() > 300);
        assert!(forbidden(crate::model::key("a_c_alligator_01")));
        assert!(forbidden(crate::model::key("cs_tomas_kid")) && forbidden(crate::model::key("cs_kat_baby")));
        assert!(!forbidden(crate::model::key("player_story000_00")));
        assert!(!forbidden(crate::model::key("a_f_y_aa_sugarbaby_swim_mixed_high_00")), "a word, not a part of one");
        assert!(!forbidden(crate::model::key("m_mny_kidnp_f_00")));
        assert!(!forbidden(0));
    }
}
