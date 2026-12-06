//! Progress: XP x5, more active perks, no hunger; unlock spells, shrines, journal,
//! kebbit burrows and maximum vendor reputation.

use super::{array_param, ActionCall, ActionReport, Game, Player, MEM};
use crate::{log, mem};
use dw_core::features::{extra_xp, MAX_ACTIVE_PERKS};
use dw_core::{Action, FunctionInfo, Memory, MemoryExt, Toggles};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Mutex;

static STATE: Mutex<Option<State>> = Mutex::new(None);

#[derive(Default)]
struct State {
    player: PlayerCache,
    perks: Originals,
    noted: HashSet<String>,
}

#[derive(Default)]
struct PlayerCache {
    key: (u64, u64),
    perks: Option<Result<Field, String>>,
    bars: [Option<Result<Bar, String>>; 3],
    xp: Xp,
}

#[derive(Default)]
struct Xp {
    component: u64,
    seen: HashMap<u64, i32>,
    subsystem: Option<Result<u64, String>>,
}

#[derive(Clone)]
struct Field {
    object: u64,
    class: u64,
    owner: u64,
    offset: u64,
    label: &'static str,
    notify: Option<(FunctionInfo, &'static str)>,
}

struct Bar {
    current: Field,
    max: u64,
}

const BARS: [(&str, &str, &str, &str, &str); 3] = [
    ("SustenanceComponent", "CurrentSustenance", "CurrentMaxSustenance", "OnRep_CurrentSustenance", "PreviousSustenance"),
    ("HydrationComponent", "CurrentHydration", "CurrentMaxHydration", "OnRep_CurrentHydration", "PreviousHydration"),
    ("EnduranceComponent", "CurrentEndurance", "MaxEndurance", "OnRep_CurrentEndurance", "PreviousEndurance"),
];

type Originals = HashMap<u64, (Field, u32)>;

fn note(noted: &mut HashSet<String>, key: &str, message: impl FnOnce() -> String) {
    if !noted.contains(key) {
        noted.insert(key.to_owned());
        log::line(&message());
    }
}

fn type_named(g: &Game, name: &str) -> Result<u64, String> {
    g.r.find_type(name).filter(|&ty| g.r.is_object(ty)).ok_or_else(|| format!("{name} type unavailable"))
}

fn property(g: &Game, ty: u64, name: &str, kind: &str, size: i32) -> Result<u64, String> {
    g.r.find_property(ty, name).filter(|p| p.type_name == kind && p.size == size)
        .and_then(|p| u64::try_from(p.offset).ok())
        .ok_or_else(|| format!("{name} unavailable as {kind} ({size} bytes)"))
}

fn object_class(g: &Game, object: u64) -> Result<u64, String> {
    g.r.is_object(object).then(|| g.r.class_of(object)).flatten()
        .filter(|&class| g.r.is_object(class)).ok_or_else(|| "live object class unavailable".into())
}

fn active_world(g: &Game) -> Option<u64> {
    let viewport = g.ptr(g.engine, g.off.viewport)?;
    g.ptr(viewport, g.off.world).filter(|&world| g.r.is_a(world, "World"))
}

fn owned_getter(g: &Game, owner: u64, class: &str, name: &str) -> Result<u64, String> {
    object_class(g, owner)?;
    let function = g.action_function(owner, name)?;
    if function.params.len() != 1 {
        return Err(format!("{name} no longer takes zero inputs"));
    }
    let bytes = ActionCall::new(&function)?.returned(owner, "ObjectProperty")?;
    g.action_component(Some(u64::from_le_bytes(bytes)), owner, class)
}

impl Field {
    fn live(&self, g: &Game) -> bool {
        g.r.is_object(self.object) && g.r.is_object(self.owner) && g.r.class_of(self.object) == Some(self.class)
            && g.r.outer_of(self.object) == Some(self.owner)
    }

    fn read(&self, g: &Game) -> Result<u32, String> {
        if !self.live(g) {
            return Err(format!("{} object is no longer live", self.label));
        }
        MEM.read_u32(self.object + self.offset).ok_or_else(|| format!("{} unreadable", self.label))
    }

    /// Prepare the notification before writing so a bad signature leaves the original value alone.
    fn write(&self, g: &Game, before: u32, after: u32) -> Result<(), String> {
        let mut notify = self.notify.as_ref().map(|(function, name)| {
            if !g.r.is_object(function.object) {
                return Err(format!("{} function is no longer live", function.name));
            }
            let mut call = ActionCall::new(function)?;
            call.set(name, "FloatProperty", &before.to_le_bytes())?;
            Ok(call)
        }).transpose()?;
        if !self.live(g) || !mem::write(self.object + self.offset, after) {
            return Err(format!("{} write failed", self.label));
        }
        if let Some(call) = &mut notify {
            call.call(self.object);
        }
        Ok(())
    }
}

fn apply(g: &Game, originals: &mut Originals, field: &Field, before: u32, after: u32) -> Result<bool, String> {
    if before == after {
        return Ok(false);
    }
    field.write(g, before, after)?;
    originals.entry(field.object).or_insert_with(|| (field.clone(), before));
    Ok(true)
}

fn restore(g: &Game, originals: &mut Originals, keep_owner: Option<u64>, noted: &mut HashSet<String>) {
    originals.retain(|_, (field, value)| {
        if !field.live(g) {
            note(noted, &format!("{} restore stale", field.label), || format!("{} restore skipped: original object gone", field.label));
            return false;
        }
        if keep_owner == Some(field.owner) {
            return true;
        }
        if let Err(error) = field.read(g).and_then(|before| {
            if before == *value { Ok(()) } else { field.write(g, before, *value) }
        }) {
            note(noted, &format!("{} restore failed", field.label), || format!("{} restore failed: {error}", field.label));
            return true;
        }
        false
    });
}

/// Game thread, 4x a second, with a live player. Applies the progress switches and
/// restores what it changed when a switch goes off.
pub(super) fn pass(g: &Game, p: &Player, t: &Toggles) {
    let Ok(mut state) = STATE.lock() else { return };
    let State { player, perks, noted } = state.get_or_insert_with(State::default);
    let key = (p.pc, p.pawn);
    if player.key != key {
        *player = PlayerCache { key, ..PlayerCache::default() };
    }
    restore(g, perks, t.more_perks.then_some(p.pc), noted);
    if t.more_perks {
        let field = player.perks.get_or_insert_with(|| {
            let object = owned_getter(g, p.pc, "SkillPerkComponent", "GetSkillPerkComponent")?;
            let class = object_class(g, object)?;
            let offset = property(g, class, "MaxActivePerks", "IntProperty", 4)?;
            Ok(Field { object, class, owner: p.pc, offset, label: "SkillPerkComponent.MaxActivePerks", notify: None })
        });
        let result = field.as_ref().map_err(Clone::clone).and_then(|field| {
            let before = field.read(g)?;
            apply(g, perks, field, before, MAX_ACTIVE_PERKS as u32)?;
            Ok(before as i32)
        });
        match result {
            Ok(before) => note(noted, "more_perks applied", || {
                format!("more_perks: SkillPerkComponent.MaxActivePerks {before} -> {MAX_ACTIVE_PERKS}")
            }),
            Err(error) => note(noted, "more_perks error", || format!("more_perks: {error}")),
        }
    }
    if t.no_hunger {
        hunger_pass(g, p, player, noted);
    }
    if t.xp_x5 {
        if let Err(error) = xp_pass(g, p, &mut player.xp, noted) {
            note(noted, &format!("xp_x5 {error}"), || format!("xp_x5: {error}"));
        }
    } else {
        // XP already awarded is character progression. Discard the observation baseline.
        player.xp.seen.clear();
    }
}

/// Meters are play state, not a setting: turning the switch off leaves them where they are.
fn hunger_pass(g: &Game, p: &Player, player: &mut PlayerCache, noted: &mut HashSet<String>) {
    let first = !noted.contains("no_hunger applied");
    let mut evidence = Vec::new();
    let mut changed = false;
    for (cached, (name, current, max, notify, previous)) in player.bars.iter_mut().zip(BARS) {
        let bar = cached.get_or_insert_with(|| {
            let pawn_class = object_class(g, p.pawn)?;
            let component = property(g, pawn_class, name, "ObjectProperty", 8).ok().and_then(|offset| g.ptr(p.pawn, offset));
            let object = g.action_component(component, p.pawn, name)
                .or_else(|_| g.action_component(g.actor_component(p.pawn, name), p.pawn, name))?;
            let class = object_class(g, object)?;
            let offset = property(g, class, current, "FloatProperty", 4)?;
            let max = property(g, class, max, "FloatProperty", 4)?;
            let function = g.action_function(object, notify)?;
            ActionCall::new(&function)?.param(previous, "FloatProperty", Some(4))?;
            let current = Field { object, class, owner: p.pawn, offset, label: name, notify: Some((function, previous)) };
            Ok(Bar { current, max })
        });
        let result = bar.as_ref().map_err(Clone::clone).and_then(|bar| {
            let before = f32::from_bits(bar.current.read(g)?);
            let full = MEM.read_f32(bar.current.object + bar.max).ok_or("max value unreadable")?;
            if !before.is_finite() || !full.is_finite() || full <= 0.0 {
                return Err("invalid current or max value".into());
            }
            let after = before.max(full);
            if after != before {
                bar.current.write(g, before.to_bits(), after.to_bits())?;
                changed = true;
            }
            Ok((before, after, full))
        });
        match result {
            Ok((before, after, full)) if first => evidence.push(format!("{name}.{current} {before:.2} -> {after:.2} (max {full:.2})")),
            Ok(_) => {}
            Err(error) => note(noted, name, || format!("no_hunger: {name}: {error}")),
        }
    }
    if changed && first {
        note(noted, "no_hunger applied", || format!("no_hunger: {}", evidence.join(", ")));
    }
}

/// Reads the TArray header before following any pointer or interpreting a count.
fn array_header(address: u64, limit: i32) -> Result<(u64, i32), String> {
    let data = MEM.read_u64(address).ok_or("array data unreadable")?;
    let count = MEM.read_i32(address + 8).ok_or("array count unreadable")?;
    let capacity = MEM.read_i32(address + 12).ok_or("array capacity unreadable")?;
    if !(0..=limit).contains(&count) || count > capacity || (count > 0 && (data == 0 || data & 7 != 0)) {
        return Err("invalid array header".into());
    }
    Ok((data, count))
}

fn boosted_xp(before: i32, observed: i32, cap: i32) -> i32 {
    observed.max(observed.saturating_add(extra_xp(before, observed)).min(cap))
}

// limit: polling treats each pass's net XP increase as one gameplay gain.
fn xp_pass(g: &Game, p: &Player, state: &mut Xp, noted: &mut HashSet<String>) -> Result<(), String> {
    let component = g.action_component(p.skills, p.pc, "SkillComponent")?;
    if state.component != component {
        state.component = component;
        state.seen.clear();
    }
    let f = g.skill_fields.as_ref().map_err(Clone::clone)?;
    let list = component + f.list;
    let (data, count) = array_header(list, 1024).map_err(|e| format!("SkillComponent.Skills: {e}"))?;
    let end = data.checked_add(count as u64 * f.stride).ok_or("invalid Skills array range")?;
    // The copy is aligned and lives until OnRep_Skills returns, as in max_skills.
    let previous: Vec<u64> = (data..end).step_by(8).map(|at| MEM.read_u64(at).ok_or("Skills snapshot unreadable"))
        .collect::<Result<_, _>>()?;
    let mut current = HashMap::new();
    let mut gains = Vec::new();
    for i in 0..count as u64 {
        let start = i * f.stride;
        let &skill = previous.get(((start + f.data) / 8) as usize).ok_or("SkillData outside Skills snapshot")?;
        if !g.r.is_object(skill) || !g.r.is_a(skill, "SkillData") {
            return Err("invalid SkillData in Skills".into());
        }
        let at = data + start + f.xp;
        let observed = MEM.read_i32(at).filter(|&n| n >= 0).ok_or("invalid Skill.CurrentXP")?;
        if current.insert(skill, observed).is_some() {
            return Err("duplicate SkillData in Skills".into());
        }
        if let Some(&before) = state.seen.get(&skill).filter(|&&before| extra_xp(before, observed) > 0) {
            gains.push((skill, at, before, observed));
        }
    }
    state.seen = current;
    if gains.is_empty() {
        return Ok(());
    }
    let subsystem = *state.subsystem.get_or_insert_with(|| {
        let instance = active_world(g).and_then(|world| g.ptr(world, g.off.game_instance))
            .ok_or("active GameInstance unavailable")?;
        g.live_instances(f.subsystem_class).find(|&object| g.r.outer_of(object) == Some(instance))
            .ok_or_else(|| "SkillSubsystem unavailable on the active GameInstance".into())
    }).as_ref().map_err(Clone::clone)?;
    if !g.r.is_object(subsystem) || !g.is_instance(subsystem, f.subsystem_class) {
        return Err("cached SkillSubsystem is no longer live".into());
    }
    let needed = g.action_function(subsystem, "GetXPNeededForLevel")?;
    let notify = g.action_function(component, "OnRep_Skills")?;
    let mut needed = ActionCall::new(&needed)?;
    let mut notify = ActionCall::new(&notify)?;
    notify.set("PreviousSkills", "ArrayProperty", &array_param(previous.as_ptr() as u64, count))?;
    let mut writes = Vec::new();
    for (skill, at, before, observed) in gains {
        let max = MEM.read_i32(skill + f.max_level).filter(|&n| n > 0).ok_or("invalid SkillData.MaxLevel")?;
        needed.set("Level", "IntProperty", &max.to_le_bytes())?;
        let cap = needed.returned_i32(subsystem)?;
        if cap < 0 || (cap == 0 && max > 1) {
            return Err("invalid SkillSubsystem.GetXPNeededForLevel result".into());
        }
        let after = boosted_xp(before, observed, cap);
        if after > observed {
            writes.push((skill, at, observed, after, cap));
        }
    }
    if !g.r.is_object(component) || !g.r.is_object(notify.function.object) || array_header(list, 1024)? != (data, count) {
        return Err("SkillComponent.Skills changed while computing caps".into());
    }
    let first = !noted.contains("xp_x5 applied");
    let mut evidence = Vec::new();
    let mut failed = false;
    let mut changed = 0;
    for (skill, at, observed, after, cap) in writes {
        if MEM.read_u64(at - f.xp + f.data) != Some(skill) || MEM.read_i32(at) != Some(observed)
            || !mem::write(at, after)
        {
            failed = true;
            continue;
        }
        state.seen.insert(skill, after);
        changed += 1;
        if first {
            let name = g.instance_name(skill).unwrap_or_else(|| "SkillData".into());
            evidence.push(format!("{name} {observed} -> {after} (cap {cap})"));
        }
    }
    if changed > 0 {
        notify.call(component);
        drop(previous);
        note(noted, "xp_x5 applied", || format!("xp_x5: SkillComponent.OnRep_Skills changed {changed}: {}", evidence.join(", ")));
    }
    if failed { Err("Skill.CurrentXP write failed or value changed".into()) } else { Ok(()) }
}

/// Runs [`Action::UnlockSpells`], [`Action::UnlockShrines`], [`Action::MaxVendorReputation`],
/// [`Action::UnlockJournal`] and [`Action::ActivateKebbitBurrows`].
pub(super) fn run(g: &Game, p: &Player, action: Action) -> Result<ActionReport, String> {
    if g.controller_and_pawn() != Some((p.pc, p.pawn)) {
        return Err("local player changed before progress action".into());
    }
    if action == Action::UnlockJournal {
        let journal = owned_getter(g, p.pc, "JournalComponent", "GetJournalComponent")?;
        return unlock_journal(g, journal);
    }
    let progress = g.action_component(p.progress, p.pc, "ProgressComponent")?;
    match action {
        Action::UnlockSpells => unlock_spells(g, progress),
        Action::UnlockShrines => unlock_actor_ids(g, progress, SHRINES),
        Action::MaxVendorReputation => max_vendor_reputation(g, progress),
        Action::ActivateKebbitBurrows => unlock_actor_ids(g, progress, BURROWS),
        _ => Err(format!("unsupported progress action {action:?}")),
    }
}

/// Field metadata is needed for ScriptStruct identity and for the spell array's PropertyClass.
fn field_metadata(g: &Game, owner: u64, name: &str) -> Option<u64> {
    let layout = &g.r.layout;
    let mut field = MEM.read_u64(owner.checked_add(layout.ustruct_child_properties)?)?;
    for _ in 0..4096 {
        if field == 0 || !field.is_multiple_of(8) {
            break;
        }
        let at = field.checked_add(layout.ffield_name)?;
        let index = MEM.read_u32(at)?;
        let number = MEM.read_u32(at.checked_add(4)?)?;
        if g.r.name(index, number).as_deref() == Some(name) {
            return Some(field);
        }
        field = MEM.read_u64(field.checked_add(layout.ffield_next)?)?;
    }
    None
}

fn require_struct(g: &Game, owner: u64, field: &str, name: &str, size: i32) -> Result<(), String> {
    match field_metadata(g, owner, field).and_then(|f| g.r.struct_property_type(f)) {
        Some((actual, actual_size)) if actual == name && actual_size == size => Ok(()),
        found => Err(format!("{field} expected {name} ({size} bytes), found {found:?}")),
    }
}

fn inherits(g: &Game, mut class: u64, base: u64) -> bool {
    for _ in 0..32 {
        if class == base {
            return true;
        }
        let Some(parent) = g.r.super_of(class) else { break };
        class = parent;
    }
    false
}

fn unlock_spells(g: &Game, progress: u64) -> Result<ActionReport, String> {
    let unlock = g.action_function(progress, "UnlockSpells")?;
    let query = g.action_function(progress, "IsSpellUnlocked")?;
    let control = g.action_function(progress, "UnlockRecipes")?;
    let offset = g.r.object_array_inner_offset(control.object, "RecipeDatas")
        .ok_or("SpellDatas inner unavailable: RecipeDatas did not confirm the array inner offset")?;
    let (recipe_inner, _) = g.r.array_inner(control.object, "RecipeDatas", offset)
        .ok_or("RecipeDatas inner unavailable at the calibrated offset")?;
    let (spell_inner, shape) = g.r.array_inner(unlock.object, "SpellDatas", offset)
        .ok_or("SpellDatas inner unavailable at the calibrated offset")?;
    if shape.type_name != "ObjectProperty" || shape.size != 8 {
        let ty = g.r.struct_property_type(spell_inner);
        return Err(format!("SpellDatas inner={} size={:#x}, struct={ty:?}", shape.type_name, shape.size));
    }
    // FObjectPropertyBase::PropertyClass uses the property payload slot, too.
    // Check it on RecipeDatas before trusting it for spells.
    let property_class = |field| g.ptr(field, offset).filter(|&class| g.r.is_a(class, "Class"));
    let recipe_class = g.recipe_class.ok_or("RecipeData class unavailable")?;
    if property_class(recipe_inner) != Some(recipe_class) {
        return Err("SpellDatas inner class unavailable: RecipeDatas did not confirm PropertyClass".into());
    }
    let class = property_class(spell_inner).ok_or("SpellDatas inner ObjectProperty class unavailable")?;
    let name = g.r.object_name(class).ok_or("SpellDatas inner ObjectProperty class name unavailable")?;
    let base = type_named(g, "DominionSpellData")?;
    let query_param = field_metadata(g, query.object, "SpellData").and_then(property_class);
    if !inherits(g, class, base) || !query_param.is_some_and(|check| inherits(g, class, check)) {
        return Err(format!("SpellDatas inner {name} is incompatible with DominionSpellData or IsSpellUnlocked.SpellData"));
    }
    let mut report = g.unlock_assets(progress, class, &unlock, "SpellDatas", "IsSpellUnlocked")?;
    report.detail = format!("ProgressComponent.UnlockSpells SpellDatas inner=ObjectProperty<{name}>, {}", report.detail);
    Ok(report)
}

fn unlock_journal(g: &Game, journal: u64) -> Result<ActionReport, String> {
    let class = type_named(g, "JournalEntryData")?;
    let saved = g.persistable(class)?;
    let unlock = g.action_function(journal, "UnlockJournalEntry")?;
    let check = g.action_function(journal, "IsJournalEntryUnlocked")?;
    let mut unlock = ActionCall::new(&unlock)?;
    let mut check = ActionCall::new(&check)?;
    check.param("InJournalEntry", "ObjectProperty", Some(8))?;
    check.param("ReturnValue", "BoolProperty", Some(1))?;
    unlock.param("InJournalEntry", "ObjectProperty", Some(8))?;
    unlock.param("ReturnValue", "BoolProperty", Some(1))?;
    unlock.set("bInMarkUnread", "BoolProperty", &[0])?;
    let mut targets = Vec::new();
    let mut skipped = 0;
    for entry in g.live_instances(class) {
        if !saved.contains(&entry) {
            skipped += 1;
            continue;
        }
        if !g.r.is_object(journal) {
            return Err("JournalComponent unloaded while querying entries".into());
        }
        check.set("InJournalEntry", "ObjectProperty", &entry.to_le_bytes())?;
        if !check.returned_bool(journal)? {
            targets.push(entry);
        }
    }
    let mut changed = 0;
    for &entry in &targets {
        if !g.r.is_object(journal) || !g.r.is_object(entry) || !g.is_instance(entry, class) {
            continue;
        }
        unlock.set("InJournalEntry", "ObjectProperty", &entry.to_le_bytes())?;
        unlock.call(journal);
        check.set("InJournalEntry", "ObjectProperty", &entry.to_le_bytes())?;
        if g.r.is_object(journal) && check.returned_bool(journal)? {
            changed += 1;
        }
    }
    Ok(ActionReport {
        ok: changed as usize == targets.len(),
        changed,
        detail: format!("JournalComponent.UnlockJournalEntry: {changed}/{} locked JournalEntryData unlocked, {skipped} left out (not saveable)", targets.len()),
    })
}

struct IdRoute {
    actor: &'static str,
    getter: &'static str,
    input: &'static str,
    query: &'static str,
    unlock: &'static str,
    discovery: Option<(&'static str, &'static str)>,
    count_field: Option<&'static str>,
}

const SHRINES: IdRoute = IdRoute {
    actor: "HealthShrine",
    getter: "GetUniqueShrineIdentifier",
    input: "UniqueShrineId",
    query: "HasUnlockedShrine",
    unlock: "UnlockShrine",
    discovery: None,
    count_field: Some("ShrinesUnlocked"),
};

const BURROWS: IdRoute = IdRoute {
    actor: "KebbitBurrow",
    getter: "GetKebbitBurrowIdentifier",
    input: "KebbitBurrowId",
    query: "IsKebbitBurrowActivated",
    unlock: "ActivateKebbitBurrow",
    discovery: Some(("WasKebbitBurrowFound", "KebbitBurrowFound")),
    count_field: None,
};

fn unlock_actor_ids(g: &Game, progress: u64, route: IdRoute) -> Result<ActionReport, String> {
    let world = active_world(g).ok_or("active viewport world unavailable")?;
    let level = type_named(g, "Level")?;
    let owning_world = property(g, level, "OwningWorld", "ObjectProperty", 8)?;
    let actor_class = type_named(g, route.actor)?;
    let getter = g.r.find_function(actor_class, route.getter).filter(|f| g.r.is_object(f.object))
        .ok_or_else(|| format!("{}.{} unavailable", route.actor, route.getter))?;
    require_struct(g, getter.object, "ReturnValue", "Guid", 16)
        .map_err(|error| format!("{}.{}: {error}", route.actor, route.getter))?;
    let mut getter = ActionCall::new(&getter)?;
    let mut ids = HashSet::new();
    let mut found = 0;
    let mut invalid = 0;
    for actor in g.live_instances(actor_class) {
        let Some(outer) = g.r.outer_of(actor).filter(|&outer| g.r.is_object(outer) && g.is_instance(outer, level)) else { continue };
        if g.ptr(outer, owning_world) != Some(world) {
            continue;
        }
        found += 1;
        let id: [u8; 16] = getter.returned(actor, "StructProperty")?;
        if id == [0; 16] {
            invalid += 1;
        } else {
            ids.insert(id);
        }
    }
    if ids.is_empty() {
        return Err(format!("{}: {found} loaded actors in active world, {invalid} invalid GUIDs, no valid IDs", route.actor));
    }
    let id_function = |name| {
        let function = g.action_function(progress, name)?;
        require_struct(g, function.object, route.input, "Guid", 16).map_err(|error| format!("{name}: {error}"))?;
        Ok::<_, String>(function)
    };
    let query = id_function(route.query)?;
    let unlock = id_function(route.unlock)?;
    let discovery = route.discovery.map(|(query, unlock)| Ok::<_, String>((id_function(query)?, id_function(unlock)?))).transpose()?;
    let mut discovery = discovery.as_ref().map(|(query, unlock)| {
        let query = ActionCall::new(query)?;
        query.param("ReturnValue", "BoolProperty", Some(1))?;
        Ok::<_, String>((query, ActionCall::new(unlock)?))
    }).transpose()?;
    let mut query = ActionCall::new(&query)?;
    query.param("ReturnValue", "BoolProperty", Some(1))?;
    let mut unlock = ActionCall::new(&unlock)?;
    let count_field = route.count_field.map(|name| property(g, object_class(g, progress)?, name, "ArrayProperty", 16)).transpose()?;
    let count = |offset| array_header(progress + offset, 65536).map(|(_, count)| count);
    let before = count_field.map(count).transpose()?;
    let mut changed = 0;
    let mut requested = 0;
    let mut discovered = 0;
    let mut unloaded = false;
    let unique = ids.len();
    for id in ids {
        if !g.r.is_object(progress) {
            unloaded = true;
            break;
        }
        query.set(route.input, "StructProperty", &id)?;
        if query.returned_bool(progress)? {
            continue;
        }
        requested += 1;
        if let Some((check, discover)) = &mut discovery {
            check.set(route.input, "StructProperty", &id)?;
            if !check.returned_bool(progress)? {
                discover.set(route.input, "StructProperty", &id)?;
                discover.call(progress);
                if !g.r.is_object(progress) {
                    unloaded = true;
                    break;
                }
                if !check.returned_bool(progress)? {
                    continue;
                }
                discovered += 1;
            }
        }
        unlock.set(route.input, "StructProperty", &id)?;
        unlock.call(progress);
        if !g.r.is_object(progress) {
            unloaded = true;
            break;
        }
        if query.returned_bool(progress)? {
            changed += 1;
        }
    }
    let mut detail = format!(
        "ProgressComponent.{}: {} found {found}, {unique} unique IDs, {invalid} invalid, {changed}/{requested} verified by {}",
        route.unlock, route.actor, route.query,
    );
    let mut ok = !unloaded && invalid == 0 && changed == requested;
    if unloaded {
        detail.push_str(", ProgressComponent unloaded during action");
    } else if let (Some(offset), Some(before)) = (count_field, before) {
        match count(offset) {
            Ok(after) => {
                ok &= after - before >= changed;
                detail.push_str(&format!(", ShrinesUnlocked {before} -> {after}"));
            }
            Err(error) => {
                ok = false;
                detail.push_str(&format!(", ShrinesUnlocked postcheck: {error}"));
            }
        }
    }
    if route.discovery.is_some() {
        detail.push_str(&format!(", KebbitBurrowFound verified {discovered} new discoveries"));
    }
    Ok(ActionReport { ok, changed, detail })
}

fn max_vendor_reputation(g: &Game, progress: u64) -> Result<ActionReport, String> {
    let recipes = g.recipe_class.ok_or("RecipeData class unavailable")?;
    let saved = g.persistable(recipes)?;
    let recipe_field = |name| {
        require_struct(g, recipes, name, "VendorReputation", 12)?;
        property(g, recipes, name, "StructProperty", 12)
    };
    let required = recipe_field("VendorReputationRequirement")?;
    let awarded = recipe_field("VendorReputationAwardedOnCraft")?;
    let rep = type_named(g, "VendorReputation")?;
    require_struct(g, rep, "ReputationTag", "GameplayTag", 8)?;
    let tag = property(g, rep, "ReputationTag", "StructProperty", 8)? as usize;
    let points = property(g, rep, "ReputationAmount", "IntProperty", 4)? as usize;
    let tag_class = type_named(g, "GameplayTag")?;
    if property(g, tag_class, "TagName", "NameProperty", 8)? != 0
        || tag + 8 > 12 || points + 4 > 12 || (tag < points + 4 && points < tag + 8)
    {
        return Err("invalid VendorReputation/GameplayTag field layout".into());
    }
    let mut vendors = BTreeMap::new();
    let mut target = 0;
    for recipe in saved {
        if !g.r.is_object(recipe) || !g.is_instance(recipe, recipes) {
            return Err("saveable RecipeData unloaded during vendor discovery".into());
        }
        for (offset, is_requirement) in [(required, true), (awarded, false)] {
            let at = recipe + offset;
            let amount = MEM.read_i32(at + points as u64).ok_or("RecipeData.VendorReputation amount unreadable")?;
            if amount <= 0 {
                continue;
            }
            let mut bytes = [0; 8];
            if !MEM.read(at + tag as u64, &mut bytes) {
                return Err("RecipeData.VendorReputation tag unreadable".into());
            }
            let index = u32::from_le_bytes(bytes[..4].try_into().map_err(|_| "invalid GameplayTag name index")?);
            let number = u32::from_le_bytes(bytes[4..].try_into().map_err(|_| "invalid GameplayTag name number")?);
            let name = g.r.name(index, number).filter(|name| name != "None").ok_or("invalid RecipeData vendor tag")?;
            vendors.entry(bytes).or_insert(name);
            if is_requirement {
                target = target.max(amount);
            }
        }
    }
    if vendors.is_empty() || target == 0 {
        return Err("saveable RecipeData yielded no vendor tags with a positive reputation requirement".into());
    }
    let get = g.action_function(progress, "GetVendorReputationAmount")?;
    let add = g.action_function(progress, "AddVendorReputation")?;
    require_struct(g, get.object, "ReputationTag", "GameplayTag", 8)?;
    require_struct(g, add.object, "VendorReputation", "VendorReputation", 12)?;
    let mut get = ActionCall::new(&get)?;
    let mut add = ActionCall::new(&add)?;
    let mut initial = Vec::new();
    for (bytes, name) in vendors {
        if !g.r.is_object(progress) {
            return Err("ProgressComponent unloaded while querying reputation".into());
        }
        get.set("ReputationTag", "StructProperty", &bytes)?;
        let before = get.returned_i32(progress)?;
        if before < 0 {
            return Err(format!("GetVendorReputationAmount({name}) returned {before}"));
        }
        initial.push((bytes, name, before));
    }
    let mut changed = 0;
    let mut ok = true;
    let mut evidence = Vec::new();
    let count = initial.len();
    for (bytes, name, before) in initial {
        if !g.r.is_object(progress) {
            ok = false;
            evidence.push(format!("{name}: ProgressComponent unloaded"));
            break;
        }
        let mut after = before;
        if before < target {
            let mut value = [0; 12];
            value[tag..tag + 8].copy_from_slice(&bytes);
            value[points..points + 4].copy_from_slice(&(target - before).to_le_bytes());
            add.set("VendorReputation", "StructProperty", &value)?;
            get.set("ReputationTag", "StructProperty", &bytes)?;
            add.call(progress);
            if !g.r.is_object(progress) {
                ok = false;
                evidence.push(format!("{name}: ProgressComponent unloaded before postcheck"));
                break;
            }
            after = get.returned_i32(progress)?;
        }
        changed += i32::from(after > before);
        ok &= after >= target;
        evidence.push(format!("{name} {before} -> {after}"));
    }
    let detail = format!("ProgressComponent.AddVendorReputation: {count} vendors, RecipeData target {target}, {}", evidence.join(", "));
    Ok(ActionReport { ok, changed, detail })
}

#[cfg(test)]
mod tests {
    use super::boosted_xp;

    #[test]
    fn xp_bonus_is_capped_and_a_written_total_does_not_repeat() {
        assert_eq!(boosted_xp(100, 110, 200), 150);
        assert_eq!(boosted_xp(100, 110, 115), 115);
        assert_eq!(boosted_xp(150, 150, 200), 150);
        assert_eq!(boosted_xp(150, 110, 200), 110);
        assert_eq!(boosted_xp(100, 110, 105), 110);
        assert_eq!(boosted_xp(2_000_000_000, 2_030_000_000, i32::MAX), i32::MAX);
    }
}
