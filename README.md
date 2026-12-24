<div align="center">

<img src="crates/app/assets/icon-256.png" width="96" alt="">

# nextup

**Google Calendar has no desktop app. This is one.**<br>
Fast, native, open source. One small program, no browser inside.

<img src="docs/demo.gif" width="860" alt="Typing &quot;lunch with Sam tomorrow 12:30 at Luigi's&quot; and watching it land in the week">

</div>

## What it does

- **Tells you what is next.** The minutes until your next event are always next to the clock: in the menu bar on a Mac, on the tray icon on Windows and Linux.
- **Gets you into the meeting.** One click joins Google Meet, Zoom, Teams, Webex and others, from the window, the tray or the reminder.
- **Understands what you type.** `lunch with Sam tomorrow 12:30 at Luigi's` is an event. So is `yarın 3'te dişçi`.
- **Opens at once.** The window appears in about 0.1 s, and the last copy of your calendar is there without a connection.
- **Brings calendars together.** Work, personal, iCloud, Outlook, the football schedule: anything with an iCal address.
- **Asks for nothing.** No account, no sign-in, no permission to your Google data, no tracking.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/dark.png">
  <img src="docs/light.png" alt="The week view">
</picture>

## Install

Downloads are on the [releases page](https://github.com/emrehangorgec/nextup/releases).

| | |
|---|---|
| **macOS** | Unzip and move `nextup.app` to Applications. The app is not signed by Apple yet, so the first time you have to allow it in System Settings → Privacy & Security. |
| **Windows** | Unzip and run `nextup.exe`. It is not signed yet either: choose *More info → Run anyway*. |
| **Linux** | Install the `.deb`, or unpack the `.tar.gz` and run `nextup`. |

Or build it with [Rust](https://rustup.rs):

```sh
cargo install --locked --git https://github.com/emrehangorgec/nextup nextup
```

Want to look around first? `nextup --demo` opens a made-up week.

## Connect your calendar

Google gives every calendar a private address. nextup reads that, so there is nothing to sign in to.

1. Open [Google Calendar's settings](https://calendar.google.com/calendar/r/settings) and pick your calendar on the left.
2. Under **Integrate calendar**, copy the **Secret address in iCal format**.
3. Paste it into nextup.

Work or school account and no such address? Your administrator has turned it off.

## Adding events

Press `N` and type, or click or drag in the calendar.

| You type | You get |
|---|---|
| `dentist tomorrow at 3` | tomorrow, 15:00 – 16:00 |
| `standup every weekday 9:30 for 15 min` | repeats Monday to Friday |
| `lunch friday 12-13:30 @ Karaköy` | with a place |
| `trip 24-27 july` | four whole days |
| `salı 14:00 demo` | Tuesday, 14:00 – 15:00 |
| `her pazartesi 19:00 İngilizce` | repeats every Monday |

`Enter` hands the event to Google Calendar in your browser, filled in, and you press *Save* there. `Shift`+`Enter` keeps it on this computer instead. The private address can only be read, which is why adding to Google takes that extra click. The settings let you swap the two.

## Keys

| | |
|---|---|
| `Alt`+`Shift`+`C` | open nextup from anywhere, ready to type |
| `N` | new event |
| `D` `W` `M` | day, week, month |
| `←` `→` `T` | back, forward, today |

Wayland does not let programs listen for keys. Add a shortcut in your desktop's settings that runs `nextup quick`.

## In the terminal

```console
$ nextup next
Design review in 12 min
$ nextup join
Google Meet
$ nextup add "coffee with Deniz friday 4pm" --local
2026-12-25 16:00-17:00  Coffee with Deniz
```

`nextup today` lists the day. `next` and `today` take `--json`. For [Waybar](https://github.com/Alexays/Waybar):

```json
"custom/nextup": {
  "exec": "nextup next",
  "interval": 30,
  "on-click": "nextup",
  "on-click-right": "nextup join"
}
```

## Good to know

- **Your data stays here.** nextup talks to the addresses you add and to nothing else. Anyone who has a calendar's secret address can read that calendar, so nextup keeps it in a file only your user can open and never prints it. If it ever leaks, reset it in Google Calendar's settings.
- **Events in Google Calendar are read-only.** To change one, open it in Google Calendar. Signing in, for full editing, is the next big step.
- **nextup checks for changes every five minutes**, and when you come back to the window. How soon a change shows up in the feed is up to Google.
- **GNOME** shows tray icons only with the [AppIndicator extension](https://extensions.gnome.org/extension/615/appindicator-support/), which Ubuntu includes. Without a tray, closing the window quits nextup, and reminders stop.

## Contributing

`crates/core` is the calendar itself: reading iCal files, repeats, time zones, understanding typed events. It never touches the network, the disk or the clock, so everything in it is easy to test. `crates/app` is the window, the tray and the command line, built with [egui](https://github.com/emilk/egui).

```sh
cargo run -- --demo
cargo test
```

A good first contribution: teach quick add your language. It lives in [`quick.rs`](crates/core/src/quick.rs) and [`lang.rs`](crates/core/src/lang.rs), and the tests show what is expected.

## License

[MIT](LICENSE). The [Inter](https://rsms.me/inter/) typeface comes under the [SIL Open Font License](crates/app/assets/Inter-LICENSE.txt).

nextup is not made by or connected to Google. Google Calendar is a trademark of Google LLC.
