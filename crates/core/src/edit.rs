//! Changing an event that exists.

use chrono::{DateTime, Duration, NaiveDateTime, Utc};
use chrono_tz::Tz;

use crate::Occurrence;
use crate::ics::When;

/// What to change. `None` leaves that part as it is.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Edit {
    pub title: Option<String>,
    pub location: Option<String>,
    pub time: Option<Span>,
}

/// When an event is, on the clock of the person looking at it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Span {
    pub start: NaiveDateTime,
    /// For whole days, midnight after the last one.
    pub end: NaiveDateTime,
    pub all_day: bool,
}

impl Span {
    pub fn of(event: &Occurrence, zone: Tz) -> Span {
        match event.all_day {
            Some((first, after)) => Span {
                start: first.and_time(Default::default()),
                end: after.and_time(Default::default()),
                all_day: true,
            },
            None => Span {
                start: event.start.with_timezone(&zone).naive_local(),
                end: event.end.with_timezone(&zone).naive_local(),
                all_day: false,
            },
        }
    }

    pub fn moved(self, by: Duration) -> Span {
        Span { start: self.start + by, end: self.end + by, ..self }
    }

    /// Whether every date of a repeating event could move the same way. Another day
    /// would need another rule, so only the time of day and the length can.
    pub fn fits_series(&self, was: &Span) -> bool {
        self.all_day == was.all_day && self.start.date() == was.start.date()
    }

    fn start(&self, zone: Tz) -> When {
        if self.all_day {
            When::Date(self.start.date())
        } else {
            When::Time(crate::tz::to_utc(&zone, self.start), zone)
        }
    }
}

impl Edit {
    /// The event as it will look.
    pub fn apply(&self, event: &Occurrence, zone: Tz) -> Occurrence {
        let mut event = event.clone();
        if let Some(title) = &self.title {
            event.title = title.clone();
        }
        if let Some(location) = &self.location {
            event.location = location.clone();
        }
        if let Some(span) = &self.time {
            event.start = span.start(zone).instant();
            event.end = Span { start: span.end, ..*span }.start(zone).instant();
            event.all_day = span.all_day.then(|| (span.start.date(), span.end.date()));
        }
        event
    }

    /// The edit that takes `event` back to how it is now.
    pub fn undo(&self, event: &Occurrence, zone: Tz) -> Edit {
        Edit {
            title: self.title.as_ref().map(|_| event.title.clone()),
            location: self.location.as_ref().map(|_| event.location.clone()),
            time: self.time.map(|_| Span::of(event, zone)),
        }
    }

    pub fn is_empty(&self) -> bool {
        *self == Edit::default()
    }
}

/// One date of a series, which started at `was`, moves to `to`. Says what the `first`
/// date becomes when all of them move along, on the clock the series follows. `None`
/// when a series with times would become whole days or the other way round.
pub(crate) fn shift(first: When, was: DateTime<Utc>, to: &Span, zone: Tz) -> Option<(Span, Tz)> {
    let length = to.end - to.start;
    let (start, all_day, zone) = match (first, to.start(zone)) {
        (When::Date(first), When::Date(day)) => {
            let by = day.and_time(Default::default()) - was.naive_utc();
            (first.and_time(Default::default()) + by, true, zone)
        }
        (When::Time(first, own), When::Time(new, _)) => {
            let clock = |at: DateTime<Utc>| at.with_timezone(&own).naive_local();
            (clock(first) + (clock(new) - clock(was)), false, own)
        }
        _ => return None,
    };
    Some((Span { start, end: start + length, all_day }, zone))
}
