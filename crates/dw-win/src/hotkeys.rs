//! In-game hotkeys: a bound key flips its catalog entry, even with the panel closed.

use crate::settings::{self, Key};
use dw_core::catalog;
use std::sync::Mutex;
use std::time::{Duration, Instant};
use windows_sys::Win32::System::Threading::GetCurrentProcessId;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, GetKeyNameTextW, MapVirtualKeyW, MAPVK_VK_TO_VSC, VK_ADD, VK_BACK,
    VK_CONTROL, VK_DECIMAL, VK_DELETE, VK_DIVIDE, VK_DOWN, VK_END, VK_ESCAPE, VK_F1, VK_F24,
    VK_HOME, VK_INSERT, VK_LEFT, VK_MENU, VK_MULTIPLY, VK_NEXT, VK_NUMPAD0, VK_NUMPAD9, VK_PRIOR,
    VK_RETURN, VK_RIGHT, VK_SHIFT, VK_SPACE, VK_SUBTRACT, VK_TAB, VK_UP,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};

/// Last state of every bound key; `None` until a key is first seen after being bound,
/// so a key still held from the binding press does not fire at once.
static POLL_DOWN: Mutex<[Option<bool>; 256]> = Mutex::new([None; 256]);
static CAPTURE_STATE: Mutex<CaptureState> = Mutex::new(CaptureState {
    down: [false; 256],
    last_call: None,
});

struct CaptureState {
    down: [bool; 256],
    last_call: Option<Instant>,
}

/// One entry flipped by its hotkey this frame, for the panel's toast.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Fired {
    pub id: &'static str,
    pub on: bool,
}

/// What the player pressed while the panel waits for a new binding.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Capture {
    Key(Key),
    /// `Esc` (reserved for the panel) cancels the binding.
    Cancel,
}

/// Called by the panel every frame, open or closed. Flips the entries whose bound key
/// went down this frame and saves the settings. Does nothing while `blocked` (the
/// panel is typing or capturing a binding) or when the game window is not in front.
pub fn poll(blocked: bool) -> Vec<Fired> {
    let mut s = settings::get();
    let mut previous = POLL_DOWN.lock().unwrap_or_else(|e| e.into_inner());
    let mut fired = Vec::new();
    if s.hotkeys.is_empty() {
        previous.fill(None);
        return fired;
    }

    let foreground = !blocked && game_is_foreground();
    let modifiers = held_modifiers();
    let mut sampled = [None; 256];
    for hotkey in &s.hotkeys {
        let key = hotkey.key;
        let vk = usize::from(key.vk);
        let Some((&seen, sample)) = previous.get(vk).zip(sampled.get_mut(vk)) else { continue };
        let down = *sample.get_or_insert_with(|| key_down(key.vk));
        let Some(was_down) = seen else { continue };
        if should_fire(was_down, down, key, modifiers, blocked, foreground) {
            if let Some(entry) = catalog::find(&hotkey.id) {
                let on = !entry.get(&s.toggles);
                entry.set(&mut s.toggles, on);
                fired.push(Fired { id: entry.id, on });
            }
        }
    }
    *previous = sampled;
    drop(previous);

    if !fired.is_empty() {
        settings::set(s);
    }
    fired
}

/// Called every frame while the panel waits for a binding: the first non-modifier key
/// that went down this frame, with the modifiers held.
pub fn capture() -> Option<Capture> {
    let mut state = CAPTURE_STATE.lock().unwrap_or_else(|e| e.into_inner());
    let now = Instant::now();
    // limit: a gap between calls marks the start of a capture session.
    let baseline = state.last_call.replace(now)
        .is_none_or(|last| now.duration_since(last) > Duration::from_millis(300));
    let mut pressed = None;
    for (vk, was_down) in (0x08u16..=0xFE).zip(state.down.iter_mut().skip(0x08)) {
        // The scan starts after the mouse-button VKs.
        if matches!(vk, 0x10..=0x12 | 0xA0..=0xA5 | 0x5B | 0x5C) {
            continue;
        }
        let down = key_down(vk);
        if !baseline && down && !*was_down && pressed.is_none() {
            pressed = Some(vk);
        }
        *was_down = down;
    }

    match pressed? {
        VK_ESCAPE => Some(Capture::Cancel),
        vk => {
            let [ctrl, shift, alt] = held_modifiers();
            Some(Capture::Key(Key { vk, ctrl, shift, alt }))
        }
    }
}

/// Readable name, e.g. "Ctrl+F5", "Shift+G", "Num 4".
pub fn name(key: Key) -> String {
    let mut name = String::new();
    for (held, prefix) in [(key.ctrl, "Ctrl+"), (key.shift, "Shift+"), (key.alt, "Alt+")] {
        if held {
            name.push_str(prefix);
        }
    }
    let label = plain_name(key.vk).or_else(|| windows_key_name(key.vk))
        .unwrap_or_else(|| format!("Key 0x{:02X}", key.vk));
    name.push_str(&label);
    name
}

fn key_down(vk: u16) -> bool {
    // SAFETY: GetAsyncKeyState takes a virtual-key integer and has no pointer arguments.
    unsafe { GetAsyncKeyState(i32::from(vk)) < 0 }
}

fn held_modifiers() -> [bool; 3] {
    [key_down(VK_CONTROL), key_down(VK_SHIFT), key_down(VK_MENU)]
}

fn game_is_foreground() -> bool {
    let mut pid = 0;
    // SAFETY: the window handle comes from Win32 and pid is a writable output.
    unsafe {
        GetWindowThreadProcessId(GetForegroundWindow(), &mut pid);
        pid == GetCurrentProcessId()
    }
}

fn should_fire(
    was_down: bool,
    down: bool,
    key: Key,
    modifiers: [bool; 3],
    blocked: bool,
    foreground: bool,
) -> bool {
    !was_down && down && !blocked && foreground && modifiers == [key.ctrl, key.shift, key.alt]
}

fn plain_name(vk: u16) -> Option<String> {
    let name = match vk {
        VK_F1..=VK_F24 => return Some(format!("F{}", vk - VK_F1 + 1)),
        0x30..=0x39 | 0x41..=0x5A => return char::from_u32(u32::from(vk)).map(|ch| ch.to_string()),
        VK_NUMPAD0..=VK_NUMPAD9 => return Some(format!("Num {}", vk - VK_NUMPAD0)),
        VK_ADD => "Num +",
        VK_SUBTRACT => "Num -",
        VK_MULTIPLY => "Num *",
        VK_DIVIDE => "Num /",
        VK_DECIMAL => "Num .",
        VK_UP => "Up",
        VK_DOWN => "Down",
        VK_LEFT => "Left",
        VK_RIGHT => "Right",
        VK_SPACE => "Space",
        VK_TAB => "Tab",
        VK_RETURN => "Enter",
        VK_BACK => "Backspace",
        VK_INSERT => "Insert",
        VK_DELETE => "Delete",
        VK_HOME => "Home",
        VK_END => "End",
        VK_PRIOR => "Page Up",
        VK_NEXT => "Page Down",
        _ => return None,
    };
    Some(name.into())
}

fn windows_key_name(vk: u16) -> Option<String> {
    // SAFETY: MapVirtualKeyW takes a key code and a mapping constant, with no pointers.
    let scan = unsafe { MapVirtualKeyW(u32::from(vk), MAPVK_VK_TO_VSC) };
    if scan == 0 {
        return None;
    }
    let mut buffer = [0u16; 64];
    // SAFETY: the buffer is writable for the supplied number of UTF-16 code units.
    let count = unsafe { GetKeyNameTextW((scan << 16) as i32, buffer.as_mut_ptr(), buffer.len() as i32) };
    let text = buffer.get(..usize::try_from(count).ok()?)?;
    (!text.is_empty()).then(|| String::from_utf16_lossy(text))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_names_cover_the_standard_keys() {
        for (vk, expected) in [
            (0x70, "F1"), (0x87, "F24"), (0x41, "A"), (0x5A, "Z"),
            (0x30, "0"), (0x39, "9"), (0x60, "Num 0"), (0x69, "Num 9"),
            (0x6B, "Num +"), (0x6D, "Num -"), (0x6A, "Num *"),
            (0x6F, "Num /"), (0x6E, "Num ."), (0x26, "Up"), (0x28, "Down"),
            (0x25, "Left"), (0x27, "Right"), (0x20, "Space"), (0x09, "Tab"),
            (0x0D, "Enter"), (0x08, "Backspace"), (0x2D, "Insert"),
            (0x2E, "Delete"), (0x24, "Home"), (0x23, "End"),
            (0x21, "Page Up"), (0x22, "Page Down"),
        ] {
            assert_eq!(plain_name(vk).as_deref(), Some(expected));
        }
        assert_eq!(plain_name(0x05), None);
        assert_eq!(plain_name(0x06), None);
    }

    #[test]
    fn modifier_prefixes_follow_the_display_order() {
        assert_eq!(name(Key { vk: 0x74, ctrl: true, shift: true, alt: true }), "Ctrl+Shift+Alt+F5");
    }

    #[test]
    fn firing_requires_a_new_press_with_exact_modifiers_in_the_active_game() {
        let key = Key { vk: 0x74, ctrl: true, ..Key::default() };
        let ctrl = [true, false, false];
        assert!(should_fire(false, true, key, ctrl, false, true));
        assert!(!should_fire(true, true, key, ctrl, false, true));
        assert!(!should_fire(true, false, key, ctrl, false, true));
        assert!(!should_fire(false, false, key, ctrl, false, true));
        assert!(!should_fire(false, true, key, [false, false, false], false, true));
        assert!(!should_fire(false, true, key, [true, true, false], false, true));
        assert!(!should_fire(false, true, key, [true, false, true], false, true));
        assert!(!should_fire(false, true, key, ctrl, true, true));
        assert!(!should_fire(false, true, key, ctrl, false, false));
    }
}
