//! Spawn tab: the creatures the panel can spawn and the saved monster-free zones.

use serde::{Deserialize, Serialize};

/// World units are centimetres.
pub const UNITS_PER_METRE: f64 = 100.0;
/// How many creatures one [`crate::Action::SpawnAi`] may create.
pub const MAX_SPAWN_COUNT: u8 = 10;
/// Power level range the panel offers (the game's `PowerLevel`).
pub const LEVELS: std::ops::RangeInclusive<i32> = 1..=10;
/// Radius range, in metres, for zones and [`crate::Action::ClearAiNearby`].
pub const RADIUS_M: std::ops::RangeInclusive<f32> = 5.0..=200.0;

/// One creature the panel can spawn.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AiEntry {
    /// The creature's `UClass` object (what [`crate::Action::SpawnAi`] takes).
    pub class: u64,
    /// The class name, such as `BP_AI_RuntGoblin_Character_C`.
    pub name: String,
}

impl AiEntry {
    pub fn label(&self) -> String {
        display_name(&self.name)
    }
}

/// `BP_AI_RuntGoblin_Character_C` -> `Runt Goblin`: drops the blueprint prefixes and
/// suffixes and splits the words.
pub fn display_name(class: &str) -> String {
    let mut s = class.strip_suffix("_C").unwrap_or(class);
    for prefix in ["BP_AI_", "BP_", "AI_"] {
        if let Some(rest) = s.strip_prefix(prefix) {
            s = rest;
            break;
        }
    }
    s = s.strip_suffix("_Character").unwrap_or(s);
    let mut out = String::new();
    let mut prev: Option<char> = None;
    for c in s.chars() {
        if c == '_' {
            if !out.ends_with(' ') && !out.is_empty() {
                out.push(' ');
            }
        } else {
            if c.is_uppercase() && prev.is_some_and(|p| p.is_lowercase()) && !out.ends_with(' ') {
                out.push(' ');
            }
            out.push(c);
        }
        prev = Some(c);
    }
    out.trim().to_string()
}

/// A saved place where monsters are removed while [`crate::Toggles::safe_zones`] is on.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Zone {
    pub name: String,
    /// World position of the centre, in centimetres.
    pub center: [f64; 3],
    pub radius_m: f32,
}

impl Zone {
    /// Horizontal distance only: a zone is a column, so a monster above or below
    /// the centre (a cave, a cliff) still counts as inside.
    pub fn contains(&self, p: [f64; 3]) -> bool {
        let (dx, dy) = (p[0] - self.center[0], p[1] - self.center[1]);
        let r = f64::from(self.radius_m) * UNITS_PER_METRE;
        dx * dx + dy * dy <= r * r
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_names_drop_blueprint_noise() {
        assert_eq!(display_name("BP_AI_RuntGoblin_Character_C"), "Runt Goblin");
        assert_eq!(display_name("BP_AI_Wolf_Grey_C"), "Wolf Grey");
        assert_eq!(display_name("DominionAICharacter"), "Dominion AICharacter");
    }

    #[test]
    fn zone_is_a_column_in_metres() {
        let z = Zone { name: "base".into(), center: [1000.0, 2000.0, 0.0], radius_m: 10.0 };
        assert!(z.contains([1000.0 + 999.0, 2000.0, 5000.0]));
        assert!(!z.contains([1000.0 + 1001.0, 2000.0, 0.0]));
        assert!(z.contains([1000.0 + 600.0, 2000.0 + 800.0, -300.0]));
    }
}
