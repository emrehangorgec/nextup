//! Everything in nextup that is not a window: reading calendars, expanding
//! repeating events, finding the meeting link, understanding "tomorrow at 3".
//!
//! Nothing here does I/O or looks at the clock. Callers pass bytes and times in,
//! which is what makes it testable.

pub mod edit;
pub mod google;
pub mod ics;
pub mod join;
pub mod lang;
pub mod layout;
pub mod next;
pub mod quick;
pub mod tz;

use chrono::{DateTime, NaiveDate, TimeZone, Utc};
use serde::{Deserialize, Serialize};

/// One concrete appearance of an event. A weekly meeting becomes one of these per week.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Occurrence {
    pub uid: String,
    pub title: String,
    pub location: String,
    pub notes: String,
    pub start: DateTime<Utc>,
    pub end: DateTime<Utc>,
    /// First day and the day after the last one. Set only for all-day events, whose
    /// dates must not shift when the viewer is in another time zone.
    pub all_day: Option<(NaiveDate, NaiveDate)>,
    pub join_url: Option<String>,
    /// Set for events that came through a Google account, and so can be changed.
    pub remote: Option<Remote>,
}

/// What it takes to change an event in Google Calendar, and what is allowed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Remote {
    pub id: String,
    /// The repeating event this belongs to. The same as `id`, unless this date was
    /// changed on its own before.
    pub series: Option<String>,
    /// The event's page in Google Calendar.
    pub link: String,
    pub editable: bool,
    pub removable: bool,
    /// Other people see changes, and get an email about them.
    pub guests: bool,
}

impl Occurrence {
    /// The days this occurrence touches in `tz`, first and last, both inclusive.
    pub fn days<T: TimeZone>(&self, tz: &T) -> (NaiveDate, NaiveDate) {
        if let Some((first, after)) = self.all_day {
            return (first, after.pred_opt().unwrap_or(first).max(first));
        }
        let first = self.start.with_timezone(tz).date_naive();
        // An event that ends at midnight does not touch the day that starts then.
        let last_instant =
            if self.end > self.start { self.end - chrono::Duration::seconds(1) } else { self.end };
        (first, last_instant.with_timezone(tz).date_naive().max(first))
    }
}
