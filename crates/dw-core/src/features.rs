//! What each trainer feature decides, independent of how the platform applies it.

use serde::{Deserialize, Serialize};

/// The switches shown in the in-game panel and stored in `settings.json`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Toggles {
    /// Keep the whole rune pouch full, so spells never run out of runes.
    pub free_runes: bool,
    /// Spells are ready again right after being cast.
    pub no_cooldown: bool,
    /// Keep the last backpack row (slots 32-39) and the first ammo slot full.
    pub fill_slots: bool,
    /// Health bar kept full and the player cannot die. Off by default on purpose.
    pub infinite_health: bool,
    /// Stamina kept full.
    pub infinite_stamina: bool,
    /// Special charge (the blue bar used by special abilities) kept full.
    pub infinite_special: bool,
    /// Every attack, any weapon or spell, deals overwhelming damage. Off by default.
    pub one_hit: bool,
    /// Carried items weigh nothing.
    pub zero_weight: bool,
    /// Building pieces the player has unlocked cost no materials. Off by default.
    pub free_build: bool,
    /// Every blow the player lands deals 10x its damage. Off by default; one hit wins over it.
    pub damage_x10: bool,
    /// Recipes at the workbenches and stations cost no materials. Off by default.
    pub free_craft: bool,
    /// Crafting and station processing finish almost at once. Off by default.
    pub instant_craft: bool,
    /// Each craft yields ten times as much. Off by default.
    pub craft_x10: bool,
    /// Fly: no gravity; Space rises and Ctrl descends while it is on. Off by default.
    pub fly: bool,
    /// Collision off, so the player passes through walls; meant to be used with fly. Off by default.
    pub noclip: bool,
    /// Falls never hurt. Off by default.
    pub no_fall_damage: bool,
    /// Walking and running twice as fast. Off by default.
    pub speed_x2: bool,
    /// Jumps reach about twice as high. Off by default.
    pub high_jump: bool,
    /// Lodestone and burrow teleports cost nothing. Off by default.
    pub free_teleport: bool,
    /// Equipment and tools do not wear out. Off by default.
    pub no_durability_loss: bool,
    /// Every XP gain counts five times. Off by default.
    pub xp_x5: bool,
    /// Raises how many skill perks can be active at once. Off by default.
    pub more_perks: bool,
    /// Sustenance, hydration and endurance kept full. Off by default.
    pub no_hunger: bool,
    /// The game's AI director stops spawning wildlife and enemies (`AiDirector.EnableDynamicSpawn`). Off by default.
    pub no_wild_spawns: bool,
    /// Monsters that enter a saved safe zone ([`crate::spawn::Zone`]) are removed. Off by default.
    pub safe_zones: bool,
    /// Enabled [`crate::boosts::BOOSTS`], one bit each (`Boost::bit`). All off by default.
    pub boosts: u64,
}

impl Default for Toggles {
    fn default() -> Self {
        Self {
            free_runes: true,
            no_cooldown: true,
            fill_slots: true,
            infinite_health: false,
            infinite_stamina: true,
            infinite_special: true,
            one_hit: false,
            zero_weight: true,
            free_build: false,
            damage_x10: false,
            free_craft: false,
            instant_craft: false,
            craft_x10: false,
            fly: false,
            noclip: false,
            no_fall_damage: false,
            speed_x2: false,
            high_jump: false,
            free_teleport: false,
            no_durability_loss: false,
            xp_x5: false,
            more_perks: false,
            no_hunger: false,
        no_wild_spawns: false,
        safe_zones: false,
            boosts: 0,
        }
    }
}

impl Toggles {
    /// Every feature off.
    pub const OFF: Toggles = Toggles {
        free_runes: false,
        no_cooldown: false,
        fill_slots: false,
        infinite_health: false,
        infinite_stamina: false,
        infinite_special: false,
        one_hit: false,
        zero_weight: false,
        free_build: false,
        damage_x10: false,
        free_craft: false,
        instant_craft: false,
        craft_x10: false,
        fly: false,
        noclip: false,
        no_fall_damage: false,
        speed_x2: false,
        high_jump: false,
        free_teleport: false,
        no_durability_loss: false,
        xp_x5: false,
        more_perks: false,
        no_hunger: false,
        no_wild_spawns: false,
        safe_zones: false,
        boosts: 0,
    };
}

/// Damage `one_hit` uses to finish a target the player hit that survived the blow.
pub const ONE_HIT_DAMAGE: f32 = 999_999.0;

/// Longest wait, after a hit, for the game to credit the player before `one_hit`
/// finishes the target (the credit is what makes it drop loot).
pub const ONE_HIT_GRACE_SECONDS: f32 = 1.5;

/// Seconds every craft and processing time is lowered to with `instant_craft`
/// (not 0: the game divides by these times for its progress bars).
pub const INSTANT_CRAFT_SECONDS: f32 = 0.05;

/// Factor `craft_x10` applies to each recipe's `CraftQuantityMultiplier`.
pub const CRAFT_YIELD_MULTIPLIER: f32 = 10.0;

/// How many times itself every XP gain counts with `xp_x5` on.
pub const XP_MULTIPLIER: i32 = 5;

/// XP to add after a skill went from `before` to `after`, so the gain totals
/// [`XP_MULTIPLIER`] times itself. A loss, no change or overflow adds nothing.
pub fn extra_xp(before: i32, after: i32) -> i32 {
    after.checked_sub(before).filter(|&d| d > 0).and_then(|d| d.checked_mul(XP_MULTIPLIER - 1)).unwrap_or(0)
}

/// Factor `speed_x2` applies to the player's movement speed multiplier.
pub const SPEED_MULTIPLIER: f32 = 2.0;

/// Factor `high_jump` applies to the player's jump velocity.
pub const JUMP_MULTIPLIER: f32 = 2.0;

/// Vertical speed (cm/s) `fly` gives while Space or Ctrl is held.
pub const FLY_VERTICAL_SPEED: f32 = 800.0;

/// How many skill perks `more_perks` lets be active at once.
pub const MAX_ACTIVE_PERKS: i32 = 99;

/// How many times its own damage a blow deals with `damage_x10` on.
pub const DAMAGE_MULTIPLIER: f32 = 10.0;

/// Damage to add after a blow so it totals [`DAMAGE_MULTIPLIER`] times what the
/// game took from the target (`hp_before - hp_after`). Healing or no loss adds nothing.
pub fn extra_damage(hp_before: f32, hp_after: f32) -> f32 {
    (hp_before - hp_after).max(0.0) * (DAMAGE_MULTIPLIER - 1.0)
}

/// One switch of [`Toggles`], for building the panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Feature {
    FreeRunes,
    NoCooldown,
    FillSlots,
    InfiniteHealth,
    InfiniteStamina,
    InfiniteSpecial,
    OneHit,
    DamageX10,
    ZeroWeight,
    FreeBuild,
    FreeCraft,
    InstantCraft,
    CraftX10,
    Fly,
    Noclip,
    NoFallDamage,
    SpeedX2,
    HighJump,
    FreeTeleport,
    NoDurabilityLoss,
    XpX5,
    MorePerks,
    NoHunger,
    NoWildSpawns,
    SafeZones,
}

impl Feature {
    pub const ALL: [Feature; 25] = [
        Feature::FreeRunes,
        Feature::NoCooldown,
        Feature::FillSlots,
        Feature::InfiniteHealth,
        Feature::InfiniteStamina,
        Feature::InfiniteSpecial,
        Feature::OneHit,
        Feature::DamageX10,
        Feature::ZeroWeight,
        Feature::FreeBuild,
        Feature::FreeCraft,
        Feature::InstantCraft,
        Feature::CraftX10,
        Feature::Fly,
        Feature::Noclip,
        Feature::NoFallDamage,
        Feature::SpeedX2,
        Feature::HighJump,
        Feature::FreeTeleport,
        Feature::NoDurabilityLoss,
        Feature::XpX5,
        Feature::MorePerks,
        Feature::NoHunger,
        Feature::NoWildSpawns,
        Feature::SafeZones,
    ];

    pub fn label(self, lang: Lang) -> &'static str {
        match (self, lang) {
            (Feature::FreeRunes, Lang::En) => "Free runes",
            (Feature::FreeRunes, Lang::PtBr) => "Runas grátis",
            (Feature::NoCooldown, Lang::En) => "No cooldown",
            (Feature::NoCooldown, Lang::PtBr) => "Sem cooldown",
            (Feature::FillSlots, Lang::En) => "Full slots (last backpack row, ammo)",
            (Feature::FillSlots, Lang::PtBr) => "Slots cheios (última fileira, munição)",
            (Feature::InfiniteHealth, Lang::En) => "Infinite health",
            (Feature::InfiniteHealth, Lang::PtBr) => "Vida infinita",
            (Feature::InfiniteStamina, Lang::En) => "Infinite stamina",
            (Feature::InfiniteStamina, Lang::PtBr) => "Stamina infinita",
            (Feature::InfiniteSpecial, Lang::En) => "Infinite special charge",
            (Feature::InfiniteSpecial, Lang::PtBr) => "Barra azul infinita",
            (Feature::OneHit, Lang::En) => "One hit (any weapon or spell)",
            (Feature::OneHit, Lang::PtBr) => "One Hit (qualquer arma ou magia)",
            (Feature::DamageX10, Lang::En) => "Damage x10",
            (Feature::DamageX10, Lang::PtBr) => "Dano x10",
            (Feature::ZeroWeight, Lang::En) => "Zero weight",
            (Feature::ZeroWeight, Lang::PtBr) => "Peso zero",
            (Feature::FreeBuild, Lang::En) => "Free build (no materials)",
            (Feature::FreeBuild, Lang::PtBr) => "Construção livre (sem materiais)",
            (Feature::FreeCraft, Lang::En) => "Free crafting (no materials)",
            (Feature::FreeCraft, Lang::PtBr) => "Craft livre (sem materiais)",
            (Feature::InstantCraft, Lang::En) => "Instant crafting",
            (Feature::InstantCraft, Lang::PtBr) => "Craft instantâneo",
            (Feature::CraftX10, Lang::En) => "Crafting yield x10",
            (Feature::CraftX10, Lang::PtBr) => "Craft rende 10x",
            (Feature::Fly, Lang::En) => "Fly (Space rises, Ctrl descends)",
            (Feature::Fly, Lang::PtBr) => "Voar (Espaço sobe, Ctrl desce)",
            (Feature::Noclip, Lang::En) => "Walk through walls (with fly)",
            (Feature::Noclip, Lang::PtBr) => "Atravessar paredes (com voo)",
            (Feature::NoFallDamage, Lang::En) => "No fall damage",
            (Feature::NoFallDamage, Lang::PtBr) => "Sem dano de queda",
            (Feature::SpeedX2, Lang::En) => "Move speed x2",
            (Feature::SpeedX2, Lang::PtBr) => "Velocidade x2",
            (Feature::HighJump, Lang::En) => "High jump",
            (Feature::HighJump, Lang::PtBr) => "Pulo alto",
            (Feature::FreeTeleport, Lang::En) => "Free lodestone teleports",
            (Feature::FreeTeleport, Lang::PtBr) => "Teleporte grátis nas lodestones",
            (Feature::NoDurabilityLoss, Lang::En) => "No durability loss",
            (Feature::NoDurabilityLoss, Lang::PtBr) => "Sem desgaste de equipamento",
            (Feature::XpX5, Lang::En) => "XP x5",
            (Feature::XpX5, Lang::PtBr) => "XP x5",
            (Feature::MorePerks, Lang::En) => "More active perks",
            (Feature::MorePerks, Lang::PtBr) => "Mais perks ativos",
            (Feature::NoHunger, Lang::En) => "No hunger, thirst or tiredness",
            (Feature::NoHunger, Lang::PtBr) => "Sem fome, sede ou cansaço",
            (Feature::NoWildSpawns, Lang::En) => "No monster spawns",
            (Feature::NoWildSpawns, Lang::PtBr) => "Sem spawn de monstros",
            (Feature::SafeZones, Lang::En) => "Monster-free zones",
            (Feature::SafeZones, Lang::PtBr) => "Zonas sem monstros",
        }
    }

    pub fn get(self, t: &Toggles) -> bool {
        match self {
            Feature::FreeRunes => t.free_runes,
            Feature::NoCooldown => t.no_cooldown,
            Feature::FillSlots => t.fill_slots,
            Feature::InfiniteHealth => t.infinite_health,
            Feature::InfiniteStamina => t.infinite_stamina,
            Feature::InfiniteSpecial => t.infinite_special,
            Feature::OneHit => t.one_hit,
            Feature::DamageX10 => t.damage_x10,
            Feature::ZeroWeight => t.zero_weight,
            Feature::FreeBuild => t.free_build,
            Feature::FreeCraft => t.free_craft,
            Feature::InstantCraft => t.instant_craft,
            Feature::CraftX10 => t.craft_x10,
            Feature::Fly => t.fly,
            Feature::Noclip => t.noclip,
            Feature::NoFallDamage => t.no_fall_damage,
            Feature::SpeedX2 => t.speed_x2,
            Feature::HighJump => t.high_jump,
            Feature::FreeTeleport => t.free_teleport,
            Feature::NoDurabilityLoss => t.no_durability_loss,
            Feature::XpX5 => t.xp_x5,
            Feature::MorePerks => t.more_perks,
            Feature::NoHunger => t.no_hunger,
            Feature::NoWildSpawns => t.no_wild_spawns,
            Feature::SafeZones => t.safe_zones,
        }
    }

    pub fn set(self, t: &mut Toggles, on: bool) {
        match self {
            Feature::FreeRunes => t.free_runes = on,
            Feature::NoCooldown => t.no_cooldown = on,
            Feature::FillSlots => t.fill_slots = on,
            Feature::InfiniteHealth => t.infinite_health = on,
            Feature::InfiniteStamina => t.infinite_stamina = on,
            Feature::InfiniteSpecial => t.infinite_special = on,
            Feature::OneHit => t.one_hit = on,
            Feature::DamageX10 => t.damage_x10 = on,
            Feature::ZeroWeight => t.zero_weight = on,
            Feature::FreeBuild => t.free_build = on,
            Feature::FreeCraft => t.free_craft = on,
            Feature::InstantCraft => t.instant_craft = on,
            Feature::CraftX10 => t.craft_x10 = on,
            Feature::Fly => t.fly = on,
            Feature::Noclip => t.noclip = on,
            Feature::NoFallDamage => t.no_fall_damage = on,
            Feature::SpeedX2 => t.speed_x2 = on,
            Feature::HighJump => t.high_jump = on,
            Feature::FreeTeleport => t.free_teleport = on,
            Feature::NoDurabilityLoss => t.no_durability_loss = on,
            Feature::XpX5 => t.xp_x5 = on,
            Feature::MorePerks => t.more_perks = on,
            Feature::NoHunger => t.no_hunger = on,
            Feature::NoWildSpawns => t.no_wild_spawns = on,
            Feature::SafeZones => t.safe_zones = on,
        }
    }

    /// Shown in the panel's World tab instead of the Features tab.
    pub fn world(self) -> bool {
        matches!(
            self,
            Feature::Fly | Feature::Noclip | Feature::NoFallDamage | Feature::SpeedX2 | Feature::HighJump | Feature::FreeTeleport | Feature::NoDurabilityLoss
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Lang {
    #[default]
    #[serde(rename = "en")]
    En,
    #[serde(rename = "pt-BR")]
    PtBr,
}

/// Inventory layout (live-read on 02/11/2026): 0-7 hotbar, 8-39 backpack in four
/// rows of eight (new loot lands in the first row, so the last row, 32-39, is the
/// one kept full), 40-48 rune pouch (runes stack to 9999), 72 first ammo slot
/// (arrows to 999). Every refilled slot goes to its item's own maximum.
pub const BACKPACK_FILL: std::ops::RangeInclusive<usize> = 32..=39;
pub const RUNE_POUCH: std::ops::RangeInclusive<usize> = 40..=48;
pub const AMMO_SLOT: usize = 72;

/// Seconds subtracted from "now" when rewriting a spell's last-cast time, so
/// every cooldown reads as long expired (same trick the server mod used).
pub const COOLDOWN_AGE_SECONDS: f64 = 1.0e6;

/// Stack size a slot should be raised to, or 0 to leave it alone: only
/// stackable items (`max > 1`) that are present (`count > 0`) and below their
/// own maximum (50, 99, 999 or 9999 depending on the item).
pub fn fill_target(count: i32, max: i32) -> i32 {
    if max > 1 && count > 0 && count < max { max } else { 0 }
}

/// What one inventory slot currently holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SlotState {
    pub slot: usize,
    pub count: i32,
    /// ItemData.MaxStackSize of the item in the slot.
    pub max_stack: i32,
}

/// A refill to apply: set `slot`'s stack from `count` to `target`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Fill {
    pub slot: usize,
    pub count: i32,
    pub target: i32,
}

/// Refills the enabled features ask for, in slot order of the input.
pub fn fills(t: &Toggles, slots: impl IntoIterator<Item = SlotState>) -> Vec<Fill> {
    slots
        .into_iter()
        .filter(|s| {
            (t.fill_slots && (BACKPACK_FILL.contains(&s.slot) || s.slot == AMMO_SLOT))
                || (t.free_runes && RUNE_POUCH.contains(&s.slot))
        })
        .filter_map(|s| match fill_target(s.count, s.max_stack) {
            0 => None,
            target => Some(Fill { slot: s.slot, count: s.count, target }),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(slot: usize, count: i32, max_stack: i32) -> SlotState {
        SlotState { slot, count, max_stack }
    }

    #[test]
    fn fill_target_goes_to_the_items_own_maximum() {
        assert_eq!(fill_target(5, 99), 99);
        assert_eq!(fill_target(99, 99), 0, "already full");
        assert_eq!(fill_target(3, 50), 50, "items capped at 50 stop at 50");
        assert_eq!(fill_target(50, 999), 999, "no 99 ceiling any more");
        assert_eq!(fill_target(1529, 9999), 9999);
        assert_eq!(fill_target(1, 1), 0, "non-stackable stays");
        assert_eq!(fill_target(0, 99), 0, "empty stays empty");
        assert_eq!(fill_target(-1, 99), 0);
    }

    #[test]
    fn fills_only_touches_enabled_slot_groups() {
        let inv = [s(8, 3, 99), s(31, 1, 99), s(32, 7, 50), s(35, 5, 9999), s(38, 99, 99), s(39, 1, 1),
                   s(40, 50, 9999), s(48, 1, 9999), s(49, 1, 9999), s(72, 992, 999), s(73, 717, 999)];
        let all = fills(&Toggles::default(), inv);
        assert_eq!(all, vec![
            Fill { slot: 32, count: 7, target: 50 },
            Fill { slot: 35, count: 5, target: 9999 },
            Fill { slot: 40, count: 50, target: 9999 },
            Fill { slot: 48, count: 1, target: 9999 },
            Fill { slot: 72, count: 992, target: 999 },
        ]);

        let runes_only = Toggles { fill_slots: false, ..Toggles::default() };
        assert_eq!(fills(&runes_only, inv).iter().map(|f| f.slot).collect::<Vec<_>>(), vec![40, 48]);

        let slots_only = Toggles { free_runes: false, ..Toggles::default() };
        assert_eq!(fills(&slots_only, inv).iter().map(|f| f.slot).collect::<Vec<_>>(), vec![32, 35, 72]);

        let off = Toggles { free_runes: false, fill_slots: false, ..Toggles::default() };
        assert!(fills(&off, inv).is_empty());
    }

    #[test]
    fn every_feature_round_trips_through_its_switch() {
        for f in Feature::ALL {
            let mut t = Toggles::default();
            f.set(&mut t, true);
            assert!(f.get(&t), "{f:?} on");
            f.set(&mut t, false);
            assert!(!f.get(&t), "{f:?} off");
            assert!(!f.label(Lang::PtBr).is_empty() && !f.label(Lang::En).is_empty());
        }
    }

    #[test]
    fn extra_damage_makes_the_blow_ten_times_what_it_took() {
        assert_eq!(extra_damage(825.0, 745.0), 720.0, "80 taken, 720 more = 800 in all");
        assert_eq!(extra_damage(100.0, 100.0), 0.0, "blocked blow adds nothing");
        assert_eq!(extra_damage(100.0, 120.0), 0.0, "healed target adds nothing");
    }

    #[test]
    fn extra_xp_makes_the_gain_five_times_itself() {
        assert_eq!(extra_xp(1000, 1010), 40, "10 gained, 40 more = 50 in all");
        assert_eq!(extra_xp(1000, 1000), 0, "no gain adds nothing");
        assert_eq!(extra_xp(1000, 900), 0, "a reset adds nothing");
        assert_eq!(extra_xp(0, i32::MAX), 0, "overflow adds nothing");
    }

    #[test]
    fn settings_saved_before_a_new_feature_get_its_default() {
        let t: Toggles = serde_json::from_str(r#"{"free_runes": false}"#).unwrap();
        assert!(!t.free_runes, "saved choice kept");
        assert!(t.infinite_stamina, "new switch takes its default");
    }

    #[test]
    fn defaults_keep_infinite_health_off() {
        assert!(!Toggles::default().infinite_health);
        assert!(!Toggles::default().free_build);
        assert!(!Toggles::default().damage_x10);
        assert!(!Toggles::default().free_craft);
        assert!(!Toggles::default().instant_craft);
        assert!(!Toggles::default().craft_x10);
        assert!(Feature::ALL.iter().filter(|f| f.world()).all(|f| !f.get(&Toggles::default())), "world switches start off");
        let t: Toggles = serde_json::from_str("{}").unwrap();
        assert_eq!(t, Toggles::default(), "missing keys fall back to defaults");
    }
}
