//! The calendars in memory.

use std::collections::HashMap;
use std::fs;
use std::io;

use chrono::{DateTime, Utc};
use chrono_tz::Tz;
use nextup_core::Occurrence;
use nextup_core::edit::Edit;
use nextup_core::ics::{self, Calendar, NewEvent};
use nextup_core::quick::Parsed;

use crate::config::{Config, LOCAL, Paths, Source, new_id, write_private};
use crate::google;

/// An event together with the calendar it came from.
#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub source: String,
    pub color: usize,
    pub event: Occurrence,
}

/// A change on its way to Google, shown as if it had arrived.
#[derive(Clone, Debug, Default)]
pub struct Pending {
    pub ticket: u64,
    pub source: String,
    /// The event that looks different now, by UID and start.
    pub hides: Option<(String, DateTime<Utc>)>,
    /// All dates of `hides` go, not only that one.
    pub whole: bool,
    pub shows: Option<Occurrence>,
}

pub struct Store {
    pub paths: Paths,
    pub zone: Tz,
    calendars: HashMap<String, Calendar>,
    pending: Vec<Pending>,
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
        let mut store = Store {
            paths,
            zone,
            calendars: HashMap::new(),
            pending: Vec::new(),
            pretend: None,
            generation: 0,
        };
        for source in &config.calendars {
            store.load_cached(source);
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
            self.load_cached(source);
        }
        self.load_local();
    }

    fn load_cached(&mut self, source: &Source) {
        let calendar = if source.google.is_some() {
            google::load(&self.paths, source, self.zone)
        } else {
            let bytes = fs::read(self.paths.cached(&source.id)).ok();
            bytes.and_then(|bytes| Calendar::parse(&bytes, self.zone).ok())
        };
        if let Some(calendar) = calendar {
            self.put(&source.id, calendar);
        }
    }

    pub fn put(&mut self, id: &str, calendar: Calendar) {
        self.calendars.insert(id.to_string(), calendar);
        self.generation += 1;
    }

    pub fn forget(&mut self, id: &str) {
        self.calendars.remove(id);
        let _ = fs::remove_file(self.paths.cached(id));
        let _ = fs::remove_file(self.paths.cached_events(id));
        self.generation += 1;
    }

    pub fn expect(&mut self, pending: Pending) {
        self.pending.push(pending);
        self.generation += 1;
    }

    /// The change arrived, or never will.
    pub fn settle(&mut self, ticket: u64) {
        self.pending.retain(|p| p.ticket != ticket);
        self.generation += 1;
    }

    pub fn is_waiting(&self) -> bool {
        !self.pending.is_empty()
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
        let mut items = Vec::new();
        for (id, color) in shown {
            let mut events =
                self.calendars.get(id).map(|c| c.between(from, to)).unwrap_or_default();
            // In order, because the same event can be changed again while it is waiting.
            for pending in self.pending.iter().filter(|p| p.source == id) {
                if let Some((uid, start)) = &pending.hides {
                    events.retain(|e| e.uid != *uid || (e.start != *start && !pending.whole));
                }
                events.extend(pending.shows.clone().filter(|e| e.start < to && e.end >= from));
            }
            let source = id.to_string();
            items.extend(events.into_iter().map(|event| Item {
                source: source.clone(),
                color,
                event,
            }));
        }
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

    /// Changes `event`, on all its dates if it repeats.
    pub fn change_local(&mut self, event: &Occurrence, edit: &Edit) -> io::Result<String> {
        self.edit_local(|file, zone| {
            ics::change(file, &event.uid, event.start, edit, zone).unwrap_or_else(|| file.into())
        })
    }

    /// Takes the calendar on this computer back to how it was.
    pub fn restore_local(&mut self, file: &str) -> io::Result<()> {
        self.write_local(file.to_string())
    }

    /// Whether there are other dates of the same event.
    pub fn repeats(&self, item: &Item) -> bool {
        match &item.event.remote {
            Some(remote) => remote.series.is_some(),
            None => self.calendars.get(&item.source).is_some_and(|c| c.repeats(&item.event.uid)),
        }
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

        let event = store.between(&config, from, to)[0].event.clone();
        let edit = Edit { title: Some("Changed".into()), ..Edit::default() };
        let before = store.change_local(&event, &edit).unwrap();
        assert_eq!(titles(&store), ["Changed"]);
        store.restore_local(&before).unwrap();
        assert_eq!(titles(&store), ["Real"]);
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_change_shows_before_it_has_arrived() {
        let paths = Paths::at(std::env::temp_dir().join(new_id()));
        let mut store = Store::open(paths, &Config::default(), Tz::UTC);
        let file = "BEGIN:VCALENDAR\nBEGIN:VEVENT\nUID:a\nDTSTART:20261224T090000Z\n\
                    DTEND:20261224T100000Z\nSUMMARY:Daily\nRRULE:FREQ=DAILY;COUNT=3\nEND:VEVENT\n\
                    END:VCALENDAR";
        store.put(LOCAL, Calendar::parse(file.as_bytes(), Tz::UTC).unwrap());
        let list = |store: &Store| -> Vec<String> {
            let day = |d: &str| format!("2026-12-{d}T00:00:00Z").parse().unwrap();
            let items = store.between(&Config::default(), day("24"), day("28"));
            items.iter().map(|i| i.event.start.format("%d %H").to_string()).collect()
        };
        assert_eq!(list(&store), ["24 09", "25 09", "26 09"]);

        let first = "2026-12-24T09:00:00Z".parse().unwrap();
        let moved = |hour: i64| {
            let calendar = Calendar::parse(file.as_bytes(), Tz::UTC).unwrap();
            let mut event = calendar.between(first, first + chrono::Duration::hours(1)).remove(0);
            event.start = first + chrono::Duration::hours(hour - 9);
            event.end = event.start + chrono::Duration::hours(1);
            event
        };
        let pending = Pending { source: LOCAL.into(), ..Pending::default() };
        let hides = |hour: i64| Some(("a".to_string(), moved(hour).start));
        store.expect(Pending {
            ticket: 1,
            hides: hides(9),
            shows: Some(moved(15)),
            ..pending.clone()
        });
        assert_eq!(list(&store), ["24 15", "25 09", "26 09"]);
        // Moved again before the first answer.
        store.expect(Pending {
            ticket: 2,
            hides: hides(15),
            shows: Some(moved(18)),
            ..pending.clone()
        });
        assert_eq!(list(&store), ["24 18", "25 09", "26 09"]);
        store.settle(2);
        store.settle(1);
        assert!(!store.is_waiting());
        assert_eq!(list(&store), ["24 09", "25 09", "26 09"]);
        store.expect(Pending { ticket: 3, hides: hides(9), whole: true, ..pending });
        assert!(list(&store).is_empty());
    }
}
