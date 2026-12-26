use vdesk_core::config::Modifiers;
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    RegisterHotKey, UnregisterHotKey, HOT_KEY_MODIFIERS, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT,
    MOD_SHIFT, MOD_WIN,
};

/// Hotkeys cover the number row from 1 to this desktop.
const HOTKEY_DESKTOPS: usize = 5;
const MOVE_ID_OFFSET: usize = 100;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HotkeyAction {
    SwitchTo(usize),
    MoveWindowTo(usize),
}

impl HotkeyAction {
    fn id(self) -> i32 {
        match self {
            Self::SwitchTo(index) => index as i32,
            Self::MoveWindowTo(index) => (MOVE_ID_OFFSET + index) as i32,
        }
    }

    pub fn from_id(id: usize) -> Option<Self> {
        let desktops = 1..=HOTKEY_DESKTOPS;
        if desktops.contains(&id) {
            return Some(Self::SwitchTo(id));
        }
        id.checked_sub(MOVE_ID_OFFSET)
            .filter(|index| desktops.contains(index))
            .map(Self::MoveWindowTo)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HotkeyBindings {
    pub switch: Modifiers,
    pub move_window: Modifiers,
}

/// Global hotkeys owned by one window. Use only on the thread that created that window.
pub struct DesktopHotkeys {
    hwnd: HWND,
    bindings: Option<HotkeyBindings>,
    registered: Vec<i32>,
    errors: Vec<String>,
}

impl DesktopHotkeys {
    pub fn new(hwnd: HWND) -> Self {
        Self {
            hwnd,
            bindings: None,
            registered: Vec::new(),
            errors: Vec::new(),
        }
    }

    pub fn is_active(&self) -> bool {
        self.bindings.is_some()
    }

    pub fn errors(&self) -> &[String] {
        &self.errors
    }

    pub fn sync(&mut self, bindings: Option<HotkeyBindings>) {
        if self.bindings != bindings {
            self.unregister();
            if let Some(bindings) = bindings {
                self.register(bindings);
            }
        }
    }

    pub fn unregister(&mut self) {
        for id in self.registered.drain(..) {
            unsafe {
                let _ = UnregisterHotKey(self.hwnd, id);
            }
        }
        self.bindings = None;
        self.errors.clear();
    }

    fn register(&mut self, bindings: HotkeyBindings) {
        self.bindings = Some(bindings);
        for index in 1..=HOTKEY_DESKTOPS {
            for (action, modifiers) in [
                (HotkeyAction::SwitchTo(index), bindings.switch),
                (HotkeyAction::MoveWindowTo(index), bindings.move_window),
            ] {
                let key = u32::from(b'0') + index as u32;
                let result = unsafe {
                    RegisterHotKey(self.hwnd, action.id(), win32_modifiers(modifiers), key)
                };
                match result {
                    Ok(()) => self.registered.push(action.id()),
                    Err(err) => self
                        .errors
                        .push(format!("{modifiers}+{index}: {}", err.message())),
                }
            }
        }
    }
}

impl Drop for DesktopHotkeys {
    fn drop(&mut self) {
        self.unregister();
    }
}

fn win32_modifiers(modifiers: Modifiers) -> HOT_KEY_MODIFIERS {
    let mut flags = MOD_NOREPEAT;
    for (enabled, flag) in [
        (modifiers.ctrl, MOD_CONTROL),
        (modifiers.alt, MOD_ALT),
        (modifiers.shift, MOD_SHIFT),
        (modifiers.win, MOD_WIN),
    ] {
        if enabled {
            flags |= flag;
        }
    }
    flags
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hotkey_ids_map_back_to_their_action() {
        for index in 1..=HOTKEY_DESKTOPS {
            for action in [
                HotkeyAction::SwitchTo(index),
                HotkeyAction::MoveWindowTo(index),
            ] {
                assert_eq!(HotkeyAction::from_id(action.id() as usize), Some(action));
            }
        }
        for id in [0, HOTKEY_DESKTOPS + 1, MOVE_ID_OFFSET] {
            assert_eq!(HotkeyAction::from_id(id), None);
        }
    }
}
