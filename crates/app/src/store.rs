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
    /// Stands in for the file of the local calendar while looking around.
    pretend: Option<String>,
    /// Goes up with every change, so views know when to look again.
    pub generation: u64,
}

/// The color of the calendar on this computer.
pub const LOCAL_COLOR: usize = 5;

impl Store {
    /// Reads the copies saved by the last sync, so there is something to show at once.
    pub fn open(paths: Paths, config: &Config, zone: Tz) -> Store {
        let mut store =
            Store { paths, zone, calendars: HashMap::new(), pretend: None, generation: 0 };
        for source in &config.calendars {
            store.load_cached(&source.id);
        }
        store.load_local();
        store
    }

    /// The computer is in another time zone now. Events without a zone of their own move
    /// with it, so everything is read again.
    pub fn move_to(&mut self, zone: Tz, config: &Config) {
        self.zone = zone;
        self.generation += 1;
        for source in &config.calendars {
            self.load_cached(&source.id);
        }
        self.load_local();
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

    /// While `on`, the calendar on this computer is empty and changes to it are not kept.
    pub fn pretend(&mut self, on: bool) {
        self.pretend = on.then(|| ics::empty("nextup"));
        self.calendars.remove(LOCAL);
        self.generation += 1;
        self.load_local();
    }

    pub fn load_local(&mut self) {
        if let Ok(file) = self.read_local()
            && let Ok(calendar) = Calendar::parse(file.as_bytes(), self.zone)
        {
            self.put(LOCAL, calendar);
        }
    }

    fn read_local(&self) -> io::Result<String> {
        match &self.pretend {
            Some(file) => Ok(file.clone()),
            None => fs::read_to_string(self.paths.local_calendar()),
        }
    }

    fn write_local(&mut self, file: String) -> io::Result<()> {
        match &mut self.pretend {
            Some(known) => *known = file,
            None => write_private(&self.paths.local_calendar(), file.as_bytes())?,
        }
        self.load_local();
        Ok(())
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

    /// Saves an event to the calendar on this computer. Like `remove_local`, returns the
    /// file as it was.
    pub fn add_local(&mut self, event: &Parsed) -> io::Result<String> {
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

    pub fn remove_local(&mut self, uid: &str) -> io::Result<String> {
        self.edit_local(|file, _| ics::remove(file, uid))
    }

    /// Takes the calendar on this computer back to how it was.
    pub fn restore_local(&mut self, file: &str) -> io::Result<()> {
        self.write_local(file.to_string())
    }

    pub fn repeats(&self, uid: &str) -> bool {
        self.calendars.get(LOCAL).is_some_and(|c| c.repeats(uid))
    }

    fn edit_local(&mut self, edit: impl FnOnce(&str, Tz) -> String) -> io::Result<String> {
        // Read again rather than trusting memory: the command line writes here too.
        let file = match self.read_local() {
            Ok(file) => file,
            Err(e) if e.kind() == io::ErrorKind::NotFound => ics::empty("nextup"),
            Err(e) => return Err(e),
        };
        self.write_local(edit(&file, self.zone))?;
        Ok(file)
    }
}

/// The zone this computer is set to.
pub fn local_zone() -> Tz {
    // `TZ=Asia/Tokyo nextup today`, as with other programs.
    let chosen =
        std::env::var("TZ").ok().and_then(|name| name.trim_start_matches(':').parse().ok());
    if let Some(zone) = chosen {
        return zone;
    }
    iana_time_zone::get_timezone()
        .ok()
        .and_then(|name| nextup_core::tz::resolve(&name))
        .unwrap_or(Tz::UTC)
}

#[cfg(test)]
mod tests {
    use super::*;
    use nextup_core::quick::{Options, parse};

    fn titles(store: &Store) -> Vec<String> {
        let from = "2026-12-01T00:00:00Z".parse().unwrap();
        let to = "2027-02-01T00:00:00Z".parse().unwrap();
        let items = store.between(&Config::default(), from, to);
        items.into_iter().map(|i| i.event.title).collect()
    }

    #[test]
    fn local_events_are_kept_and_pretend_ones_are_not() {
        let folder = std::env::temp_dir().join(format!("nextup-store-{}", new_id()));
        fs::create_dir_all(&folder).unwrap();
        let paths = Paths::at(folder.clone());
        let config = Config::default();
        let event =
            |text: &str| parse(text, "2026-12-24T10:20:00".parse().unwrap(), Options::default());
        let mut store = Store::open(paths.clone(), &config, Tz::UTC);
        assert!(!store.has_local());
        store.add_local(&event("real tomorrow 3pm")).unwrap();

        store.pretend(true);
        assert!(!store.has_local());
        store.add_local(&event("made up tomorrow 3pm")).unwrap();
        assert_eq!(titles(&store), ["Made up"]);
        assert_eq!(titles(&Store::open(paths.clone(), &config, Tz::UTC)), ["Real"]);

        store.pretend(false);
        assert_eq!(titles(&store), ["Real"]);

        // Delete and undo.
        let from = "2026-12-01T00:00:00Z".parse().unwrap();
        let to = "2027-02-01T00:00:00Z".parse().unwrap();
        let uid = store.between(&config, from, to)[0].event.uid.clone();
        let before = store.remove_local(&uid).unwrap();
        assert!(!store.has_local());
        store.restore_local(&before).unwrap();
        assert_eq!(titles(&store), ["Real"]);
        fs::remove_dir_all(folder).unwrap();
    }
}
