//! The game's own developer commands (`DominionCheatManager`) that survive in the
//! shipping build: gear presets, photo mode, enemy health bars.

use super::{ActionCall, ActionReport, BACKPACK_CLASS, Game, MEM, Player};
use crate::{log, mem};
use dw_core::{Action, Memory, MemoryExt};
use std::collections::HashSet;
use std::sync::{LazyLock, Mutex};

const MANAGER_CLASS: &str = "DominionCheatManager";

#[derive(Clone, Copy)]
struct CachedManager {
    controller: u64,
    field: u64,
    object: u64,
}

static MANAGER: Mutex<Option<CachedManager>> = Mutex::new(None);
static MANAGER_LOG: LazyLock<Mutex<HashSet<String>>> = LazyLock::new(|| Mutex::new(HashSet::new()));

fn note_manager(detail: &str) {
    if let Ok(mut noted) = MANAGER_LOG.lock() {
        if noted.insert(detail.to_owned()) {
            log::line(&format!("dev cheat manager: {detail}"));
        }
    }
}

fn live_manager(g: &Game, object: u64, controller: u64) -> bool {
    g.r.is_object(object) && g.r.is_a(object, MANAGER_CLASS) && g.r.outer_of(object) == Some(controller)
}

/// Reuse the controller's manager while its GC-visible reference still points to it.
fn cheat_manager(g: &Game, controller: u64) -> Result<u64, String> {
    if !g.r.is_object(controller) || !g.r.is_a(controller, "PlayerController") {
        return Err("local PlayerController is no longer live or has changed type".into());
    }
    let cached = MANAGER.lock().ok().and_then(|cache| *cache);
    if let Some(cached) = cached.filter(|cached| {
        cached.controller == controller && MEM.read_u64(cached.field) == Some(cached.object)
            && live_manager(g, cached.object, controller)
    }) {
        return Ok(cached.object);
    }

    let class = g.r.class_of(controller).ok_or("local PlayerController class unavailable")?;
    let property = g.r.find_property(class, "CheatManager").ok_or("PlayerController.CheatManager not found")?;
    if property.type_name != "ObjectProperty" || property.size != 8 || property.offset <= 0 || property.offset % 8 != 0 {
        return Err("PlayerController.CheatManager is not an aligned 8-byte ObjectProperty".into());
    }
    let field = controller + property.offset as u64;
    let existing = MEM.read_u64(field).ok_or("PlayerController.CheatManager could not be read")?;
    let object = if live_manager(g, existing, controller) {
        note_manager("found existing DominionCheatManager in PlayerController.CheatManager");
        existing
    } else {
        let object = spawn_manager(g, controller)?;
        if !g.r.is_object(controller) {
            return Err("local PlayerController became invalid during GameplayStatics.SpawnObject".into());
        }
        if !mem::write(field, object) {
            return Err("could not store spawned DominionCheatManager in PlayerController.CheatManager".into());
        }
        note_manager("created DominionCheatManager via GameplayStatics.SpawnObject and stored it in PlayerController.CheatManager");
        object
    };
    if let Ok(mut cache) = MANAGER.lock() {
        *cache = Some(CachedManager { controller, field, object });
    }
    Ok(object)
}

fn spawn_manager(g: &Game, controller: u64) -> Result<u64, String> {
    let class = g.r.find_type(MANAGER_CLASS).filter(|&c| g.r.is_object(c) && g.r.is_a(c, "Class"))
        .ok_or("DominionCheatManager UClass not found")?;
    let count = g.r.object_count().ok_or("object array unavailable while finding Default__GameplayStatics")?;
    let library = (0..count).filter_map(|i| g.r.object_at(i)).find(|&o| {
        g.r.object_name(o).as_deref() == Some("Default__GameplayStatics")
            && g.r.is_object(o) && g.r.is_a(o, "GameplayStatics")
    }).ok_or("live Default__GameplayStatics not found")?;
    let spawn = g.action_function(library, "SpawnObject")?;
    if spawn.params.len() != 3 {
        return Err("GameplayStatics.SpawnObject has an unexpected parameter count".into());
    }
    let mut call = ActionCall::new(&spawn)?;
    call.set("ObjectClass", "ClassProperty", &class.to_le_bytes())?;
    call.set("Outer", "ObjectProperty", &controller.to_le_bytes())?;
    let object = u64::from_le_bytes(call.returned(library, "ObjectProperty")?);
    if !live_manager(g, object, controller) {
        return Err("GameplayStatics.SpawnObject did not return a live DominionCheatManager owned by the local PlayerController".into());
    }
    Ok(object)
}

/// `domGetGearPreset` resolves `CheatManagerDeveloperSettings.GearPresets[tier - 1]`, a
/// soft reference to an item table, without loading it: unloaded, the command silently
/// does nothing. Load it first through `KismetSystemLibrary.LoadAsset_Blocking`.
fn load_gear_preset(g: &Game, tier: u8) -> Result<(String, u64), String> {
    const SOFT_REF: usize = 0x28;
    let default = |name: &str| {
        let count = g.r.object_count().ok_or("object array unavailable")?;
        (0..count).filter_map(|i| g.r.object_at(i)).find(|&o| g.r.object_name(o).as_deref() == Some(name))
            .ok_or_else(|| format!("{name} not found"))
    };
    let settings = default("Default__CheatManagerDeveloperSettings")?;
    let class = g.r.class_of(settings).ok_or("CheatManagerDeveloperSettings class unavailable")?;
    let list = g.r.find_property(class, "GearPresets").filter(|p| p.type_name == "ArrayProperty" && p.size == 16)
        .ok_or("CheatManagerDeveloperSettings.GearPresets not found")?;
    let at = settings + list.offset as u64;
    let (data, num) = (MEM.read_u64(at).ok_or("GearPresets unreadable")?, MEM.read_i32(at + 8).ok_or("GearPresets unreadable")?);
    if !(0..=64).contains(&num) || (num > 0 && data == 0) {
        return Err("GearPresets has an invalid header".into());
    }
    if i32::from(tier) > num {
        return Err(format!("this build has {num} gear presets, none for tier {tier}"));
    }
    let mut soft = [0u8; SOFT_REF];
    if !MEM.read(data + u64::from(tier - 1) * SOFT_REF as u64, &mut soft) {
        return Err(format!("GearPresets[{}] unreadable", tier - 1));
    }
    let library = default("Default__KismetSystemLibrary")?;
    let load = g.action_function(library, "LoadAsset_Blocking")?;
    let mut call = ActionCall::new(&load)?;
    call.set("Asset", "SoftObjectProperty", &soft)?;
    let table = u64::from_le_bytes(call.returned(library, "ObjectProperty")?);
    if !g.r.is_object(table) {
        return Err(format!("GearPresets[{}] did not load (asset missing from this build?)", tier - 1));
    }
    Ok((g.r.object_name(table).unwrap_or_default(), table))
}

/// `domGearTierN` runs but hands out nothing in this shipping build, so the kit is
/// delivered here: every `CheatItemDataContainer` row of the preset table goes through
/// the trainer's own `add_item`. `UDataTable` keeps `RowStruct` at +0x28 and
/// `RowMap: TMap<FName, uint8*>` at +0x30; the first is checked against the row struct
/// before the second is trusted.
fn deliver_preset(g: &Game, p: &Player, table: u64) -> Result<(i32, Vec<String>), String> {
    const ROW_STRUCT: u64 = 0x28;
    const ROW_MAP: u64 = 0x30;
    // Set element: FName key (8), row pointer (8), HashNextId and HashIndex (4 + 4).
    const STRIDE: u64 = 24;
    let row_type = g.r.find_type("CheatItemDataContainer").ok_or("CheatItemDataContainer not found")?;
    if MEM.read_u64(table + ROW_STRUCT) != Some(row_type) {
        return Err("preset table layout unexpected: RowStruct is not CheatItemDataContainer".into());
    }
    let field = |name: &str, ty: &str| g.r.find_property(row_type, name).filter(|f| f.type_name == ty && f.offset >= 0)
        .map(|f| f.offset as u64).ok_or_else(|| format!("CheatItemDataContainer.{name} not found"));
    let (item_at, count_at) = (field("ItemData", "ObjectProperty")?, field("Count", "IntProperty")?);
    let (data, num) = (MEM.read_u64(table + ROW_MAP).unwrap_or(0), MEM.read_i32(table + ROW_MAP + 8).unwrap_or(-1));
    if !(1..=256).contains(&num) || data == 0 {
        return Err(format!("preset table has {num} rows"));
    }
    let bag = g.action_component(p.backpack, p.pc, BACKPACK_CLASS)?;
    let (mut added, mut notes) = (0, Vec::new());
    for i in 0..num as u64 {
        // limit: free slots of the sparse row map fail these checks and are skipped.
        let Some(row) = MEM.read_u64(data + i * STRIDE + 8).filter(|&r| r != 0) else { continue };
        let (Some(item), Some(count)) = (MEM.read_u64(row + item_at), MEM.read_i32(row + count_at)) else { continue };
        if !g.r.is_object(item) || !g.is_instance(item, g.item_data_class) || !(1..=9999).contains(&count) {
            continue;
        }
        match g.add_item(bag, item, count) {
            Ok(r) if r.ok => added += r.changed,
            Ok(r) => notes.push(r.detail),
            Err(e) => notes.push(e),
        }
    }
    Ok((added, notes))
}

/// Runs [`Action::GearKit`], [`Action::PhotoMode`] and [`Action::EnemyHealthBars`].
pub(super) fn run(g: &Game, p: &Player, action: Action) -> Result<ActionReport, String> {
    let name = match action {
        Action::GearKit { tier: tier @ 1..=10 } => {
            let (preset, table) = load_gear_preset(g, tier)?;
            let (added, notes) = deliver_preset(g, p, table)?;
            let failed = if notes.is_empty() { String::new() } else { format!("; not added: {}", notes.join("; ")) };
            return Ok(ActionReport { ok: added > 0, changed: added, detail: format!("preset {preset}: {added} items added{failed}") });
        }
        Action::GearKit { tier } => return Err(format!("invalid gear tier {tier}, expected 1..=10")),
        Action::PhotoMode => "domTogglePhotoMode",
        Action::EnemyHealthBars => "domToggleEnemyHealthVisibility",
        _ => return Err(format!("unsupported developer action {action:?}")),
    };
    let manager = cheat_manager(g, p.pc).map_err(|reason| {
        note_manager(&format!("failed: {reason}"));
        reason
    })?;
    let function = g.action_function(manager, name)?;
    if !function.params.is_empty() {
        return Err(format!("{MANAGER_CLASS}.{name} unexpectedly takes parameters"));
    }
    ActionCall::new(&function)?.call(manager);
    Ok(ActionReport { ok: true, changed: 0, detail: format!("called {MANAGER_CLASS}.{name} (resulting state unmeasured)") })
}
