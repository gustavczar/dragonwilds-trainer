//! Every switch the panel shows, features and boosts alike, in one list: the panel's
//! category, a short name, one line of what it does, and the tags that warn the player.
//!
//! `id` is stable and is what `settings.json` stores for profiles and hotkeys. Never
//! rename or reuse an id; append new entries.

use crate::boosts::BOOSTS;
use crate::features::{Feature, Lang};
use crate::Toggles;

/// The panel's switch categories, in rail order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cat {
    Survival,
    Combat,
    Gathering,
    Craft,
    Movement,
    Progress,
}

impl Cat {
    pub const ALL: [Cat; 6] = [Cat::Survival, Cat::Combat, Cat::Gathering, Cat::Craft, Cat::Movement, Cat::Progress];

    pub fn label(self, lang: Lang) -> &'static str {
        let (en, pt) = match self {
            Cat::Survival => ("Survival", "Sobrevivência"),
            Cat::Combat => ("Combat", "Combate"),
            Cat::Gathering => ("Gathering", "Coleta"),
            Cat::Craft => ("Crafting & base", "Craft e base"),
            Cat::Movement => ("Movement", "Movimento"),
            Cat::Progress => ("Progress", "Progresso"),
        };
        pick(lang, en, pt)
    }
}

/// Warnings shown as small tags on a row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tag {
    /// Stays in the save after it is turned off.
    Save,
    /// The host decides it; may not apply in a world someone else hosts.
    Host,
    /// Not fully tested in game yet, or its value is still being tuned.
    Testing,
}

impl Tag {
    pub fn label(self, lang: Lang) -> &'static str {
        match self {
            Tag::Save => pick(lang, "changes save", "mexe no save"),
            Tag::Host => pick(lang, "your world only", "só no seu mundo"),
            Tag::Testing => pick(lang, "testing", "em teste"),
        }
    }

    pub fn help(self, lang: Lang) -> &'static str {
        match self {
            Tag::Save => pick(lang, "Stays in the save even after you turn it off.", "Fica gravado no save mesmo depois de desligar."),
            Tag::Host => pick(lang, "May not apply when someone else hosts the world.", "Pode não valer quando outra pessoa hospeda o mundo."),
            Tag::Testing => pick(lang, "Not fully tested in game yet; values may change.", "Ainda não testado a fundo no jogo; os valores podem mudar."),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Switch {
    Feature(Feature),
    /// `Boost::bit` in [`BOOSTS`].
    Boost(u8),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Entry {
    pub id: &'static str,
    pub switch: Switch,
    pub cat: Cat,
    pub tags: &'static [Tag],
    /// Name and hint for features (boosts take theirs from [`BOOSTS`]): en, pt.
    text: [&'static str; 4],
}

fn pick(lang: Lang, en: &'static str, pt: &'static str) -> &'static str {
    match lang {
        Lang::En => en,
        Lang::PtBr => pt,
    }
}

impl Entry {
    fn boost(&self) -> Option<&'static crate::boosts::Boost> {
        match self.switch {
            Switch::Boost(bit) => BOOSTS.iter().find(|b| b.bit == bit),
            Switch::Feature(_) => None,
        }
    }

    pub fn label(&self, lang: Lang) -> &'static str {
        match self.boost() {
            Some(b) => pick(lang, b.en, b.pt),
            None => pick(lang, self.text[0], self.text[2]),
        }
    }

    pub fn hint(&self, lang: Lang) -> &'static str {
        match self.boost() {
            Some(b) => pick(lang, b.hint_en, b.hint_pt),
            None => pick(lang, self.text[1], self.text[3]),
        }
    }

    pub fn get(&self, t: &Toggles) -> bool {
        match self.switch {
            Switch::Feature(f) => f.get(t),
            Switch::Boost(bit) => t.boosts & (1u64 << bit) != 0,
        }
    }

    pub fn set(&self, t: &mut Toggles, on: bool) {
        match self.switch {
            Switch::Feature(f) => f.set(t, on),
            Switch::Boost(bit) => t.boosts = crate::boosts::with(t.boosts, bit, on),
        }
    }

    /// Case- and accent-insensitive match on name and hint, in both languages.
    pub fn matches(&self, query: &str) -> bool {
        let q = fold(query.trim());
        q.is_empty()
            || [Lang::En, Lang::PtBr].iter().any(|&l| fold(self.label(l)).contains(&q) || fold(self.hint(l)).contains(&q))
    }
}

/// Lowercase without the Portuguese accents, for search.
pub fn fold(s: &str) -> String {
    s.chars()
        .flat_map(char::to_lowercase)
        .map(|c| match c {
            'á' | 'à' | 'â' | 'ã' | 'ä' => 'a',
            'é' | 'ê' | 'è' | 'ë' => 'e',
            'í' | 'ì' | 'î' | 'ï' => 'i',
            'ó' | 'ò' | 'ô' | 'õ' | 'ö' => 'o',
            'ú' | 'ù' | 'û' | 'ü' => 'u',
            'ç' => 'c',
            c => c,
        })
        .collect()
}

const fn f(id: &'static str, feature: Feature, cat: Cat, tags: &'static [Tag], text: [&'static str; 4]) -> Entry {
    Entry { id, switch: Switch::Feature(feature), cat, tags, text }
}

const fn b(id: &'static str, bit: u8, cat: Cat, tags: &'static [Tag]) -> Entry {
    Entry { id, switch: Switch::Boost(bit), cat, tags, text: [""; 4] }
}

const HOST: &[Tag] = &[Tag::Host];
const TEST: &[Tag] = &[Tag::Testing];
const SAVE_TEST: &[Tag] = &[Tag::Save, Tag::Testing];
const HOST_TEST: &[Tag] = &[Tag::Host, Tag::Testing];
const NONE: &[Tag] = &[];

/// Every switch, in panel order within each category.
pub const ENTRIES: &[Entry] = &[
    // Survival
    f("health", Feature::InfiniteHealth, Cat::Survival, NONE, ["Infinite health", "Health stays full and you cannot die.", "Vida infinita", "A barra de vida fica cheia e você não morre."]),
    f("stamina", Feature::InfiniteStamina, Cat::Survival, NONE, ["Infinite stamina", "Run, dodge and swing without tiring.", "Stamina infinita", "Correr, esquivar e bater sem cansar."]),
    f("special", Feature::InfiniteSpecial, Cat::Survival, NONE, ["Infinite special charge", "Special-ability charge stays full.", "Barra azul infinita", "A carga das habilidades especiais fica cheia."]),
    f("hunger", Feature::NoHunger, Cat::Survival, NONE, ["No hunger, thirst or tiredness", "Sustenance, hydration and endurance stay full.", "Sem fome, sede ou cansaço", "Sustento, hidratação e resistência sempre cheios."]),
    b("status", 3, Cat::Survival, TEST),
    b("cold", 30, Cat::Survival, TEST),
    f("fall", Feature::NoFallDamage, Cat::Survival, TEST, ["No fall damage", "Jump from any height without losing health.", "Sem dano de queda", "Pular de qualquer altura sem perder vida."]),
    // Combat
    f("one_hit", Feature::OneHit, Cat::Combat, HOST, ["One hit", "Any blow, weapon or spell, finishes the target.", "One hit", "Qualquer golpe, arma ou magia, derruba o alvo."]),
    f("damage_x10", Feature::DamageX10, Cat::Combat, HOST, ["Damage x10", "Every blow deals ten times its damage.", "Dano x10", "Cada golpe causa dez vezes o dano."]),
    b("crit", 0, Cat::Combat, NONE),
    b("fast_attacks", 1, Cat::Combat, TEST),
    b("arrows", 2, Cat::Combat, TEST),
    b("archers_miss", 54, Cat::Combat, TEST),
    b("stealth", 4, Cat::Combat, TEST),
    f("free_runes", Feature::FreeRunes, Cat::Combat, NONE, ["Free runes", "The rune pouch stays full.", "Runas grátis", "A bolsa de runas fica sempre cheia."]),
    f("no_cooldown", Feature::NoCooldown, Cat::Combat, NONE, ["No cooldown", "Spells are ready right after casting.", "Sem cooldown", "Magias ficam prontas logo depois de usadas."]),
    f("no_wild_spawns", Feature::NoWildSpawns, Cat::Combat, HOST_TEST, ["No monster spawns", "The world stops spawning wildlife and enemies.", "Sem spawn de monstros", "O mundo para de criar animais e inimigos."]),
    f("safe_zones", Feature::SafeZones, Cat::Combat, HOST_TEST, ["Monster-free zones", "Monsters inside your saved zones vanish.", "Zonas sem monstros", "Monstros dentro das suas zonas somem."]),
    // Gathering
    b("fast_swing", 10, Cat::Gathering, TEST),
    b("extra_ore", 11, Cat::Gathering, TEST),
    b("gather_crit", 12, Cat::Gathering, TEST),
    b("rare_wood", 13, Cat::Gathering, TEST),
    b("harvest_x3", 14, Cat::Gathering, TEST),
    b("magnet", 15, Cat::Gathering, TEST),
    b("collect_far", 16, Cat::Gathering, TEST),
    b("ore_radar", 17, Cat::Gathering, TEST),
    // Crafting & base
    f("free_craft", Feature::FreeCraft, Cat::Craft, HOST, ["Free crafting", "Unlocked recipes cost no materials.", "Craft livre", "Receitas já desbloqueadas não gastam material."]),
    f("instant_craft", Feature::InstantCraft, Cat::Craft, TEST, ["Instant crafting", "Crafting and stations finish almost at once.", "Craft instantâneo", "Craft e estações terminam quase na hora."]),
    f("craft_x10", Feature::CraftX10, Cat::Craft, TEST, ["Crafting yield x10", "Each craft yields ten times as much.", "Craft rende 10x", "Cada craft sai dez vezes maior."]),
    f("free_build", Feature::FreeBuild, Cat::Craft, HOST, ["Free build", "Unlocked building pieces cost no materials.", "Construção livre", "Peças já desbloqueadas não gastam material."]),
    b("lucky_craft", 22, Cat::Craft, TEST),
    b("chef", 21, Cat::Craft, TEST),
    b("free_repair", 50, Cat::Craft, TEST),
    b("linked_storage", 51, Cat::Craft, TEST),
    b("fuel", 52, Cat::Craft, SAVE_TEST),
    b("no_disease", 53, Cat::Craft, TEST),
    // Movement
    f("fly", Feature::Fly, Cat::Movement, TEST, ["Fly", "Space rises, Ctrl descends.", "Voar", "Espaço sobe, Ctrl desce."]),
    f("noclip", Feature::Noclip, Cat::Movement, TEST, ["Walk through walls", "Only works together with fly.", "Atravessar paredes", "Só funciona junto com o voo."]),
    f("speed_x2", Feature::SpeedX2, Cat::Movement, NONE, ["Move speed x2", "Walk and run twice as fast.", "Velocidade x2", "Andar e correr duas vezes mais rápido."]),
    f("high_jump", Feature::HighJump, Cat::Movement, TEST, ["High jump", "Jumps reach about twice as high.", "Pulo alto", "Pulos chegam a cerca do dobro da altura."]),
    b("fast_mount", 40, Cat::Movement, NONE),
    b("air_control", 41, Cat::Movement, NONE),
    f("free_teleport", Feature::FreeTeleport, Cat::Movement, TEST, ["Free lodestone teleports", "Lodestones and burrows cost nothing.", "Teleporte grátis nas lodestones", "Lodestones e tocas não cobram."]),
    // Progress
    f("xp_x5", Feature::XpX5, Cat::Progress, TEST, ["XP x5", "Every XP gain counts five times.", "XP x5", "Todo ganho de XP conta cinco vezes."]),
    f("more_perks", Feature::MorePerks, Cat::Progress, TEST, ["More active perks", "Raises how many perks can be active at once.", "Mais perks ativos", "Aumenta quantos perks ficam ativos ao mesmo tempo."]),
    b("fishing", 20, Cat::Progress, TEST),
    b("long_buffs", 23, Cat::Progress, TEST),
    f("zero_weight", Feature::ZeroWeight, Cat::Progress, NONE, ["Zero weight", "Carried items weigh nothing.", "Peso zero", "Os itens carregados não pesam nada."]),
    f("fill_slots", Feature::FillSlots, Cat::Progress, NONE, ["Full slots", "Last backpack row and ammo stay full.", "Slots cheios", "Última fileira da mochila e munição sempre cheias."]),
    f("no_durability", Feature::NoDurabilityLoss, Cat::Progress, NONE, ["No durability loss", "Equipment and tools do not wear out.", "Sem desgaste de equipamento", "Equipamento e ferramentas não se desgastam."]),
];

pub fn find(id: &str) -> Option<&'static Entry> {
    ENTRIES.iter().find(|e| e.id == id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn every_feature_and_boost_is_listed_once() {
        let mut ids = HashSet::new();
        let mut features = HashSet::new();
        let mut bits = HashSet::new();
        for e in ENTRIES {
            assert!(ids.insert(e.id), "id {} reused", e.id);
            match e.switch {
                Switch::Feature(f) => assert!(features.insert(f as u8), "{:?} listed twice", f),
                Switch::Boost(bit) => {
                    assert!(BOOSTS.iter().any(|b| b.bit == bit), "boost bit {bit} not in BOOSTS");
                    assert!(bits.insert(bit), "boost bit {bit} listed twice");
                }
            }
        }
        assert_eq!(features.len(), Feature::ALL.len(), "a feature is missing from the catalog");
        assert_eq!(bits.len(), BOOSTS.len(), "a boost is missing from the catalog");
    }

    #[test]
    fn get_and_set_round_trip_for_both_kinds() {
        let mut t = Toggles::OFF;
        for e in ENTRIES {
            e.set(&mut t, true);
            assert!(e.get(&t), "{}", e.id);
        }
        for e in ENTRIES {
            e.set(&mut t, false);
        }
        assert_eq!(t, Toggles::OFF);
    }

    #[test]
    fn search_ignores_case_accents_and_language() {
        let crit = find("crit").unwrap();
        assert!(crit.matches("CRITICO"));
        assert!(crit.matches("critical"));
        assert!(!crit.matches("runas"));
        assert!(find("fly").unwrap().matches("voar"));
    }
}
