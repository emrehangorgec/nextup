use super::*;
use crate::edit::Span;

const IST: Tz = Tz::Europe__Istanbul;

fn file(body: &str) -> String {
    format!("BEGIN:VCALENDAR\nVERSION:2.0\n{body}\nEND:VCALENDAR\n").replace('\n', "\r\n")
}

fn utc(text: &str) -> DateTime<Utc> {
    text.parse().unwrap()
}

fn expand(body: &str, from: &str, to: &str) -> Vec<Occurrence> {
    Calendar::parse(file(body).as_bytes(), IST).unwrap().between(utc(from), utc(to))
}

fn starts(occurrences: &[Occurrence]) -> Vec<String> {
    occurrences.iter().map(|o| o.start.format("%Y-%m-%dT%H:%MZ").to_string()).collect()
}

#[test]
fn reads_a_google_event() {
    let all = expand(
        "X-WR-CALNAME:me@example.com\nX-WR-TIMEZONE:Europe/Istanbul\nBEGIN:VEVENT\n\
         DTSTART:20261225T120000Z\nDTEND:20261225T123000Z\nUID:abc@google.com\n\
         DESCRIPTION:Join: https://meet.google.com/abc-defg-hij\\nBring\\, notes\n\
         LOCATION:Kadıköy\\, İstanbul\nSUMMARY:Tasarım değerlendirme\n\
         BEGIN:VALARM\nACTION:DISPLAY\nDESCRIPTION:This is an event reminder\nTRIGGER:-P0DT0H10M0S\nEND:VALARM\n\
         END:VEVENT",
        "2026-12-25T00:00:00Z",
        "2026-12-26T00:00:00Z",
    );
    assert_eq!(all.len(), 1);
    assert_eq!(all[0].title, "Tasarım değerlendirme");
    assert_eq!(all[0].location, "Kadıköy, İstanbul");
    // The alarm's own description must not replace the event's.
    assert!(all[0].notes.ends_with("Bring, notes"));
    assert_eq!(all[0].join_url.as_deref(), Some("https://meet.google.com/abc-defg-hij"));
}

#[test]
fn rejects_a_login_page() {
    let error = Calendar::parse(b"<!DOCTYPE html><html>Sign in</html>", IST).unwrap_err();
    assert_eq!(error, ParseError::NotACalendar);
}

#[test]
fn joins_folded_lines_even_inside_a_character() {
    let mut bytes =
        b"BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\nDTSTART:20260101T000000Z\r\nSUMMARY:Di".to_vec();
    let s = "ş".as_bytes();
    bytes.push(s[0]);
    bytes.extend(b"\r\n ");
    bytes.push(s[1]);
    bytes.extend("çi\r\nEND:VEVENT\r\nEND:VCALENDAR".as_bytes());
    let calendar = Calendar::parse(&bytes, IST).unwrap();
    assert_eq!(calendar.entries[0].title, "Dişçi");
}

#[test]
fn a_weekly_meeting_keeps_its_wall_clock_time_across_dst() {
    let all = expand(
        "BEGIN:VEVENT\nUID:1\nDTSTART;TZID=Europe/Berlin:20260320T090000\nDTEND;TZID=Europe/Berlin:20260320T093000\n\
         RRULE:FREQ=WEEKLY;BYDAY=FR\nSUMMARY:Sync\nEND:VEVENT",
        "2026-03-19T00:00:00Z",
        "2026-04-04T00:00:00Z",
    );
    assert_eq!(starts(&all), ["2026-03-20T08:00Z", "2026-03-27T08:00Z", "2026-04-03T07:00Z"]);
}

#[test]
fn moved_cancelled_and_excluded_dates_of_a_series() {
    let all = expand(
        "BEGIN:VEVENT\nUID:s\nDTSTART;TZID=Europe/Istanbul:20261201T100000\nDTEND;TZID=Europe/Istanbul:20261201T110000\n\
         RRULE:FREQ=DAILY;COUNT=6\nEXDATE;TZID=Europe/Istanbul:20261202T100000\nSUMMARY:Daily\nEND:VEVENT\n\
         BEGIN:VEVENT\nUID:s\nRECURRENCE-ID;TZID=Europe/Istanbul:20261203T100000\n\
         DTSTART;TZID=Europe/Istanbul:20261203T150000\nDTEND;TZID=Europe/Istanbul:20261203T160000\nSUMMARY:Daily (moved)\nEND:VEVENT\n\
         BEGIN:VEVENT\nUID:s\nRECURRENCE-ID;TZID=Europe/Istanbul:20261204T100000\n\
         DTSTART;TZID=Europe/Istanbul:20261204T100000\nSTATUS:CANCELLED\nSUMMARY:Daily\nEND:VEVENT",
        "2026-12-01T00:00:00Z",
        "2026-12-31T00:00:00Z",
    );
    assert_eq!(
        starts(&all),
        ["2026-12-01T07:00Z", "2026-12-03T12:00Z", "2026-12-05T07:00Z", "2026-12-06T07:00Z"]
    );
    assert_eq!(all[1].title, "Daily (moved)");
}

#[test]
fn until_is_understood_in_every_spelling() {
    for until in ["20261203T065959Z", "20261202", "20261202T235959"] {
        let all = expand(
            &format!(
                "BEGIN:VEVENT\nUID:u\nDTSTART;TZID=Europe/Istanbul:20261201T100000\nRRULE:FREQ=DAILY;UNTIL={until}\nEND:VEVENT"
            ),
            "2026-11-01T00:00:00Z",
            "2027-01-01T00:00:00Z",
        );
        assert_eq!(starts(&all), ["2026-12-01T07:00Z", "2026-12-02T07:00Z"], "{until}");
    }
}

#[test]
fn all_day_events_keep_their_dates() {
    let all = expand(
        "BEGIN:VEVENT\nUID:h\nDTSTART;VALUE=DATE:20261229\nDTEND;VALUE=DATE:20270101\nSUMMARY:Tatil\nEND:VEVENT\n\
         BEGIN:VEVENT\nUID:b\nDTSTART;VALUE=DATE:19900102\nRRULE:FREQ=YEARLY\nSUMMARY:Doğum günü\nEND:VEVENT",
        "2026-12-31T00:00:00Z",
        "2027-01-05T00:00:00Z",
    );
    let day = |y, m, d| NaiveDate::from_ymd_opt(y, m, d).unwrap();
    assert_eq!(all[0].all_day, Some((day(2026, 12, 29), day(2027, 1, 1))));
    assert_eq!(all[0].days(&Tz::America__Los_Angeles), (day(2026, 12, 29), day(2026, 12, 31)));
    assert_eq!(all[1].all_day, Some((day(2027, 1, 2), day(2027, 1, 3))));
}

#[test]
fn an_event_that_started_before_the_window_is_included() {
    let all = expand(
        "BEGIN:VEVENT\nUID:n\nDTSTART:20260101T220000Z\nDURATION:PT4H\nRRULE:FREQ=DAILY\nEND:VEVENT",
        "2026-06-10T00:00:00Z",
        "2026-06-10T12:00:00Z",
    );
    assert_eq!(starts(&all), ["2026-06-09T22:00Z"]);
}

#[test]
fn meetings_the_owner_declined_are_hidden() {
    let body = |owner: &str| {
        format!(
            "X-WR-CALNAME:{owner}\nBEGIN:VEVENT\nUID:d\nDTSTART:20260101T090000Z\n\
             ATTENDEE;CUTYPE=INDIVIDUAL;PARTSTAT=DECLINED;CN=\"Me: here\":mailto:me@example.com\nEND:VEVENT"
        )
    };
    let count = |owner| expand(&body(owner), "2026-01-01T00:00:00Z", "2026-01-02T00:00:00Z").len();
    assert_eq!(count("Me@example.com"), 0);
    assert_eq!(count("someone@example.com"), 1);
}

#[test]
fn a_broken_event_does_not_hide_the_others() {
    let all = expand(
        "BEGIN:VEVENT\nUID:x\nDTSTART:tomorrow\nEND:VEVENT\n\
         BEGIN:VEVENT\nUID:y\nDTSTART:20260101T090000Z\nRRULE:FREQ=SOMETIMES\nSUMMARY:Odd rule\nEND:VEVENT\n\
         garbage without a colon\n\
         BEGIN:VEVENT\nUID:z\nDTSTART:20260101T100000Z\nSUMMARY:Fine\nEND:VEVENT",
        "2026-01-01T00:00:00Z",
        "2026-01-02T00:00:00Z",
    );
    assert_eq!(all.iter().map(|o| o.title.as_str()).collect::<Vec<_>>(), ["Odd rule", "Fine"]);
}

#[test]
fn outlook_zone_names_work() {
    let all = expand(
        "BEGIN:VEVENT\nUID:o\nDTSTART;TZID=\"Turkey Standard Time\":20260101T090000\nEND:VEVENT",
        "2026-01-01T00:00:00Z",
        "2026-01-02T00:00:00Z",
    );
    assert_eq!(starts(&all), ["2026-01-01T06:00Z"]);
}

#[test]
fn durations() {
    assert_eq!(parse_duration("PT1H30M"), Some(Duration::minutes(90)));
    assert_eq!(parse_duration("P1W"), Some(Duration::days(7)));
    assert_eq!(parse_duration("-PT15M"), Some(Duration::minutes(-15)));
    assert_eq!(parse_duration("1 hour"), None);
    assert_eq!(parse_duration("P99999999999999999999D"), None);
}

#[test]
fn local_events_survive_a_round_trip() {
    let at = |d, h| NaiveDate::from_ymd_opt(2026, 12, d).unwrap().and_hms_opt(h, 0, 0).unwrap();
    let event = NewEvent {
        uid: "one".into(),
        title: "Çok uzun bir başlık; virgül, ters \\ çizgi ve satır atlatacak kadar uzun şey"
            .into(),
        location: "Kadıköy, 3. kat".into(),
        start: at(25, 15),
        end: at(25, 16),
        all_day: false,
        rrule: Some("FREQ=WEEKLY".into()),
    };
    let whole_day = NewEvent {
        uid: "two".into(),
        title: "Tatil".into(),
        location: String::new(),
        start: at(26, 0),
        end: at(28, 0),
        all_day: true,
        rrule: None,
    };
    let now = utc("2026-12-24T00:00:00Z");
    let text = append(&append(&empty("Bu bilgisayar"), &event, IST, now), &whole_day, IST, now);
    assert!(text.lines().all(|line| line.len() <= 75), "{text}");

    let calendar = Calendar::parse(text.as_bytes(), Tz::UTC).unwrap();
    assert_eq!(calendar.name.as_deref(), Some("Bu bilgisayar"));
    let all = calendar.between(utc("2026-12-25T00:00:00Z"), utc("2026-12-31T00:00:00Z"));
    assert_eq!(all.len(), 2);
    assert_eq!(
        (all[0].title.as_str(), all[0].location.as_str()),
        (&*event.title, "Kadıköy, 3. kat")
    );
    assert_eq!(starts(&all)[0], "2026-12-25T12:00Z");
    assert_eq!(all[1].days(&IST).1.to_string(), "2026-12-27");

    let without = remove(&text, "one");
    assert_eq!(Calendar::parse(without.as_bytes(), IST).unwrap().len(), 1);
    assert_eq!(remove(&without, "two"), empty("Bu bilgisayar"));
    assert_eq!(remove(&text, "missing"), text);
}

#[test]
fn an_old_daily_event_is_still_fast() {
    let started = std::time::Instant::now();
    let all = expand(
        "BEGIN:VEVENT\nUID:p\nDTSTART;TZID=Europe/Istanbul:20060101T090000\nRRULE:FREQ=DAILY\nEND:VEVENT",
        "2026-12-21T00:00:00Z",
        "2026-12-28T00:00:00Z",
    );
    assert_eq!(all.len(), 7);
    assert!(started.elapsed().as_secs() < 5);
}

#[test]
fn local_events_can_be_changed() {
    let time = |start: &str, end: &str| Span {
        start: start.parse().unwrap(),
        end: end.parse().unwrap(),
        all_day: false,
    };
    let event = |uid: &str, rrule: Option<&str>| NewEvent {
        uid: uid.into(),
        title: "Old, title".into(),
        location: "Moda".into(),
        start: "2026-12-01T09:00:00".parse().unwrap(),
        end: "2026-12-01T10:00:00".parse().unwrap(),
        all_day: false,
        rrule: rrule.map(str::to_string),
    };
    let now = utc("2026-12-01T00:00:00Z");
    let file = append(&empty("x"), &event("once", None), IST, now);
    let file = append(&file, &event("often", Some("FREQ=DAILY")), IST, now);

    let edit = Edit {
        title: Some("Yeni; başlık".into()),
        time: Some(time("2026-12-03T12:00:00", "2026-12-03T12:30:00")),
        ..Edit::default()
    };
    let once = change(&file, "once", utc("2026-12-01T06:00:00Z"), &edit, IST).unwrap();
    let day = |file: &str, day: &str| {
        Calendar::parse(file.as_bytes(), IST)
            .unwrap()
            .between(utc(&format!("{day}T00:00:00Z")), utc(&format!("{day}T23:00:00Z")))
    };
    let moved = day(&once, "2026-12-03").into_iter().find(|o| o.uid == "once").unwrap();
    assert_eq!((moved.title.as_str(), moved.location.as_str()), ("Yeni; başlık", "Moda"));
    assert_eq!(starts(&[moved]), ["2026-12-03T09:00Z"]);
    assert_eq!(once.matches("BEGIN:VEVENT").count(), 2);
    assert!(day(&once, "2026-12-01").iter().all(|o| o.uid == "often"));

    // All dates of a series move together, seen from another zone too.
    let berlin = Tz::Europe__Berlin;
    let edit =
        Edit { time: Some(time("2026-12-03T09:00:00", "2026-12-03T09:30:00")), ..Edit::default() };
    let often = change(&file, "often", utc("2026-12-03T06:00:00Z"), &edit, berlin).unwrap();
    assert!(often.contains("DTSTART;TZID=Europe/Istanbul:20261201T110000"), "{often}");
    let first = day(&often, "2026-12-01").into_iter().find(|o| o.uid == "often").unwrap();
    assert_eq!(starts(&[first]), ["2026-12-01T08:00Z"]);
    assert_eq!(change(&file, "missing", now, &edit, IST), None);
}
