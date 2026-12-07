//! Feature switches, panel language, profiles and hotkeys, kept in `dw-trainer/settings.json`.

use dw_core::catalog;
use dw_core::features::Lang;
use dw_core::{Toggles, Zone};
use serde::{Deserialize, Serialize};
use std::sync::Mutex;
use windows_sys::Win32::Globalization::GetUserDefaultUILanguage;

/// Primary language id of Portuguese (Brazil and Portugal).
const LANG_PORTUGUESE: u16 = 0x16;

/// A saved set of switches: applying it turns exactly these catalog entries on.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Profile {
    pub name: String,
    /// `dw_core::catalog::Entry::id` of every entry that is on.
    pub on: Vec<String>,
}

/// A key combination: a Windows virtual-key code plus modifiers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Key {
    pub vk: u16,
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
}

/// Pressing `key` in game flips the catalog entry `id`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Hotkey {
    pub key: Key,
    pub id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub toggles: Toggles,
    pub lang: Lang,
    pub profiles: Vec<Profile>,
    pub hotkeys: Vec<Hotkey>,
    /// Monster-free zones, enforced while `toggles.safe_zones` is on.
    pub zones: Vec<Zone>,
}

impl Default for Settings {
    /// Until the player picks one, the panel follows the Windows display language.
    fn default() -> Self {
        // SAFETY: plain Win32 getter.
        let primary = unsafe { GetUserDefaultUILanguage() } & 0x3ff;
        Self {
            toggles: Toggles::default(),
            lang: if primary == LANG_PORTUGUESE { Lang::PtBr } else { Lang::En },
            profiles: Vec::new(),
            hotkeys: Vec::new(),
            zones: Vec::new(),
        }
    }
}

static CURRENT: Mutex<Option<Settings>> = Mutex::new(None);

fn path() -> std::path::PathBuf {
    crate::data_dir().join("settings.json")
}

fn with<R>(f: impl FnOnce(&Settings) -> R) -> R {
    let mut cur = CURRENT.lock().unwrap_or_else(|e| e.into_inner());
    f(cur.get_or_insert_with(|| {
        std::fs::read(path()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }))
}

pub fn get() -> Settings {
    with(Settings::clone)
}

/// The game thread reads this 4x a second: copies the switches only.
pub fn toggles() -> Toggles {
    with(|s| s.toggles)
}

/// The game thread reads this with the switches: the saved monster-free zones.
pub fn zones() -> Vec<Zone> {
    with(|s| s.zones.clone())
}

/// Stores new settings and writes them to disk.
pub fn set(s: Settings) {
    if let Ok(json) = serde_json::to_vec_pretty(&s) {
        let _ = std::fs::write(path(), json);
    }
    *CURRENT.lock().unwrap_or_else(|e| e.into_inner()) = Some(s);
}

// ---- Profiles and hotkeys ----

/// Turns on exactly the entries of `profiles[index]` and every other catalog entry off.
/// Unknown ids are ignored. Out-of-range index: nothing changes.
pub fn apply_profile(s: &mut Settings, index: usize) {
    let Some(profile) = s.profiles.get(index) else { return };
    for entry in catalog::ENTRIES {
        entry.set(&mut s.toggles, profile.on.iter().any(|id| id == entry.id));
    }
}

/// Saves the entries that are on now as a profile called `name` (trimmed, non-empty),
/// replacing a profile with the same name. Returns the profile's index.
pub fn save_profile(s: &mut Settings, name: &str) -> Option<usize> {
    let name = name.trim();
    if name.is_empty() {
        return None;
    }

    let profile = Profile {
        name: name.into(),
        on: catalog::ENTRIES.iter().filter(|entry| entry.get(&s.toggles))
            .map(|entry| entry.id.to_owned()).collect(),
    };
    let lowercase = name.to_lowercase();
    if let Some((index, existing)) = s.profiles.iter_mut().enumerate()
        .find(|(_, existing)| existing.name.to_lowercase() == lowercase)
    {
        *existing = profile;
        Some(index)
    } else {
        let index = s.profiles.len();
        s.profiles.push(profile);
        Some(index)
    }
}

pub fn delete_profile(s: &mut Settings, index: usize) {
    if index < s.profiles.len() {
        s.profiles.remove(index);
    }
}

/// Binds `key` to entry `id`: one key per entry, and a key flips one entry only
/// (binding a key already in use moves it to `id`).
pub fn bind(s: &mut Settings, id: &str, key: Key) {
    if key.vk == 0 || catalog::find(id).is_none() {
        return;
    }
    s.hotkeys.retain(|hotkey| hotkey.key != key && hotkey.id != id);
    s.hotkeys.push(Hotkey { key, id: id.into() });
}

pub fn unbind(s: &mut Settings, id: &str) {
    s.hotkeys.retain(|hotkey| hotkey.id != id);
}

/// The key bound to `id`, if any.
pub fn key_of(s: &Settings, id: &str) -> Option<Key> {
    s.hotkeys.iter().find(|h| h.id == id).map(|h| h.key)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings() -> Settings {
        Settings { toggles: Toggles::OFF, ..Settings::default() }
    }

    #[test]
    fn apply_profile_sets_exactly_the_known_entries() {
        let mut s = settings();
        let health = catalog::find("health").expect("health entry");
        health.set(&mut s.toggles, true);
        s.profiles.push(Profile {
            name: "Gathering".into(),
            on: vec!["extra_ore".into(), "unknown".into()],
        });

        apply_profile(&mut s, usize::MAX);
        assert!(health.get(&s.toggles));
        apply_profile(&mut s, 0);
        for entry in catalog::ENTRIES {
            assert_eq!(entry.get(&s.toggles), entry.id == "extra_ore", "{}", entry.id);
        }
    }

    #[test]
    fn save_profile_snapshots_in_catalog_order_and_replaces_in_place() {
        let mut s = settings();
        let health = catalog::find("health").expect("health entry");
        let ore = catalog::find("extra_ore").expect("extra ore entry");
        ore.set(&mut s.toggles, true);
        health.set(&mut s.toggles, true);

        assert_eq!(save_profile(&mut s, " \t "), None);
        assert!(s.profiles.is_empty());
        assert_eq!(save_profile(&mut s, " Ação "), Some(0));
        assert_eq!(s.profiles[0].name, "Ação");
        assert_eq!(s.profiles[0].on, ["health", "extra_ore"]);
        assert_eq!(save_profile(&mut s, "Other"), Some(1));

        health.set(&mut s.toggles, false);
        assert_eq!(save_profile(&mut s, "AÇÃO"), Some(0));
        assert_eq!(s.profiles.len(), 2);
        assert_eq!(s.profiles[0].name, "AÇÃO");
        assert_eq!(s.profiles[0].on, ["extra_ore"]);
        assert_eq!(s.profiles[1].name, "Other");
    }

    #[test]
    fn delete_profile_removes_only_the_valid_index() {
        let mut s = settings();
        s.profiles = vec![
            Profile { name: "First".into(), on: Vec::new() },
            Profile { name: "Second".into(), on: Vec::new() },
        ];

        delete_profile(&mut s, usize::MAX);
        assert_eq!(s.profiles.len(), 2);
        delete_profile(&mut s, 0);
        assert_eq!(s.profiles.len(), 1);
        assert_eq!(s.profiles[0].name, "Second");
    }

    #[test]
    fn bind_rejects_invalid_inputs_and_replaces_both_conflicts() {
        let mut s = settings();
        let key = Key { vk: 0x74, ..Key::default() };
        let ctrl_key = Key { ctrl: true, ..key };
        let shift_key = Key { shift: true, ..key };

        bind(&mut s, "health", key);
        bind(&mut s, "stamina", ctrl_key);
        bind(&mut s, "special", shift_key);
        bind(&mut s, "unknown", key);
        bind(&mut s, "health", Key::default());
        assert_eq!(key_of(&s, "health"), Some(key));
        assert_eq!(key_of(&s, "stamina"), Some(ctrl_key));
        assert_eq!(key_of(&s, "unknown"), None);

        bind(&mut s, "stamina", key);
        assert_eq!(s.hotkeys.len(), 2);
        assert_eq!(key_of(&s, "health"), None);
        assert_eq!(key_of(&s, "stamina"), Some(key));
        assert_eq!(key_of(&s, "special"), Some(shift_key));
    }

    #[test]
    fn unbind_removes_only_the_requested_entry() {
        let mut s = settings();
        let key = Key { vk: 0x74, ..Key::default() };
        s.hotkeys = vec![
            Hotkey { key, id: "health".into() },
            Hotkey { key: Key { ctrl: true, ..key }, id: "stamina".into() },
        ];

        unbind(&mut s, "unknown");
        assert_eq!(s.hotkeys.len(), 2);
        unbind(&mut s, "health");
        assert_eq!(s.hotkeys.len(), 1);
        assert_eq!(key_of(&s, "health"), None);
        assert_eq!(key_of(&s, "stamina"), Some(Key { ctrl: true, ..key }));
    }
}
