//! The icon next to the clock.

use std::sync::Arc;

use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

use crate::ui::text::Text;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Open,
    QuickAdd,
    Join,
    Sync,
    Quit,
}

/// What the tray shows right now.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct State {
    /// Next to the icon where the system allows text (macOS, some Linux panels).
    pub label: String,
    /// When pointing at the icon, and as the first line of the menu.
    pub detail: String,
    /// On the icon itself: minutes until the next event, up to 99.
    pub badge: Option<u8>,
    pub can_join: bool,
}

pub struct Tray {
    icon: TrayIcon,
    detail: MenuItem,
    join: MenuItem,
    shown: State,
}

impl Tray {
    /// Must be called on the main thread once the window system is running. `None` when
    /// there is no place for tray icons, as on a plain GNOME desktop.
    pub fn new(text: &Text, on_action: impl Fn(Action) + Send + Sync + 'static) -> Option<Tray> {
        if !available() {
            return None;
        }
        let item = |id: &str, label: &str, on| MenuItem::with_id(id, label, on, None);
        let detail = item("open-next", text.nothing_next, false);
        let join = item("join", text.join, false);
        let menu = Menu::new();
        menu.append_items(&[
            &detail,
            &join,
            &PredefinedMenuItem::separator(),
            &item("open", text.open, true),
            &item("quick", text.new_event, true),
            &item("sync", text.sync_now, true),
            &PredefinedMenuItem::separator(),
            &item("quit", text.quit, true),
        ])
        .ok()?;
        let icon = draw(None)?;
        let builder = TrayIconBuilder::new();
        // A template takes the color of the menu bar.
        #[cfg(target_os = "macos")]
        let builder = builder.with_icon_templated(icon);
        #[cfg(not(target_os = "macos"))]
        let builder = builder.with_icon(icon);
        let icon = builder
            .with_menu(Box::new(menu))
            // On a Mac a click on a menu bar item opens its menu. Elsewhere it opens the app.
            .with_menu_on_left_click(cfg!(target_os = "macos"))
            .with_tooltip("nextup")
            .build()
            .ok()?;

        let on_action = Arc::new(on_action);
        let on_menu = on_action.clone();
        MenuEvent::set_event_handler(Some(Arc::new(move |event: MenuEvent| {
            let action = match event.id().as_ref() {
                "open" => Action::Open,
                "quick" => Action::QuickAdd,
                "join" => Action::Join,
                "sync" => Action::Sync,
                "quit" => Action::Quit,
                _ => return,
            };
            on_menu(action);
        })));
        TrayIconEvent::set_event_handler(Some(move |event: TrayIconEvent| {
            let clicked = matches!(
                event,
                TrayIconEvent::Click {
                    button: MouseButton::Left,
                    button_state: MouseButtonState::Up,
                    ..
                }
            );
            if clicked && !cfg!(target_os = "macos") {
                on_action(Action::Open);
            }
        }));
        Some(Tray { icon, detail, join, shown: State::default() })
    }

    pub fn update(&mut self, state: State, text: &Text) {
        if state == self.shown {
            return;
        }
        // The menu bar on a Mac has room for the words, so its icon stays plain.
        if !cfg!(target_os = "macos") && state.badge != self.shown.badge {
            let _ = self.icon.set_icon(draw(state.badge));
        }
        let detail = if state.detail.is_empty() { text.nothing_next } else { &state.detail };
        self.icon.set_title(Some(&state.label));
        let _ = self.icon.set_tooltip(Some(detail));
        self.detail.set_text(detail);
        self.join.set_enabled(state.can_join);
        self.shown = state;
    }
}

/// At login the panel may start after nextup does. Gives it some time.
pub fn wait_for_panel() {
    for _ in 0..20 {
        if available() {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(500));
    }
}

/// A tray icon that nobody displays would take the window with it when it hides.
#[cfg(target_os = "linux")]
fn available() -> bool {
    let has_owner = || -> zbus::Result<bool> {
        let bus = zbus::blocking::Connection::session()?;
        let reply = bus.call_method(
            Some("org.freedesktop.DBus"),
            "/org/freedesktop/DBus",
            Some("org.freedesktop.DBus"),
            "NameHasOwner",
            &"org.kde.StatusNotifierWatcher",
        )?;
        reply.body().deserialize()
    };
    has_owner().unwrap_or(false)
}

#[cfg(not(target_os = "linux"))]
fn available() -> bool {
    true
}

const SIZE: u32 = 44;

fn draw(badge: Option<u8>) -> Option<Icon> {
    Icon::from_rgba(pixels(badge), SIZE, SIZE).ok()
}

/// A calendar page with a filled header, and either a dot or up to two digits. Drawn
/// here because it changes every minute.
fn pixels(badge: Option<u8>) -> Vec<u8> {
    let template = cfg!(target_os = "macos");
    let paper: [u8; 4] = if template { [0, 0, 0, 0] } else { [255, 255, 255, 255] };
    let ink: [u8; 4] = if template { [0, 0, 0, 255] } else { [30, 33, 40, 255] };
    let accent: [u8; 4] = if template { [0, 0, 0, 255] } else { [255, 90, 78, 255] };
    let mut image = vec![0u8; (SIZE * SIZE * 4) as usize];
    let mut set = |x: u32, y: u32, color: [u8; 4]| {
        let at = ((y * SIZE + x) * 4) as usize;
        image[at..at + 4].copy_from_slice(&color);
    };

    let (left, top, right, bottom, radius) = (3i32, 3i32, 41i32, 41i32, 8i32);
    let inside = |x: i32, y: i32, shrink: i32| {
        let (l, t, r, b, q) =
            (left + shrink, top + shrink, right - shrink, bottom - shrink, radius - shrink);
        if x < l || x >= r || y < t || y >= b {
            return false;
        }
        let dx = (l + q - x).max(x - (r - 1 - q)).max(0);
        let dy = (t + q - y).max(y - (b - 1 - q)).max(0);
        dx * dx + dy * dy <= q * q
    };
    for y in 0..SIZE as i32 {
        for x in 0..SIZE as i32 {
            if !inside(x, y, 0) {
                continue;
            }
            let header = y < 13;
            let color = match (header, template && !inside(x, y, 3)) {
                (true, _) => accent,
                (_, true) => ink,
                _ => paper,
            };
            set(x as u32, y as u32, color);
        }
    }

    match badge {
        None => {
            for y in 21..33 {
                for x in 16..28 {
                    let (dx, dy) = (2 * x - 43, 2 * y - 53);
                    if dx * dx + dy * dy <= 121 {
                        set(x as u32, y as u32, accent);
                    }
                }
            }
        }
        Some(number) => {
            let digits: Vec<u32> =
                number.min(99).to_string().chars().filter_map(|c| c.to_digit(10)).collect();
            // Every dot of a 5 by 7 digit is three pixels.
            let width = digits.len() as u32 * 18 - 3;
            let from = (SIZE - width) / 2;
            for (i, digit) in digits.iter().enumerate() {
                for (row, bits) in DIGITS[*digit as usize].iter().enumerate() {
                    for column in (0..5u32).filter(|c| bits >> (4 - c) & 1 == 1) {
                        for (dx, dy) in (0..9).map(|n| (n % 3, n / 3)) {
                            let x = from + i as u32 * 18 + column * 3 + dx;
                            set(x, 16 + row as u32 * 3 + dy, ink);
                        }
                    }
                }
            }
        }
    }
    image
}

const DIGITS: [[u8; 7]; 10] = [
    [0b01110, 0b11011, 0b11011, 0b11011, 0b11011, 0b11011, 0b01110],
    [0b00110, 0b01110, 0b00110, 0b00110, 0b00110, 0b00110, 0b01111],
    [0b01110, 0b11011, 0b00011, 0b00110, 0b01100, 0b11000, 0b11111],
    [0b11110, 0b00011, 0b00011, 0b01110, 0b00011, 0b00011, 0b11110],
    [0b00110, 0b01110, 0b10110, 0b10110, 0b11111, 0b00110, 0b00110],
    [0b11111, 0b11000, 0b11110, 0b00011, 0b00011, 0b11011, 0b01110],
    [0b01110, 0b11000, 0b11110, 0b11011, 0b11011, 0b11011, 0b01110],
    [0b11111, 0b00011, 0b00110, 0b00110, 0b01100, 0b01100, 0b01100],
    [0b01110, 0b11011, 0b11011, 0b01110, 0b11011, 0b11011, 0b01110],
    [0b01110, 0b11011, 0b11011, 0b11011, 0b01111, 0b00011, 0b01110],
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_badge_can_be_drawn() {
        for badge in [None, Some(0), Some(7), Some(12), Some(99), Some(255)] {
            assert!(draw(badge).is_some());
        }
        assert_ne!(pixels(Some(12)), pixels(Some(13)));
    }
}
