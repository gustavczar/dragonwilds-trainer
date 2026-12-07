//! One-shot actions the panel asks the game to run, and what came of them.
//! The panel queues an [`Action`]; the game thread runs it and reports an [`Outcome`].

/// A one-shot request from the panel. Most actions are permanent: the game writes
/// the result into the save and there is no undo ([`Action::permanent`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    /// Put `count` of the item whose `ItemData` object is `item` into the backpack.
    AddItem { item: u64, count: i32 },
    /// Unlock every mount.
    UnlockMounts,
    /// Unlock every crafting recipe.
    UnlockRecipes,
    /// Unlock every building piece.
    UnlockBuildings,
    /// Raise every skill to its maximum level.
    MaxSkills,
    /// Unlock every spell the save can keep.
    UnlockSpells,
    /// Unlock every health shrine (each raises maximum health).
    UnlockShrines,
    /// Raise the reputation with every vendor to its maximum.
    MaxVendorReputation,
    /// Unlock every journal entry the save can keep.
    UnlockJournal,
    /// Find and activate every kebbit burrow (fast travel).
    ActivateKebbitBurrows,
    /// Reveal every region of the map.
    RevealMap,
    /// Move the player to the waypoint placed on the map.
    TeleportToWaypoint,
    /// Clear weather, then hold it.
    ClearWeather,
    /// Grow every crop in the farm plots to harvest at once.
    GrowCrops,
    /// The game's own developer gear preset for `tier` 1 to 10 (armour, weapon, tools).
    GearKit { tier: u8 },
    /// The game's developer photo mode, on or off.
    PhotoMode,
    /// Enemy health bars shown or hidden (developer switch).
    EnemyHealthBars,
    /// Spawn `count` (1..=[`crate::spawn::MAX_SPAWN_COUNT`]) creatures of the AI class `class`
    /// ([`crate::AiEntry::class`]) at power level `level`, a few metres in front of the player.
    SpawnAi { class: u64, count: u8, level: i32 },
    /// Remove every monster within `radius_m` metres of the player (no loot, no corpse).
    /// Creatures the trainer spawned this session are removed too.
    ClearAiNearby { radius_m: u16 },
}

impl Action {
    /// True when the action changes the save for good (the panel backs the save up first).
    pub fn permanent(self) -> bool {
        !matches!(
            self,
            Action::AddItem { .. }
                | Action::TeleportToWaypoint
                | Action::ClearWeather
                | Action::PhotoMode
                | Action::EnemyHealthBars
                | Action::SpawnAi { .. }
                | Action::ClearAiNearby { .. }
        )
    }
}

/// What the game thread did with an action.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Outcome {
    pub action: Action,
    pub ok: bool,
    /// How many things changed: items added, recipes, pieces or mounts unlocked, skills raised.
    pub changed: i32,
}

/// One entry of the item list the panel shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ItemEntry {
    /// The `ItemData` object (what [`Action::AddItem`] takes).
    pub data: u64,
    /// The asset name, such as `ITEM_Resources_BronzeBar`.
    pub name: String,
    /// `ItemData.MaxStackSize` (1 for tools, weapons and armour).
    pub max_stack: i32,
    /// The name the game shows, in the game's language, once the game thread has read it.
    pub label: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn save_changing_actions_are_permanent() {
        for a in [Action::AddItem { item: 1, count: 1 }, Action::TeleportToWaypoint, Action::ClearWeather, Action::PhotoMode, Action::EnemyHealthBars] {
            assert!(!a.permanent(), "{a:?}");
        }
        for a in [
            Action::UnlockMounts,
            Action::UnlockRecipes,
            Action::UnlockBuildings,
            Action::MaxSkills,
            Action::UnlockSpells,
            Action::UnlockShrines,
            Action::MaxVendorReputation,
            Action::UnlockJournal,
            Action::ActivateKebbitBurrows,
            Action::RevealMap,
            Action::GrowCrops,
            Action::GearKit { tier: 5 },
        ] {
            assert!(a.permanent(), "{a:?}");
        }
    }
}
