//! Reminders.

use notify_rust::Notification;

/// Shows a notification without waiting for it. Where the system supports buttons, one
/// opens the meeting.
pub fn show(title: &str, body: &str, join: Option<(String, String)>) {
    let mut notification = Notification::new();
    notification.appname("nextup").summary(title).body(body);
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        notification.icon("nextup").urgency(notify_rust::Urgency::Critical);
        if let Some((label, _)) = &join {
            notification.action("join", label);
        }
    }
    // Some notification services answer only after the user reacts.
    let _ = std::thread::Builder::new().name("notification".into()).spawn(move || {
        let shown = notification.show();
        #[cfg(all(unix, not(target_os = "macos")))]
        if let (Ok(handle), Some((_, url))) = (shown, join) {
            handle.wait_for_action(|action| {
                if action == "join" {
                    crate::open(&url);
                }
            });
        }
        #[cfg(not(all(unix, not(target_os = "macos"))))]
        let _ = (shown, join);
    });
}
