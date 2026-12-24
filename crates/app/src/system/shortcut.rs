//! The key combination that opens nextup from anywhere.

use global_hotkey::hotkey::HotKey;
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};

pub struct Shortcut {
    manager: Option<GlobalHotKeyManager>,
    current: Option<HotKey>,
    /// The last setting did not work: misspelled, or taken by another program.
    pub failed: bool,
}

impl Shortcut {
    /// Must be called on the main thread once the window system is running.
    pub fn new(on_press: impl Fn() + Send + Sync + 'static) -> Shortcut {
        GlobalHotKeyEvent::set_event_handler(Some(move |event: GlobalHotKeyEvent| {
            if event.state() == HotKeyState::Pressed {
                on_press();
            }
        }));
        Shortcut { manager: GlobalHotKeyManager::new().ok(), current: None, failed: false }
    }

    /// Wayland does not let programs listen for keys. There the desktop's own keyboard
    /// settings can run `nextup quick` instead.
    pub fn supported(&self) -> bool {
        self.manager.is_some() && !crate::wayland()
    }

    pub fn set(&mut self, keys: &str) {
        let Some(manager) = &self.manager else { return };
        if let Some(old) = self.current.take() {
            let _ = manager.unregister(old);
        }
        self.failed = false;
        if keys.trim().is_empty() {
            return;
        }
        match keys.parse::<HotKey>() {
            Ok(key) if manager.register(key).is_ok() => self.current = Some(key),
            _ => self.failed = true,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_default_can_be_read() {
        let keys = crate::config::Config::default().shortcut;
        assert!(keys.parse::<HotKey>().is_ok());
    }
}
