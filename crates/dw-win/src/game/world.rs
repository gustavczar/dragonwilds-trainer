//! Movement and world: fly, noclip, no fall damage, speed, jump, free teleports,
//! no durability loss; reveal map, teleport to waypoint, clear weather, grow crops.

use std::collections::HashSet;
use std::sync::Mutex;

use super::{ActionCall, ActionReport, Game, MEM, Player, array_param};
use crate::{log, mem};
use dw_core::features::{FLY_VERTICAL_SPEED, JUMP_MULTIPLIER, SPEED_MULTIPLIER};
use dw_core::reflection::FUNC_NATIVE;
use dw_core::{Action, FunctionInfo, Memory, MemoryExt, Toggles};
use windows_sys::Win32::System::Threading::GetCurrentProcessId;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_CONTROL, VK_SPACE};
use windows_sys::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};

const FLYING: u8 = 5;
const FALLING: u8 = 3;
const TELEPORT_COMPONENTS: [&str; 2] = ["LodestoneTeleportationComponent", "KebbitBurrowTeleportationComponent"];
static STATE: Mutex<Option<WorldState>> = Mutex::new(None);

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
enum Switch {
    Fly,
    Noclip,
    FallDamage,
    Speed,
    Jump,
    FreeTeleport,
    Durability,
}

#[derive(Default)]
struct WorldState {
    player: (u64, u64),
    attempted: HashSet<Switch>,
    teleporters: Option<Vec<u64>>,
    patches: Vec<Patch>,
    notes: HashSet<(Switch, &'static str)>,
}

/// Keeps originals with the object that supplied them, including across pawn changes.
struct Patch {
    player: (u64, u64),
    switch: Switch,
    object: u64,
    index: i32,
    class: u64,
    route: &'static str,
    value: Override,
    failed: bool,
}

enum Override {
    Float { at: u64, original: f32, target: f32 },
    Durability { at: u64, original: i32 },
    Bool { control: BoolControl, original: bool, target: bool },
    Fly(Flight),
}

enum BoolControl {
    Bit(Bit),
    Setter { function: FunctionInfo, param: &'static str, read: BoolRead },
}

enum BoolRead {
    Getter(FunctionInfo),
    Bit(Bit),
}

#[derive(Clone, Copy)]
struct Bit {
    at: u64,
    mask: u8,
}

struct Flight {
    mode_at: u64,
    velocity_z: u64,
    set_mode: FunctionInfo,
    cheat: Bit,
    original_mode: u8,
    original_cheat: bool,
    original_z: f64,
    last_z: Option<f64>,
}

fn offset(g: &Game, owner: u64, name: &str, kind: &str, size: i32) -> Result<u64, String> {
    let owner_size = MEM.read_u32(owner + g.r.layout.ustruct_size).unwrap_or(0);
    g.r.find_property(owner, name)
        .filter(|p| p.type_name == kind && p.size == size && p.offset >= 0
            && p.offset.checked_add(size).is_some_and(|end| end as u32 <= owner_size))
        .map(|p| p.offset as u64)
        .ok_or_else(|| format!("{name} unavailable or not {kind} ({size} bytes)"))
}

fn object_class(g: &Game, object: u64) -> Result<u64, String> {
    g.r.class_of(object).filter(|_| g.r.is_object(object)).ok_or_else(|| "live object unavailable".into())
}

fn class_ancestor(g: &Game, object: u64, name: &str) -> Option<u64> {
    let mut class = object_class(g, object).ok()?;
    for _ in 0..64 {
        if g.r.object_name(class).as_deref() == Some(name) {
            return Some(class);
        }
        class = g.r.super_of(class)?;
    }
    None
}

fn object_field(g: &Game, object: u64, name: &str, class: &str) -> Option<u64> {
    let at = offset(g, object_class(g, object).ok()?, name, "ObjectProperty", 8).ok()?;
    g.ptr(object, at).filter(|&value| g.r.is_a(value, class))
}

fn component(g: &Game, actor: u64, class: &str) -> Option<u64> {
    object_field(g, actor, class, class)
        .or_else(|| g.actor_component(actor, class))
        .filter(|&value| g.r.outer_of(value) == Some(actor))
}

fn movement(g: &Game, pawn: u64) -> Result<u64, String> {
    object_field(g, pawn, "CharacterMovement", "DominionMovementComponent")
        .filter(|&o| g.r.outer_of(o) == Some(pawn))
        .ok_or_else(|| "Character.CharacterMovement is not a live DominionMovementComponent".into())
}

// FProperty's payload follows Offset_Internal, RepNotifyFunc and four links.
fn payload(g: &Game, field: u64) -> u64 {
    field + g.r.layout.fproperty_offset + 4 + 8 + 4 * 8
}

/// Finds a directly declared FField for metadata that PropertyInfo does not expose.
fn field(g: &Game, owner: u64, name: &str, kind: &str, size: i32) -> Option<u64> {
    let l = &g.r.layout;
    let mut field = MEM.read_u64(owner + l.ustruct_child_properties)?;
    for _ in 0..4096 {
        if field < 0x10000 || field & 7 != 0 {
            return None;
        }
        let fname = field.checked_add(l.ffield_name)?;
        if g.r.name(MEM.read_u32(fname)?, MEM.read_u32(fname.checked_add(4)?)?).as_deref() == Some(name) {
            let class = MEM.read_u64(field.checked_add(l.ffield_class)?)?;
            let actual = g.r.name(MEM.read_u32(class)?, MEM.read_u32(class.checked_add(4)?)?)?;
            return (actual == kind && MEM.read_i32(field.checked_add(l.fproperty_element_size)?)? == size).then_some(field);
        }
        field = MEM.read_u64(field.checked_add(l.ffield_next)?)?;
    }
    None
}

fn bool_mask([size, byte, mask, field_mask]: [u8; 4]) -> Option<u8> {
    (size == 1 && byte == 0 && mask.is_power_of_two()
        && (field_mask == mask || (field_mask == u8::MAX && mask == 1))).then_some(mask)
}

fn reflected_bool_mask(g: &Game, owner: u64, name: &str) -> Option<u8> {
    let mut data = [0; 4];
    let field = field(g, owner, name, "BoolProperty", 1)?;
    MEM.read(payload(g, field), &mut data).then_some(())?;
    bool_mask(data)
}

impl Bit {
    fn find(g: &Game, object: u64, owner: &str, name: &str) -> Result<Self, String> {
        let class = class_ancestor(g, object, owner).ok_or_else(|| format!("{owner} class unavailable"))?;
        let at = object + offset(g, class, name, "BoolProperty", 1)?;
        let mask = reflected_bool_mask(g, class, name)
            .ok_or_else(|| format!("{owner}.{name} has unsupported FBoolProperty byte offset or mask"))?;
        Ok(Self { at, mask })
    }

    fn read(self) -> Result<bool, String> {
        Ok(MEM.read_u8(self.at).ok_or("boolean unreadable")? & self.mask != 0)
    }

    fn write(self, value: bool) -> Result<(), String> {
        let current = MEM.read_u8(self.at).ok_or("boolean unreadable")?;
        let next = if value { current | self.mask } else { current & !self.mask };
        write_if_changed(self.at, current, next)
    }
}

fn write_if_changed<T: Copy + PartialEq>(at: u64, old: T, new: T) -> Result<(), String> {
    if old == new || mem::write(at, new) { Ok(()) } else { Err("memory write failed".into()) }
}

fn call_on<'a>(g: &Game, object: u64, function: &'a FunctionInfo) -> Result<ActionCall<'a>, String> {
    if !g.r.is_object(object) || !g.r.is_object(function.object) {
        return Err(format!("{} target or function expired", function.name));
    }
    ActionCall::new(function)
}

fn native(g: &Game, object: u64, name: &str) -> Result<FunctionInfo, String> {
    let function = g.action_function(object, name)?;
    if function.flags & FUNC_NATIVE == 0 {
        return Err(format!("{name} has no native implementation"));
    }
    Ok(function)
}

impl BoolControl {
    fn read(&self, g: &Game, object: u64) -> Result<bool, String> {
        match self {
            Self::Bit(bit) | Self::Setter { read: BoolRead::Bit(bit), .. } => bit.read(),
            Self::Setter { read: BoolRead::Getter(getter), .. } => call_on(g, object, getter)?.returned_bool(object),
        }
    }

    fn set(&self, g: &Game, object: u64, target: bool) -> Result<(), String> {
        match self {
            Self::Bit(bit) => bit.write(target),
            Self::Setter { function, param, .. } => {
                if self.read(g, object)? != target {
                    let mut call = call_on(g, object, function)?;
                    call.set(param, "BoolProperty", &[u8::from(target)])?;
                    call.call(object);
                    if self.read(g, object)? != target {
                        return Err(format!("{} did not change the value", function.name));
                    }
                }
                Ok(())
            }
        }
    }
}

/// The shipping setter writes a private byte. Accept only its known wrapper shape
/// and obtain the displacement from the reflected native function at runtime.
fn fall_flag_offset(code: &[u8; 0x85], inherited: u32, size: u32) -> Option<u64> {
    const PROLOGUE: [u8; 27] = [
        0x48, 0x89, 0x5c, 0x24, 0x10, 0x48, 0x89, 0x74, 0x24, 0x18, 0x57, 0x48, 0x83, 0xec,
        0x20, 0x33, 0xff, 0x48, 0x8b, 0xda, 0x89, 0x7c, 0x24, 0x30, 0x48, 0x8b, 0xf1,
    ];
    const STORE: [u8; 5] = [0x0f, 0x95, 0xc0, 0x88, 0x86]; // setne al; mov [rsi+disp32], al
    const EPILOGUE: [u8; 11] = [0x48, 0x8b, 0x74, 0x24, 0x40, 0x48, 0x83, 0xc4, 0x20, 0x5f, 0xc3];
    if !code.starts_with(&PROLOGUE) || code[0x71..0x76] != STORE || !code.ends_with(&EPILOGUE) {
        return None;
    }
    let at = u32::from_le_bytes(code[0x76..0x7a].try_into().ok()?);
    (inherited..size).contains(&at).then_some(u64::from(at))
}

fn fall_control(g: &Game, movement: u64) -> Result<BoolControl, String> {
    let setter = native(g, movement, "SetFallDamageImmune")?;
    let param = "bInFallDamageImmune";
    call_on(g, movement, &setter)?.param(param, "BoolProperty", Some(1))?;
    let class = class_ancestor(g, movement, "DominionMovementComponent").ok_or("DominionMovementComponent unavailable")?;
    let size_at = g.r.layout.ustruct_size;
    let size = MEM.read_u32(class + size_at).ok_or("DominionMovementComponent size unavailable")?;
    let super_class = g.r.super_of(class).ok_or("CharacterMovementComponent unavailable")?;
    let inherited = MEM.read_u32(super_class + size_at).ok_or("CharacterMovementComponent size unavailable")?;
    let entry = MEM.read_u64(setter.object + g.r.layout.ufunction_func).ok_or("fall immunity setter address unreadable")?;
    let mut code = [0; 0x85];
    let at = MEM.read(entry, &mut code).then(|| fall_flag_offset(&code, inherited, size))
        .flatten().map(|at| movement + at)
        .filter(|&at| matches!(MEM.read_u8(at), Some(0 | 1)))
        .ok_or("SetFallDamageImmune private flag could not be validated for restoration")?;
    Ok(BoolControl::Setter { function: setter, param, read: BoolRead::Bit(Bit { at, mask: 1 }) })
}

impl Flight {
    fn find(g: &Game, object: u64) -> Result<Self, String> {
        let class = object_class(g, object)?;
        let velocity = class_ancestor(g, object, "MovementComponent")
            .and_then(|owner| field(g, owner, "Velocity", "StructProperty", 24))
            .and_then(|f| g.r.struct_property_type(f))
            .filter(|(name, size)| name == "Vector" && *size == 24)
            .ok_or("MovementComponent.Velocity is not a 24-byte FVector")?;
        let velocity_z = object + offset(g, class, "Velocity", "StructProperty", velocity.1)? + 16;
        let mode_at = object + offset(g, class, "MovementMode", "ByteProperty", 1)?;
        let original_mode = MEM.read_u8(mode_at).filter(|n| *n < 7).ok_or("MovementMode unreadable or out of range")?;
        let cheat = Bit::find(g, object, "CharacterMovementComponent", "bCheatFlying")?;
        let set_mode = native(g, object, "SetMovementMode")?;
        let call = call_on(g, object, &set_mode)?;
        call.param("NewMovementMode", "ByteProperty", Some(1))?;
        call.param("NewCustomMode", "ByteProperty", Some(1))?;
        Ok(Self {
            mode_at, velocity_z, set_mode, cheat, original_mode, original_cheat: cheat.read()?,
            original_z: read_z(velocity_z)?, last_z: None,
        })
    }

    fn mode(&self) -> Result<u8, String> {
        MEM.read_u8(self.mode_at).ok_or_else(|| "MovementMode unreadable".into())
    }

    fn set_mode(&self, g: &Game, object: u64, mode: u8) -> Result<(), String> {
        if self.mode()? != mode {
            let mut call = call_on(g, object, &self.set_mode)?;
            call.set("NewMovementMode", "ByteProperty", &[mode])?;
            call.set("NewCustomMode", "ByteProperty", &[0])?;
            call.call(object);
            if self.mode()? != mode {
                return Err(format!("SetMovementMode refused mode {mode}"));
            }
        }
        Ok(())
    }

    fn apply(&mut self, g: &Game, object: u64) -> Result<(), String> {
        self.set_mode(g, object, FLYING)?;
        self.cheat.write(true)?;
        // limit: 4 Hz input updates make vertical movement step-like.
        let old_z = read_z(self.velocity_z)?;
        let target = vertical_input();
        write_if_changed(self.velocity_z, old_z, target)?;
        if old_z != target || self.last_z.is_some() {
            self.last_z = Some(target);
        }
        Ok(())
    }

    fn restore(&mut self, g: &Game, object: u64) -> Result<(), String> {
        let flying = self.mode()? == FLYING;
        let velocity = if let Some(last_z) = self.last_z {
            read_z(self.velocity_z).and_then(|current| {
                if current != last_z {
                    return Ok(());
                }
                let target = if self.original_mode == FLYING { self.original_z } else { 0.0 };
                write_if_changed(self.velocity_z, current, target)
            })
        } else {
            Ok(())
        };
        let cheat = self.cheat.write(self.original_cheat);
        let mode = if flying && self.original_mode != FLYING { self.set_mode(g, object, FALLING) } else { Ok(()) };
        velocity.and(cheat).and(mode)
    }
}

fn read_z(at: u64) -> Result<f64, String> {
    MEM.read_u64(at).map(f64::from_bits).filter(|v| v.is_finite()).ok_or_else(|| "Velocity.Z unreadable or nonfinite".into())
}

fn vertical_input() -> f64 {
    let mut pid = 0;
    // SAFETY: pid is a writable output and the key-state calls take virtual-key integers.
    unsafe {
        GetWindowThreadProcessId(GetForegroundWindow(), &mut pid);
        if pid != GetCurrentProcessId() {
            return 0.0;
        }
        let up = i32::from(GetAsyncKeyState(i32::from(VK_SPACE)) < 0);
        let down = i32::from(GetAsyncKeyState(i32::from(VK_CONTROL)) < 0);
        f64::from(up - down) * f64::from(FLY_VERTICAL_SPEED)
    }
}

impl Override {
    fn boolean(g: &Game, object: u64, control: BoolControl, target: bool) -> Result<Self, String> {
        let original = control.read(g, object)?;
        Ok(Self::Bool { control, original, target })
    }

    fn set(&mut self, g: &Game, object: u64, active: bool) -> Result<(), String> {
        match self {
            Self::Float { at, original, target } => {
                write_if_changed(*at, MEM.read_f32(*at).ok_or("float unreadable")?, if active { *target } else { *original })
            }
            Self::Durability { at, original } => {
                write_if_changed(*at, MEM.read_i32(*at).ok_or("DurabilityLossRate unreadable")?, if active { 0 } else { *original })
            }
            Self::Bool { control, original, target } => control.set(g, object, if active { *target } else { *original }),
            Self::Fly(fly) if active => fly.apply(g, object),
            Self::Fly(fly) => fly.restore(g, object),
        }
    }

    fn detail(&self) -> String {
        match self {
            Self::Float { original, target, .. } => format!("{original} -> {target}"),
            Self::Durability { original, .. } => format!("{original} -> 0"),
            Self::Bool { original, target, .. } => format!("{original} -> {target}"),
            Self::Fly(fly) => format!(
                "mode {} -> {FLYING}, bCheatFlying {} -> true, Velocity.Z {} -> {} (Space/Ctrl ±{FLY_VERTICAL_SPEED})",
                fly.original_mode, fly.original_cheat, fly.original_z, fly.last_z.unwrap_or(fly.original_z),
            ),
        }
    }
}

impl Patch {
    fn find(g: &Game, p: &Player, switch: Switch, teleporter: Option<u64>) -> Result<Self, String> {
        let (object, route, value) = match switch {
            Switch::Fly => {
                let m = movement(g, p.pawn)?;
                (m, "CharacterMovementComponent.SetMovementMode", Override::Fly(Flight::find(g, m)?))
            }
            Switch::Noclip => {
                let function = native(g, p.pawn, "SetActorEnableCollision")?;
                let param = "bNewActorEnableCollision";
                call_on(g, p.pawn, &function)?.param(param, "BoolProperty", Some(1))?;
                let read = BoolRead::Getter(native(g, p.pawn, "GetActorEnableCollision")?);
                let control = BoolControl::Setter { function, param, read };
                (p.pawn, "Actor.SetActorEnableCollision", Override::boolean(g, p.pawn, control, false)?)
            }
            Switch::FallDamage => {
                let m = movement(g, p.pawn)?;
                (m, "DominionMovementComponent.SetFallDamageImmune", Override::boolean(g, m, fall_control(g, m)?, true)?)
            }
            Switch::Speed | Switch::Jump => {
                let m = movement(g, p.pawn)?;
                let (name, route, multiplier) = if switch == Switch::Speed {
                    ("MovementSpeedMultiplier", "DominionMovementComponent.MovementSpeedMultiplier", SPEED_MULTIPLIER)
                } else {
                    ("JumpZVelocity", "CharacterMovementComponent.JumpZVelocity", JUMP_MULTIPLIER)
                };
                let at = m + offset(g, object_class(g, m)?, name, "FloatProperty", 4)?;
                let original = MEM.read_f32(at).ok_or_else(|| format!("{route} unreadable"))?;
                let target = original * multiplier;
                if !target.is_finite() {
                    return Err(format!("{route} has invalid value {original}"));
                }
                (m, route, Override::Float { at, original, target })
            }
            Switch::FreeTeleport => {
                let o = teleporter.ok_or("controller's teleportation components unavailable")?;
                let bit = Bit::find(g, o, "BaseTeleportationComponent", "bEnableTeleportationCost")?;
                (o, "BaseTeleportationComponent.bEnableTeleportationCost", Override::boolean(g, o, BoolControl::Bit(bit), false)?)
            }
            Switch::Durability => {
                let o = component(g, p.pawn, "ItemDurabilityComponent").ok_or("pawn's ItemDurabilityComponent unavailable")?;
                let at = o + offset(g, object_class(g, o)?, "DurabilityLossRate", "IntProperty", 4)?;
                let original = MEM.read_i32(at).ok_or("DurabilityLossRate unreadable")?;
                (o, "ItemDurabilityComponent.DurabilityLossRate", Override::Durability { at, original })
            }
        };
        let class = object_class(g, object)?;
        let index = MEM.read_i32(object + g.r.layout.uobject_index).ok_or("object index unreadable")?;
        Ok(Self { player: (p.pc, p.pawn), switch, object, index, class, route, value, failed: false })
    }

    fn live(&self, g: &Game) -> bool {
        g.r.is_object(self.object) && g.r.class_of(self.object) == Some(self.class)
            && MEM.read_i32(self.object + g.r.layout.uobject_index) == Some(self.index)
    }
}

fn teleporters(g: &Game, pc: u64) -> Vec<u64> {
    let mut found = TELEPORT_COMPONENTS.map(|class| component(g, pc, class));
    if found.iter().any(Option::is_none) {
        for i in 0..g.r.object_count().unwrap_or(0) {
            let Some(o) = g.r.object_at(i) else { continue };
            if g.r.outer_of(o) != Some(pc) || !g.r.is_object(o) {
                continue;
            }
            for (slot, class) in found.iter_mut().zip(TELEPORT_COMPONENTS) {
                if slot.is_none() && g.r.is_a(o, class) {
                    *slot = Some(o);
                }
            }
            if found.iter().all(Option::is_some) {
                break;
            }
        }
    }
    found.into_iter().flatten().collect()
}

fn note(notes: &mut HashSet<(Switch, &'static str)>, switch: Switch, stage: &'static str, msg: &str) {
    if notes.insert((switch, stage)) {
        log::line(&format!("world {switch:?} {stage}: {msg}"));
    }
}

/// Runs at 4 Hz. Restore old or disabled patches before sampling fresh values.
pub(super) fn pass(g: &Game, p: &Player, t: &Toggles) {
    let Ok(mut guard) = STATE.lock() else { return };
    let st = guard.get_or_insert_with(WorldState::default);
    // Noclip only with fly: without it the player would drop through the ground.
    let enabled = [
        (Switch::Fly, t.fly), (Switch::Noclip, t.noclip && t.fly), (Switch::FallDamage, t.no_fall_damage),
        // Speed x2 runs through the MovementSpeedMultiplier attribute (boosts_attr.rs).
        (Switch::Speed, false), (Switch::Jump, t.high_jump),
        (Switch::FreeTeleport, t.free_teleport), (Switch::Durability, t.no_durability_loss),
    ];
    let player = (p.pc, p.pawn);
    if st.player != player {
        st.player = player;
        st.attempted.clear();
        st.teleporters = None;
    }
    st.patches.retain_mut(|patch| {
        let wanted = patch.player == player && enabled.contains(&(patch.switch, true));
        if !patch.live(g) {
            if wanted {
                note(&mut st.notes, patch.switch, "unavailable", &format!("{} target expired", patch.route));
            }
            return false;
        }
        if wanted && !patch.failed {
            return true;
        }
        match patch.value.set(g, patch.object, false) {
            Ok(()) => false,
            Err(err) => {
                note(&mut st.notes, patch.switch, "restore failed", &format!("{}: {err}", patch.route));
                true
            }
        }
    });

    for (switch, on) in enabled {
        if !on {
            st.attempted.remove(&switch);
            continue;
        }
        if !st.attempted.insert(switch) {
            continue;
        }
        let targets = if switch == Switch::FreeTeleport {
            let found = st.teleporters.get_or_insert_with(|| teleporters(g, p.pc));
            if found.len() < TELEPORT_COMPONENTS.len() {
                note(&mut st.notes, switch, "unavailable", &format!("found {}/2 lodestone and kebbit-burrow components on the controller", found.len()));
            }
            found.iter().copied().map(Some).collect()
        } else {
            vec![None]
        };
        for target in targets {
            match Patch::find(g, p, switch, target) {
                Ok(patch) => {
                    if st.patches.iter().any(|prior| prior.switch == switch && prior.object == patch.object) {
                        // A failed restoration still owns the original for this object.
                        st.attempted.remove(&switch);
                    } else {
                        st.patches.push(patch);
                    }
                }
                Err(err) => note(&mut st.notes, switch, "unavailable", &err),
            }
        }
    }

    let mut applied = Vec::<(Switch, Vec<String>)>::new();
    st.patches.retain_mut(|patch| {
        if patch.player != player || patch.failed || !enabled.contains(&(patch.switch, true)) {
            return true;
        }
        if !patch.live(g) {
            note(&mut st.notes, patch.switch, "unavailable", &format!("{} target expired", patch.route));
            return false;
        }
        match patch.value.set(g, patch.object, true) {
            Ok(()) if !st.notes.contains(&(patch.switch, "applied")) => {
                let class = g.r.object_name(patch.class).unwrap_or_else(|| "unknown class".into());
                let detail = format!("{class} via {}: {}", patch.route, patch.value.detail());
                if let Some((_, details)) = applied.iter_mut().find(|(switch, _)| *switch == patch.switch) {
                    details.push(detail);
                } else {
                    applied.push((patch.switch, vec![detail]));
                }
            }
            Ok(()) => {}
            Err(err) => {
                patch.failed = true;
                note(&mut st.notes, patch.switch, "apply failed", &format!("{}: {err}", patch.route));
                let restore = if patch.live(g) { patch.value.set(g, patch.object, false) } else { Ok(()) };
                let Err(restore) = restore else { return false };
                note(&mut st.notes, patch.switch, "restore failed", &format!("{}: {restore}", patch.route));
            }
        }
        true
    });
    for (switch, details) in applied {
        note(&mut st.notes, switch, "applied", &format!("{} object(s), {}", details.len(), details.join(", ")));
    }
}

/// All four actions use the live local player as their world context.
pub(super) fn run(g: &Game, p: &Player, action: Action) -> Result<ActionReport, String> {
    if !g.r.is_object(p.pc) || !g.r.is_object(p.pawn) {
        return Err("local controller or pawn expired".into());
    }
    match action {
        Action::RevealMap => reveal_map(g, p),
        Action::TeleportToWaypoint => teleport_to_waypoint(g, p),
        Action::ClearWeather => clear_weather(g, p),
        Action::GrowCrops => grow_crops(g, p),
        _ => Err(format!("{action:?} is not a world action")),
    }
}

fn local_world(g: &Game) -> Result<u64, String> {
    g.ptr(g.engine, g.off.viewport).and_then(|view| g.ptr(view, g.off.world))
        .filter(|&world| g.r.is_a(world, "World")).ok_or_else(|| "live viewport world unavailable".into())
}

/// Loaded actors are outered to a level in their world. Skip templates and other worlds.
fn in_world(g: &Game, object: u64, world: u64) -> bool {
    let mut outer = object;
    for _ in 0..8 {
        let Some(next) = g.r.outer_of(outer) else { return false };
        if next == world {
            return true;
        }
        outer = next;
    }
    false
}

fn class_default(g: &Game, class: &str) -> Result<u64, String> {
    let ty = g.r.find_type(class).ok_or_else(|| format!("{class} class unavailable"))?;
    let name = format!("Default__{class}");
    (0..g.r.object_count().unwrap_or(0)).filter_map(|i| g.r.object_at(i)).find(|&o| {
        g.r.class_of(o) == Some(ty) && g.r.is_object(o) && g.r.object_name(o).as_deref() == Some(name.as_str())
    }).ok_or_else(|| format!("{name} unavailable"))
}

fn returned_bool(g: &Game, object: u64, name: &str) -> Result<bool, String> {
    let function = native(g, object, name)?;
    call_on(g, object, &function)?.returned_bool(object)
}

fn reveal_map(g: &Game, p: &Player) -> Result<ActionReport, String> {
    if !returned_bool(g, p.pc, "HasAuthority")? {
        return Err("DominionRuntimeBlueprintLibrary.RevealMapFog requires controller authority to update the save".into());
    }
    let world = local_world(g)?;
    let fog = component(g, p.pc, "RevealedMapFogComponent").ok_or("controller's RevealedMapFogComponent unavailable")?;
    let bitmap = fog + offset(g, object_class(g, fog)?, "RevealedMapRegionsBitmap", "UInt32Property", 4)?;
    let before = MEM.read_u32(bitmap).ok_or("RevealedMapRegionsBitmap unreadable")?;
    let regions = g.r.find_type("MapRegion").ok_or("MapRegion class unavailable")?;
    let region_id = offset(g, regions, "RegionID", "ByteProperty", 1)?;
    let library = class_default(g, "DominionRuntimeBlueprintLibrary")?;
    let function = native(g, library, "RevealMapFog")?;
    let mut reveal = call_on(g, library, &function)?;
    reveal.set("PlayerController", "ObjectProperty", &p.pc.to_le_bytes())?;
    reveal.param("Region", "ObjectProperty", Some(8))?;
    let mut seen = 0u32;
    let mut skipped = 0;
    // limit: region actors have to be loaded to use the native, save-aware reveal path.
    for region in g.live_instances(regions).filter(|&o| in_world(g, o, world)) {
        let Some(bit) = MEM.read_u8(region + region_id).and_then(|id| 1u32.checked_shl(u32::from(id))) else {
            skipped += 1;
            continue;
        };
        if (seen | before) & bit == 0 {
            reveal.set("Region", "ObjectProperty", &region.to_le_bytes())?;
            reveal.call(library);
        }
        seen |= bit;
    }
    if seen == 0 {
        return Err(format!("no loaded MapRegion with a valid 32-bit RegionID in the local world ({skipped} invalid)"));
    }
    if !g.r.is_object(fog) {
        return Err("RevealedMapFogComponent expired during RevealMapFog".into());
    }
    let after = MEM.read_u32(bitmap).ok_or("RevealedMapRegionsBitmap unreadable after RevealMapFog")?;
    let changed = (after & !before & seen).count_ones() as i32;
    let missing = (seen & !after).count_ones();
    Ok(ActionReport {
        ok: missing == 0 && skipped == 0, changed,
        detail: format!("DominionRuntimeBlueprintLibrary.RevealMapFog: {changed}/{} loaded MapRegion IDs newly revealed, {missing} refused, {skipped} invalid; bitmap {before:#010x} -> {after:#010x}", seen.count_ones()),
    })
}

fn vector_bytes(value: [f64; 3]) -> [u8; 24] {
    let mut bytes = [0; 24];
    for (slot, n) in bytes.as_chunks_mut::<8>().0.iter_mut().zip(value) {
        slot.copy_from_slice(&n.to_le_bytes());
    }
    bytes
}

fn vector(bytes: &[u8]) -> Option<[f64; 3]> {
    let slots = <&[u8; 24]>::try_from(bytes).ok()?.as_chunks::<8>().0;
    let [x, y, z] = slots else { return None };
    let xyz = [*x, *y, *z].map(f64::from_le_bytes);
    xyz.iter().all(|n| n.is_finite()).then_some(xyz)
}

fn hit_vector(g: &Game, hit: u64, bytes: &[u8], name: &str) -> Result<[f64; 3], String> {
    let at = offset(g, hit, name, "StructProperty", 24)? as usize;
    bytes.get(at..at + 24).and_then(vector).ok_or_else(|| format!("trace HitResult.{name} invalid"))
}

fn trace_ground(g: &Game, pawn: u64, [x, y, z]: [f64; 3]) -> Result<[f64; 3], String> {
    // limit: the downward Visibility trace needs loaded collision at the marker.
    const TRACE_HEIGHT: f64 = 100_000.0;
    let library = class_default(g, "KismetSystemLibrary")?;
    let trace = native(g, library, "LineTraceSingle")?;
    let mut call = call_on(g, library, &trace)?;
    let hit = g.r.find_type("HitResult").ok_or("HitResult struct unavailable")?;
    let hit_size = MEM.read_i32(hit + g.r.layout.ustruct_size).filter(|&n| n > 0)
        .ok_or("HitResult size unavailable")?;
    let out = call.param("OutHit", "StructProperty", Some(hit_size as usize))?;
    if field(g, trace.object, "OutHit", "StructProperty", hit_size).and_then(|f| g.r.struct_property_type(f))
        .is_none_or(|(name, size)| name != "HitResult" || size != hit_size)
    {
        return Err("LineTraceSingle.OutHit is not an FHitResult".into());
    }
    let at = offset(g, hit, "bStartPenetrating", "BoolProperty", 1)? as usize;
    let start_penetrating = reflected_bool_mask(g, hit, "bStartPenetrating").ok_or("HitResult.bStartPenetrating mask unavailable")?;
    let pawn_list = [pawn];
    call.set("WorldContextObject", "ObjectProperty", &pawn.to_le_bytes())?;
    call.set("Start", "StructProperty", &vector_bytes([x, y, z + TRACE_HEIGHT]))?;
    call.set("End", "StructProperty", &vector_bytes([x, y, z - TRACE_HEIGHT]))?;
    call.set("TraceChannel", "ByteProperty", &[0])?; // Default TraceTypeQuery1 is Visibility.
    call.set("bTraceComplex", "BoolProperty", &[0])?;
    call.set("ActorsToIgnore", "ArrayProperty", &array_param(pawn_list.as_ptr() as u64, 1))?;
    call.set("DrawDebugType", "ByteProperty", &[0])?;
    call.set("bIgnoreSelf", "BoolProperty", &[1])?;
    if !call.returned_bool(library)? {
        return Err("LineTraceSingle found no loaded collision below the waypoint".into());
    }
    let bytes = call.buf.get(out).ok_or("ground trace returned an invalid FHitResult")?;
    if bytes.get(at).is_none_or(|b| b & start_penetrating != 0) {
        return Err("ground trace started inside collision".into());
    }
    let impact = hit_vector(g, hit, bytes, "ImpactPoint")?;
    let normal = hit_vector(g, hit, bytes, "ImpactNormal")?;
    if normal[2] < 0.55 || (impact[0] - x).abs() > 1.0 || (impact[1] - y).abs() > 1.0
        || (impact[2] - z).abs() > TRACE_HEIGHT
    {
        return Err("ground trace did not hit a walkable surface under the waypoint".into());
    }
    Ok(impact)
}

fn teleport_to_waypoint(g: &Game, p: &Player) -> Result<ActionReport, String> {
    let map = component(g, p.pc, "MapCustomizationComponent")
        .or_else(|| component(g, p.pawn, "MapCustomizationComponent"))
        .ok_or("local MapCustomizationComponent unavailable")?;
    let world = local_world(g)?;
    let waypoint = object_field(g, map, "CurrentWaypoint", "Waypoint").filter(|&w| in_world(g, w, world))
        .ok_or("no live waypoint is placed in the local world")?;
    let location = native(g, waypoint, "K2_GetActorLocation")?;
    let position = call_on(g, waypoint, &location)?.returned::<24>(waypoint, "StructProperty")?;
    let position = vector(&position).filter(|xyz| xyz.iter().all(|v| v.abs() < 100_000_000.0))
        .ok_or("waypoint location is invalid")?;
    if !returned_bool(g, p.pawn, "GetActorEnableCollision")? {
        return Err("waypoint teleport needs pawn collision enabled for the landing check".into());
    }
    let capsule = object_field(g, p.pawn, "CapsuleComponent", "CapsuleComponent")
        .filter(|&c| object_field(g, p.pawn, "RootComponent", "CapsuleComponent") == Some(c))
        .ok_or("pawn's root capsule unavailable")?;
    if !returned_bool(g, capsule, "K2_IsQueryCollisionEnabled")? {
        return Err("waypoint teleport needs collision queries enabled on the pawn capsule".into());
    }
    let half_height = native(g, capsule, "GetScaledCapsuleHalfHeight")?;
    let half_height = f32::from_le_bytes(call_on(g, capsule, &half_height)?.returned(capsule, "FloatProperty")?);
    if !half_height.is_finite() || half_height <= 0.0 {
        return Err("pawn's capsule returned an invalid half-height".into());
    }
    let [x, y, ground] = trace_ground(g, p.pawn, position)?;
    let z = ground + f64::from(half_height) + 5.0;
    let rotation = native(g, p.pawn, "K2_GetActorRotation")?;
    let rotation = call_on(g, p.pawn, &rotation)?.returned::<24>(p.pawn, "StructProperty")?;
    if vector(&rotation).is_none() {
        return Err("pawn rotation is invalid".into());
    }
    let teleport = native(g, p.pawn, "K2_TeleportTo")?;
    let mut call = call_on(g, p.pawn, &teleport)?;
    call.set("DestLocation", "StructProperty", &vector_bytes([x, y, z]))?;
    call.set("DestRotation", "StructProperty", &rotation)?;
    if !call.returned_bool(p.pawn)? {
        return Err(format!("Actor.K2_TeleportTo rejected waypoint landing ({x:.1}, {y:.1}, {z:.1})"));
    }
    Ok(ActionReport { ok: true, changed: 1, detail: format!("MapCustomizationComponent.CurrentWaypoint -> Actor.K2_TeleportTo ({x:.1}, {y:.1}, {z:.1}), ground z={ground:.1}, capsule half-height={half_height:.1}") })
}

fn sunny_weather(g: &Game, setter: &FunctionInfo) -> Result<u8, String> {
    let field = field(g, setter.object, "Weather", "EnumProperty", 1).ok_or("TrySetWeather.Weather EnumProperty unavailable")?;
    let payload = payload(g, field);
    let enumeration = [payload, payload + 8].into_iter().filter_map(|at| MEM.read_u64(at))
        .find(|&o| g.r.is_object(o) && g.r.is_a(o, "Enum") && g.r.object_name(o).as_deref() == Some("EWeatherType"))
        .ok_or("TrySetWeather.Weather does not resolve to EWeatherType")?;
    // UEnum::Names: TArray<TPair<FName, int64>> after UField and the CppType FString.
    let names = enumeration + g.r.layout.ufield_next + 8 + 16;
    let data = MEM.read_u64(names).filter(|&at| at >= 0x10000 && at & 7 == 0).ok_or("EWeatherType names unavailable")?;
    let len = MEM.read_i32(names + 8).filter(|n| (2..=128).contains(n)).ok_or("EWeatherType name count invalid")?;
    let cap = MEM.read_i32(names + 12).ok_or("EWeatherType name capacity unavailable")?;
    if !(len..=256).contains(&cap) || data.checked_add(len as u64 * 16).is_none() {
        return Err("EWeatherType name array bounds invalid".into());
    }
    let mut default = false;
    let mut sunny = None;
    for i in 0..len as u64 {
        let row = data + i * 16;
        let name = MEM.read_u32(row).zip(MEM.read_u32(row + 4)).and_then(|(index, number)| g.r.name(index, number))
            .ok_or("EWeatherType contains an unreadable name")?;
        match name.as_str() {
            "EWeatherType::Default" => default = true,
            "EWeatherType::Sunny" => {
                let value = MEM.read_u64(row + 8).and_then(|v| u8::try_from(v).ok())
                    .ok_or("EWeatherType::Sunny value is unreadable or out of byte range")?;
                if sunny.replace(value).is_some() {
                    return Err("EWeatherType contains duplicate Sunny entries".into());
                }
            }
            _ => {}
        }
    }
    sunny.filter(|_| default).ok_or_else(|| "EWeatherType::Sunny unavailable in a validated enum table".into())
}

fn clear_weather(g: &Game, p: &Player) -> Result<ActionReport, String> {
    let library = class_default(g, "WeatherFunctionLibrary")?;
    let setter = native(g, library, "TrySetWeather")?;
    let pause = native(g, library, "PauseWeather")?;
    let current = native(g, library, "GetWeatherForLocalPlayer")?;
    let paused = native(g, library, "IsWeatherPaused")?;
    let sunny = sunny_weather(g, &setter)?;
    fn weather_call<'a>(g: &Game, library: u64, pc: u64, function: &'a FunctionInfo) -> Result<ActionCall<'a>, String> {
        let mut call = call_on(g, library, function)?;
        call.set("WorldContextObject", "ObjectProperty", &pc.to_le_bytes())?;
        Ok(call)
    }
    let mut set = weather_call(g, library, p.pc, &setter)?;
    let mut freeze = weather_call(g, library, p.pc, &pause)?;
    let mut weather = weather_call(g, library, p.pc, &current)?;
    let mut is_paused = weather_call(g, library, p.pc, &paused)?;
    let [before] = weather.returned(library, "EnumProperty")?;
    let was_paused = is_paused.returned_bool(library)?;
    set.set("Weather", "EnumProperty", &[sunny])?;
    freeze.set("bShouldPause", "BoolProperty", &[1])?;
    set.call(library);
    let [after] = weather.returned(library, "EnumProperty")?;
    if after != sunny {
        return Err(format!("WeatherFunctionLibrary.TrySetWeather requested Sunny ({sunny}), local weather {before} -> {after}"));
    }
    if !was_paused {
        freeze.call(library);
    }
    let now_paused = is_paused.returned_bool(library)?;
    let [after_pause] = weather.returned(library, "EnumProperty")?;
    Ok(ActionReport {
        ok: now_paused && after_pause == sunny, changed: i32::from(before != after_pause || was_paused != now_paused),
        detail: format!("WeatherFunctionLibrary.TrySetWeather EWeatherType::Sunny ({sunny}), local weather {before} -> {after_pause}; PauseWeather {was_paused} -> {now_paused}"),
    })
}

fn grow_crops(g: &Game, p: &Player) -> Result<ActionReport, String> {
    let command = component(g, p.pc, "FarmCommandComponent")
        .or_else(|| component(g, p.pawn, "FarmCommandComponent"))
        .ok_or("local FarmCommandComponent unavailable")?;
    let world = local_world(g)?;
    let slots = g.r.find_type("FarmSlotComponent").ok_or("FarmSlotComponent class unavailable")?;
    let rpc = native(g, command, "Server_TryRapidGrow")?;
    let mut grow = call_on(g, command, &rpc)?;
    grow.param("PlotID", "UInt64Property", Some(8))?;
    let instigator_field = field(g, rpc.object, "Instigator", "ObjectProperty", 8).ok_or("Server_TryRapidGrow.Instigator metadata unavailable")?;
    let instigator_class = MEM.read_u64(payload(g, instigator_field))
        .filter(|&o| g.r.is_object(o) && g.r.is_a(o, "Class")).ok_or("Server_TryRapidGrow.Instigator class unavailable")?;
    let instigator = [p.pawn, p.pc].into_iter().find(|&o| g.r.is_object(o) && g.is_instance(o, instigator_class))
        .ok_or("neither the local pawn nor controller matches Server_TryRapidGrow.Instigator")?;
    grow.set("Instigator", "ObjectProperty", &instigator.to_le_bytes())?;
    let mut ids = HashSet::new();
    let mut eligible = Vec::new();
    let mut found = 0;
    let mut invalid = 0;
    for slot in g.live_instances(slots).filter(|&o| in_world(g, o, world)) {
        found += 1;
        let rapid = native(g, slot, "CanRapidGrow")?;
        if !call_on(g, slot, &rapid)?.returned_bool(slot)? {
            continue;
        }
        let harvest = native(g, slot, "CanHarvest")?;
        if call_on(g, slot, &harvest)?.returned_bool(slot)? {
            continue;
        }
        let plot = native(g, slot, "GetPlotID")?;
        let id = u64::from_le_bytes(call_on(g, slot, &plot)?.returned(slot, "Int64Property")?);
        if id == 0 || id == u64::MAX {
            invalid += 1;
        } else if ids.insert(id) {
            eligible.push((slot, id, harvest));
        }
    }
    if found == 0 {
        return Err("no loaded FarmSlotComponent in the local world".into());
    }
    let mut requested = 0;
    let mut changed = 0;
    for (slot, id, harvest) in eligible {
        if !g.r.is_object(slot) || !g.r.is_object(command) || !g.r.is_object(instigator) || !g.r.is_object(rpc.object) {
            invalid += 1;
            continue;
        }
        grow.set("PlotID", "UInt64Property", &id.to_le_bytes())?;
        grow.call(command);
        requested += 1;
        // A void server RPC may queue or refuse the request. Count only observed growth.
        match call_on(g, slot, &harvest).and_then(|mut call| call.returned_bool(slot)) {
            Ok(true) => changed += 1,
            Ok(false) => {}
            Err(_) => invalid += 1,
        }
    }
    Ok(ActionReport {
        ok: changed == requested && invalid == 0, changed,
        detail: format!("FarmCommandComponent.Server_TryRapidGrow: {found} loaded slots, {requested} eligible unique plots requested, {changed} newly harvestable, {} unconfirmed, {invalid} invalid slots/results", requested - changed),
    })
}

#[cfg(test)]
mod tests {
    use super::{bool_mask, fall_flag_offset};

    #[test]
    fn accepts_only_consistent_single_byte_bool_metadata() {
        assert_eq!(bool_mask([1, 0, 4, 4]), Some(4));
        assert_eq!(bool_mask([1, 0, 1, 255]), Some(1));
        assert_eq!(bool_mask([1, 1, 4, 4]), None);
        assert_eq!(bool_mask([1, 0, 3, 3]), None);
        assert_eq!(bool_mask([1, 0, 2, 4]), None);
    }

    #[test]
    fn fall_flag_offset_requires_the_matching_native_wrapper() {
        let mut code = [0; 0x85];
        code[..27].copy_from_slice(&[
            0x48, 0x89, 0x5c, 0x24, 0x10, 0x48, 0x89, 0x74, 0x24, 0x18, 0x57, 0x48, 0x83, 0xec,
            0x20, 0x33, 0xff, 0x48, 0x8b, 0xda, 0x89, 0x7c, 0x24, 0x30, 0x48, 0x8b, 0xf1,
        ]);
        code[0x71..].copy_from_slice(&[
            0x0f, 0x95, 0xc0, 0x88, 0x86, 0x04, 0x02, 0, 0, 0x48, 0x8b, 0x74, 0x24, 0x40, 0x48,
            0x83, 0xc4, 0x20, 0x5f, 0xc3,
        ]);
        assert_eq!(fall_flag_offset(&code, 0x200, 0x300), Some(0x204));
        assert_eq!(fall_flag_offset(&code, 0x200, 0x204), None);
        code[0x77] = 0x01;
        assert_eq!(fall_flag_offset(&code, 0x200, 0x300), None);
        code[0x74] = 0x87;
        assert_eq!(fall_flag_offset(&code, 0x100, 0x300), None);
    }
}
