//! `nextup next`, for status bars, scripts and people who live in a terminal.

use std::process::ExitCode;
use std::time::{Duration as StdDuration, SystemTime};

use chrono::{DateTime, Duration, Utc};
use nextup_core::next::{Phase, focus};
use nextup_core::{join, quick};
use serde_json::{Value, json};

use crate::config::{self, Config, Paths, SaveTo};
use crate::google::auth;
use crate::google::{Change, Google};
use crate::store::{Item, Store, local_zone};
use crate::sync::{Client, Problem};
use crate::system::instance::{self, Request};

pub const HELP: &str = "\
nextup: Google Calendar for your desktop

Usage: nextup [command]

  (nothing)           open the window
  next [--json]       the current or next event, e.g. \"Standup in 12 min\"
  today [--json]      everything on today's calendar
  join                open the link of the current or next meeting
  add \"text\"          add an event: nextup add \"dentist tomorrow at 3\"
      --google          put it in Google Calendar
      --local           keep it on this computer
  quick               open the window ready to type an event

  --hidden            start next to the clock, without a window
  --demo              look around with a made-up calendar
  --version, --help

`next` prints nothing and exits with 1 when nothing is planned for the next 24 hours.
";

/// Longer than the window's own interval: a status bar asks every few seconds, and when
/// the window is running it keeps the copies fresh anyway.
const STALE: StdDuration = StdDuration::from_secs(10 * 60);

/// Runs a command, or returns `None` if `arguments` ask for the window.
pub fn run(arguments: &[String]) -> Option<ExitCode> {
    let has = |flag: &str| arguments.iter().any(|a| a == flag);
    let command = arguments.first().map(String::as_str)?;
    let result = match command {
        "--help" | "-h" | "help" => {
            print!("{HELP}");
            Ok(ExitCode::SUCCESS)
        }
        "--version" | "-V" => {
            println!("nextup {}", env!("CARGO_PKG_VERSION"));
            Ok(ExitCode::SUCCESS)
        }
        "next" => next(has("--json")),
        "today" => today(has("--json")),
        "join" => join_meeting(),
        "add" => add(&arguments[1..]),
        "quick" | "--hidden" | "--demo" => return None,
        other => Err(format!("unknown command \"{other}\". See nextup --help.")),
    };
    Some(result.unwrap_or_else(|message| {
        eprintln!("nextup: {message}");
        ExitCode::from(2)
    }))
}

fn load() -> Result<(Config, Store), String> {
    let paths = Paths::new().map_err(|e| e.to_string())?;
    let config = paths.load().map_err(|e| e.to_string())?;
    let mut store = Store::open(paths.clone(), &config, local_zone());
    let mut client = None;
    for source in &config.calendars {
        let age = std::fs::metadata(paths.cached(&source.id))
            .and_then(|m| m.modified())
            .ok()
            .and_then(|at| SystemTime::now().duration_since(at).ok());
        if age.is_some_and(|age| age < STALE) {
            continue;
        }
        let client = client.get_or_insert_with(|| Client::new(&paths));
        match client.fetch(&paths, source, store.zone) {
            Ok(Some(calendar)) => store.put(&source.id, calendar),
            Ok(None) => {}
            // An old copy beats an error in a status bar.
            Err(_) if age.is_some() => {}
            Err(problem) => eprintln!("nextup: {}: {}", source.name, explain(problem)),
        }
    }
    Ok((config, store))
}

fn explain(problem: Problem) -> &'static str {
    match problem {
        Problem::Offline => "could not connect",
        Problem::NotFound => "the address no longer works",
        Problem::Server(_) => "the server has a problem",
        Problem::NotACalendar => "the address is not a calendar",
        Problem::BadAddress => "the address is not valid",
        Problem::SignedOut => "sign in again in the settings of nextup",
        Problem::PermissionMissing => "a permission is missing, sign in again",
        Problem::Refused => "Google does not allow this",
        Problem::Gone => "it is no longer in Google Calendar",
        Problem::NotSetUp => "the Google Calendar API is not enabled for this copy of nextup",
        Problem::Disk => "could not write to disk",
    }
}

fn soon(config: &Config, store: &Store, now: DateTime<Utc>) -> Option<(Item, Phase)> {
    let items = store.between(config, now, now + Duration::hours(24));
    let events: Vec<_> = items.iter().map(|i| i.event.clone()).collect();
    let (event, phase) = focus(&events, now)?;
    let item = items.iter().find(|i| i.event == *event)?.clone();
    Some((item, phase))
}

fn next(as_json: bool) -> Result<ExitCode, String> {
    let (config, store) = load()?;
    let Some((item, phase)) = soon(&config, &store, Utc::now()) else {
        if as_json {
            println!("null");
        }
        return Ok(ExitCode::from(1));
    };
    if as_json {
        let mut value = describe(&config, &store, &item);
        let (state, minutes) = match phase {
            Phase::Upcoming(m) => ("upcoming", m),
            Phase::Running(m) => ("running", m),
        };
        value["state"] = json!(state);
        value["minutes"] = json!(minutes);
        println!("{value}");
    } else {
        let lang = config.lang();
        let when = match phase {
            Phase::Upcoming(minutes) => lang.starts_in(minutes),
            Phase::Running(minutes) => lang.time_left(minutes),
        };
        println!("{} {when}", one_line(&item.event.title));
    }
    Ok(ExitCode::SUCCESS)
}

fn today(as_json: bool) -> Result<ExitCode, String> {
    let (config, store) = load()?;
    let midnight = Utc::now().with_timezone(&store.zone).date_naive().and_time(Default::default());
    let from = nextup_core::tz::to_utc(&store.zone, midnight);
    let to = nextup_core::tz::to_utc(&store.zone, midnight + Duration::days(1));
    let items: Vec<Item> = store
        .between(&config, from - Duration::hours(14), to + Duration::hours(14))
        .into_iter()
        .filter(|i| {
            let (first, last) = i.event.days(&store.zone);
            (first..=last).contains(&midnight.date())
        })
        .collect();
    if as_json {
        let all: Vec<Value> = items.iter().map(|i| describe(&config, &store, i)).collect();
        println!("{}", Value::from(all));
        return Ok(ExitCode::SUCCESS);
    }
    for item in items {
        let clock = |at: DateTime<Utc>| at.with_timezone(&store.zone).format("%H:%M").to_string();
        let when = match item.event.all_day {
            Some(_) => "-----------".to_string(),
            None => format!("{}-{}", clock(item.event.start), clock(item.event.end)),
        };
        println!("{when}  {}", one_line(&item.event.title));
    }
    Ok(ExitCode::SUCCESS)
}

fn describe(config: &Config, store: &Store, item: &Item) -> Value {
    let event = &item.event;
    let name = config.calendars.iter().find(|c| c.id == item.source).map(|c| c.name.as_str());
    let time = |at: DateTime<Utc>| at.with_timezone(&store.zone).to_rfc3339();
    json!({
        "title": event.title,
        "start": time(event.start),
        "end": time(event.end),
        "all_day": event.all_day.is_some(),
        "location": event.location,
        "join_url": event.join_url,
        "calendar": name.unwrap_or("nextup"),
    })
}

fn join_meeting() -> Result<ExitCode, String> {
    let (config, store) = load()?;
    match soon(&config, &store, Utc::now()).and_then(|(item, _)| item.event.join_url) {
        Some(url) => {
            println!("{}", join::service(&url));
            browse(&url)?;
            Ok(ExitCode::SUCCESS)
        }
        None => Err("the next event has no meeting link".into()),
    }
}

fn browse(url: &str) -> Result<(), String> {
    if crate::open(url) { Ok(()) } else { Err(format!("could not open a browser for {url}")) }
}

fn add(arguments: &[String]) -> Result<ExitCode, String> {
    let mut words = Vec::new();
    let (mut to, mut google) = (None, false);
    for argument in arguments {
        match argument.as_str() {
            "--google" => google = true,
            "--local" => to = Some(SaveTo::Local),
            word => words.push(word),
        }
    }
    let text = words.join(" ");
    let paths = Paths::new().map_err(|e| e.to_string())?;
    let config = paths.load().map_err(|e| e.to_string())?;
    let zone = local_zone();
    let options = quick::Options {
        lang: config.lang(),
        month_first: config::month_first(),
        ..Default::default()
    };
    let now = Utc::now().with_timezone(&zone).naive_local();
    let event = quick::parse(&text, now, options);
    if event.title.is_empty() {
        return Err("what is the event called? Try: nextup add \"dentist tomorrow at 3\"".into());
    }
    let day = |at: chrono::NaiveDateTime| at.format("%Y-%m-%d").to_string();
    let last = event.end - Duration::days(1);
    let when = match (event.all_day, last > event.start) {
        (true, true) => format!("{}..{}", day(event.start), day(last)),
        (true, false) => day(event.start),
        _ => format!(
            "{} {}-{}",
            day(event.start),
            event.start.format("%H:%M"),
            event.end.format("%H:%M")
        ),
    };
    println!("{when}  {}", event.title);
    if google {
        to = Some(config.google());
    }
    match to.unwrap_or_else(|| config.save_to()) {
        SaveTo::Calendar(id) => {
            let source = config.source(&id).ok_or("no such calendar")?;
            let id = auth::random().map_err(|e| e.to_string())?;
            Google::new(&paths)
                .apply(source, &Change::Add { id, event }, zone)
                .map_err(|problem| explain(problem).to_string())?;
            instance::ask(&paths, Request::Reload);
        }
        SaveTo::Google => browse(&nextup_core::google::create_url(&event, zone))?,
        SaveTo::Local => {
            let mut store = Store::open(paths, &config, zone);
            store.add_local(&event).map_err(|e| e.to_string())?;
            instance::ask(&store.paths, Request::Reload);
        }
    }
    Ok(ExitCode::SUCCESS)
}

/// Titles come from other people. A line break or an escape code in one must not reach
/// a terminal or break a status bar.
fn one_line(text: &str) -> String {
    let clean: String = text.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
    clean.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn titles_cannot_control_the_terminal() {
        assert_eq!(one_line("a\n b\x1b[31m\tc"), "a b [31m c");
    }

    #[test]
    fn window_arguments_are_left_alone() {
        for arguments in [vec![], vec!["--hidden".to_string()], vec!["quick".to_string()]] {
            assert!(run(&arguments).is_none());
        }
    }
}
