//! Boosts: switches that pin a game value while on and put it back when off.
//!
//! Two routes, one table. [`Route::Attr`] pins the `BaseValue` of the player's own
//! `FloatAttribute` objects (proven in game on 02/12/2026: crit chance pinned to 1.0
//! held and every blow was critical). [`Route::Field`] sets or multiplies a float
//! field on every live object of a class (assets, components, settings defaults).
//! Attributes are not stored in the character save; fields on assets and settings
//! are not saved either. The one exception is [`Op::AtLeast`], noted on its entry.
//!
//! A boost is identified by its `bit`, which is what `settings.json` stores
//! (`Toggles::boosts`). Never reuse or renumber a bit; append new entries.

/// Where the panel lists a boost.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Category {
    Combat,
    Gathering,
    Skills,
    Survival,
    Movement,
    Base,
}

/// What a [`Route::Field`] boost does to the field while on.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Op {
    /// Write this value; restore the original when off.
    Set(f32),
    /// Write original x factor; restore the original when off.
    Mul(f32),
    /// Raise the field to at least this value every pass; nothing to restore.
    /// The game may save the raised value (station fuel is world state).
    AtLeast(f32),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Route {
    /// `(FloatAttribute class name, value)` pairs on the local pawn: `BaseValue`
    /// is written every pass while on, and the value read before the first
    /// write is restored when off.
    Attr(&'static [(&'static str, f32)]),
    /// `field` (a 4-byte `FloatProperty`) on every live instance of `class`,
    /// including the class default object (`Default__<class>`), which settings
    /// classes are read from.
    Field { class: &'static str, field: &'static str, op: Op },
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Boost {
    /// Stable bit in `Toggles::boosts` (0..64).
    pub bit: u8,
    pub en: &'static str,
    pub pt: &'static str,
    /// One line for the tooltip, English then Portuguese.
    pub hint_en: &'static str,
    pub hint_pt: &'static str,
    pub category: Category,
    pub route: Route,
}

impl Boost {
    pub fn on(&self, boosts: u64) -> bool {
        boosts & (1u64 << self.bit) != 0
    }
}

/// Sets or clears `bit` in `boosts`.
pub fn with(boosts: u64, bit: u8, on: bool) -> u64 {
    if on { boosts | (1u64 << bit) } else { boosts & !(1u64 << bit) }
}

macro_rules! boost {
    ($bit:expr, $cat:ident, $en:expr, $pt:expr, $hen:expr, $hpt:expr, $route:expr) => {
        Boost { bit: $bit, en: $en, pt: $pt, hint_en: $hen, hint_pt: $hpt, category: Category::$cat, route: $route }
    };
}

// Values marked "calibrate" have an unverified scale or direction: the block that
// applies them logs base before/after, and the in-game test settles the number.
pub const BOOSTS: &[Boost] = &[
    // ---- Combat (Route::Attr)
    boost!(0, Combat, "Always critical", "Sempre crítico",
        "Every blow is a critical hit.", "Todo golpe é crítico.",
        Route::Attr(&[("CriticalHitChanceBaseAttribute", 1.0), ("MaxCriticalHitChanceAttribute", 1.0)])),
    boost!(1, Combat, "Faster attacks", "Ataques mais rápidos",
        "Melee swings, spell casts and bow draws are faster.", "Golpes, magias e arco mais rápidos.",
        // calibrate: magic modifier base is 0 (additive?), ranged draw time base 1 (lower = faster?)
        Route::Attr(&[("MeleeAttackSpeedMultiplierAttribute", 2.0), ("MagicAttackSpeedModifierAttribute", 1.0), ("RangedAttackDrawTimeModifierAttribute", 0.3)])),
    boost!(2, Combat, "Arrows come back", "Flechas voltam",
        "Every arrow fired returns to the quiver.", "Toda flecha disparada volta pra aljava.",
        Route::Attr(&[("RangedAttackProjectileRefundChanceAttribute", 1.0)])),
    boost!(3, Combat, "Status immunity", "Imune a efeitos",
        "Bleeding, burning, poison, shock, cold, wither, scorch and scourge never build up.",
        "Sangramento, queimadura, veneno, choque, frio, wither, calor e scourge não acumulam.",
        Route::Attr(&[("BleedingBuildUp", 0.0), ("BurningBuildUp", 0.0), ("PoisonBuildUp", 0.0), ("ShockedBuildUp", 0.0),
            ("ColdBuildUp", 0.0), ("WitherBuildUp", 0.0), ("ScorchBuildup", 0.0), ("SoulScourgeBuildUp", 0.0)])),
    boost!(4, Combat, "Stealth", "Furtividade",
        "Wildlife notices you from much closer.", "Animais só te notam bem de perto.",
        // calibrate: Sneakiness base 1, direction unknown
        Route::Attr(&[("ThreatRangeModifierTypeWildlifeAttribute", 0.1), ("Sneakiness", 3.0)])),
    // ---- Gathering
    boost!(10, Gathering, "Fast mining and logging", "Mineração e lenhador rápidos",
        "Pickaxe and axe swing much faster.", "Picareta e machado batem bem mais rápido.",
        // calibrate: base 0.92, higher assumed faster
        Route::Attr(&[("MiningSwingSpeedMultiplier", 2.0), ("LoggingSwingSpeedMultiplier", 2.0)])),
    boost!(11, Gathering, "Extra ore and logs", "Mais minério e madeira",
        "Each ore and log node gives extra drops.", "Cada minério e árvore rende a mais.",
        // calibrate: base 0, assumed extra items per drop
        Route::Attr(&[("MiningDropAmountAttribute", 2.0), ("WoodcuttingDropAmountAttribute", 2.0)])),
    boost!(12, Gathering, "Gathering always critical", "Coleta sempre crítica",
        "Every mining and woodcutting hit is critical.", "Todo golpe de mineração e lenhador é crítico.",
        // mining scale is 0..1 (base 0.294), woodcutting is 0..100 (base 29.4)
        Route::Attr(&[("MiningCriticalHitChanceBaseAttribute", 1.0), ("WoodcuttingCriticalHitChanceBaseAttribute", 100.0)])),
    boost!(13, Gathering, "Rare wood finds", "Achados raros na madeira",
        "Woodcutting special items and skillcape effects always trigger.", "Itens especiais e efeito da capa sempre ativam.",
        // calibrate: scale unknown (base 0)
        Route::Attr(&[("WoodcuttingSpecialItemDropChanceAttribute", 1.0), ("WoodcuttingSkillcapeProcChanceBaseAttribute", 1.0), ("MiningSkillcapeProcChanceBaseAttribute", 1.0)])),
    boost!(14, Gathering, "Harvest tools x3", "Ferramentas de coleta x3",
        "Harvesting tools yield three times as much.", "Ferramentas de colheita rendem 3x.",
        Route::Field { class: "HarvestToolEquipmentData", field: "HarvestYieldMultiplier", op: Op::Mul(3.0) }),
    boost!(15, Gathering, "Long item magnet", "Ímã de itens longo",
        "Nearby loot flies to you from five times as far.", "Itens próximos vêm até você de 5x mais longe.",
        Route::Field { class: "ItemMagnet", field: "MagnetRange", op: Op::Mul(5.0) }),
    boost!(16, Gathering, "Collect all from afar", "Coletar tudo de longe",
        "Collect-all reaches five times as far.", "O coletar tudo alcança 5x mais longe.",
        Route::Field { class: "ItemDeveloperSettings", field: "CollectAllRadius", op: Op::Mul(5.0) }),
    boost!(17, Gathering, "Wide ore radar", "Radar de minério amplo",
        "Ore detection reaches five times as far.", "A detecção de minério alcança 5x mais longe.",
        Route::Field { class: "DetectOreGameplayEffectData", field: "DetectionRange", op: Op::Mul(5.0) }),
    // ---- Skills
    boost!(20, Skills, "Perfect fishing", "Pesca perfeita",
        "Instant catches, no junk, the fish stays in the spot.", "Fisgada na hora, sem lixo, o peixe fica no ponto.",
        Route::Attr(&[("FishingChanceInstantCatch", 1.0), ("FishingJunkChanceReductionAttribute", 1.0),
            ("FishingChanceKeepFishInNode", 1.0), ("ATT_Fishing_IncreasedCatchChance_C", 1.0)])),
    boost!(21, Skills, "Master chef", "Chef perfeito",
        "Food never burns, is always delicious and sometimes doubles.", "Comida nunca queima, sai sempre deliciosa e às vezes dobra.",
        Route::Attr(&[("NoBurntItemsAttribute", 1.0), ("DeliciousFoodChance", 1.0), ("ExtraFoodChance", 1.0)])),
    boost!(22, Skills, "Lucky crafting", "Craft com sorte",
        "Extra potions, seeds come back, repairs refund their cost.", "Poção extra, sementes voltam, reparo devolve o custo.",
        Route::Attr(&[("ExtraPotionCraftingChance", 1.0), ("SeedRecoveryChance", 1.0),
            ("ArtisanRepairCostRefundChanceAttribute", 1.0), ("RunecraftingRepairCostRefundChanceAttribute", 1.0)])),
    boost!(23, Skills, "Long buffs", "Buffs longos",
        "Food and potion effects last ten times as long.", "Efeitos de comida e poção duram 10x mais.",
        Route::Attr(&[("FoodBuffDuration", 10.0), ("PotionBuffDuration", 10.0)])),
    // ---- Survival
    boost!(30, Survival, "Never cold", "Nunca sente frio",
        "Lots of extra warmth.", "Muito calor extra.",
        // calibrate: base 3
        Route::Attr(&[("AdditionalWarmth", 100.0)])),
    // ---- Movement
    boost!(40, Movement, "Fast mount", "Montaria rápida",
        "Mounts run and sprint twice as fast.", "Montaria corre e dispara 2x mais rápido.",
        Route::Attr(&[("MountRunSpeed", 1220.0), ("MountSprintSpeed", 1820.0)])),
    boost!(41, Movement, "Full air control", "Controle total no ar",
        "Steer freely while jumping or falling.", "Controle livre durante o pulo e a queda.",
        Route::Attr(&[("AirControl", 1.0)])),
    // ---- Base
    boost!(50, Base, "Free building repairs", "Reparo de construção grátis",
        "Repairing buildings costs nothing.", "Reparar construções não custa nada.",
        Route::Attr(&[("ConstructionNoCostRepairBuildingAttribute", 1.0)])),
    boost!(51, Base, "Wide linked storage", "Baús ligados de longe",
        "Stations pull materials from chests five times as far away.", "Estações puxam material de baús 5x mais longe.",
        Route::Field { class: "InventorySettings", field: "LinkedStorageRadius", op: Op::Mul(5.0) }),
    boost!(52, Base, "Stations never run out of fuel", "Estações sem acabar combustível",
        "Fuelled stations stay lit. The extra fuel stays in the world save.", "Estações com combustível ficam acesas. O combustível extra fica salvo no mundo.",
        Route::Field { class: "ProcessingStationComponent", field: "RemainingFuelTime", op: Op::AtLeast(3600.0) }),
    boost!(53, Base, "No crop disease", "Plantação sem doença",
        "Crops never get diseased.", "A plantação nunca pega doença.",
        Route::Field { class: "FarmPlantDataAsset", field: "DiseaseChance", op: Op::Set(0.0) }),
    boost!(54, Combat, "Enemy archers always miss", "Arqueiros inimigos sempre erram",
        "Ranged enemy attacks miss.", "Ataques à distância dos inimigos erram.",
        Route::Field { class: "AiRangedAttackData", field: "BaseMissChance", op: Op::Set(1.0) }),
];

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn bits_are_unique_and_fit_in_u64() {
        let mut seen = HashSet::new();
        for b in BOOSTS {
            assert!(b.bit < 64, "{} bit {}", b.en, b.bit);
            assert!(seen.insert(b.bit), "bit {} reused by {}", b.bit, b.en);
        }
    }

    #[test]
    fn with_sets_and_clears_one_bit() {
        let b = with(with(0, 3, true), 40, true);
        assert!(BOOSTS.iter().find(|x| x.bit == 3).unwrap().on(b));
        assert_eq!(with(b, 3, false), 1u64 << 40);
    }

    #[test]
    fn attribute_routes_are_not_empty() {
        for b in BOOSTS {
            if let Route::Attr(list) = b.route {
                assert!(!list.is_empty(), "{}", b.en);
            }
        }
    }
}
