//! The calendars in memory.

use std::collections::HashMap;
use std::fs;
use std::io;

use chrono::{DateTime, Utc};
use chrono_tz::Tz;
use nextup_core::Occurrence;
use nextup_core::ics::{self, Calendar, NewEvent};
use nextup_core::quick::Parsed;

use crate::config::{Config, LOCAL, Paths, new_id, write_private};

/// An event together with the calendar it came from.
#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub source: String,
    pub color: usize,
    pub event: Occurrence,
}

pub struct Store {
    pub paths: Paths,
    pub zone: Tz,
    calendars: HashMap<String, Calendar>,
    /// Goes up with every change, so views know when to look again.
    pub generation: u64,
}

/// The color of the calendar on this computer.
pub const LOCAL_COLOR: usize = 5;

impl Store {
    /// Reads the copies saved by the last sync, so there is something to show at once.
    pub fn open(paths: Paths, config: &Config, zone: Tz) -> Store {
        let mut store = Store { paths, zone, calendars: HashMap::new(), generation: 0 };
        for source in &config.calendars {
            store.load_cached(&source.id);
        }
        store.load_local();
        store
    }

    pub fn load_cached(&mut self, id: &str) {
        if let Ok(bytes) = fs::read(self.paths.cached(id))
            && let Ok(calendar) = Calendar::parse(&bytes, self.zone)
        {
            self.put(id, calendar);
        }
    }

    pub fn put(&mut self, id: &str, calendar: Calendar) {
        self.calendars.insert(id.to_string(), calendar);
        self.generation += 1;
    }

    pub fn forget(&mut self, id: &str) {
        self.calendars.remove(id);
        let _ = fs::remove_file(self.paths.cached(id));
        self.generation += 1;
    }

    fn load_local(&mut self) {
        if let Ok(bytes) = fs::read(self.paths.local_calendar())
            && let Ok(calendar) = Calendar::parse(&bytes, self.zone)
        {
            self.put(LOCAL, calendar);
        }
    }

    pub fn has_local(&self) -> bool {
        self.calendars.get(LOCAL).is_some_and(|c| !c.is_empty())
    }

    /// Everything visible that overlaps `from..to`, sorted by start.
    pub fn between(&self, config: &Config, from: DateTime<Utc>, to: DateTime<Utc>) -> Vec<Item> {
        let shown = config
            .calendars
            .iter()
            .filter(|s| !s.hidden)
            .map(|s| (s.id.as_str(), s.color))
            .chain((!config.local_hidden).then_some((LOCAL, LOCAL_COLOR)));
        let mut items: Vec<Item> = shown
            .filter_map(|(id, color)| Some((id, color, self.calendars.get(id)?)))
            .flat_map(|(id, color, calendar)| {
                calendar.between(from, to).into_iter().map(move |event| Item {
                    source: id.to_string(),
                    color,
                    event,
                })
            })
            .collect();
        items.sort_by_key(|i| (i.event.start, i.event.end));
        // The same meeting in a personal and a shared calendar is one meeting.
        let mut seen = std::collections::HashSet::new();
        items.retain(|i| {
            i.event.uid.is_empty() || seen.insert((i.event.uid.clone(), i.event.start))
        });
        items
    }

    /// Saves an event to the calendar on this computer.
    pub fn add_local(&mut self, event: &Parsed) -> io::Result<()> {
        let event = NewEvent {
            uid: format!("{}@nextup", new_id()),
            title: event.title.clone(),
            location: event.location.clone(),
            start: event.start,
            end: event.end,
            all_day: event.all_day,
            rrule: event.rrule.clone(),
        };
        self.edit_local(|file, zone| ics::append(file, &event, zone, Utc::now()))
    }

    /// Returns the file as it was, for `restore_local`.
    pub fn remove_local(&mut self, uid: &str) -> io::Result<String> {
        let before = fs::read_to_string(self.paths.local_calendar())?;
        self.edit_local(|file, _| ics::remove(file, uid))?;
        Ok(before)
    }

    pub fn restore_local(&mut self, file: &str) -> io::Result<()> {
        write_private(&self.paths.local_calendar(), file.as_bytes())?;
        self.load_local();
        Ok(())
    }

    pub fn repeats(&self, uid: &str) -> bool {
        self.calendars.get(LOCAL).is_some_and(|c| c.repeats(uid))
    }

    fn edit_local(&mut self, edit: impl FnOnce(&str, Tz) -> String) -> io::Result<()> {
        let path = self.paths.local_calendar();
        // Read again rather than trusting memory: the command line writes here too.
        let file = match fs::read_to_string(&path) {
            Ok(file) => file,
            Err(e) if e.kind() == io::ErrorKind::NotFound => ics::empty("nextup"),
            Err(e) => return Err(e),
        };
        write_private(&path, edit(&file, self.zone).as_bytes())?;
        self.load_local();
        Ok(())
    }
}

/// The zone this computer is set to.
pub fn local_zone() -> Tz {
    iana_time_zone::get_timezone()
        .ok()
        .and_then(|name| nextup_core::tz::resolve(&name))
        .unwrap_or(Tz::UTC)
}
