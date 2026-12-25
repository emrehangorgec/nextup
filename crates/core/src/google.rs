//! Google Calendar: its events as the API describes them, and the page for adding an
//! event without giving any program access to the account.

mod link;

use std::collections::BTreeMap;

use chrono::{DateTime, Duration, NaiveDate, Utc};
use chrono_tz::Tz;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::edit::{Edit, Span, shift};
use crate::ics::{Calendar, Entry, Repeat, When, sensible};
use crate::quick::Parsed;
use crate::{Remote, join, tz};

pub use link::{create_url, encode};

/// The parts of an event that nextup reads, in the API's notation. `Event` below has
/// the same fields.
pub const FIELDS: &str = "id,status,iCalUID,recurringEventId,originalStartTime,start,end,summary,\
    location,description,recurrence,htmlLink,hangoutLink,conferenceData/entryPoints(entryPointType,\
    uri),attendees(self,responseStatus),attendeesOmitted,guestsCanModify,organizer/self,locked,\
    eventType";

fn is_default<T: Default + PartialEq>(value: &T) -> bool {
    *value == T::default()
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Event {
    pub id: String,
    pub status: String,
    #[serde(rename = "iCalUID", skip_serializing_if = "is_default")]
    pub uid: String,
    #[serde(skip_serializing_if = "is_default")]
    pub recurring_event_id: Option<String>,
    #[serde(skip_serializing_if = "is_default")]
    pub original_start_time: Option<Time>,
    #[serde(skip_serializing_if = "is_default")]
    pub start: Option<Time>,
    #[serde(skip_serializing_if = "is_default")]
    pub end: Option<Time>,
    #[serde(skip_serializing_if = "is_default")]
    pub summary: String,
    #[serde(skip_serializing_if = "is_default")]
    pub location: String,
    #[serde(skip_serializing_if = "is_default")]
    pub description: String,
    #[serde(skip_serializing_if = "is_default")]
    pub recurrence: Vec<String>,
    #[serde(skip_serializing_if = "is_default")]
    pub html_link: String,
    #[serde(skip_serializing_if = "is_default")]
    pub hangout_link: String,
    #[serde(skip_serializing_if = "is_default")]
    pub conference_data: Conference,
    #[serde(skip_serializing_if = "is_default")]
    pub attendees: Vec<Person>,
    #[serde(skip_serializing_if = "is_default")]
    pub attendees_omitted: bool,
    #[serde(skip_serializing_if = "is_default")]
    pub guests_can_modify: bool,
    #[serde(skip_serializing_if = "is_default")]
    pub organizer: Option<Person>,
    #[serde(skip_serializing_if = "is_default")]
    pub locked: bool,
    #[serde(skip_serializing_if = "is_default")]
    pub event_type: String,
}

/// Either a date or a time.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Time {
    #[serde(skip_serializing_if = "is_default")]
    pub date: Option<String>,
    #[serde(skip_serializing_if = "is_default")]
    pub date_time: Option<String>,
    #[serde(skip_serializing_if = "is_default")]
    pub time_zone: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Conference {
    pub entry_points: Vec<EntryPoint>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct EntryPoint {
    pub entry_point_type: String,
    pub uri: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Person {
    #[serde(rename = "self", skip_serializing_if = "is_default")]
    pub me: bool,
    #[serde(skip_serializing_if = "is_default")]
    pub response_status: String,
}

impl Time {
    fn when(&self, zone: Tz) -> Option<When> {
        if let Some(date) = &self.date {
            return Some(When::Date(date.parse::<NaiveDate>().ok()?));
        }
        let at = DateTime::parse_from_rfc3339(self.date_time.as_ref()?).ok()?;
        let zone = self.time_zone.as_deref().and_then(tz::resolve).unwrap_or(zone);
        Some(When::Time(at.with_timezone(&Utc), zone))
    }
}

impl Event {
    fn cancelled(&self) -> bool {
        self.status == "cancelled"
    }

    /// `writable` is about the calendar, `zone` is the calendar's.
    fn entry(&self, writable: bool, zone: Tz) -> Option<Entry> {
        let when = |time: &Option<Time>| time.as_ref().and_then(|t| t.when(zone));
        let replaces = self.recurring_event_id.as_ref().and(when(&self.original_start_time));
        // A cancelled date of a series says little more than which date it was.
        let start = when(&self.start).or(replaces)?;
        let length = when(&self.end).map(|end| end.instant() - start.instant());

        let video = self.conference_data.entry_points.iter();
        let video = video.filter(|p| p.entry_point_type == "video").map(|p| p.uri.as_str());
        let texts = [self.hangout_link.as_str(), &self.location, &self.description];

        let declined = self.attendees.iter().any(|a| a.me && a.response_status == "declined");
        // "At the office" is a note to colleagues, not something to be on time for.
        let place = self.event_type == "workingLocation";
        let ordinary = matches!(self.event_type.as_str(), "" | "default");
        let mine = self.organizer.as_ref().is_none_or(|o| o.me) || self.guests_can_modify;
        Some(Entry {
            uid: self.uid.clone(),
            title: self.summary.trim().to_string(),
            location: self.location.trim().to_string(),
            notes: self.description.trim().to_string(),
            join_url: join::find(video.chain(texts)),
            start,
            length: sensible(start, length.unwrap_or_default()),
            repeat: Repeat::from_lines(&self.recurrence, zone),
            replaces,
            hidden: declined || place || self.cancelled(),
            remote: Some(Remote {
                id: self.id.clone(),
                series: self
                    .recurring_event_id
                    .clone()
                    .or_else(|| (!self.recurrence.is_empty()).then(|| self.id.clone())),
                link: self.html_link.clone(),
                editable: writable && ordinary && mine && !self.locked,
                removable: writable && ordinary,
                guests: self.attendees_omitted || self.attendees.iter().any(|a| !a.me),
            }),
        })
    }
}

pub type Events = BTreeMap<String, Event>;

/// Brings the known events up to date with what the server says has changed.
pub fn merge(events: &mut Events, changed: Vec<Event>) {
    for event in changed {
        // A cancelled date has to be remembered, or the series would bring it back.
        if event.cancelled() && event.recurring_event_id.is_none() {
            events.remove(&event.id);
            events.retain(|_, e| e.recurring_event_id.as_ref() != Some(&event.id));
        } else {
            events.insert(event.id.clone(), event);
        }
    }
}

pub fn calendar(events: &Events, writable: bool, zone: Tz) -> Calendar {
    let entry = |event: &Event| {
        let mut entry = event.entry(writable, zone)?;
        // A cancelled date may come without its UID, which is what ties it to its series.
        if let Some(series) = event.recurring_event_id.as_ref().and_then(|id| events.get(id)) {
            entry.uid.clone_from(&series.uid);
        }
        // Invited to one date only, there is no series to change.
        if let Some(remote) = &mut entry.remote {
            remote.series = remote.series.take().filter(|id| events.contains_key(id));
        }
        Some(entry)
    };
    Calendar { name: None, entries: events.values().filter_map(entry).collect() }
}

/// The date of a series that was meant for `start` and was changed on its own before.
pub fn changed_date<'a>(
    events: &'a Events,
    series: &str,
    start: DateTime<Utc>,
    zone: Tz,
) -> Option<&'a Event> {
    events
        .values()
        .find(|e| e.recurring_event_id.as_deref() == Some(series) && e.is_at(start, zone))
}

impl Event {
    /// Whether this is the date of its series that would normally start at `start`.
    pub fn is_at(&self, start: DateTime<Utc>, zone: Tz) -> bool {
        let original = self.original_start_time.as_ref().and_then(|t| t.when(zone));
        original.is_some_and(|w| w.instant() == start)
    }
}

/// `null` clears what is there, which matters when a time becomes a whole day.
fn times(span: &Span, zone: Tz) -> [Value; 2] {
    [span.start, span.end].map(|at| {
        if span.all_day {
            json!({ "date": at.format("%Y-%m-%d").to_string(), "dateTime": null, "timeZone": null })
        } else {
            json!({
                "date": null,
                "dateTime": at.format("%Y-%m-%dT%H:%M:%S").to_string(),
                "timeZone": zone.name(),
            })
        }
    })
}

/// What to send to create an event. With an `id` of our own, sending it twice after a
/// bad connection cannot create it twice.
pub fn new_event(id: &str, event: &Parsed, zone: Tz) -> Value {
    let span = Span { start: event.start, end: event.end, all_day: event.all_day };
    let [start, end] = times(&span, zone);
    let mut body = json!({ "id": id, "summary": event.title, "start": start, "end": end });
    if !event.location.is_empty() {
        body["location"] = json!(event.location);
    }
    if let Some(rule) = &event.rrule {
        body["recurrence"] = json!([format!("RRULE:{rule}")]);
    }
    body
}

/// What to send to change one event, or one date of a series.
pub fn changes(edit: &Edit, zone: Tz) -> Value {
    let mut body = json!({});
    if let Some(title) = &edit.title {
        body["summary"] = json!(title);
    }
    if let Some(location) = &edit.location {
        body["location"] = json!(location);
    }
    if let Some(span) = &edit.time {
        let [start, end] = times(span, zone);
        body["start"] = start;
        body["end"] = end;
    }
    body
}

/// What to send to change every date of `series`, after one that started at `was` was
/// edited. `None` if the change cannot apply to all of them.
pub fn series_changes(series: &Event, was: DateTime<Utc>, edit: &Edit, zone: Tz) -> Option<Value> {
    let Some(span) = &edit.time else { return Some(changes(edit, zone)) };
    let first = series.start.as_ref()?.when(zone)?;
    let (span, zone) = shift(first, was, span, zone)?;
    Some(changes(&Edit { time: Some(span), ..edit.clone() }, zone))
}

/// One of the calendars in an account.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Listed {
    pub id: String,
    pub summary: String,
    pub summary_override: String,
    pub primary: bool,
    pub selected: bool,
    pub hidden: bool,
    pub deleted: bool,
    pub access_role: String,
    pub background_color: String,
}

pub const LIST_FIELDS: &str =
    "id,summary,summaryOverride,primary,selected,hidden,deleted,accessRole,backgroundColor";

impl Listed {
    pub fn name(&self) -> &str {
        if self.summary_override.is_empty() { &self.summary } else { &self.summary_override }
    }

    /// Some calendars say only when someone is busy, which is not an event.
    pub fn readable(&self) -> bool {
        !self.hidden && !self.deleted && (self.access_role == "reader" || self.writable())
    }

    pub fn writable(&self) -> bool {
        matches!(self.access_role.as_str(), "owner" | "writer" | "writerWithoutPrivateAccess")
    }

    /// Red, green and blue.
    pub fn color(&self) -> Option<[u8; 3]> {
        let hex = self.background_color.strip_prefix('#').filter(|h| h.len() == 6)?;
        let number = u32::from_str_radix(hex, 16).ok()?;
        let [_, r, g, b] = number.to_be_bytes();
        Some([r, g, b])
    }
}

/// Around `start`, wide enough to find one date of a series whatever zone it is in.
pub fn around(start: DateTime<Utc>) -> [String; 2] {
    [-26, 26].map(|h| (start + Duration::hours(h)).format("%Y-%m-%dT%H:%M:%SZ").to_string())
}

#[cfg(test)]
mod tests;
