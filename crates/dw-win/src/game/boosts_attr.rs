//! [`dw_core::boosts::Route::Attr`] boosts: pin the player's FloatAttribute base values.

use super::{ActionCall, Game, Player};
use crate::log;
use dw_core::boosts::{Boost, Route, BOOSTS};
use dw_core::features::SPEED_MULTIPLIER;
use dw_core::Toggles;
use std::collections::{HashMap, HashSet};
use std::sync::{LazyLock, Mutex, OnceLock};

const BASE_EPSILON: f32 = 1.0e-5;
/// `Toggles::speed_x2` rides on this module: movement speed comes from the
/// `MovementSpeedMultiplier` attribute (`DominionMovementComponent.MovemementSpeedMultiplierAttributeClass`),
/// not from the component field of the same name. Outside the boost bit range.
const SPEED_BIT: u8 = 200;
static STATE: LazyLock<Mutex<State>> = LazyLock::new(|| Mutex::new(State::default()));
static VALID_BASE: OnceLock<bool> = OnceLock::new();

#[derive(Clone, Copy)]
struct Target {
    bit: u8,
    name: &'static str,
    class: &'static str,
    value: f32,
}

struct Original {
    target: Target,
    base: f32,
    /// The value the game was reading before the boost (`Game::cached`).
    cached: Option<f32>,
}

type LogKey = (u8, &'static str, &'static str);

#[derive(Default)]
struct State {
    player: Option<(u64, u64)>,
    originals: HashMap<u64, Original>,
    applied: HashSet<(u8, &'static str)>,
    noted: HashSet<LogKey>,
}

/// Keep the first enabled entry for each class, in table order.
fn wanted_attributes(table: &[Boost], enabled: u64) -> (Vec<Target>, Vec<Target>) {
    let mut seen = HashSet::new();
    let mut wanted = Vec::new();
    let mut duplicates = Vec::new();
    for boost in table.iter().filter(|b| b.on(enabled)) {
        let Route::Attr(attrs) = boost.route else { continue };
        for &(class, value) in attrs {
            let target = Target { bit: boost.bit, name: boost.en, class, value };
            if seen.insert(class) {
                wanted.push(target);
            } else {
                duplicates.push(target);
            }
        }
    }
    (wanted, duplicates)
}

fn note(noted: &mut HashSet<LogKey>, target: Target, reason: &'static str, msg: impl FnOnce() -> String) {
    if noted.insert((target.bit, target.class, reason)) {
        log::line(&msg());
    }
}

/// The base accessors use the offset resolved in Game::init.
fn valid_base(g: &Game) -> bool {
    *VALID_BASE.get_or_init(|| {
        let valid = g.r.find_type("FloatAttribute")
            .and_then(|c| g.r.find_property(c, "BaseValue"))
            .is_some_and(|p| p.type_name == "FloatProperty" && p.size == 4 && u64::try_from(p.offset).ok() == Some(g.off.base_value));
        if !valid {
            log::line("attribute boosts: FloatAttribute.BaseValue missing or invalid; expected a 4-byte FloatProperty");
        }
        valid
    })
}

/// Validate the reflected buffers and objects before Game::value calls ProcessEvent.
fn effective_value(g: &Game, p: &Player, attr: u64) -> Result<f32, String> {
    if let (Some(component), Some(f)) = (p.attributes, &g.get_attribute) {
        if !g.r.is_object(component) || !g.r.is_object(f.object) {
            return Err("attribute component or function is no longer live".into());
        }
        let call = ActionCall::new(f)?;
        call.param("FloatAttribute", "ClassProperty", Some(8))?;
        call.param("OutAttributeValue", "FloatProperty", Some(4))?;
        call.param("OutbFound", "BoolProperty", Some(1))?;
    }
    g.value(p, attr).ok_or_else(|| "attribute value was not returned".into())
}

/// Tell listeners such as movement that `attr` changed. The handler broadcasts the cached
/// value (`Game::cached`), so write that first: it does not recalculate anything.
fn notify(g: &Game, p: &Player, attr: u64) -> Result<(), String> {
    let component = p.attributes.filter(|&c| g.r.is_object(c)).ok_or("attribute component not live")?;
    let function = g.action_function(component, "OnAttributeChanged")?;
    let mut call = ActionCall::new(&function)?;
    call.set("Attribute", "ObjectProperty", &attr.to_le_bytes())?;
    call.call(component);
    Ok(())
}

/// Restore old owners first, so a new winner can save the unboosted base.
fn restore(g: &Game, p: &Player, st: &mut State, wanted: &[Target]) {
    let mut restored = HashMap::<_, usize>::new();
    let noted = &mut st.noted;
    st.originals.retain(|&attr, saved| {
        let Target { bit, name, class, .. } = saved.target;
        if p.attrs.get(class) == Some(&attr) && wanted.iter().any(|a| a.bit == bit && a.class == class) {
            return true;
        }
        if !g.r.is_object(attr) {
            note(noted, saved.target, "missing", || format!("boost {name}: attribute {class} not found"));
            return false;
        }
        if !g.set_base(attr, saved.base) {
            note(noted, saved.target, "restore", || format!("boost {name}: could not restore {class}.BaseValue"));
            return true;
        }
        // limit: puts back the value read when the boost started; a modifier gained
        // meanwhile shows up at the game's next recalculation, not here.
        if let Some(cached) = saved.cached {
            g.set_cached(p, attr, cached);
        }
        if let Err(err) = notify(g, p, attr) {
            note(noted, saved.target, "notify", || format!("boost {name}: {class} restored, OnAttributeChanged failed: {err}"));
        }
        *restored.entry((bit, name)).or_default() += 1;
        false
    });
    for ((_, name), count) in restored {
        log::line(&format!("boost {name}: restored {count} attributes"));
    }
}

/// Game thread, every tick while a player is ready.
pub(super) fn pass(g: &Game, p: &Player, t: &Toggles) {
    let Ok(mut st) = STATE.lock() else { return };
    if st.player != Some((p.pc, p.pawn)) {
        st.player = Some((p.pc, p.pawn));
        st.originals.clear();
        st.applied.clear();
    }

    let (mut wanted, duplicates) = wanted_attributes(BOOSTS, t.boosts);
    // limit: assumes the multiplier's base is 1, so x2 is pinned as 2.0.
    if t.speed_x2 && wanted.iter().all(|w| w.class != "MovementSpeedMultiplier") {
        wanted.push(Target { bit: SPEED_BIT, name: "Move speed x2", class: "MovementSpeedMultiplier", value: SPEED_MULTIPLIER });
    }
    for target @ Target { name, class, .. } in duplicates {
        note(&mut st.noted, target, "duplicate", || {
            format!("boost {name}: attribute {class} already claimed by an earlier enabled boost")
        });
    }
    if (wanted.is_empty() && st.originals.is_empty()) || !valid_base(g) {
        return;
    }
    restore(g, p, &mut st, &wanted);

    for target @ Target { bit, name, class, value } in wanted {
        let Some(attr) = p.attrs.get(class).copied().filter(|&a| g.r.is_object(a)) else {
            note(&mut st.noted, target, "missing", || format!("boost {name}: attribute {class} not found"));
            continue;
        };
        let saved = st.originals.get(&attr);
        if saved.is_some_and(|s| s.target.bit != bit || s.target.class != class) {
            // The prior owner's restore failed; retry it before taking over.
            continue;
        }
        let first = saved.is_none();
        let Some(base) = g.base(attr) else {
            note(&mut st.noted, target, "read", || format!("boost {name}: could not read {class}.BaseValue"));
            continue;
        };
        let matches = (base - value).abs() <= BASE_EPSILON;
        if !matches && !g.set_base(attr, value) {
            note(&mut st.noted, target, "write", || format!("boost {name}: could not write {class}.BaseValue"));
            continue;
        }
        let cached = g.cached(p, attr);
        if cached.is_none() {
            note(&mut st.noted, target, "cache", || format!("boost {name}: cached value of {class} not found"));
        }
        // limit: pins the value the game reads, so a modifier (slow, perk) is overridden while on.
        let stale = cached.is_some_and(|c| (c - value).abs() > BASE_EPSILON);
        if stale && !g.set_cached(p, attr, value) {
            note(&mut st.noted, target, "cache write", || format!("boost {name}: could not write the cached value of {class}"));
        }
        if !matches || stale {
            if let Err(err) = notify(g, p, attr) {
                note(&mut st.noted, target, "notify", || format!("boost {name}: {class} OnAttributeChanged failed: {err}"));
            }
        }
        if first {
            st.originals.insert(attr, Original { target, base, cached });
        } else if !matches || stale {
            note(&mut st.noted, target, "rewrite", || {
                format!("boost {name}: game rewrote {class} (base {base}, cached {cached:?}), re-pinned")
            });
        }
        if st.applied.insert((bit, class)) {
            let effective = match effective_value(g, p, attr) {
                Ok(v) => v.to_string(),
                Err(err) => format!("unavailable: {err}"),
            };
            log::line(&format!("boost {name}: {class} base {base} -> {value} (effective {effective})"));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dw_core::boosts::{Category, Op};

    const fn boost(bit: u8, route: Route) -> Boost {
        Boost { bit, en: "Test boost", pt: "", hint_en: "", hint_pt: "", category: Category::Combat, route }
    }

    const TABLE: &[Boost] = &[
        boost(4, Route::Attr(&[("Shared", 1.0)])),
        boost(0, Route::Attr(&[("Shared", 2.0), ("Other", 3.0)])),
        boost(2, Route::Field { class: "Shared", field: "BaseValue", op: Op::Set(4.0) }),
    ];

    #[test]
    fn first_enabled_attribute_route_in_table_order_wins() {
        let (wanted, duplicates) = wanted_attributes(TABLE, (1 << 4) | 1 | (1 << 2));
        let targets: Vec<_> = wanted.iter().map(|a| (a.bit, a.class, a.value)).collect();
        assert_eq!(targets, [(4, "Shared", 1.0), (0, "Other", 3.0)]);
        let skipped: Vec<_> = duplicates.iter().map(|a| (a.bit, a.class)).collect();
        assert_eq!(skipped, [(0, "Shared")]);
    }

    #[test]
    fn disabled_attribute_route_does_not_claim_a_class() {
        let (wanted, duplicates) = wanted_attributes(TABLE, 1);
        let targets: Vec<_> = wanted.iter().map(|a| (a.bit, a.class, a.value)).collect();
        assert_eq!(targets, [(0, "Shared", 2.0), (0, "Other", 3.0)]);
        assert!(duplicates.is_empty());
    }

    #[test]
    fn field_only_selection_has_no_attribute_targets() {
        let (wanted, duplicates) = wanted_attributes(TABLE, 1 << 2);
        assert!(wanted.is_empty());
        assert!(duplicates.is_empty());
    }
}
