//! Finds the local player and applies the enabled features. Names are
//! resolved once (`init`); a background pass finds the player's components
//! and attributes (`player_pass`); `tick` applies the features on the game
//! thread 4x a second.
//!
//! Health, stamina and special charge are `FloatAttribute`
//! objects owned by the player character. The game reports an attribute's
//! effective value through `DominionAttributesComponent.BP_TryGetFloatAttributeValue`;
//! resources are topped up by raising the attribute's `BaseValue`.

use crate::{engine, log, mem::InProcess, settings};
use dw_core::features::{self, SlotState};
use dw_core::{FunctionInfo, MemoryExt, Reflection, Toggles};
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

// World, progress and developer features, one file each under `game/`. As children
// of this module they use `Game`, `Player`, `ActionCall` and the helpers here as is.
mod boosts_attr;
mod boosts_field;
mod dev;
mod progress;
mod spawn;
mod world;

pub use spawn::{ai_classes, player_position};

static MEM: InProcess = InProcess;
static GAME: OnceLock<Game> = OnceLock::new();
static PAUSED: AtomicBool = AtomicBool::new(false);
static ACTIONS: Mutex<VecDeque<dw_core::Action>> = Mutex::new(VecDeque::new());
static LAST_OUTCOME: Mutex<Option<dw_core::Outcome>> = Mutex::new(None);
static ITEMS: Mutex<Vec<dw_core::ItemEntry>> = Mutex::new(Vec::new());
/// In-game item names by ItemData, read on the game thread (`name_pass`); "" = none readable.
static ITEM_NAMES: Mutex<Option<HashMap<u64, String>>> = Mutex::new(None);
const ITEM_DURABILITY: f32 = 1.0;
/// Shown in the panel: the player's components were found.
pub static PLAYER_FOUND: AtomicBool = AtomicBool::new(false);
/// Players in the current world (GameState.PlayerArray), from the background pass.
pub static PLAYERS: AtomicUsize = AtomicUsize::new(0);

/// A spell's last-cast time is written this far in the past (float seconds).
const LONG_AGO: f32 = -1.0e9;
/// Element of TMap<UObject*, float>: key 8 + value 4 + hash links 8, aligned to 8.
const CAST_MAP_STRIDE: u64 = 24;
const CAST_MAP_VALUE: u64 = 8;
/// The backpack: the controller's paged inventory (hotbar, backpack, rune and ammo pouches).
const BACKPACK_CLASS: &str = "PagedInventoryWithLogComponent";
/// Attributes logged when a player is found, to compare base and effective values.
const LOGGED_ATTRS: [&str; 6] = [
    "HealthAttribute",
    "MaxHealthAttribute",
    "StaminaAttribute",
    "MaxStaminaAttribute",
    "SpecialChargeAttribute",
    "MaxSpecialChargeAttribute",
];

struct Offsets {
    viewport: u64,
    world: u64,
    game_instance: u64,
    game_state: u64,
    player_array: u64,
    local_players: u64,
    player_controller: u64,
    pawn: u64,
    item_count: u64,
    item_data: u64,
    max_stack: u64,
    weight: u64,
    item_slots: u64,
    cast_times: u64,
    carry_weight: u64,
    base_value: u64,
    /// (attribute list, value list) pairs in DominionAttributesComponent: own, then shared.
    attr_lists: [(u64, u64); 2],
    damage_amount: u64,
    damage_instigator: u64,
    /// TArray<TypeDamage> inside the damage event (event + TypeDamagesArray + TypeDamages).
    type_damages: u64,
    type_damage_amount: u64,
    type_damage_size: u64,
    /// AActor arrays listing an actor's components.
    actor_components: [u64; 2],
}

/// A damage function whose parameters carry a DominionDamageEvent.
struct DamageWatch {
    name: &'static str,
    /// Offset of the event inside the function's parameter block.
    event_offset: u64,
}

struct Game {
    r: Reflection<'static, InProcess>,
    engine: u64,
    off: Offsets,
    item_class: u64,
    item_data_class: u64,
    recipe_class: Option<u64>,
    recipe_fields: [Option<u64>; RECIPE_FIELDS.len()],
    building_class: Option<u64>,
    skill_fields: Result<SkillFields, String>,
    persist: Result<Persist, String>,
    /// Material lists the free build and free craft switches empty, in [`COST_LISTS`] order.
    costs: [Option<CostList>; 2],
    set_immortal: Option<FunctionInfo>,
    set_can_die: Option<FunctionInfo>,
    set_stack: Option<FunctionInfo>,
    update_encumbrance: Option<FunctionInfo>,
    get_attribute: Option<FunctionInfo>,
    decrease_health: Option<FunctionInfo>,
    is_dead: Option<FunctionInfo>,
    get_health: Option<FunctionInfo>,
    /// ItemData.GetName, KismetTextLibrary.Conv_TextToString and that library's default object.
    item_name: Option<(FunctionInfo, FunctionInfo, u64)>,
    damage_events: Vec<DamageWatch>,
    credit: Option<Credit>,
    state: Mutex<State>,
}

/// A data asset class and the offset of its material list (a TArray).
#[derive(Clone, Copy)]
struct CostList {
    class: u64,
    field: u64,
}

struct SkillFields {
    list: u64,
    stride: u64,
    xp: u64,
    data: u64,
    max_level: u64,
    subsystem_class: u64,
}

impl SkillFields {
    fn find(r: &Reflection<'_, InProcess>) -> Result<Self, String> {
        let class = |name| r.find_type(name).ok_or_else(|| format!("type {name} not found"));
        let field = |ty, name, kind, size| {
            r.find_property(ty, name)
                .filter(|p| p.type_name == kind && p.size == size)
                .and_then(|p| u64::try_from(p.offset).ok())
                .ok_or_else(|| format!("skill field {name} not found with type {kind}"))
        };
        let skill = class("Skill")?;
        let stride = MEM.read_i32(skill + r.layout.ustruct_size)
            .and_then(|n| u64::try_from(n).ok())
            .filter(|&n| (8..=256).contains(&n) && n.is_multiple_of(8))
            .ok_or("invalid Skill size")?;
        let xp = field(skill, "CurrentXP", "IntProperty", 4)?;
        let data = field(skill, "SkillData", "ObjectProperty", 8)?;
        if xp + 4 > stride || data + 8 > stride || !data.is_multiple_of(8) {
            return Err("Skill fields do not fit the reflected array element".into());
        }
        Ok(Self {
            list: field(class("SkillComponent")?, "Skills", "ArrayProperty", 16)?,
            stride,
            xp,
            data,
            max_level: field(class("SkillData")?, "MaxLevel", "IntProperty", 4)?,
            subsystem_class: class("SkillSubsystem")?,
        })
    }
}

/// What the save loader accepts: each `DominionDataSubsystem` (recipes, building
/// pieces...) maps `PersistenceID` to its asset. A world refuses a character whose
/// save names an id missing from these maps ("Unknown id in RecipesUnlocked"), and
/// the game also holds assets that are not in them (cut or soft-deleted content).
struct Persist {
    subsystem_class: u64,
    map: u64,
    id: u64,
}

impl Persist {
    fn find(r: &Reflection<'_, InProcess>) -> Result<Self, String> {
        let class = |name| r.find_type(name).ok_or_else(|| format!("type {name} not found"));
        let field = |ty, name, kind, size| {
            r.find_property(ty, name)
                .filter(|p| p.type_name == kind && p.size == size)
                .and_then(|p| u64::try_from(p.offset).ok())
                .ok_or_else(|| format!("persistence field {name} not found with type {kind}"))
        };
        let subsystem_class = class("DominionDataSubsystem")?;
        Ok(Self {
            subsystem_class,
            map: field(subsystem_class, "PersistenceIDToDataMap", "MapProperty", 0x50)?,
            id: field(class("DominionDataAsset")?, "PersistenceID", "StrProperty", 16)?,
        })
    }
}

/// (class, material list, what the log calls one asset): building pieces, then recipes.
/// `RecipeData` covers every workbench and station, rune recipes included.
const COST_LISTS: [(&str, &str, &str); 2] = [("BuildingPieceData", "Requirements", "pieces"), ("RecipeData", "ItemsConsumed", "recipes")];
const RECIPE_FIELDS: [&str; 5] = ["MinProcessingTime", "MaxProcessingTime", "CraftTime", "MaxCraftTime", "CraftQuantityMultiplier"];
const CRAFT_SWITCHES: [&str; 2] = ["instant craft", "craft x10"];

/// Where an AI keeps who hurt it. The game's loot code
/// (`LootDropComponent::GetAllPlayersDeservingRewards(true)`) rewards only the
/// players in `AiThreatSystem.DamageInstigators`.
struct Credit {
    ai_controller: u64,
    threat: u64,
    instigators: u64,
}

/// The player's objects, found by the background pass.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Player {
    pc: u64,
    pawn: u64,
    health: Option<u64>,
    magic: Option<u64>,
    encumbrance: Option<u64>,
    attributes: Option<u64>,
    backpack: Option<u64>,
    progress: Option<u64>,
    skills: Option<u64>,
    mount: Option<u64>,
    /// FloatAttribute objects of the pawn, by class name.
    attrs: HashMap<String, u64>,
}

#[derive(Default)]
struct State {
    player: Option<Player>,
    /// Health component we made immortal, if any.
    immortal: Option<u64>,
    /// Damage events logged for the current player (the first few, as evidence).
    damage_logged: u32,
    /// Actors the player hit with one hit or damage x10 on, when, and their health
    /// before the blow; a later tick finishes them or adds the extra damage.
    doomed: Vec<(u64, Instant, Option<f32>)>,
    finishes_logged: u32,
    /// Original list length of every asset we emptied, per [`COST_LISTS`] entry.
    requirements: [HashMap<u64, i32>; 2],
    /// Original weight of every ItemData we zeroed.
    weights: HashMap<u64, f32>,
    /// Original floats by (asset, field), one map per craft switch.
    recipe_originals: [HashMap<(u64, u64), f32>; CRAFT_SWITCHES.len()],
    /// One-time log lines already written for the current player.
    noted: HashSet<String>,
}

fn note(st: &mut State, key: &str, msg: impl FnOnce() -> String) {
    if st.noted.insert(key.to_string()) {
        log::line(&msg());
    }
}

/// Resolves the engine object, the player pointer chain, field offsets and game functions.
pub fn init(objects: u64, names: u64) -> Result<(), String> {
    let r = Reflection::new(&MEM, dw_core::Layout::default(), objects, names);
    let prop = |class: &str, name: &str| -> Result<u64, String> {
        let c = r.find_type(class).ok_or(format!("class {class} not found"))?;
        let p = r.find_property(c, name).ok_or(format!("{class}.{name} not found"))?;
        Ok(p.offset as u64)
    };
    let func = |class: &str, name: &str| r.find_type(class).and_then(|c| r.find_function(c, name));
    let engine = *r.instances_of("GameEngine").first().ok_or("GameEngine instance not found")?;
    let off = Offsets {
        viewport: prop("Engine", "GameViewport")?,
        world: prop("GameViewportClient", "World")?,
        game_instance: prop("World", "OwningGameInstance")?,
        game_state: prop("World", "GameState")?,
        player_array: prop("GameStateBase", "PlayerArray")?,
        local_players: prop("GameInstance", "LocalPlayers")?,
        player_controller: prop("Player", "PlayerController")?,
        pawn: prop("Controller", "Pawn")?,
        item_count: prop("Item", "Count")?,
        item_data: prop("Item", "ItemData")?,
        max_stack: prop("ItemData", "MaxStackSize")?,
        weight: prop("ItemData", "Weight")?,
        item_slots: prop("InventoryComponent", "ItemSlots")?,
        cast_times: prop("PlayerUtilityMagicComponent", "LastCastTimeBySpellData")?,
        carry_weight: prop("PlayerEncumbranceComponent", "CurrentCarryWeight")?,
        base_value: prop("FloatAttribute", "BaseValue")?,
        attr_lists: [
            (prop("DominionAttributesComponent", "FloatAttributes")?, prop("DominionAttributesComponent", "AttributeValues")?),
            (prop("DominionAttributesComponent", "SharedFloatAttributes")?, prop("DominionAttributesComponent", "SharedAttributeValues")?),
        ],
        damage_amount: prop("DominionDamageEvent", "Amount")?,
        damage_instigator: prop("DominionDamageEvent", "Instigator")?,
        type_damages: prop("DominionDamageEvent", "TypeDamagesArray")? + prop("TypeDamageArray", "TypeDamages")?,
        type_damage_amount: prop("TypeDamage", "Amount")?,
        type_damage_size: r
            .find_type("TypeDamage")
            .and_then(|s| MEM.read_i32(s + r.layout.ustruct_size))
            .filter(|&n| n > 0)
            .ok_or("TypeDamage size not readable")? as u64,
        actor_components: [prop("Actor", "BlueprintCreatedComponents")?, prop("Actor", "InstanceComponents")?],
    };
    // Damage functions run through ProcessEvent with the event by reference:
    // the "will receive" Blueprint events first, the multicasts as a backup.
    let mut damage_events = Vec::new();
    for (name, event) in [
        ("BP_OnWillReceiveDamage", "DamageEvent"),
        ("BP_OnWillReceivePointDamage", "PointDamageEvent"),
        ("Multicast_ApplyDamageFromGameplayEffect", "DamageEvent"),
        ("Multicast_ApplyPointDamageFromGameplayEffect", "PointDamageEvent"),
    ] {
        match func("DamageComponent", name).and_then(|f| f.params.iter().find(|p| p.name == event).map(|p| (f.object, p.offset))) {
            Some((ufunc, at)) if damage_events.len() < engine::WATCHED.len() => {
                engine::WATCHED[damage_events.len()].store(ufunc as usize, Ordering::Relaxed);
                damage_events.push(DamageWatch { name, event_offset: at as u64 });
            }
            _ => log::line(&format!("damage function {name} not found; one hit misses it")),
        }
    }
    let credit = (|| {
        Some(Credit {
            ai_controller: prop("DominionAICharacter", "CachedAiController").ok()?,
            threat: prop("DominionAIController", "ThreatSystem").ok()?,
            instigators: prop("AiThreatSystem", "DamageInstigators").ok()?,
        })
    })();
    if credit.is_none() {
        log::line("AI damage instigators not found; one hit finishes after the full wait");
    }
    let recipe_class = r.find_type("RecipeData");
    let recipe_fields = RECIPE_FIELDS.map(|name| {
        recipe_class
            .and_then(|class| r.find_property(class, name))
            .filter(|p| p.type_name == "FloatProperty" && p.size == 4)
            .and_then(|p| u64::try_from(p.offset).ok())
    });
    for (name, field) in RECIPE_FIELDS.iter().zip(recipe_fields) {
        if field.is_none() {
            log::line(&format!("RecipeData.{name}: float field not found"));
        }
    }
    let game = Game {
        credit,
        item_class: r.find_type("Item").ok_or("class Item not found")?,
        item_data_class: r.find_type("ItemData").ok_or("class ItemData not found")?,
        recipe_class,
        recipe_fields,
        building_class: r.find_type("BuildingPieceData"),
        skill_fields: SkillFields::find(&r),
        persist: Persist::find(&r),
        costs: COST_LISTS.map(|(class, field, _)| {
            Some(CostList { class: r.find_type(class)?, field: prop(class, field).ok()? })
        }),
        set_immortal: func("HealthComponent", "SetIsImmortal"),
        set_can_die: func("HealthComponent", "SetCanDie"),
        set_stack: func("Item", "SetStackSize"),
        update_encumbrance: func("PlayerEncumbranceComponent", "UpdateEncumberedStatus"),
        get_attribute: func("DominionAttributesComponent", "BP_TryGetFloatAttributeValue"),
        decrease_health: func("HealthComponent", "DecreaseHealth"),
        is_dead: func("HealthComponent", "IsDead"),
        get_health: func("HealthComponent", "GetAuthoritativeHealth"),
        // Static functions run through ProcessEvent on their class's default object.
        item_name: (|| {
            let library = (0..r.object_count()?)
                .filter_map(|i| r.object_at(i))
                .find(|&o| r.object_name(o).as_deref() == Some("Default__KismetTextLibrary"))?;
            Some((func("ItemData", "GetName")?, func("KismetTextLibrary", "Conv_TextToString")?, library))
        })(),
        damage_events,
        r,
        engine,
        off,
        state: Mutex::new(State::default()),
    };
    for (name, f) in [
        ("SetIsImmortal", &game.set_immortal),
        ("SetCanDie", &game.set_can_die),
        ("SetStackSize", &game.set_stack),
        ("UpdateEncumberedStatus", &game.update_encumbrance),
        ("BP_TryGetFloatAttributeValue", &game.get_attribute),
    ] {
        if f.is_none() {
            log::line(&format!("function {name} not found; its feature stays off"));
        }
    }
    if let Err(e) = &game.persist {
        log::line(&format!("{e}; unlocking recipes and buildings stays off"));
    }
    if game.item_name.is_none() {
        log::line("ItemData.GetName or KismetTextLibrary not found; the items tab shows asset names");
    }
    for ((class, field, _), c) in COST_LISTS.iter().zip(&game.costs) {
        if c.is_none() {
            log::line(&format!("{class}.{field} not found; its free switch stays off"));
        }
    }
    GAME.set(game).map_err(|_| "init ran twice".to_string())
}

pub fn pause() {
    PAUSED.store(true, Ordering::Relaxed);
}

impl Game {
    fn ptr(&self, obj: u64, off: u64) -> Option<u64> {
        let p = MEM.read_u64(obj + off)?;
        self.r.is_object(p).then_some(p)
    }

    /// Engine -> viewport -> world -> game instance -> LocalPlayers[0] -> (controller, pawn).
    fn controller_and_pawn(&self) -> Option<(u64, u64)> {
        let o = &self.off;
        let world = self.ptr(self.ptr(self.engine, o.viewport)?, o.world)?;
        let gi = self.ptr(world, o.game_instance)?;
        let players = MEM.read_u64(gi + o.local_players)?;
        let lp = self.ptr(players, 0)?;
        let pc = self.ptr(lp, o.player_controller)?;
        Some((pc, self.ptr(pc, o.pawn)?))
    }

    /// Players in the world the local player is in.
    fn player_count(&self) -> Option<usize> {
        let o = &self.off;
        let world = self.ptr(self.ptr(self.engine, o.viewport)?, o.world)?;
        let gs = self.ptr(world, o.game_state)?;
        Some(MEM.read_i32(gs + o.player_array + 8)?.max(0) as usize)
    }

    /// Components and attributes are subobjects of their actor: walk the object
    /// array once and keep the ones whose outer is the pawn or the controller.
    fn find_player(&self, pc: u64, pawn: u64) -> Player {
        let mut p = Player { pc, pawn, ..Player::default() };
        let outer_at = self.r.layout.uobject_outer;
        let slot = |found: &mut Option<u64>, o: u64, class: &str| {
            if found.is_none() && self.r.is_a(o, class) {
                *found = Some(o);
                true
            } else {
                false
            }
        };
        for i in 0..self.r.object_count().unwrap_or(0) {
            let Some(o) = self.r.object_at(i) else { continue };
            let Some(outer) = MEM.read_u64(o + outer_at) else { continue };
            if outer == pawn {
                let _ = slot(&mut p.health, o, "HealthComponent")
                    || slot(&mut p.magic, o, "PlayerUtilityMagicComponent")
                    || slot(&mut p.encumbrance, o, "PlayerEncumbranceComponent")
                    || slot(&mut p.attributes, o, "DominionAttributesComponent")
                    || slot(&mut p.mount, o, "DominionMountComponent")
                    || (self.r.is_a(o, "FloatAttribute")
                        && self.r.class_of(o).and_then(|c| self.r.object_name(c)).map(|n| p.attrs.insert(n, o)).is_some());
            } else if outer == pc {
                let _ = slot(&mut p.backpack, o, BACKPACK_CLASS)
                    || slot(&mut p.progress, o, "ProgressComponent")
                    || slot(&mut p.skills, o, "SkillComponent");
            }
        }
        p
    }

    fn label(&self, o: Option<u64>) -> String {
        o.and_then(|o| self.r.class_of(o)).and_then(|c| self.r.object_name(c)).unwrap_or_else(|| "NOT FOUND".into())
    }

    fn is_instance(&self, obj: u64, class: u64) -> bool {
        let mut c = self.r.class_of(obj);
        for _ in 0..32 {
            match c {
                Some(x) if x == class => return true,
                Some(x) => c = self.r.super_of(x),
                None => return false,
            }
        }
        false
    }

    fn instance_name(&self, obj: u64) -> Option<String> {
        self.r.object_name(obj).filter(|name| !name.starts_with("Default__"))
    }

    fn live_instances(&self, class: u64) -> impl Iterator<Item = u64> + '_ {
        (0..self.r.object_count().unwrap_or(0))
            .filter_map(|i| self.r.object_at(i))
            .filter(move |&o| self.is_instance(o, class) && self.r.is_object(o) && self.instance_name(o).is_some())
    }

    /// First component of `actor` that is a `class`, from the actor's component arrays.
    fn actor_component(&self, actor: u64, class: &str) -> Option<u64> {
        self.off.actor_components.iter().find_map(|&arr| {
            let (data, num) = (MEM.read_u64(actor + arr)?, MEM.read_i32(actor + arr + 8)?);
            (0..num.clamp(0, 256) as u64).find_map(|i| MEM.read_u64(data + i * 8).filter(|&c| self.r.is_object(c) && self.r.is_a(c, class)))
        })
    }

    /// Health component of any actor: AI characters, buildings and destructibles
    /// keep it in a native `HealthComponent` field; Blueprint actors list it.
    fn health_component(&self, actor: u64) -> Option<u64> {
        let field = self.r.class_of(actor).and_then(|c| self.r.find_property(c, "HealthComponent"));
        field
            .and_then(|f| self.ptr(actor, f.offset as u64))
            .filter(|&hc| self.r.is_a(hc, "HealthComponent"))
            .or_else(|| self.actor_component(actor, "HealthComponent"))
    }

    /// The local player is listed among the AI's damage instigators (the game
    /// counted a blow as theirs). False when the actor is not an AI.
    fn hurt_by_player(&self, actor: u64, pawn: u64) -> bool {
        let Some(p) = &self.credit else { return false };
        let Some(t) = self.ptr(actor, p.ai_controller).and_then(|c| self.ptr(c, p.threat)) else { return false };
        let (data, num) = (MEM.read_u64(t + p.instigators).unwrap_or(0), MEM.read_i32(t + p.instigators + 8).unwrap_or(0));
        (0..num.clamp(0, 16) as u64).any(|i| MEM.read_u64(data + i * 8) == Some(pawn))
    }

    fn base(&self, attr: u64) -> Option<f32> {
        MEM.read_f32(attr + self.off.base_value)
    }

    fn set_base(&self, attr: u64, v: f32) -> bool {
        crate::mem::write(attr + self.off.base_value, v)
    }

    /// Address of the float the game reads for `attr`. `FloatAttribute::GetValue` (native
    /// 0x62fd640 -> 0x63759e0 in build 26658295) returns `AttributeValues[i]`, `i` being the
    /// attribute's index in `FloatAttributes` (else the shared pair). Writing `BaseValue`
    /// leaves this cache stale until the game recalculates, and `OnAttributeChanged` only
    /// broadcasts the cached number.
    fn value_slot(&self, p: &Player, attr: u64) -> Option<u64> {
        let comp = p.attributes.filter(|&c| self.r.is_object(c))?;
        self.off.attr_lists.iter().find_map(|&(keys, values)| {
            let (data, num) = (MEM.read_u64(comp + keys)?, MEM.read_i32(comp + keys + 8)?);
            let i = (0..num.clamp(0, 1024) as u64).find(|&i| MEM.read_u64(data + i * 8) == Some(attr))?;
            let len = MEM.read_i32(comp + values + 8)?;
            if i >= len.max(0) as u64 {
                return None;
            }
            MEM.read_u64(comp + values).filter(|&d| d != 0).map(|d| d + i * 4)
        })
    }

    fn cached(&self, p: &Player, attr: u64) -> Option<f32> {
        MEM.read_f32(self.value_slot(p, attr)?)
    }

    fn set_cached(&self, p: &Player, attr: u64, v: f32) -> bool {
        self.value_slot(p, attr).is_some_and(|slot| crate::mem::write(slot, v))
    }

    /// Effective value of `attr` as the game computes it (base + modifiers).
    /// Game thread only. Falls back to the base value.
    fn value(&self, p: &Player, attr: u64) -> Option<f32> {
        let (Some(comp), Some(f)) = (p.attributes, &self.get_attribute) else { return self.base(attr) };
        let class = self.r.class_of(attr)?;
        let param = |n: &str| f.params.iter().find(|x| x.name == n).map(|x| x.offset as usize);
        let (Some(c), Some(v), Some(found)) = (param("FloatAttribute"), param("OutAttributeValue"), param("OutbFound")) else {
            return self.base(attr);
        };
        let mut buf = vec![0u8; engine::params_size(f)];
        buf[c..c + 8].copy_from_slice(&class.to_le_bytes());
        engine::call(comp, f, &mut buf);
        (buf[found] != 0).then(|| f32::from_le_bytes(buf[v..v + 4].try_into().unwrap()))
    }
}

/// Calls a no-argument game function that returns a float.
fn returned_f32(obj: u64, f: &FunctionInfo) -> Option<f32> {
    let at = f.params.iter().find(|p| p.name == "ReturnValue")?.offset as usize;
    let mut buf = vec![0u8; engine::params_size(f)];
    engine::call(obj, f, &mut buf);
    Some(f32::from_le_bytes(buf.get(at..at + 4)?.try_into().ok()?))
}

/// Calls a game function, putting `value` in its first parameter of type `kind`
/// (or no parameter when `kind` is empty).
fn call_with(obj: u64, f: &FunctionInfo, kind: &str, value: &[u8]) {
    let mut buf = vec![0u8; engine::params_size(f)];
    if !kind.is_empty() {
        let Some(p) = f.params.iter().find(|p| p.type_name == kind) else { return };
        let at = p.offset as usize;
        if at + value.len() > buf.len() {
            return;
        }
        buf[at..at + value.len()].copy_from_slice(value);
    }
    engine::call(obj, f, &mut buf);
}

/// The saved switches. They stay on in shared worlds too; the panel warns.
fn active_toggles() -> Toggles {
    settings::toggles()
}

/// Game thread, 4x a second.
pub fn tick() {
    let Some(g) = GAME.get() else { return };
    if PAUSED.load(Ordering::Relaxed) {
        return;
    }
    let t = active_toggles();
    name_pass(g);
    // The pass may be up to 2 s old: drop it if the player changed meanwhile.
    let Ok(mut st) = g.state.lock() else { return run_next_action(g, None) };
    let ready = st.player.as_ref().filter(|p| g.controller_and_pawn() == Some((p.pc, p.pawn)));
    let Some(p) = ready.cloned() else {
        drop(st);
        run_next_action(g, None);
        return;
    };
    let live = |o: Option<u64>| o.filter(|&o| g.r.is_object(o));

    if !st.noted.contains("values") {
        log_values(g, &mut st, &p);
    }
    if let Some(hc) = live(p.health) {
        immortality(g, &mut st, &t, hc);
    }
    if t.infinite_health {
        top_up(g, &mut st, &p, "HealthAttribute", "MaxHealthAttribute");
    }
    if t.infinite_stamina {
        top_up(g, &mut st, &p, "StaminaAttribute", "MaxStaminaAttribute");
    }
    if t.infinite_special {
        top_up(g, &mut st, &p, "SpecialChargeAttribute", "MaxSpecialChargeAttribute");
    }
    if (t.one_hit || t.damage_x10) && !st.doomed.is_empty() {
        finish_doomed(g, &mut st, t.one_hit);
    }
    if let (true, Some(magic)) = (t.no_cooldown, live(p.magic)) {
        cooldowns(g, magic);
    }
    if let (true, Some(enc)) = (t.zero_weight, live(p.encumbrance)) {
        carry_weight(g, enc);
    }
    if let (true, Some(bag)) = (t.fill_slots || t.free_runes, live(p.backpack)) {
        refill(g, &t, bag);
    }
    drop(st);
    world::pass(g, &p, &t);
    progress::pass(g, &p, &t);
    boosts_attr::pass(g, &p, &t);
    boosts_field::pass(g, &p, &t);
    spawn::pass(g, &p, &t);
    run_next_action(g, Some(&p));
}

/// Game thread: reads the in-game name of a few catalog items per tick, so the
/// panel can show "Bronze bar" instead of `ITEM_Resources_BronzeBar`.
fn name_pass(g: &Game) {
    const PER_TICK: usize = 64;
    let Some((get_name, to_string, library)) = &g.item_name else { return };
    let Ok(mut names) = ITEM_NAMES.lock() else { return };
    let names = names.get_or_insert_with(HashMap::new);
    let pending: Vec<u64> = match ITEMS.lock() {
        Ok(items) => items.iter().map(|e| e.data).filter(|d| !names.contains_key(d)).take(PER_TICK).collect(),
        Err(_) => return,
    };
    for data in pending {
        let name = g.display_name(data, get_name, to_string, *library).unwrap_or_default();
        if names.is_empty() {
            log::line(&format!("item names: {:?} is {name:?}", g.r.object_name(data)));
        }
        names.insert(data, name);
    }
}

/// Base and effective value of the attributes the features use, once per player.
fn log_values(g: &Game, st: &mut State, p: &Player) {
    st.noted.insert("values".into());
    for name in LOGGED_ATTRS {
        match p.attrs.get(name) {
            Some(&a) => log::line(&format!("attr {name}: base={:?} value={:?}", g.base(a), g.value(p, a))),
            None => log::line(&format!("attr {name}: NOT FOUND")),
        }
    }
}

/// Raises the base of `cur` so its effective value reaches the effective value of `max`.
fn top_up(g: &Game, st: &mut State, p: &Player, cur: &str, max: &str) {
    let (Some(&c), Some(&m)) = (p.attrs.get(cur), p.attrs.get(max)) else {
        note(st, &format!("missing {cur}"), || format!("{cur} or {max} not found; cannot top up"));
        return;
    };
    let (Some(now), Some(full), Some(base)) = (g.value(p, c), g.value(p, m), g.base(c)) else { return };
    if full <= 0.0 || now >= full {
        return;
    }
    if g.set_base(c, base + (full - now)) {
        let first = !st.noted.contains(cur);
        if first {
            let after = g.value(p, c);
            note(st, cur, || format!("top up {cur}: {now} -> {after:?} (max {full}, base {base} -> {})", base + full - now));
        }
    }
}

/// `SetIsImmortal(bValue, LockerObj) -> bool`: the game counts immortality per
/// locker object, so the request must name one and the release must use the
/// same one. The health component itself is our locker.
fn set_immortal(hc: u64, f: &FunctionInfo, on: bool) -> Option<bool> {
    let mut buf = vec![0u8; engine::params_size(f)];
    let param = |name: &str| f.params.iter().find(|p| p.name == name).map(|p| p.offset as usize);
    buf[param("bValue")?] = on as u8;
    let locker = param("LockerObj")?;
    buf[locker..locker + 8].copy_from_slice(&hc.to_le_bytes());
    engine::call(hc, f, &mut buf);
    param("ReturnValue").map(|r| buf[r] != 0)
}

/// Guards against a single blow bigger than the whole bar landing between two ticks.
fn immortality(g: &Game, st: &mut State, t: &Toggles, hc: u64) {
    let (Some(immortal), Some(can_die)) = (&g.set_immortal, &g.set_can_die) else { return };
    // Only undo what we did: never clear an immortality the game set itself.
    match (t.infinite_health, st.immortal == Some(hc)) {
        (true, false) => {
            let accepted = set_immortal(hc, immortal, true);
            call_with(hc, can_die, "BoolProperty", &[0]);
            st.immortal = Some(hc);
            log::line(&format!("infinite health on (immortal accepted: {accepted:?})"));
        }
        (false, true) => {
            let accepted = set_immortal(hc, immortal, false);
            call_with(hc, can_die, "BoolProperty", &[1]);
            st.immortal = None;
            log::line(&format!("infinite health off (release accepted: {accepted:?})"));
        }
        _ => {}
    }
}

/// One hit, part 1. Called from the ProcessEvent detour *before* the game runs
/// one of the watched damage functions (`engine::WATCHED[index]`); each target
/// of damage the local player caused is queued for `finish_doomed`. The blow
/// runs untouched: lowering the target's health here, before it, kept the game
/// from crediting the player, and the kill dropped no loot (tested 22/11).
pub fn before_call(index: usize, obj: u64, params: u64) {
    let Some(g) = GAME.get() else { return };
    let Some(watch) = g.damage_events.get(index) else { return };
    if PAUSED.load(Ordering::Relaxed) {
        return;
    }
    let t = active_toggles();
    let Ok(mut st) = g.state.try_lock() else { return };
    let Some((pc, pawn)) = st.player.as_ref().map(|p| (p.pc, p.pawn)) else { return };
    let event = params + watch.event_offset;
    let Some(instigator) = MEM.read_u64(event + g.off.damage_instigator) else { return };
    let Some(amount) = MEM.read_f32(event + g.off.damage_amount) else { return };
    // Damage the player causes to something else; never to the player (fall damage
    // can name the player as its own instigator).
    let target = g.r.outer_of(obj);
    let mine = instigator != 0 && (instigator == pawn || instigator == pc) && target != Some(pawn);
    let list = event + g.off.type_damages;
    let (data, num) = (MEM.read_u64(list).unwrap_or(0), MEM.read_i32(list + 8).unwrap_or(0).clamp(0, 16) as u64);
    let type_amount = |i: u64| data + i * g.off.type_damage_size + g.off.type_damage_amount;
    let hc = target.filter(|_| mine && amount > 0.0).and_then(|a| g.health_component(a));
    let hp = hc.and_then(|hc| g.get_health.as_ref().and_then(|f| returned_f32(hc, f)));
    if st.damage_logged < 5 {
        st.damage_logged += 1;
        let types: Vec<f32> = (0..num).filter_map(|i| MEM.read_f32(type_amount(i))).collect();
        log::line(&format!(
            "damage via {}: target={} ({}) instigator={} amount={amount} types={types:?} mine={mine} health={} hp={hp:?}",
            watch.name,
            g.label(Some(obj)),
            g.label(target),
            g.label(Some(instigator)),
            g.label(hc),
        ));
    }
    if !(t.one_hit || t.damage_x10) || !mine || amount <= 0.0 {
        return;
    }
    // Several blows before the next tick: the first one's health is the baseline,
    // so the measured loss covers them all.
    if let Some(actor) = target.filter(|a| !st.doomed.iter().any(|(d, ..)| d == a)) {
        if st.doomed.len() < 32 {
            st.doomed.push((actor, Instant::now(), hp));
        }
    }
}

/// One hit / damage x10, part 2 (game thread): once the game has credited the
/// player with the blow, an actor still alive gets its health component's
/// DecreaseHealth: 999999 for one hit, 9x what the blow took for damage x10
/// (an attribute multiplier did not work: the effective value stayed at 1.15).
/// The credit makes the kill drop its loot.
fn finish_doomed(g: &Game, st: &mut State, one_hit: bool) {
    let (Some(decrease), Some(is_dead)) = (&g.decrease_health, &g.is_dead) else { return };
    let pawn = st.player.as_ref().map_or(0, |p| p.pawn);
    let health_of = |hc: u64| g.get_health.as_ref().and_then(|f| returned_f32(hc, f));
    for (actor, hit, before) in std::mem::take(&mut st.doomed) {
        let waiting = hit.elapsed().as_secs_f32() < features::ONE_HIT_GRACE_SECONDS && g.r.is_object(actor);
        // Wait until the game credits the player with the blow (loot follows
        // the damage instigators), at most the grace time.
        if waiting && !g.hurt_by_player(actor, pawn) {
            st.doomed.push((actor, hit, before));
            continue;
        }
        if !one_hit {
            let Some(hc) = g.health_component(actor).filter(|_| g.r.is_object(actor)) else { continue };
            let (Some(before), Some(now)) = (before, health_of(hc)) else { continue };
            let extra = features::extra_damage(before, now);
            if extra <= 0.0 && waiting {
                st.doomed.push((actor, hit, Some(before))); // the blow has not landed yet
                continue;
            }
            if extra > 0.0 && dead(hc, is_dead) == Some(false) {
                call_with(hc, decrease, "FloatProperty", &extra.to_le_bytes());
                if st.finishes_logged < 5 {
                    st.finishes_logged += 1;
                    log::line(&format!("x10: {} hp {before} -> {now}, +{extra} -> {:?}", g.label(Some(actor)), health_of(hc)));
                }
            }
            continue;
        }
        if !g.r.is_object(actor) {
            continue;
        }
        let Some(hc) = g.health_component(actor) else {
            if st.finishes_logged < 5 {
                st.finishes_logged += 1;
                log::line(&format!("finish: no HealthComponent on {}", g.label(Some(actor))));
            }
            continue;
        };
        let dead = |hc: u64| dead(hc, is_dead);
        if st.finishes_logged < 5 {
            st.finishes_logged += 1;
            log::line(&format!("finish: {} dead={:?}", g.label(Some(actor)), dead(hc)));
        }
        if dead(hc) != Some(false) {
            continue; // the blow already killed it (or the state is unknown)
        }
        call_with(hc, decrease, "FloatProperty", &features::ONE_HIT_DAMAGE.to_le_bytes());
        if st.finishes_logged < 5 {
            st.finishes_logged += 1;
            log::line(&format!("finish: {} still alive after the hit; DecreaseHealth -> dead={:?}", g.label(Some(actor)), dead(hc)));
        }
    }
}

fn dead(hc: u64, is_dead: &FunctionInfo) -> Option<bool> {
    let mut buf = vec![0u8; engine::params_size(is_dead)];
    engine::call(hc, is_dead, &mut buf);
    is_dead.params.iter().find(|p| p.name == "ReturnValue").map(|p| buf[p.offset as usize] != 0)
}

fn cooldowns(g: &Game, magic: u64) {
    let map = magic + g.off.cast_times;
    let (Some(data), Some(num)) = (MEM.read_u64(map), MEM.read_i32(map + 8)) else { return };
    for i in 0..num.clamp(0, 512) as u64 {
        let e = data + i * CAST_MAP_STRIDE;
        // Free sparse-array slots hold list links, never a live object: skip them.
        if MEM.read_u64(e).is_some_and(|k| g.r.is_object(k)) {
            crate::mem::write(e + CAST_MAP_VALUE, LONG_AGO);
        }
    }
}

/// The game caches the carried total; zero it and let the game re-check the penalty.
fn carry_weight(g: &Game, enc: u64) {
    let at = enc + g.off.carry_weight;
    if MEM.read_f32(at).is_some_and(|w| w > 0.0) && crate::mem::write(at, 0.0f32) {
        if let Some(update) = &g.update_encumbrance {
            call_with(enc, update, "", &[]);
        }
    }
}

fn refill(g: &Game, t: &Toggles, bag: u64) {
    let Some(set_stack) = &g.set_stack else { return };
    let o = &g.off;
    let slots = bag + o.item_slots;
    let (Some(data), Some(num)) = (MEM.read_u64(slots), MEM.read_i32(slots + 8)) else { return };
    let wanted = features::BACKPACK_FILL.chain(features::RUNE_POUCH).chain([features::AMMO_SLOT]);
    let mut items = HashMap::new();
    let states: Vec<SlotState> = wanted
        .filter(|&s| (s as i32) < num)
        .filter_map(|slot| {
            let item = MEM.read_u64(data + slot as u64 * 8).filter(|&i| g.r.is_object(i) && g.is_instance(i, g.item_class))?;
            let count = MEM.read_i32(item + o.item_count)?;
            let idata = g.ptr(item, o.item_data)?;
            let max_stack = MEM.read_i32(idata + o.max_stack)?;
            items.insert(slot, item);
            Some(SlotState { slot, count, max_stack })
        })
        .collect();
    for f in features::fills(t, states) {
        if let Some(&item) = items.get(&f.slot) {
            call_with(item, set_stack, "IntProperty", &f.target.to_le_bytes());
            log::line(&format!("refilled slot {} ({} -> {})", f.slot, f.count, f.target));
        }
    }
}

/// One log line per occupied slot in `range`: item, count and the item's max.
fn log_slots(g: &Game, bag: u64, range: std::ops::RangeInclusive<usize>) {
    let slots = bag + g.off.item_slots;
    let (Some(data), Some(num)) = (MEM.read_u64(slots), MEM.read_i32(slots + 8)) else { return };
    for slot in range.filter(|&s| (s as i32) < num) {
        let Some(item) = MEM.read_u64(data + slot as u64 * 8).filter(|&i| g.r.is_object(i)) else { continue };
        let idata = g.ptr(item, g.off.item_data);
        log::line(&format!(
            "slot {slot}: {} count={:?} max={:?}",
            idata.and_then(|d| g.r.object_name(d)).unwrap_or_else(|| "?".into()),
            MEM.read_i32(item + g.off.item_count),
            idata.and_then(|d| MEM.read_i32(d + g.off.max_stack)),
        ));
    }
}

/// Background thread, every 2 s: (re)finds the player's components and
/// attributes when the player changes (world load, respawn), and logs them.
pub fn player_pass() {
    let Some(g) = GAME.get() else { return };
    let Some((pc, pawn)) = g.controller_and_pawn() else {
        PLAYER_FOUND.store(false, Ordering::Relaxed);
        return;
    };
    if let Some(n) = g.player_count() {
        if PLAYERS.swap(n, Ordering::Relaxed) != n {
            log::line(&format!("players in world: {n}{}", if n > 1 { " (shared world)" } else { "" }));
        }
    }
    let known = g.state.lock().ok().and_then(|st| st.player.as_ref().map(|p| (p.pc, p.pawn)));
    if known == Some((pc, pawn)) {
        return;
    }
    let p = g.find_player(pc, pawn);
    log::line(&format!(
        "player: pawn={} health={} magic={} encumbrance={} attributes={} ({} attrs) backpack={} progress={} skills={} mount={}",
        g.label(Some(pawn)),
        g.label(p.health),
        g.label(p.magic),
        g.label(p.encumbrance),
        g.label(p.attributes),
        p.attrs.len(),
        g.label(p.backpack),
        g.label(p.progress),
        g.label(p.skills),
        g.label(p.mount),
    ));
    if let Some(bag) = p.backpack {
        log_slots(g, bag, 24..=48);
    }
    PLAYER_FOUND.store(p.health.is_some() || p.backpack.is_some(), Ordering::Relaxed);
    if let Ok(mut st) = g.state.lock() {
        // A new pawn: log its values and damage events again.
        st.noted.clear();
        st.damage_logged = 0;
        st.finishes_logged = 0;
        st.doomed.clear();
        st.player = Some(p);
    }
}

/// Background thread, every 20 s: refreshes the catalog and applies or restores item weights.
pub fn weights_pass() {
    let Some(g) = GAME.get() else { return };
    if PAUSED.load(Ordering::Relaxed) {
        return;
    }
    let on = active_toggles().zero_weight;
    let Ok(mut st) = g.state.lock() else { return };
    if !on {
        for (obj, w) in st.weights.drain() {
            if g.r.is_object(obj) {
                crate::mem::write(obj + g.off.weight, w);
            }
        }
    }
    drop(st);
    // Walk without holding the lock: this pass takes a while.
    let mut catalog = Vec::new();
    let mut found = Vec::new();
    for i in 0..g.r.object_count().unwrap_or(0) {
        if let Some(o) = g.r.object_at(i) {
            if g.is_instance(o, g.item_data_class) {
                if on {
                    found.push(o);
                }
                if let (Some(name), Some(max_stack)) = (g.instance_name(o), MEM.read_i32(o + g.off.max_stack)) {
                    catalog.push(dw_core::ItemEntry { data: o, name, max_stack, label: None });
                }
            }
        }
    }
    catalog.sort_unstable_by(|a, b| a.name.cmp(&b.name).then(a.data.cmp(&b.data)));
    spawn::catalog(g);
    if let Ok(mut items) = ITEMS.lock() {
        *items = catalog;
    }
    if !on {
        return;
    }
    let Ok(mut st) = g.state.lock() else { return };
    let before = st.weights.len();
    for o in found {
        let Some(w) = MEM.read_f32(o + g.off.weight) else { continue };
        if w != 0.0 || st.weights.contains_key(&o) {
            st.weights.entry(o).or_insert(w);
            crate::mem::write(o + g.off.weight, 0.0f32);
        }
    }
    if st.weights.len() != before {
        log::line(&format!("zero weight: {} item types", st.weights.len()));
    }
}

/// Background thread, every 20 s: while free build (free craft) is on, empties
/// the material list of every BuildingPieceData (RecipeData): its TArray count
/// is set to 0. Switched off, the original counts come back. Unlocks live
/// elsewhere, so only what the player has unlocked can be built or crafted.
/// Called every 2 s; between full passes (`full`) a list only runs when its
/// switch changed, so a flip applies fast.
pub fn requirements_pass(full: bool) {
    static WAS_ON: [AtomicBool; 2] = [AtomicBool::new(false), AtomicBool::new(false)];
    static CRAFT_WAS_ON: [AtomicBool; 2] = [AtomicBool::new(false), AtomicBool::new(false)];
    let Some(g) = GAME.get() else { return };
    if PAUSED.load(Ordering::Relaxed) {
        return;
    }
    let t = active_toggles();
    // Recipe edits wait for the player: a world loaded with free recipes froze on
    // the loading screen while its stations resumed their saved work. Back at the
    // menu they are restored, so the next world loads with the real recipes.
    let in_world = PLAYER_FOUND.load(Ordering::Relaxed);
    let t = Toggles { free_craft: t.free_craft && in_world, instant_craft: t.instant_craft && in_world, craft_x10: t.craft_x10 && in_world, ..t };
    for (k, on) in [t.free_build, t.free_craft].into_iter().enumerate() {
        if let Some(list) = g.costs[k] {
            if WAS_ON[k].swap(on, Ordering::Relaxed) != on || full {
                cost_pass(g, k, list, on);
            }
        }
    }
    let switches = [t.instant_craft, t.craft_x10];
    let passes = std::array::from_fn(|k| {
        let on = switches[k];
        (CRAFT_WAS_ON[k].swap(on, Ordering::Relaxed) != on || full).then_some(on)
    });
    recipe_pass(g, passes);
}

fn cost_pass(g: &Game, k: usize, CostList { class, field }: CostList, on: bool) {
    let what = COST_LISTS[k].2;
    let Ok(mut st) = g.state.lock() else { return };
    if !on {
        if !st.requirements[k].is_empty() {
            log::line(&format!("free {what} off: {} restored", st.requirements[k].len()));
        }
        for (obj, n) in st.requirements[k].drain() {
            if g.r.is_object(obj) {
                crate::mem::write(obj + field + 8, n);
            }
        }
        return;
    }
    drop(st);
    let mut found = Vec::new();
    for i in 0..g.r.object_count().unwrap_or(0) {
        if let Some(o) = g.r.object_at(i) {
            if g.is_instance(o, class) {
                found.push(o);
            }
        }
    }
    let Ok(mut st) = g.state.lock() else { return };
    let saved = &mut st.requirements[k];
    let before = saved.len();
    for o in found {
        let Some(n) = MEM.read_i32(o + field + 8) else { continue };
        if n > 0 && !saved.contains_key(&o) {
            if saved.is_empty() {
                // Evidence of the layout: the first element's leading words, objects by name.
                let data = MEM.read_u64(o + field).unwrap_or(0);
                let words: Vec<String> = (0..3)
                    .filter_map(|w| MEM.read_u64(data + w * 8))
                    .map(|v| g.r.is_object(v).then(|| g.r.object_name(v)).flatten().unwrap_or(format!("{v:#x}")))
                    .collect();
                log::line(&format!("free {what}: first is {:?}, {n} entries, [0] = {words:?}", g.r.object_name(o)));
            }
            saved.insert(o, n);
            crate::mem::write(o + field + 8, 0i32);
        }
    }
    if saved.len() != before {
        log::line(&format!("free {what}: {} cost nothing", saved.len()));
    }
}

/// Applies both craft switches with one asset walk when both need a refresh.
fn recipe_pass(g: &Game, passes: [Option<bool>; CRAFT_SWITCHES.len()]) {
    let Some(class) = g.recipe_class else { return };
    if passes == [None; CRAFT_SWITCHES.len()] {
        return;
    }
    let mut assets = Vec::new();
    if passes.contains(&Some(true)) {
        assets.extend(g.live_instances(class));
    }
    let Ok(mut st) = g.state.lock() else { return };
    for (k, pass) in passes.into_iter().enumerate() {
        let Some(on) = pass else { continue };
        let label = CRAFT_SWITCHES[k];
        let saved = &mut st.recipe_originals[k];
        let before = saved.len();
        if !on {
            let mut restored = 0;
            saved.retain(|&(obj, field), original| {
                if !g.r.is_object(obj) || !g.is_instance(obj, class) {
                    return false;
                }
                let wrote = crate::mem::write(obj + field, *original);
                restored += usize::from(wrote);
                !wrote
            });
            if before != 0 {
                log::line(&format!("{label} off: {restored} fields restored, {} pending", saved.len()));
            }
            continue;
        }
        let fields = if k == 0 { &g.recipe_fields[..4] } else { &g.recipe_fields[4..] };
        for &obj in &assets {
            if !g.r.is_object(obj) {
                continue;
            }
            for &field in fields.iter().flatten() {
                let key = (obj, field);
                let Some(current) = MEM.read_f32(obj + field) else { continue };
                let original = saved.get(&key).copied().unwrap_or(current);
                let target = if k == 0 {
                    if current <= features::INSTANT_CRAFT_SECONDS || current.is_nan() {
                        continue;
                    }
                    features::INSTANT_CRAFT_SECONDS
                } else if original <= 0.0 {
                    features::CRAFT_YIELD_MULTIPLIER
                } else {
                    original * features::CRAFT_YIELD_MULTIPLIER
                };
                if !target.is_finite() || current == target || !crate::mem::write(obj + field, target) {
                    continue;
                }
                if saved.insert(key, original).is_none() && k == 1 && saved.len() <= 5 {
                    log::line(&format!("{label}: {:?} CraftQuantityMultiplier {original} -> {target}", g.r.object_name(obj)));
                }
            }
        }
        if saved.len() != before {
            log::line(&format!("{label}: {} fields changed", saved.len()));
        }
    }
}

// ---- Contract with the panel (v0.4.0). ----

/// Queues a one-shot action; the game thread runs it on a later tick. The panel
/// backs the save up before queueing a permanent one.
pub fn request(action: dw_core::Action) {
    const CAPACITY: usize = 16;
    if let Ok(mut pending) = ACTIONS.lock() {
        if pending.len() < CAPACITY {
            pending.push_back(action);
            return;
        }
    }
    log::line(&format!("action {action:?}: ok=false changed=0 (queue unavailable or full)"));
}

/// Every item type in the game, sorted by the name shown; empty until the game has loaded.
pub fn items() -> Vec<dw_core::ItemEntry> {
    let mut items = ITEMS.lock().map(|items| items.clone()).unwrap_or_default();
    if let Ok(Some(names)) = ITEM_NAMES.lock().as_deref() {
        for e in &mut items {
            e.label = names.get(&e.data).filter(|n| !n.is_empty()).cloned();
        }
    }
    items.sort_by_cached_key(|e| (e.label.as_deref().unwrap_or(&e.name).to_lowercase(), e.data));
    items
}

/// The most recent finished action, if any (the panel shows it under the buttons).
pub fn last_outcome() -> Option<dw_core::Outcome> {
    LAST_OUTCOME.lock().ok().and_then(|outcome| *outcome)
}

struct ActionReport {
    ok: bool,
    changed: i32,
    detail: String,
}

fn run_next_action(g: &Game, player: Option<&Player>) {
    let Some(action) = ACTIONS.lock().ok().and_then(|mut pending| pending.pop_front()) else { return };
    let result = player.ok_or_else(|| "local player unavailable".to_string()).and_then(|p| g.run_action(p, action));
    let ActionReport { ok, changed, detail } = result.unwrap_or_else(|detail| ActionReport { ok: false, changed: 0, detail });
    let durability = if matches!(action, dw_core::Action::AddItem { .. }) {
        format!(" durability={ITEM_DURABILITY:.1}")
    } else {
        String::new()
    };
    log::line(&format!("action {action:?}: ok={ok} changed={changed}{durability} ({detail})"));
    if let Ok(mut outcome) = LAST_OUTCOME.lock() {
        *outcome = Some(dw_core::Outcome { action, ok, changed });
    }
}

/// Zeroes the parameter block and checks its reflected fields before calling native code.
struct ActionCall<'a> {
    function: &'a FunctionInfo,
    buf: Vec<u8>,
}

impl<'a> ActionCall<'a> {
    fn new(function: &'a FunctionInfo) -> Result<Self, String> {
        if function.params.iter().any(|p| p.offset < 0 || p.size <= 0 || p.offset > 0x10000 - p.size) {
            return Err(format!("invalid parameter layout for {}", function.name));
        }
        Ok(Self { function, buf: vec![0; engine::params_size(function)] })
    }

    fn param(&self, name: &str, kind: &str, size: Option<usize>) -> Result<std::ops::Range<usize>, String> {
        self.function.params.iter().find(|p| p.name == name && p.type_name == kind && size.is_none_or(|n| n == p.size as usize))
            .map(|p| p.offset as usize..(p.offset + p.size) as usize)
            .ok_or_else(|| format!("{}.{} has no matching {kind} parameter", self.function.name, name))
    }

    fn set(&mut self, name: &str, kind: &str, bytes: &[u8]) -> Result<(), String> {
        let range = self.param(name, kind, Some(bytes.len()))?;
        self.buf[range].copy_from_slice(bytes);
        Ok(())
    }

    fn call(&mut self, object: u64) {
        engine::call(object, self.function, &mut self.buf);
    }

    fn returned<const N: usize>(&mut self, object: u64, kind: &str) -> Result<[u8; N], String> {
        let range = self.param("ReturnValue", kind, Some(N))?;
        self.buf[range.clone()].fill(0);
        self.call(object);
        self.buf[range].try_into().map_err(|_| format!("invalid return value from {}", self.function.name))
    }

    fn returned_bool(&mut self, object: u64) -> Result<bool, String> {
        let [result] = self.returned(object, "BoolProperty")?;
        Ok(result != 0)
    }

    fn returned_i32(&mut self, object: u64) -> Result<i32, String> {
        Ok(i32::from_le_bytes(self.returned(object, "IntProperty")?))
    }
}

/// Only the TArray header goes into ProcessEvent; the caller owns its storage.
fn array_param(data: u64, len: i32) -> [u8; 16] {
    let mut header = [0; 16];
    header[..8].copy_from_slice(&data.to_le_bytes());
    header[8..12].copy_from_slice(&len.to_le_bytes());
    header[12..].copy_from_slice(&len.to_le_bytes());
    header
}

struct SkillChange {
    data: u64,
    name: String,
    before: i32,
    max: i32,
    write: Option<(u64, i32)>,
}

impl Game {
    /// `ItemData.GetName()` as a string, through `Conv_TextToString`.
    // limit: the FText reference and the FString buffer the game hands back are never
    // released (once per item type, a few dozen KB in all); freeing them needs FMemory::Free.
    fn display_name(&self, item: u64, get_name: &FunctionInfo, to_string: &FunctionInfo, library: u64) -> Option<String> {
        if !self.r.is_object(item) || !self.is_instance(item, self.item_data_class) || !self.r.is_object(library) {
            return None;
        }
        let text: [u8; 16] = ActionCall::new(get_name).ok()?.returned(item, "TextProperty").ok()?;
        let mut conv = ActionCall::new(to_string).ok()?;
        conv.set("InText", "TextProperty", &text).ok()?;
        let s: [u8; 16] = conv.returned(library, "StrProperty").ok()?;
        // FString: TCHAR* data, i32 length counting the NUL, i32 capacity.
        let data = u64::from_le_bytes(s[..8].try_into().ok()?);
        let len = usize::try_from(i32::from_le_bytes(s[8..12].try_into().ok()?)).ok().filter(|n| (2..=128).contains(n))?;
        let mut bytes = vec![0u8; (len - 1) * 2];
        if data == 0 || !dw_core::Memory::read(&MEM, data, &mut bytes) {
            return None;
        }
        let units: Vec<u16> = bytes.as_chunks::<2>().0.iter().map(|&b| u16::from_le_bytes(b)).collect();
        let name = String::from_utf16_lossy(&units).trim().to_string();
        (!name.is_empty()).then_some(name)
    }

    fn action_component(&self, component: Option<u64>, outer: u64, class: &str) -> Result<u64, String> {
        component
            .filter(|&o| self.r.is_object(o) && self.r.outer_of(o) == Some(outer) && self.r.is_a(o, class))
            .ok_or_else(|| format!("{class} unavailable"))
    }

    fn action_function(&self, obj: u64, name: &str) -> Result<FunctionInfo, String> {
        self.r.class_of(obj).and_then(|c| self.r.find_function(c, name)).filter(|f| self.r.is_object(f.object))
            .ok_or_else(|| format!("function {name} not found"))
    }

    fn run_action(&self, p: &Player, action: dw_core::Action) -> Result<ActionReport, String> {
        use dw_core::Action;
        match action {
            Action::AddItem { item, count } => self.add_item(self.action_component(p.backpack, p.pc, BACKPACK_CLASS)?, item, count),
            Action::UnlockMounts => self.unlock_mounts(self.action_component(p.mount, p.pawn, "DominionMountComponent")?),
            Action::UnlockRecipes => {
                let progress = self.action_component(p.progress, p.pc, "ProgressComponent")?;
                let class = self.recipe_class.ok_or("RecipeData class not found")?;
                let unlock = self.action_function(progress, "UnlockRecipes")?;
                self.unlock_assets(progress, class, &unlock, "RecipeDatas", "IsRecipeUnlocked")
            }
            Action::UnlockBuildings => self.unlock_buildings(self.action_component(p.progress, p.pc, "ProgressComponent")?),
            Action::MaxSkills => self.max_skills(self.action_component(p.skills, p.pc, "SkillComponent")?),
            Action::RevealMap | Action::TeleportToWaypoint | Action::ClearWeather | Action::GrowCrops => world::run(self, p, action),
            Action::UnlockSpells
            | Action::UnlockShrines
            | Action::MaxVendorReputation
            | Action::UnlockJournal
            | Action::ActivateKebbitBurrows => progress::run(self, p, action),
            Action::GearKit { .. } | Action::PhotoMode | Action::EnemyHealthBars => dev::run(self, p, action),
            Action::SpawnAi { .. } | Action::ClearAiNearby { .. } => spawn::run(self, p, action),
        }
    }

    fn add_item(&self, bag: u64, item: u64, count: i32) -> Result<ActionReport, String> {
        let count = count.clamp(1, 9999);
        if !self.r.is_object(item) || !self.is_instance(item, self.item_data_class) {
            return Err("ItemData has unloaded or changed type".into());
        }
        let name = self.instance_name(item).ok_or("item asset name unavailable or default object")?;
        let can_add = self.action_function(bag, "CanAddItemByData")?;
        let add = self.action_function(bag, "AddItemByData")?;
        let mut can_add = ActionCall::new(&can_add)?;
        let mut add = ActionCall::new(&add)?;
        for call in [&mut can_add, &mut add] {
            call.set("ItemData", "ObjectProperty", &item.to_le_bytes())?;
            call.set("Count", "IntProperty", &count.to_le_bytes())?;
        }
        add.set("DurabilityPercentage", "FloatProperty", &ITEM_DURABILITY.to_le_bytes())?;
        add.param("GameplayTags", "StructProperty", None)?; // The zeroed block represents empty tags.
        if !can_add.returned_bool(bag)? {
            return Err(format!("CanAddItemByData rejected {count} x {name}"));
        }
        let ok = add.returned_bool(bag)?;
        Ok(ActionReport { ok, changed: if ok { count } else { 0 }, detail: format!("AddItemByData({count} x {name}) returned {ok}") })
    }

    fn unlock_mounts(&self, mount: u64) -> Result<ActionReport, String> {
        let check = self.action_function(mount, "IsAnyMountUnlocked")?;
        let unlock = self.action_function(mount, "SetAllMountsUnlocked")?;
        let mut check = ActionCall::new(&check)?;
        let mut unlock = ActionCall::new(&unlock)?;
        unlock.set("bUnlocked", "BoolProperty", &[1])?;
        let before = check.returned_bool(mount)?;
        unlock.call(mount);
        let after = check.returned_bool(mount)?;
        Ok(ActionReport {
            ok: after,
            changed: i32::from(!before && after),
            detail: format!("IsAnyMountUnlocked {before} -> {after}"),
        })
    }

    fn unlock_buildings(&self, progress: u64) -> Result<ActionReport, String> {
        let unlock = self.action_function(progress, "UnlockBuildings")?;
        let control = self.action_function(progress, "UnlockRecipes")?;
        let offset = self.r.object_array_inner_offset(control.object, "RecipeDatas")
            .ok_or("BuildingDataRefs inner unavailable: RecipeDatas did not confirm the array inner offset")?;
        let (inner, property) = self.r.array_inner(unlock.object, "BuildingDataRefs", offset)
            .ok_or("BuildingDataRefs inner unavailable at the calibrated offset")?;
        if property.type_name == "StructProperty" {
            let (name, size) = self.r.struct_property_type(inner).unwrap_or_else(|| ("unknown".into(), property.size));
            return Err(format!("BuildingDataRefs inner=StructProperty struct={name} size={size:#x}"));
        }
        if property.type_name != "ObjectProperty" || property.size != 8 {
            return Err(format!("BuildingDataRefs inner={} size={:#x}", property.type_name, property.size));
        }
        let class = self.building_class.ok_or("BuildingPieceData class not found")?;
        let mut report = self.unlock_assets(progress, class, &unlock, "BuildingDataRefs", "IsBuildingUnlocked")?;
        report.detail = format!("BuildingDataRefs inner=ObjectProperty offset={offset:#x}, {}", report.detail);
        Ok(report)
    }

    fn unlock_assets(
        &self, progress: u64, class: u64, unlock: &FunctionInfo, array: &str, query: &str,
    ) -> Result<ActionReport, String> {
        let check = self.action_function(progress, query)?;
        // The query has a single UObject argument, even if its reflected name differs by asset type.
        let mut inputs = check.params.iter().filter(|p| p.name != "ReturnValue");
        let Some(input) = inputs.next().filter(|_| inputs.next().is_none()) else {
            return Err(format!("{query} does not take one asset"));
        };
        let mut check = ActionCall::new(&check)?;
        check.param(&input.name, "ObjectProperty", Some(8))?;
        check.param("ReturnValue", "BoolProperty", Some(1))?;
        let mut is_unlocked = |asset: u64| {
            check.set(&input.name, "ObjectProperty", &asset.to_le_bytes())?;
            check.returned_bool(progress)
        };
        let mut unlock = ActionCall::new(unlock)?;
        unlock.param(array, "ArrayProperty", Some(16))?;
        // Only what the save loader can read back: an unknown id makes the next world refuse the character.
        let saved = self.persistable(class)?;
        let mut targets = Vec::new();
        let mut skipped = 0;
        for asset in self.live_instances(class) {
            if !saved.contains(&asset) {
                skipped += 1;
            } else if !is_unlocked(asset)? {
                targets.push(asset);
            }
        }
        let requested = i32::try_from(targets.len()).map_err(|_| "too many assets to unlock")?;
        let mut changed = 0;
        if requested > 0 {
            unlock.set(array, "ArrayProperty", &array_param(targets.as_ptr() as u64, requested))?;
            unlock.call(progress);
            for asset in targets {
                if self.r.is_object(asset) && self.is_instance(asset, class) && is_unlocked(asset)? {
                    changed += 1;
                }
            }
        }
        Ok(ActionReport {
            ok: changed == requested,
            changed,
            detail: format!("{changed}/{requested} locked assets became unlocked, {skipped} left out (not saveable)"),
        })
    }

    /// The `class` assets the save loader knows: values of a `PersistenceIDToDataMap`
    /// stored under their own `PersistenceID`. Errors instead of returning nothing.
    fn persistable(&self, class: u64) -> Result<std::collections::HashSet<u64>, String> {
        let f = self.persist.as_ref().map_err(Clone::clone)?;
        let mut saved = std::collections::HashSet::new();
        for subsystem in self.live_instances(f.subsystem_class) {
            for (id, asset) in dw_core::string_object_map(&MEM, subsystem + f.map) {
                if self.r.is_object(asset) && self.is_instance(asset, class) && MEM.read_fstring(asset + f.id).as_deref() == Some(&id) {
                    saved.insert(asset);
                }
            }
        }
        if saved.is_empty() {
            return Err("no saveable assets found in PersistenceIDToDataMap; nothing unlocked".into());
        }
        Ok(saved)
    }

    fn max_skills(&self, component: u64) -> Result<ActionReport, String> {
        let f = self.skill_fields.as_ref().map_err(Clone::clone)?;
        let subsystem = self.live_instances(f.subsystem_class).next().ok_or("SkillSubsystem instance unavailable")?;
        let level = self.action_function(component, "GetSkillLevel")?;
        let needed = self.action_function(subsystem, "GetXPNeededForLevel")?;
        let notify = self.action_function(component, "OnRep_Skills")?;
        let mut level = ActionCall::new(&level)?;
        let mut needed = ActionCall::new(&needed)?;
        let mut notify = ActionCall::new(&notify)?;
        let mut get_level = |data: u64| {
            level.set("SkillData", "ObjectProperty", &data.to_le_bytes())?;
            level.returned_i32(component)
        };

        let list = component + f.list;
        let data = MEM.read_u64(list).ok_or("Skills data unavailable")?;
        let count = MEM.read_i32(list + 8).ok_or("Skills count unavailable")?;
        let capacity = MEM.read_i32(list + 12).ok_or("Skills capacity unavailable")?;
        if !(0..=1024).contains(&count) || count > capacity || (count > 0 && (data == 0 || data & 7 != 0)) {
            return Err("invalid Skills array header".into());
        }
        let end = data.checked_add(count as u64 * f.stride).ok_or("invalid Skills array range")?;
        // Use aligned words so Unreal can read the copied Skill values through the TArray header.
        let old: Vec<u64> = (data..end).step_by(8).map(|at| MEM.read_u64(at).ok_or("Skills snapshot unreadable"))
            .collect::<Result<_, _>>()?;
        notify.set("PreviousSkills", "ArrayProperty", &array_param(old.as_ptr() as u64, count))?;

        let mut changes = Vec::new();
        for i in 0..count as u64 {
            let skill_start = i * f.stride;
            let &skill = old.get(((skill_start + f.data) / 8) as usize).ok_or("SkillData outside snapshot")?;
            if !self.r.is_object(skill) || !self.r.is_a(skill, "SkillData") {
                return Err(format!("invalid SkillData in Skills[{i}]"));
            }
            let name = self.instance_name(skill).ok_or("skill asset name unavailable or default object")?;
            let max = MEM.read_i32(skill + f.max_level).filter(|&n| n > 0).ok_or("invalid SkillData.MaxLevel")?;
            let before = get_level(skill)?;
            let mut write = None;
            if before < max {
                needed.set("Level", "IntProperty", &max.to_le_bytes())?;
                let xp = needed.returned_i32(subsystem)?;
                if xp < 0 {
                    return Err(format!("GetXPNeededForLevel({max}) returned {xp} for {name}"));
                }
                write = Some((data + skill_start + f.xp, xp));
            }
            changes.push(SkillChange { data: skill, name, before, max, write });
        }

        if MEM.read_u64(list) != Some(data) || MEM.read_i32(list + 8) != Some(count) {
            return Err("Skills array changed while reading levels".into());
        }
        let mut write_failed = false;
        let mut wrote = false;
        for (at, xp) in changes.iter().filter_map(|skill| skill.write) {
            let success = crate::mem::write(at, xp);
            wrote |= success;
            write_failed |= !success;
        }
        if wrote {
            notify.call(component);
        }
        // Keep the PreviousSkills storage alive until the notification returns.
        drop(old);

        let mut changed = 0;
        let mut ok = !write_failed;
        let mut levels = Vec::new();
        for skill in changes {
            let after = get_level(skill.data)?;
            changed += i32::from(after > skill.before);
            ok &= after >= skill.max;
            levels.push(format!("{} {} -> {} (max {})", skill.name, skill.before, after, skill.max));
        }
        let detail = format!("OnRep_Skills called={wrote} write_failed={write_failed}, skills=[{}]", levels.join(", "));
        Ok(ActionReport { ok, changed, detail })
    }
}
