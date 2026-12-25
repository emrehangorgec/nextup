//! Reading iCalendar files (RFC 5545), the format every calendar can export,
//! and writing the small part of it that locally saved events need.

use std::collections::HashSet;

use chrono::{DateTime, Duration, NaiveDate, NaiveDateTime, TimeZone, Utc};
use chrono_tz::Tz;

use crate::edit::{Edit, shift};
use crate::{Occurrence, Remote, join, tz};

/// A start or end as written in the file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum When {
    Date(NaiveDate),
    /// The instant, and the zone whose clock repeating events follow.
    Time(DateTime<Utc>, Tz),
}

impl When {
    pub(crate) fn instant(self) -> DateTime<Utc> {
        match self {
            When::Date(date) => Utc.from_utc_datetime(&date.and_time(Default::default())),
            When::Time(instant, _) => instant,
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) struct Entry {
    pub uid: String,
    pub title: String,
    pub location: String,
    pub notes: String,
    pub join_url: Option<String>,
    pub start: When,
    pub length: Duration,
    pub repeat: Repeat,
    pub replaces: Option<When>,
    pub hidden: bool,
    pub remote: Option<Remote>,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct Repeat {
    rrule: Option<String>,
    rdates: Vec<When>,
    exdates: Vec<When>,
}

impl Repeat {
    fn read(properties: &[&Property], zone: Tz) -> Repeat {
        let dates = |name: &str| -> Vec<When> {
            properties
                .iter()
                .filter(|p| p.name == name)
                .flat_map(|p| {
                    p.value.split(',').filter_map(|value| parse_when(value, p.param("TZID"), zone))
                })
                .collect()
        };
        let rrule = properties.iter().find(|p| p.name == "RRULE");
        Repeat {
            rrule: rrule.map(|p| p.value.trim().to_string()).filter(|r| !r.is_empty()),
            rdates: dates("RDATE"),
            exdates: dates("EXDATE"),
        }
    }

    /// From lines such as `RRULE:FREQ=WEEKLY`.
    pub fn from_lines(lines: &[String], zone: Tz) -> Repeat {
        let properties: Vec<Property> = lines.iter().filter_map(|l| parse_property(l)).collect();
        Repeat::read(&properties.iter().collect::<Vec<_>>(), zone)
    }

    pub fn happens_once(&self) -> bool {
        self.rrule.is_none() && self.rdates.is_empty()
    }
}

/// A parsed calendar. Expanding it into occurrences is a separate step, because the
/// file changes rarely and the visible week changes all the time.
#[derive(Clone, Debug, Default)]
pub struct Calendar {
    pub name: Option<String>,
    pub(crate) entries: Vec<Entry>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum ParseError {
    /// Not an iCalendar file. Usually a login page or an error page.
    NotACalendar,
}

impl std::fmt::Display for ParseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("not an iCalendar file")
    }
}

impl std::error::Error for ParseError {}

struct Property<'a> {
    name: String,
    params: Vec<(String, &'a str)>,
    value: &'a str,
}

impl Property<'_> {
    fn param(&self, name: &str) -> Option<&str> {
        self.params.iter().find(|(key, _)| key == name).map(|(_, value)| *value)
    }
}

impl Calendar {
    /// `local` is used for times that carry no zone of their own. A broken event is
    /// skipped; one bad entry must not hide the rest of the calendar.
    pub fn parse(bytes: &[u8], local: Tz) -> Result<Calendar, ParseError> {
        let text = unfold(bytes);
        let properties: Vec<Property> = text.lines().filter_map(parse_property).collect();
        if !properties
            .iter()
            .any(|p| p.name == "BEGIN" && p.value.trim().eq_ignore_ascii_case("VCALENDAR"))
        {
            return Err(ParseError::NotACalendar);
        }

        // These can come after the events that need them, so they are read first.
        let header = |name: &str| {
            properties
                .iter()
                .find(|p| p.name == name)
                .map(|p| unescape(p.value).trim().to_string())
                .filter(|value| !value.is_empty())
        };
        let name = header("X-WR-CALNAME").or_else(|| header("NAME"));
        let zone = header("X-WR-TIMEZONE").and_then(|id| tz::resolve(&id)).unwrap_or(local);

        let mut entries = Vec::new();
        let mut open: Vec<String> = Vec::new();
        let mut current: Vec<&Property> = Vec::new();
        for property in &properties {
            match property.name.as_str() {
                "BEGIN" => {
                    let component = property.value.trim().to_ascii_uppercase();
                    if component == "VEVENT" {
                        current.clear();
                    }
                    open.push(component);
                }
                "END" => {
                    let component = property.value.trim().to_ascii_uppercase();
                    if component == "VEVENT" {
                        entries.extend(Entry::read(&current, zone, name.as_deref()));
                    }
                    // Tolerates a missing END somewhere inside.
                    if let Some(at) = open.iter().rposition(|c| *c == component) {
                        open.truncate(at);
                    }
                }
                // Alarms sit inside events and have descriptions of their own.
                _ if open.last().is_some_and(|c| c == "VEVENT") => current.push(property),
                _ => {}
            }
        }
        Ok(Calendar { name, entries })
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Whether the event with this UID happens more than once.
    pub fn repeats(&self, uid: &str) -> bool {
        self.entries.iter().any(|e| e.uid == uid && !e.repeat.happens_once())
    }

    /// Every occurrence that overlaps `from..to`, sorted by start.
    pub fn between(&self, from: DateTime<Utc>, to: DateTime<Utc>) -> Vec<Occurrence> {
        // One changed or cancelled date of a series is a separate entry with the same UID.
        let replaced: HashSet<(&str, DateTime<Utc>)> = self
            .entries
            .iter()
            .filter_map(|e| Some((e.uid.as_str(), e.replaces?.instant())))
            .collect();

        let mut result = Vec::new();
        for entry in &self.entries {
            if entry.hidden {
                continue;
            }
            for start in entry.starts(from, to) {
                if entry.replaces.is_none()
                    && replaced.contains(&(entry.uid.as_str(), start.instant()))
                {
                    continue;
                }
                let occurrence = entry.at(start);
                let end = occurrence.end.max(occurrence.start + Duration::seconds(1));
                if occurrence.start < to && end > from {
                    result.push(occurrence);
                }
            }
        }
        result.sort_by(|a, b| (a.start, a.end, &a.title).cmp(&(b.start, b.end, &b.title)));
        result
    }
}

impl Entry {
    fn read(properties: &[&Property], zone: Tz, owner: Option<&str>) -> Option<Entry> {
        let get = |name: &str| properties.iter().find(|p| p.name == name);
        let text = |name: &str| get(name).map(|p| unescape(p.value)).unwrap_or_default();
        let when = |name: &str| get(name).and_then(|p| parse_when(p.value, p.param("TZID"), zone));

        let start = when("DTSTART")?;
        let length = match (when("DTEND"), get("DURATION").and_then(|p| parse_duration(p.value))) {
            (Some(end), _) => end.instant() - start.instant(),
            (None, Some(length)) => length,
            (None, None) => Duration::zero(),
        };

        let location = text("LOCATION");
        let notes = text("DESCRIPTION");
        let conference = text("X-GOOGLE-CONFERENCE");
        let teams = text("X-MICROSOFT-SKYPETEAMSMEETINGURL");
        let url = text("URL");
        let join_url = join::find([
            conference.as_str(),
            teams.as_str(),
            location.as_str(),
            url.as_str(),
            notes.as_str(),
        ]);

        // A primary Google calendar is named after its owner's address, which is the only
        // way to tell from the file which of the guests is "me".
        let declined = owner.filter(|name| name.contains('@')).is_some_and(|owner| {
            properties.iter().any(|p| {
                p.name == "ATTENDEE"
                    && p.param("PARTSTAT").is_some_and(|s| s.eq_ignore_ascii_case("DECLINED"))
                    && p.value
                        .trim()
                        .get(..7)
                        .is_some_and(|scheme| scheme.eq_ignore_ascii_case("mailto:"))
                    && p.value.trim()[7..].eq_ignore_ascii_case(owner)
            })
        });
        let cancelled = text("STATUS").trim().eq_ignore_ascii_case("CANCELLED");

        Some(Entry {
            uid: get("UID").map(|p| p.value.trim().to_string()).unwrap_or_default(),
            title: text("SUMMARY").trim().to_string(),
            location: location.trim().to_string(),
            notes: notes.trim().to_string(),
            join_url,
            start,
            length: sensible(start, length),
            repeat: Repeat::read(properties, zone),
            replaces: when("RECURRENCE-ID"),
            hidden: declined || cancelled,
            remote: None,
        })
    }

    /// Start times that could matter for `from..to`.
    fn starts(&self, from: DateTime<Utc>, to: DateTime<Utc>) -> Vec<When> {
        // A replacement stands for a single date, even if it repeats the series' rule.
        if self.replaces.is_some() || self.repeat.happens_once() {
            return vec![self.start];
        }
        let mut starts = match &self.repeat.rrule {
            Some(rule) => self.follow(rule, from, to),
            None => vec![self.start],
        };
        starts.extend(&self.repeat.rdates);
        let excluded: HashSet<DateTime<Utc>> =
            self.repeat.exdates.iter().map(|d| d.instant()).collect();
        let mut seen = HashSet::new();
        starts.retain(|s| !excluded.contains(&s.instant()) && seen.insert(s.instant()));
        starts
    }

    fn follow(&self, rule: &str, from: DateTime<Utc>, to: DateTime<Utc>) -> Vec<When> {
        // All-day events repeat on dates, so they are counted in UTC, which has no
        // clock changes to trip over.
        let zone = match self.start {
            When::Date(_) => Tz::UTC,
            When::Time(_, zone) => zone,
        };
        let first = self.start.instant().with_timezone(&rrule::Tz::Tz(zone));
        let parsed = normalize_rule(rule, zone)
            .parse::<rrule::RRule<rrule::Unvalidated>>()
            .and_then(|rule| rule.build(first));
        let Ok(set) = parsed else {
            // A rule we cannot follow still has a first date.
            return vec![self.start];
        };
        // Events that started before the window can reach into it. A day of slack covers
        // all-day events seen from the other side of the world.
        let after = from - self.length - Duration::days(1);
        let set = set
            .after(after.with_timezone(&rrule::Tz::UTC))
            .before(to.with_timezone(&rrule::Tz::UTC));
        set.all(5000)
            .dates
            .into_iter()
            .map(|date| match self.start {
                When::Date(_) => When::Date(date.date_naive()),
                When::Time(..) => When::Time(date.with_timezone(&Utc), zone),
            })
            .collect()
    }

    fn at(&self, start: When) -> Occurrence {
        let begin = start.instant();
        let end = begin + self.length;
        Occurrence {
            uid: self.uid.clone(),
            title: self.title.clone(),
            location: self.location.clone(),
            notes: self.notes.clone(),
            start: begin,
            end,
            all_day: match start {
                When::Date(date) => Some((date, date + Duration::days(self.length.num_days()))),
                When::Time(..) => None,
            },
            join_url: self.join_url.clone(),
            remote: self.remote.clone(),
        }
    }
}

/// Never negative, and at least a day for a whole day.
pub(crate) fn sensible(start: When, length: Duration) -> Duration {
    length.max(if matches!(start, When::Date(_)) { Duration::days(1) } else { Duration::zero() })
}

/// Joins continuation lines. Done on bytes, because some programs fold in the middle of
/// a multi-byte character.
fn unfold(bytes: &[u8]) -> String {
    let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
    let mut out = Vec::with_capacity(bytes.len());
    for line in bytes.split(|&b| b == b'\n') {
        let line = line.strip_suffix(b"\r").unwrap_or(line);
        if let [b' ' | b'\t', rest @ ..] = line {
            out.extend_from_slice(rest);
        } else {
            if !out.is_empty() {
                out.push(b'\n');
            }
            out.extend_from_slice(line);
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// `NAME;PARAM=value;PARAM="quoted:value":the value`
fn parse_property(line: &str) -> Option<Property<'_>> {
    let mut quoted = false;
    let mut cuts = Vec::new();
    let mut colon = None;
    for (at, c) in line.char_indices() {
        match c {
            '"' => quoted = !quoted,
            ';' if !quoted => cuts.push(at),
            ':' if !quoted => {
                colon = Some(at);
                break;
            }
            _ => {}
        }
    }
    let colon = colon?;
    cuts.push(colon);
    let name = line[..cuts[0]].trim().to_ascii_uppercase();
    let params = cuts
        .windows(2)
        .filter_map(|cut| {
            let (key, value) = line[cut[0] + 1..cut[1]].split_once('=')?;
            Some((key.trim().to_ascii_uppercase(), value.trim_matches('"')))
        })
        .collect();
    (!name.is_empty()).then_some(Property { name, params, value: &line[colon + 1..] })
}

fn unescape(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut chars = value.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('n' | 'N') => out.push('\n'),
            Some(other) => out.push(other),
            None => {}
        }
    }
    out
}

fn escape(value: &str) -> String {
    value
        .replace('\\', "\\\\")
        .replace(';', "\\;")
        .replace(',', "\\,")
        .replace("\r\n", "\\n")
        .replace(['\n', '\r'], "\\n")
}

fn parse_when(value: &str, tzid: Option<&str>, zone: Tz) -> Option<When> {
    let value = value.trim();
    // RDATE may hold periods. Their start is what matters.
    let value = value.split('/').next()?;
    let date = NaiveDate::parse_from_str(value.get(..8)?, "%Y%m%d").ok()?;
    let Some(time) = value.get(8..).filter(|rest| !rest.is_empty()) else {
        return Some(When::Date(date));
    };
    let (time, utc) = match time.strip_suffix(['Z', 'z']) {
        Some(time) => (time, true),
        None => (time, false),
    };
    let time = time.strip_prefix(['T', 't'])?;
    let time = chrono::NaiveTime::parse_from_str(time, "%H%M%S")
        .or_else(|_| chrono::NaiveTime::parse_from_str(time, "%H%M"))
        .ok()?;
    let local = date.and_time(time);
    if utc {
        return Some(When::Time(Utc.from_utc_datetime(&local), Tz::UTC));
    }
    let zone = tzid.and_then(tz::resolve).unwrap_or(zone);
    Some(When::Time(tz::to_utc(&zone, local), zone))
}

/// `P1D`, `PT1H30M`, `P2W`, `-PT15M`
fn parse_duration(value: &str) -> Option<Duration> {
    let value = value.trim();
    let (sign, rest) = match value.strip_prefix('-') {
        Some(rest) => (-1, rest),
        None => (1, value.strip_prefix('+').unwrap_or(value)),
    };
    let mut seconds: i64 = 0;
    let mut number: Option<i64> = None;
    for c in rest.strip_prefix('P')?.chars() {
        if let Some(digit) = c.to_digit(10) {
            number = Some(number.unwrap_or(0).checked_mul(10)?.checked_add(digit.into())?);
            continue;
        }
        let unit = match c {
            'T' => continue,
            'W' => 7 * 86_400,
            'D' => 86_400,
            'H' => 3_600,
            'M' => 60,
            'S' => 1,
            _ => return None,
        };
        seconds = seconds.checked_add(number.take()?.checked_mul(unit)?)?;
    }
    Duration::try_seconds(sign * seconds)
}

/// The expander insists on UNTIL in UTC. Files write it as a date, a local time or UTC.
fn normalize_rule(rule: &str, zone: Tz) -> String {
    rule.split(';')
        .map(|part| {
            let Some((key, value)) = part.split_once('=') else { return part.to_string() };
            if !key.eq_ignore_ascii_case("UNTIL") {
                return part.to_string();
            }
            let until = match parse_when(value, None, zone) {
                // "Until the 5th" includes everything on the 5th.
                Some(When::Date(date)) => {
                    tz::to_utc(&zone, date.and_hms_opt(23, 59, 59).unwrap_or_default())
                }
                Some(When::Time(instant, _)) => instant,
                None => return part.to_string(),
            };
            format!("UNTIL={}", until.format("%Y%m%dT%H%M%SZ"))
        })
        .collect::<Vec<_>>()
        .join(";")
}

/// An event to be written to the local calendar file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewEvent {
    pub uid: String,
    pub title: String,
    pub location: String,
    pub start: NaiveDateTime,
    pub end: NaiveDateTime,
    pub all_day: bool,
    pub rrule: Option<String>,
}

/// An empty calendar file with the given name.
pub fn empty(name: &str) -> String {
    format!(
        "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//nextup//nextup//EN\r\n{}END:VCALENDAR\r\n",
        fold(&format!("X-WR-CALNAME:{}", escape(name)))
    )
}

fn written(at: NaiveDateTime, all_day: bool, zone: Tz) -> String {
    if all_day {
        format!(";VALUE=DATE:{}", at.format("%Y%m%d"))
    } else {
        format!(";TZID={}:{}", zone.name(), at.format("%Y%m%dT%H%M%S"))
    }
}

/// Returns `file` with the event added at the end.
pub fn append(file: &str, event: &NewEvent, zone: Tz, now: DateTime<Utc>) -> String {
    let mut lines = vec![
        "BEGIN:VEVENT".to_string(),
        format!("UID:{}", event.uid),
        format!("DTSTAMP:{}", now.format("%Y%m%dT%H%M%SZ")),
        format!("DTSTART{}", written(event.start, event.all_day, zone)),
        format!("DTEND{}", written(event.end, event.all_day, zone)),
        format!("SUMMARY:{}", escape(&event.title)),
    ];
    if !event.location.is_empty() {
        lines.push(format!("LOCATION:{}", escape(&event.location)));
    }
    if let Some(rule) = &event.rrule {
        lines.push(format!("RRULE:{rule}"));
    }
    lines.push("END:VEVENT".to_string());
    let block: String = lines.iter().map(|line| fold(line)).collect();

    let at = file.rfind("END:VCALENDAR").unwrap_or(file.len());
    format!("{}{}{}", &file[..at], block, &file[at..])
}

/// Returns `file` without the events that have this UID.
pub fn remove(file: &str, uid: &str) -> String {
    rewrite(file, uid, |_| String::new())
}

/// Returns `file` with the event changed. `was` is when the date that was edited starts;
/// a repeating event changes on all its dates. `None` if that is not possible.
pub fn change(file: &str, uid: &str, was: DateTime<Utc>, edit: &Edit, zone: Tz) -> Option<String> {
    let calendar = Calendar::parse(file.as_bytes(), zone).ok()?;
    let entry = calendar.entries.iter().find(|e| e.uid == uid)?;
    let mut new = Vec::new();
    if let Some(title) = &edit.title {
        new.push(format!("SUMMARY:{}", escape(title)));
    }
    if let Some(location) = &edit.location {
        new.push(format!("LOCATION:{}", escape(location)));
    }
    if let Some(span) = &edit.time {
        let (span, zone) = if entry.repeat.happens_once() {
            (*span, zone)
        } else {
            shift(entry.start, was, span, zone)?
        };
        new.push(format!("DTSTART{}", written(span.start, span.all_day, zone)));
        new.push(format!("DTEND{}", written(span.end, span.all_day, zone)));
    }
    let replaced: Vec<&str> = new.iter().filter_map(|l| l.split([':', ';']).next()).collect();
    Some(rewrite(file, uid, |block| {
        let kept = unfold(block.as_bytes());
        let kept = kept.lines().filter(|line| {
            let name = parse_property(line).map(|p| p.name).unwrap_or_default();
            !replaced.contains(&name.as_str())
                && !(name == "DURATION" && edit.time.is_some())
                && !line.starts_with("END:VEVENT")
        });
        let new = new.iter().map(String::as_str).chain(["END:VEVENT"]);
        kept.chain(new).map(fold).collect()
    }))
}

/// Replaces the events that have this UID with what `new` makes of them.
fn rewrite(file: &str, uid: &str, new: impl Fn(&str) -> String) -> String {
    let mut out = String::with_capacity(file.len());
    let mut rest = file;
    while let Some(begin) = rest.find("BEGIN:VEVENT") {
        let Some(length) = rest[begin..].find("END:VEVENT") else { break };
        let mut end = begin + length + "END:VEVENT".len();
        end += rest[end..].len() - rest[end..].trim_start_matches(['\r', '\n']).len();
        let block = &rest[begin..end];
        out.push_str(&rest[..begin]);
        let same = unfold(block.as_bytes())
            .lines()
            .filter_map(parse_property)
            .any(|p| p.name == "UID" && p.value.trim() == uid);
        if same {
            out.push_str(&new(block));
        } else {
            out.push_str(block);
        }
        rest = &rest[end..];
    }
    out.push_str(rest);
    out
}

/// Lines may be at most 75 bytes long.
fn fold(line: &str) -> String {
    let mut out = String::with_capacity(line.len() + 8);
    let mut width = 0;
    for c in line.chars() {
        if width + c.len_utf8() > 74 {
            out.push_str("\r\n ");
            width = 1;
        }
        out.push(c);
        width += c.len_utf8();
    }
    out.push_str("\r\n");
    out
}

#[cfg(test)]
mod tests;
