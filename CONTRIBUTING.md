# Contributing

Reports, ideas and code are all welcome. For something big, please [open an issue](https://github.com/emrehangorgec/nextup/issues/new/choose) first, so that no work is wasted.

## Run it

You need [Rust](https://rustup.rs) 1.95 or newer.

```sh
cargo run -- --demo
```

This opens a made-up week and leaves your own calendar alone. To try the real thing without touching the nextup you use every day, give it a folder of its own:

```sh
NEXTUP_HOME=/tmp/nextup cargo run
```

In PowerShell: `$env:NEXTUP_HOME = "C:\nextup-test"; cargo run`.

## Find your way

| | |
|---|---|
| `crates/core` | The calendar itself: reading iCal files, repeats, time zones, understanding typed events. It never touches the network, the disk or the clock, so everything in it is easy to test. |
| `crates/app` | The window, the tray, reminders, Google and the command line, built with [egui](https://github.com/emilk/egui). |

## Before you open a pull request

These three run on every pull request:

```sh
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
```

Fixing a bug? A test that fails without your fix is the best explanation of it.

A calendar's secret address and Google's sign-in tokens work like passwords. They must never appear in a log, an error message or a test.

## Teach it your language

A good first contribution. nextup speaks English and Turkish so far.

1. **Typed events:** add your words for days, months and times to [`quick.rs`](crates/core/src/quick.rs), and examples to [its tests](crates/core/src/quick/tests.rs). The words of all languages are understood at the same time, so check that yours do not mean something else in another one. This part is useful by itself.
2. **Dates and lengths:** add the language to `Lang` and to `Lang::from_locale` in [`lang.rs`](crates/core/src/lang.rs). The compiler then points to most of the places that need it.
3. **The window:** add its texts to [`text.rs`](crates/app/src/ui/text.rs), and its name to the list in [`settings.rs`](crates/app/src/ui/settings.rs).

## Sign in with Google in your own build

Google does not allow the keys for signing in to be part of open source code, so a nextup you build yourself has no **Connect Google Calendar** button until you bring your own:

1. Create a project in the [Google Cloud console](https://console.cloud.google.com) and enable the Google Calendar API.
2. Create an OAuth client of the type *Desktop app*.
3. Save its JSON file as `google-client.json` in nextup's folder:

| | |
|---|---|
| Linux | `~/.config/nextup` |
| macOS | `~/Library/Application Support/nextup` |
| Windows | `%APPDATA%\nextup\config` |

With `NEXTUP_HOME`, it goes into that folder instead.
