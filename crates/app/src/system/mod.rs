//! Everything that talks to the desktop around the window.

pub mod autostart;
pub mod instance;
pub mod notify;
pub mod shortcut;
pub mod tray;

/// Whether the desktop asks for dark windows. Linux has no window system call for this,
/// only a settings service.
#[cfg(target_os = "linux")]
pub fn prefers_dark() -> bool {
    let ask = || -> zbus::Result<u32> {
        let bus = zbus::blocking::connection::Builder::session()?
            .method_timeout(std::time::Duration::from_millis(500))
            .build()?;
        let reply = bus.call_method(
            Some("org.freedesktop.portal.Desktop"),
            "/org/freedesktop/portal/desktop",
            Some("org.freedesktop.portal.Settings"),
            "Read",
            &("org.freedesktop.appearance", "color-scheme"),
        )?;
        let value: zbus::zvariant::OwnedValue = reply.body().deserialize()?;
        // Older portals wrap the value twice.
        let mut value = zbus::zvariant::Value::from(value);
        while let zbus::zvariant::Value::Value(inner) = value {
            value = *inner;
        }
        Ok(u32::try_from(value)?)
    };
    ask().is_ok_and(|scheme| scheme == 1)
}
