//! [`dw_core::boosts::Route::Field`] boosts: set or scale a float field on every live object of a class.

use super::{Game, Player, MEM};
use crate::{log, mem};
use dw_core::boosts::{Boost, Op, Route, BOOSTS};
use dw_core::{MemoryExt, Toggles};
use std::collections::{HashMap, HashSet};
use std::fmt::Arguments;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

const SCAN_INTERVAL: Duration = Duration::from_secs(5);
const ADDED_LOG_INTERVAL: Duration = Duration::from_secs(30);

static STATE: Mutex<Option<State>> = Mutex::new(None);

#[derive(Default)]
struct State {
    fields: Vec<FieldBoost>,
    enabled: u64,
    last_scan: Option<Instant>,
}

#[derive(Clone, Copy)]
struct Field {
    class: u64,
    offset: u64,
}

struct Target {
    index: i32,
    class: u64,
    default_object: bool,
    original: Option<f32>,
}

impl Target {
    fn address(&self, g: &Game, object: u64, field: Field) -> Option<u64> {
        // limit: reflection exposes address, slot and class, but no object serial.
        if !g.r.is_object(object) || g.r.object_at(self.index) != Some(object)
            || g.r.class_of(object) != Some(self.class)
        {
            return None;
        }
        object.checked_add(field.offset)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Note {
    Resolve,
    Scan,
    Stale,
    Read,
    Write,
    Restore,
    Rebase,
    Applied,
}

struct FieldBoost {
    boost: &'static Boost,
    class: &'static str,
    name: &'static str,
    op: Op,
    resolved: OnceLock<Option<Field>>,
    targets: HashMap<u64, Target>,
    noted: HashSet<Note>,
    last_added_log: Option<Instant>,
}

fn note(noted: &mut HashSet<Note>, key: Note, en: &str, detail: Arguments<'_>) {
    if noted.insert(key) {
        log::line(&format!("boost {en}: {detail}"));
    }
}

fn resolve(g: &Game, class: &str, name: &str) -> Result<Field, &'static str> {
    let ty = g.r.find_type(class).filter(|&ty| g.r.is_object(ty)).ok_or("class not found")?;
    let prop = g.r.find_property(ty, name).ok_or("property not found")?;
    if prop.type_name != "FloatProperty" || prop.size != 4 {
        return Err("expected a 4-byte FloatProperty");
    }
    let size = MEM.read_i32(ty + g.r.layout.ustruct_size).ok_or("class size unreadable")?;
    let end = prop.offset.checked_add(prop.size).ok_or("invalid field range")?;
    let offset = u64::try_from(prop.offset).map_err(|_| "invalid field offset")?;
    if end > size {
        return Err("field outside the reflected class size");
    }
    Ok(Field { class: ty, offset })
}

impl FieldBoost {
    fn new(boost: &'static Boost) -> Option<Self> {
        let Route::Field { class, field, op } = boost.route else { return None };
        Some(Self {
            boost, class, name: field, op, resolved: OnceLock::new(), targets: HashMap::new(),
            noted: HashSet::new(), last_added_log: None,
        })
    }

    fn resolve(&mut self, g: &Game) -> Option<Field> {
        *self.resolved.get_or_init(|| match resolve(g, self.class, self.name) {
            Ok(field) => Some(field),
            Err(reason) => {
                note(&mut self.noted, Note::Resolve, self.boost.en, format_args!("{}.{}: {reason}", self.class, self.name));
                None
            }
        })
    }

    fn apply(&mut self, g: &Game) {
        let Some(field) = self.resolved.get().copied().flatten() else { return };
        let Self { boost, op, targets, noted, class, name, .. } = self;
        let en = boost.en;
        let mut applied = 0;
        let mut defaults = 0;
        let mut sample = None;
        targets.retain(|&object, target| {
            let Some(address) = target.address(g, object, field) else {
                note(noted, Note::Stale, en, format_args!("{class}.{name}: dropped a dead or replaced object"));
                return false;
            };
            let Some(current) = MEM.read_f32(address) else {
                note(noted, Note::Read, en, format_args!("{class}.{name}: field read failed"));
                return true;
            };
            let (original, write) = field_update(*op, target.original, current);
            if matches!(op, Op::Mul(_)) {
                if let (Some(before), Some(after)) = (target.original, original) {
                    if before.to_bits() != after.to_bits() {
                        note(noted, Note::Rebase, en, format_args!("{class}.{name}: game updated original {before} -> {after}"));
                    }
                }
                // Mul remembers the base on sight, even if the write must be retried.
                target.original = original;
            }
            if let Some(value) = write {
                if !mem::write(address, value) {
                    note(noted, Note::Write, en, format_args!("{class}.{name}: field write failed"));
                    return true;
                }
                target.original = original;
                sample.get_or_insert((current, value));
            }
            applied += 1;
            defaults += usize::from(target.default_object);
            true
        });
        if let Some((before, after)) = sample {
            note(noted, Note::Applied, en, format_args!("{class}.{name} on {applied} objects (default objects: {defaults}), sample {before} -> {after}"));
        }
    }

    fn restore(&mut self, g: &Game) {
        let mut restored = 0;
        let en = self.boost.en;
        let (class, name) = (self.class, self.name);
        if let Some(field) = self.resolved.get().copied().flatten() {
            for (object, target) in self.targets.drain() {
                let Some(original) = target.original else { continue };
                let Some(address) = target.address(g, object, field) else {
                    note(&mut self.noted, Note::Stale, en, format_args!("{class}.{name}: dropped a dead or replaced object"));
                    continue;
                };
                if mem::write(address, original) {
                    restored += 1;
                } else {
                    note(&mut self.noted, Note::Restore, en, format_args!("{class}.{name}: original value restore failed"));
                }
            }
        }
        log::line(&format!("boost {en}: restored {restored} objects"));
    }
}

/// One object-array walk, with the reflected ancestry checked once per concrete class.
fn scan(g: &Game, fields: &mut [FieldBoost], enabled: u64, previous: u64, now: Instant) {
    let mut active: Vec<_> = fields.iter_mut().filter_map(|field| {
        if !field.boost.on(enabled) { return None; }
        let class = field.resolve(g)?.class;
        Some((field, class, 0usize))
    }).collect();
    if active.is_empty() { return; }
    let Some(count) = g.r.object_count() else {
        for (field, _, _) in active {
            note(&mut field.noted, Note::Scan, field.boost.en, format_args!("object count unavailable; scan skipped"));
        }
        return;
    };
    let mut by_class = HashMap::new();
    for index in 0..count {
        let Some(object) = g.r.object_at(index) else { continue };
        let Some(class) = g.r.class_of(object) else { continue };
        let matches = by_class.entry(class).or_insert_with(|| {
            active.iter().enumerate().filter_map(|(slot, &(_, base, _))| {
                g.is_instance(object, base).then_some(slot)
            }).collect::<Vec<_>>()
        });
        if matches.is_empty() || !g.r.is_object(object) { continue; }
        let default_object = g.r.object_name(object).is_some_and(|name| name.starts_with("Default__"));
        for &slot in matches.iter() {
            let Some((field, _, added)) = active.get_mut(slot) else { continue };
            if field.targets.get(&object).is_none_or(|target| target.index != index || target.class != class) {
                field.targets.insert(object, Target { index, class, default_object, original: None });
                *added += 1;
            }
        }
    }
    for (field, _, added) in active {
        if added != 0 && field.boost.on(previous)
            && field.last_added_log.is_none_or(|last| now.duration_since(last) >= ADDED_LOG_INTERVAL)
        {
            log::line(&format!("boost {}: +{added} objects", field.boost.en));
            field.last_added_log = Some(now);
        }
    }
}

/// Game thread, every tick while a player is ready.
pub(super) fn pass(g: &Game, _p: &Player, t: &Toggles) {
    let Ok(mut state) = STATE.lock() else { return };
    let State { fields, enabled: previous, last_scan } = state.get_or_insert_with(|| State {
        fields: BOOSTS.iter().filter_map(FieldBoost::new).collect(),
        ..State::default()
    });
    let enabled = fields.iter().filter(|field| field.boost.on(t.boosts))
        .fold(0, |mask, field| mask | (1u64 << field.boost.bit));
    let changed = enabled != *previous;
    if changed {
        for field in fields.iter_mut() {
            if field.boost.on(*previous) && !field.boost.on(enabled) {
                field.restore(g);
            }
        }
    }
    let now = Instant::now();
    if enabled != 0 && (changed || last_scan.is_none_or(|last| now.duration_since(last) >= SCAN_INTERVAL)) {
        scan(g, fields, enabled, *previous, now);
        *last_scan = Some(now);
    }
    *previous = enabled;
    for field in fields.iter_mut().filter(|field| field.boost.on(enabled)) {
        field.apply(g);
    }
}

/// Returns the next remembered original and the value to write, if any.
fn field_update(op: Op, original: Option<f32>, current: f32) -> (Option<f32>, Option<f32>) {
    let (original, target) = match op {
        Op::Set(value) if current.to_bits() != value.to_bits() => (original.or(Some(current)), value),
        Op::Set(_) => return (original, None),
        Op::Mul(factor) => {
            let base = original.filter(|base| {
                current.to_bits() == base.to_bits() || current.to_bits() == (base * factor).to_bits()
            }).unwrap_or(current);
            (Some(base), base * factor)
        }
        Op::AtLeast(value) => return (None, (current < value).then_some(value)),
    };
    (original, (current.to_bits() != target.to_bits()).then_some(target))
}

#[cfg(test)]
mod tests {
    use super::field_update;
    use dw_core::boosts::Op;

    #[test]
    fn mul_does_not_compound() {
        let op = Op::Mul(3.0);
        assert_eq!(field_update(op, None, 2.0), (Some(2.0), Some(6.0)));
        assert_eq!(field_update(op, Some(2.0), 6.0), (Some(2.0), None));
        assert_eq!(field_update(op, Some(2.0), 2.0), (Some(2.0), Some(6.0)));
    }

    #[test]
    fn mul_uses_the_games_rewritten_value_as_the_new_original() {
        let op = Op::Mul(3.0);
        assert_eq!(field_update(op, Some(2.0), 5.0), (Some(5.0), Some(15.0)));
        assert_eq!(field_update(op, Some(5.0), 15.0), (Some(5.0), None));
    }

    #[test]
    fn at_least_only_raises_and_does_not_save_an_original() {
        let op = Op::AtLeast(10.0);
        assert_eq!(field_update(op, None, 5.0), (None, Some(10.0)));
        assert_eq!(field_update(op, None, 10.0), (None, None));
        assert_eq!(field_update(op, None, 15.0), (None, None));
    }

    #[test]
    fn set_saves_the_first_value_it_replaces() {
        let op = Op::Set(1.0);
        assert_eq!(field_update(op, None, 1.0), (None, None));
        assert_eq!(field_update(op, None, 0.5), (Some(0.5), Some(1.0)));
        assert_eq!(field_update(op, Some(0.5), 0.2), (Some(0.5), Some(1.0)));
    }
}
