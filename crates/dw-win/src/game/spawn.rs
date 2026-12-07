//! Spawn tab: spawn creatures, clear the ones nearby, stop the world spawning them,
//! and keep saved zones free of monsters.
//!
//! CONTRACT (fixed by the lead; the bodies are the worker's):
//! - `catalog` runs on the background thread every 20 s and fills [`ai_classes`].
//! - `pass` runs on the game thread 4x a second while the player is in a world.
//! - `run` runs [`Action::SpawnAi`] and [`Action::ClearAiNearby`] on the game thread.
//! - [`ai_classes`] and [`player_position`] are read by the panel thread.

use super::{ActionCall, ActionReport, GAME, Game, MEM, Player};
use crate::log;
use dw_core::spawn::{LEVELS, MAX_SPAWN_COUNT, RADIUS_M, UNITS_PER_METRE};
use dw_core::{Action, AiEntry, FunctionInfo, Memory, MemoryExt, Toggles, Zone};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

static AI_CLASSES: Mutex<Vec<AiEntry>> = Mutex::new(Vec::new());
static PLAYER_POS: Mutex<Option<[f64; 3]>> = Mutex::new(None);
static POSITION_PAWN: Mutex<u64> = Mutex::new(0);
static CATALOG: Mutex<Option<Arc<Catalog>>> = Mutex::new(None);
static STATE: LazyLock<Mutex<State>> = LazyLock::new(|| Mutex::new(State::default()));

const AI: &str = "DominionAICharacter";
const DIRECTOR: &str = "AiDirector";
const FACTORY: &str = "AsyncAction_DomSpawnAI";
const SPAWN: &str = "AsyncDomSpawnAIAtLocation";
const LOCATION: &str = "K2_GetActorLocation";
const DESTROY: &str = "K2_DestroyActor";
const DEBUG_FLAG: &str = "bCanBeSpawnedByDebugMenu";

#[derive(Default)]
struct Catalog {
    ai: Option<u64>,
    director: Option<u64>,
    factory: Option<u64>,
    validity: Option<Result<Validity, String>>,
    actors: Vec<u64>,
    directors: Vec<(i32, u64)>,
    flag_skipped: usize,
    flag_unreadable: usize,
}

#[derive(Default)]
struct State {
    location: Option<FunctionInfo>,
    world: Option<u64>,
    director: Option<Director>,
    last_sweep: Option<Instant>,
    scan: ActorScan,
    seeded: Option<Arc<Catalog>>,
    actors: HashSet<u64>,
    removed: HashSet<String>,
    notes: HashSet<String>,
}

impl State {
    fn note(&mut self, key: impl Into<String>, detail: impl FnOnce() -> String) {
        if self.notes.insert(key.into()) {
            log::line(&detail());
        }
    }
}

struct Director {
    object: u64,
    index: i32,
    original: Option<bool>,
    enforced: bool,
    reapplied: bool,
}

impl Director {
    fn new(index: i32, object: u64) -> Self {
        Self { object, index, original: None, enforced: false, reapplied: false }
    }
}

// A class is classified once per circuit. Addresses are only candidates until revalidated.
#[derive(Default)]
struct ActorScan {
    cursor: i32,
    kinds: HashMap<u64, ActorKind>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ActorKind { Other, Ai, Director }

fn raw_class(g: &Game, object: u64) -> Option<u64> {
    MEM.read_u64(object.checked_add(g.r.layout.uobject_class)?).filter(|&c| c != 0)
}

impl ActorScan {
    fn kind(&mut self, g: &Game, object: u64, catalog: &Catalog) -> ActorKind {
        let Some(class) = raw_class(g, object) else { return ActorKind::Other };
        self.kind_for_class(g, object, class, catalog)
    }

    fn kind_for_class(&mut self, g: &Game, object: u64, class: u64, catalog: &Catalog) -> ActorKind {
        *self.kinds.entry(class).or_insert_with(|| {
            if catalog.ai.is_some_and(|ai| g.is_instance(object, ai)) {
                ActorKind::Ai
            } else if catalog.director.is_some_and(|director| g.is_instance(object, director)) {
                ActorKind::Director
            } else {
                ActorKind::Other
            }
        })
    }
}

fn current_catalog() -> Result<Arc<Catalog>, String> {
    CATALOG.lock().map_err(|_| "spawn catalog lock poisoned")?.clone()
        .ok_or_else(|| "background spawn catalog has not loaded yet".into())
}

/// Creatures the panel can spawn, sorted by label. Panel thread.
pub fn ai_classes() -> Vec<AiEntry> {
    AI_CLASSES.lock().map(|v| v.clone()).unwrap_or_default()
}

/// The player's world position (centimetres) as of the last game tick; `None` outside a world.
pub fn player_position() -> Option<[f64; 3]> {
    let (_, current) = GAME.get()?.controller_and_pawn()?;
    let pos = PLAYER_POS.lock().ok()?;
    let pawn = *POSITION_PAWN.lock().ok()?;
    if current == pawn { *pos } else { None }
}

/// Background thread, every 20 s.
pub(super) fn catalog(g: &Game) {
    let Some(count) = g.r.object_count() else { return };
    let mut next = Catalog { ai: g.r.find_type(AI), director: g.r.find_type(DIRECTOR), ..Catalog::default() };
    let factory = g.r.find_type(FACTORY);
    let kismet = g.r.find_type("KismetSystemLibrary");
    let mut kismet_default = None;
    let flag = next.ai.and_then(|ai| debug_flag(g, ai));
    let mut scan = ActorScan::default();
    let mut classes = Vec::new();
    for index in 0..count {
        let Some(object) = g.r.object_at(index) else { continue };
        let Some(class) = raw_class(g, object) else { continue };
        if Some(class) == factory && is_default(g, object, class, FACTORY) {
            next.factory = Some(object);
        }
        if Some(class) == kismet && is_default(g, object, class, "KismetSystemLibrary") {
            kismet_default = Some(object);
        }
        match scan.kind_for_class(g, object, class, &next) {
            ActorKind::Director => {
                next.directors.push((index, object));
                continue;
            }
            ActorKind::Ai => {}
            ActorKind::Other => continue,
        }
        let Some(object_name) = g.r.object_name(object) else { continue };
        let Some(default_name) = object_name.strip_prefix("Default__") else {
            next.actors.push(object);
            continue;
        };
        // Publish the exact class of a live CDO, excluding the native base.
        if next.ai == Some(class) || !g.r.is_object(object) || !g.r.is_a(class, "Class")
            || g.r.object_name(class).as_deref() != Some(default_name) {
            continue;
        }
        let name = default_name.to_owned();
        match flag.and_then(|(offset, mask)| MEM.read_u8(object.checked_add(offset)?).map(|b| b & mask != 0)) {
            Some(true) => classes.push(AiEntry { class, name }),
            Some(false) => next.flag_skipped += 1,
            // An unreadable flag lists the class anyway: a longer list beats an empty one.
            None => {
                next.flag_unreadable += 1;
                classes.push(AiEntry { class, name });
            }
        }
    }
    classes.sort_by_cached_key(|entry| (entry.label(), entry.name.clone(), entry.class));
    classes.dedup();
    next.validity = kismet_default.map(|object| Validity::from_library(g, object));
    let (Ok(mut old), Ok(mut entries)) = (CATALOG.lock(), AI_CLASSES.lock()) else { return };
    let changed = *entries != classes || old.as_ref().is_none_or(|c| {
        c.flag_skipped != next.flag_skipped || c.flag_unreadable != next.flag_unreadable
    });
    let summary = (classes.len(), next.flag_skipped, next.flag_unreadable);
    *entries = classes;
    *old = Some(Arc::new(next));
    drop(entries);
    drop(old);
    if changed {
        let (count, skipped, unreadable) = summary;
        log::line(&format!("spawn catalog: {count} classes, {skipped} skipped by debug flag, {unreadable} with unreadable debug flag"));
    }
}

fn is_default(g: &Game, object: u64, class: u64, name: &str) -> bool {
    g.r.is_object(object) && g.r.class_of(object) == Some(class)
        && g.r.object_name(object).is_some_and(|n| n.strip_prefix("Default__") == Some(name))
}

fn debug_flag(g: &Game, ai: u64) -> Option<(u64, u8)> {
    let prop = g.r.find_property(ai, DEBUG_FLAG)?;
    if prop.type_name != "BoolProperty" || prop.size != 1 || prop.offset <= 0 {
        return None;
    }
    let l = &g.r.layout;
    let mut field = MEM.read_u64(ai + l.ustruct_child_properties)?;
    // limit: the reflection walker also caps a UStruct's FField list at 4096 entries.
    for _ in 0..4096 {
        if field == 0 {
            break;
        }
        let at = field.checked_add(l.ffield_name)?;
        if g.r.name(MEM.read_u32(at)?, MEM.read_u32(at + 4)?).as_deref() == Some(DEBUG_FLAG) {
            // FBoolProperty payload follows Offset_Internal, RepNotifyFunc and four links.
            let mut data = [0; 4];
            MEM.read(field.checked_add(l.fproperty_offset + 4 + 8 + 4 * 8)?, &mut data).then_some(())?;
            let [size, byte, mask, field_mask] = data;
            return (size == 1 && byte == 0 && mask.is_power_of_two()
                && (field_mask == mask || (field_mask == u8::MAX && mask == 1))).then_some((prop.offset as u64, mask));
        }
        field = MEM.read_u64(field.checked_add(l.ffield_next)?)?;
    }
    None
}

fn local_world(g: &Game) -> Option<u64> {
    g.ptr(g.ptr(g.engine, g.off.viewport)?, g.off.world)
}

fn in_world(g: &Game, object: u64, world: u64) -> bool {
    let mut outer = object;
    // limit: actors are outered to a level; allow up to eight outers, as in world.rs.
    for _ in 0..8 {
        let Some(next) = g.r.outer_of(outer) else { return false };
        if next == world {
            return true;
        }
        outer = next;
    }
    false
}

fn native(function: FunctionInfo) -> Result<FunctionInfo, String> {
    if function.native.is_none() {
        return Err(format!("{} has no native implementation", function.name));
    }
    Ok(function)
}

fn actor_function(g: &Game, pawn: u64, name: &str) -> Result<FunctionInfo, String> {
    let mut class = g.r.class_of(pawn);
    // limit: matches Game::is_instance's 32-class ancestry ceiling.
    for _ in 0..32 {
        let Some(c) = class.filter(|&c| g.r.is_object(c)) else { break };
        if g.r.object_name(c).as_deref() == Some("Actor") {
            return native(g.r.find_function(c, name).ok_or_else(|| format!("Actor.{name} not found"))?);
        }
        class = g.r.super_of(c);
    }
    Err("Actor ancestor of local pawn is unavailable".into())
}

fn call_on<'a>(g: &Game, object: u64, function: &'a FunctionInfo) -> Result<ActionCall<'a>, String> {
    if !g.r.is_object(object) || !g.r.is_object(function.object) {
        return Err(format!("{} target or function expired", function.name));
    }
    ActionCall::new(function)
}

fn expect_params(function: &FunctionInfo, count: usize) -> Result<(), String> {
    if function.params.len() != count {
        return Err(format!("{} has {} reflected parameters, expected {count}", function.name, function.params.len()));
    }
    Ok(())
}

fn vector(g: &Game, object: u64, function: &FunctionInfo) -> Result<[f64; 3], String> {
    expect_params(function, 1)?;
    let bytes = call_on(g, object, function)?.returned::<24>(object, "StructProperty")?;
    let (parts, _) = bytes.as_chunks::<8>();
    let [x, y, z] = parts else { return Err(format!("{} returned an invalid vector", function.name)) };
    let xyz = [*x, *y, *z].map(f64::from_le_bytes);
    if xyz.iter().any(|v| !v.is_finite()) {
        return Err(format!("{} returned non-finite coordinates", function.name));
    }
    Ok(xyz)
}

fn vector_bytes(xyz: [f64; 3]) -> [u8; 24] {
    let mut bytes = [0; 24];
    for (slot, value) in bytes.as_chunks_mut::<8>().0.iter_mut().zip(xyz) {
        *slot = value.to_le_bytes();
    }
    bytes
}

fn pawn_location(g: &Game, p: &Player, location: &mut Option<FunctionInfo>) -> Result<[f64; 3], String> {
    if location.as_ref().is_none_or(|f| !g.r.is_object(f.object)) {
        *location = Some(actor_function(g, p.pawn, LOCATION)?);
    }
    vector(g, p.pawn, location.as_ref().ok_or("pawn location function unavailable")?)
}

struct Validity {
    library: u64,
    function: FunctionInfo,
}

impl Validity {
    fn from_library(g: &Game, library: u64) -> Result<Self, String> {
        let function = native(g.action_function(library, "IsValid")?)?;
        expect_params(&function, 2)?;
        Ok(Self { library, function })
    }

    fn cached(catalog: &Catalog) -> Result<&Self, String> {
        catalog.validity.as_ref().ok_or("live Default__KismetSystemLibrary unavailable")?
            .as_ref().map_err(Clone::clone)
    }

    fn check(&self, g: &Game, object: u64) -> Result<bool, String> {
        if !g.r.is_object(object) {
            return Ok(false);
        }
        let mut call = call_on(g, self.library, &self.function)?;
        let input = self.function.params.iter().find(|p| p.type_name == "ObjectProperty" && p.name != "ReturnValue")
            .ok_or("KismetSystemLibrary.IsValid object parameter unavailable")?;
        call.set(&input.name, "ObjectProperty", &object.to_le_bytes())?;
        call.returned_bool(self.library)
    }
}

fn dynamic_enabled(g: &Game, object: u64) -> Result<bool, String> {
    let query = native(g.action_function(object, "IsDynamicSpawningEnabled")?)?;
    expect_params(&query, 1)?;
    call_on(g, object, &query)?.returned_bool(object)
}

fn set_dynamic(g: &Game, object: u64, on: bool) -> Result<(), String> {
    let setter = native(g.action_function(object, "EnableDynamicSpawn")?)?;
    expect_params(&setter, 1)?;
    let param = setter.params.first().filter(|p| p.name != "ReturnValue")
        .ok_or("AiDirector.EnableDynamicSpawn boolean input unavailable")?;
    let mut call = call_on(g, object, &setter)?;
    call.set(&param.name, "BoolProperty", &[u8::from(on)])?;
    call.call(object);
    if dynamic_enabled(g, object)? != on {
        return Err(format!("AiDirector.EnableDynamicSpawn({on}) did not change the reported state"));
    }
    Ok(())
}

impl Director {
    fn update(&mut self, g: &Game, on: bool) -> Result<(), String> {
        if on {
            let enabled = dynamic_enabled(g, self.object)?;
            let original = *self.original.get_or_insert(enabled);
            if !self.enforced || enabled {
                set_dynamic(g, self.object, false)?;
                if !self.enforced {
                    self.enforced = true;
                    log::line(&format!("spawn director: disabled dynamic spawning on {:#x} (original={original})", self.object));
                } else if !self.reapplied {
                    self.reapplied = true;
                    log::line(&format!("spawn director: dynamic spawning re-enabled by game on {:#x}; disabled again", self.object));
                }
            }
        } else if let Some(original) = self.original {
            set_dynamic(g, self.object, original)?;
            log::line(&format!("spawn director: restored dynamic spawning to {original} on {:#x}", self.object));
            self.original = None;
            self.enforced = false;
            self.reapplied = false;
        }
        Ok(())
    }
}

fn local_actor(g: &Game, object: u64, class: u64, world: u64) -> bool {
    g.r.is_object(object) && g.is_instance(object, class) && in_world(g, object, world)
        && g.instance_name(object).is_some()
}

fn scan_actors(g: &Game, state: &mut State, catalog: &Catalog, world: u64, collect_ai: bool, find_director: bool,
    validity: &Validity) -> Result<(), String> {
    let count = g.r.object_count().ok_or("object array unavailable during spawn actor scan")?;
    let scan = &mut state.scan;
    if scan.cursor >= count {
        scan.cursor = 0;
        scan.kinds.clear();
    }
    // limit: inspect at most 20,000 slots or roughly 3 ms per tick; new actors can wait for a full circuit.
    let started = Instant::now();
    let end = count.min(scan.cursor + 20_000);
    let mut find_director = find_director;
    while scan.cursor < end && (scan.cursor % 64 != 0 || started.elapsed() < Duration::from_millis(3)) {
        let index = scan.cursor;
        scan.cursor += 1;
        let Some(object) = g.r.object_at(index) else { continue };
        match scan.kind(g, object, catalog) {
            ActorKind::Ai if collect_ai && in_world(g, object, world) => {
                state.actors.insert(object);
            }
            ActorKind::Director if find_director && catalog.director.is_some_and(|c| local_actor(g, object, c, world))
                && validity.check(g, object)? => {
                state.director = Some(Director::new(index, object));
                find_director = false;
                if !collect_ai {
                    break;
                }
            }
            _ => {}
        }
    }
    Ok(())
}

fn protected_class(name: &str) -> bool {
    ["Mount", "Npc", "NPC", "Vendor", "Companion", "Pet", "Follower"].iter().any(|part| name.contains(part))
}

struct Removal<'a> {
    class: u64,
    world: u64,
    pawn: u64,
    valid: &'a Validity,
    location: &'a FunctionInfo,
    destroy: FunctionInfo,
}

impl Removal<'_> {
    fn apply(&self, g: &Game, object: u64, inside: &impl Fn([f64; 3]) -> bool,
        removed: &mut HashSet<String>) -> Result<(bool, bool), String> {
        if object == self.pawn || !local_actor(g, object, self.class, self.world) {
            return Ok((false, false));
        }
        let name = g.r.class_of(object).and_then(|c| g.r.object_name(c))
            .ok_or_else(|| format!("AI actor {object:#x} class name unreadable"))?;
        if protected_class(&name) || !self.valid.check(g, object)? {
            return Ok((false, false));
        }
        if !inside(vector(g, object, self.location)?) {
            return Ok((true, false));
        }
        if g.controller_and_pawn().is_none_or(|(_, pawn)| pawn != self.pawn) || local_world(g) != Some(self.world) {
            return Err("local world or pawn changed during AI removal".into());
        }
        call_on(g, object, &self.destroy)?.call(object);
        if self.valid.check(g, object)? {
            return Err(format!("Actor.K2_DestroyActor did not mark {name} ({object:#x}) for destruction"));
        }
        if removed.insert(name.clone()) {
            log::line(&format!("spawn removal: destroyed class {name}"));
        }
        Ok((false, true))
    }
}

fn removal<'a>(g: &Game, p: &Player, catalog: &Catalog, world: u64, valid: &'a Validity, location: &'a FunctionInfo)
    -> Result<Removal<'a>, String> {
    let class = catalog.ai.filter(|&c| g.r.is_object(c)).ok_or("DominionAICharacter UClass unavailable")?;
    let destroy = actor_function(g, p.pawn, DESTROY)?;
    expect_params(&destroy, 0)?;
    Ok(Removal { class, world, pawn: p.pawn, valid, location, destroy })
}

fn active_pass(g: &Game, p: &Player, t: &Toggles, state: &mut State, world: u64, zones: &[Zone]) -> Result<(), String> {
    let catalog = current_catalog()?;
    let valid = Validity::cached(&catalog)?;
    if !zones.is_empty() && state.seeded.as_ref().is_none_or(|old| !Arc::ptr_eq(old, &catalog)) {
        state.actors.extend(catalog.actors.iter().copied().filter(|&object| in_world(g, object, world)));
        state.seeded = Some(Arc::clone(&catalog));
        state.scan.kinds.clear();
    }
    if let Some(director) = &state.director {
        let same = g.r.object_at(director.index) == Some(director.object)
            && catalog.director.is_some_and(|c| local_actor(g, director.object, c, world));
        if !same || !valid.check(g, director.object)? {
            state.director = None;
        }
    }
    if t.no_wild_spawns && state.director.is_none() {
        for &(index, object) in &catalog.directors {
            if g.r.object_at(index) == Some(object)
                && catalog.director.is_some_and(|c| local_actor(g, object, c, world)) && valid.check(g, object)? {
                state.director = Some(Director::new(index, object));
                break;
            }
        }
    }
    if t.no_wild_spawns && catalog.director.is_none() {
        state.note("director class", || "spawn director: AiDirector UClass unavailable".into());
    }
    let find_director = t.no_wild_spawns && state.director.is_none() && catalog.director.is_some();
    if !zones.is_empty() || find_director {
        scan_actors(g, state, &catalog, world, !zones.is_empty(), find_director, valid)?;
    }
    if let Some(director) = &mut state.director {
        if let Err(e) = director.update(g, t.no_wild_spawns) {
            state.note(format!("director {e}"), || format!("spawn director: {e}"));
        }
    }
    let now = Instant::now();
    if zones.is_empty() || state.last_sweep.is_some_and(|at| now.duration_since(at) < Duration::from_secs(1)) {
        return Ok(());
    }
    state.last_sweep = Some(now);
    let location = state.location.as_ref().ok_or("Actor.K2_GetActorLocation unavailable")?;
    let removal = removal(g, p, &catalog, world, valid, location)?;
    let mut changed = 0;
    let mut errors = HashSet::new();
    state.actors.retain(|&object| match removal.apply(g, object, &|xyz| zones.iter().any(|z| z.contains(xyz)), &mut state.removed) {
        Ok((keep, destroyed)) => {
            changed += i32::from(destroyed);
            keep
        }
        Err(e) => {
            errors.insert(e);
            true
        }
    });
    if changed > 0 {
        log::line(&format!("spawn safe zones: destroyed {changed} AI"));
    }
    for e in errors {
        state.note(format!("zones {e}"), || format!("spawn safe zones: {e}"));
    }
    Ok(())
}

/// Game thread, 4x a second.
pub(super) fn pass(g: &Game, p: &Player, t: &Toggles) {
    let Ok(mut state) = STATE.lock() else { return };
    let pos = match pawn_location(g, p, &mut state.location) {
        Ok(pos) => {
            state.note("position", || format!("spawn player position: recording pawn location in centimetres ({pos:?})"));
            Some(pos)
        }
        Err(e) => {
            state.note(format!("position {e}"), || format!("spawn player position: {e}"));
            None
        }
    };
    if let (Ok(mut stored), Ok(mut pawn)) = (PLAYER_POS.lock(), POSITION_PAWN.lock()) {
        *stored = pos;
        *pawn = p.pawn;
    }
    let world = local_world(g);
    if world != state.world {
        state.world = world;
        state.director = None;
        state.scan = ActorScan::default();
        state.seeded = None;
        state.actors.clear();
    }
    let zones = if t.safe_zones { crate::settings::zones() } else { Vec::new() };
    if zones.is_empty() {
        state.seeded = None;
        state.actors.clear();
    }
    if !t.no_wild_spawns && state.director.as_ref().is_none_or(|director| director.original.is_none()) {
        state.director = None;
        if zones.is_empty() {
            state.scan = ActorScan::default();
            return;
        }
    }
    if let Some(world) = world {
        if let Err(e) = active_pass(g, p, t, &mut state, world, &zones) {
            state.note(format!("pass {e}"), || format!("spawn pass: {e}"));
        }
    }
}

fn soft_class_bytes(package: [u8; 8], asset: [u8; 8]) -> [u8; 40] {
    let mut bytes = [0; 40];
    bytes[8..16].copy_from_slice(&package);
    bytes[16..24].copy_from_slice(&asset);
    bytes
}

fn soft_class(g: &Game, class: u64) -> Result<[u8; 40], String> {
    let l = &g.r.layout;
    let mut outer = class;
    // limit: use the reflection path walker's 64-object ceiling for the package chain.
    for _ in 0..64 {
        let next = MEM.read_u64(outer + l.uobject_outer).ok_or("AI class outer chain unreadable")?;
        if next == 0 {
            if outer == class || !g.r.is_a(outer, "Package") {
                return Err("AI class has no top-level UPackage".into());
            }
            let (mut package, mut asset) = ([0; 8], [0; 8]);
            if !MEM.read(outer + l.uobject_name, &mut package) || !MEM.read(class + l.uobject_name, &mut asset) {
                return Err("AI class or package FName unreadable".into());
            }
            // The reflection reader does not expose the object's serial number.
            return Ok(soft_class_bytes(package, asset));
        }
        if !g.r.is_object(next) {
            return Err("AI class outer chain contains an expired object".into());
        }
        outer = next;
    }
    Err("AI class outer chain did not reach its package within 64 objects".into())
}

fn spawn_ai(g: &Game, p: &Player, location: [f64; 3], class: u64, count: u8, level: i32) -> Result<ActionReport, String> {
    let catalog = current_catalog()?;
    let name = AI_CLASSES.lock().map_err(|_| "AI classes lock poisoned")?.iter()
        .find(|entry| entry.class == class).map(|entry| entry.name.clone()).ok_or("AI class is absent from the current catalog")?;
    if !g.r.is_object(class) || !g.r.is_a(class, "Class") || g.r.object_name(class).as_deref() != Some(&name) {
        return Err(format!("catalogued AI UClass {name} ({class:#x}) expired or changed"));
    }
    let factory = catalog.factory.filter(|&o| g.r.is_object(o) && g.r.is_a(o, FACTORY)
        && g.r.object_name(o).as_deref() == Some("Default__AsyncAction_DomSpawnAI"))
        .ok_or("live Default__AsyncAction_DomSpawnAI unavailable")?;
    let valid = Validity::cached(&catalog)?;
    if !valid.check(g, class)? {
        return Err(format!("catalogued AI UClass {name} ({class:#x}) is pending destruction"));
    }
    let spawn = native(g.action_function(factory, SPAWN)?)?;
    expect_params(&spawn, 8)?;
    let activate = native(g.action_function(factory, "Activate")?)?;
    expect_params(&activate, 0)?;
    let rotation = actor_function(g, p.pawn, "K2_GetActorRotation")?;
    let forward = actor_function(g, p.pawn, "GetActorForwardVector")?;
    let [_, yaw, _] = vector(g, p.pawn, &rotation)?;
    let [fx, fy, _] = vector(g, p.pawn, &forward)?;
    let length = fx.hypot(fy);
    let (fx, fy) = if length > 1e-6 { (fx / length, fy / length) } else {
        let (sin, cos) = yaw.to_radians().sin_cos();
        (cos, sin)
    };
    let count = count.clamp(1, MAX_SPAWN_COUNT);
    let level = level.clamp(*LEVELS.start(), *LEVELS.end());
    let mut call = call_on(g, factory, &spawn)?;
    for param in ["WorldContextObject", "PlayerInstigator", "NavMeshOriginActor"] {
        call.set(param, "ObjectProperty", &p.pawn.to_le_bytes())?;
    }
    call.set("Rotation", "StructProperty", &vector_bytes([0.0, (yaw.rem_euclid(360.0) + 180.0).rem_euclid(360.0), 0.0]))?;
    call.set("AIClass", "SoftClassProperty", &soft_class(g, class)?)?;
    call.set("PowerLevel", "IntProperty", &level.to_le_bytes())?;
    let [x, y, z] = location;
    let mut changed = 0;
    let mut errors = Vec::new();
    for i in 0..count {
        let result = (|| {
            if g.controller_and_pawn() != Some((p.pc, p.pawn)) || !valid.check(g, p.pawn)? {
                return Err("local pawn changed or expired during spawning".into());
            }
            if !g.r.is_object(factory) || !g.r.is_object(spawn.object) || !g.r.is_object(class) {
                return Err("AI class, spawn factory or function expired".into());
            }
            let ahead = 4.0 * UNITS_PER_METRE;
            let side = f64::from(i) * 1.5 * UNITS_PER_METRE;
            let origin = [x + fx * ahead - fy * side, y + fy * ahead + fx * side, z];
            call.set("Origin", "StructProperty", &vector_bytes(origin))?;
            let object = u64::from_le_bytes(call.returned(factory, "ObjectProperty")?);
            let live = valid.check(g, object);
            log::line(&format!("spawn {SPAWN}: returned action {object:#x}, live={}", matches!(live, Ok(true))));
            if !live? || !g.r.is_a(object, FACTORY) {
                return Err(format!("{SPAWN} returned no live {FACTORY} ({object:#x})"));
            }
            call_on(g, object, &activate)?.call(object);
            log::line(&format!("spawn Activate: called on {object:#x} for {name} at power level {level}"));
            Ok(())
        })();
        match result {
            Ok(()) => changed += 1,
            Err(e) => errors.push(format!("creature {}: {e}", i + 1)),
        }
    }
    action_report("async spawn actions activated", changed, errors)
}

fn action_report(effect: &str, changed: i32, errors: Vec<String>) -> Result<ActionReport, String> {
    let detail = format!("{changed} {effect}");
    if errors.is_empty() {
        return Ok(ActionReport { ok: true, changed, detail });
    }
    Err(format!("{detail} before or alongside errors. {}", errors.join(". ")))
}

fn clear_nearby(g: &Game, p: &Player, state: &mut State, center: [f64; 3], radius_m: u16) -> Result<ActionReport, String> {
    let catalog = current_catalog()?;
    let valid = Validity::cached(&catalog)?;
    let world = local_world(g).ok_or("live viewport world unavailable")?;
    let location = state.location.as_ref().ok_or("Actor.K2_GetActorLocation unavailable")?;
    let removal = removal(g, p, &catalog, world, valid, location)?;
    let radius_m = f32::from(radius_m).clamp(*RADIUS_M.start(), *RADIUS_M.end());
    let zone = Zone { center, radius_m, ..Zone::default() };
    let count = g.r.object_count().ok_or("object array unavailable while clearing nearby AI")?;
    let mut scan = ActorScan::default();
    // limit: a manual clear takes one snapshot of loaded slots; later arrivals need another clear.
    let candidates: Vec<_> = (0..count).filter_map(|i| g.r.object_at(i))
        .filter(|&object| scan.kind(g, object, &catalog) == ActorKind::Ai).collect();
    let mut changed = 0;
    let mut errors = Vec::new();
    for object in candidates {
        match removal.apply(g, object, &|xyz| zone.contains(xyz), &mut state.removed) {
            Ok((_, destroyed)) => changed += i32::from(destroyed),
            Err(e) => errors.push(e),
        }
    }
    action_report(&format!("AI destroyed within {radius_m} m"), changed, errors)
}

/// Runs [`Action::SpawnAi`] and [`Action::ClearAiNearby`].
pub(super) fn run(g: &Game, p: &Player, action: Action) -> Result<ActionReport, String> {
    if !g.r.is_object(p.pawn) {
        return Err("local pawn expired".into());
    }
    let mut state = STATE.lock().map_err(|_| "spawn state lock poisoned")?;
    let location = pawn_location(g, p, &mut state.location)?;
    match action {
        Action::SpawnAi { class, count, level } => spawn_ai(g, p, location, class, count, level),
        Action::ClearAiNearby { radius_m } => clear_nearby(g, p, &mut state, location, radius_m),
        _ => Err(format!("unsupported spawn action {action:?}")),
    }
}

#[cfg(test)]
mod tests {
    use super::soft_class_bytes;

    #[test]
    fn soft_class_keeps_both_fnames_and_leaves_the_weak_ref_and_subpath_empty() {
        let package = [0x12, 0x34, 0x56, 0x78, 0, 0, 0, 0];
        let asset = [0x98, 0x76, 0x54, 0x32, 2, 0, 0, 0];
        let bytes = soft_class_bytes(package, asset);
        assert_eq!(bytes[..8], [0; 8]);
        assert_eq!(bytes[8..16], package);
        assert_eq!(bytes[16..24], asset);
        assert_eq!(bytes[24..], [0; 16]);
    }
}
