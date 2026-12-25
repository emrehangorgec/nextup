use super::*;
use crate::Occurrence;
use crate::quick::{Options, parse};

const IST: Tz = Tz::Europe__Istanbul;

fn read(items: Value) -> Events {
    let mut events = Events::new();
    merge(&mut events, serde_json::from_value(items).unwrap());
    events
}

fn utc(text: &str) -> DateTime<Utc> {
    text.parse().unwrap()
}

fn week(events: &Events) -> Vec<Occurrence> {
    calendar(events, true, IST).between(utc("2026-12-21T00:00:00Z"), utc("2026-12-28T00:00:00Z"))
}

fn span(start: &str, end: &str) -> Span {
    Span { start: start.parse().unwrap(), end: end.parse().unwrap(), all_day: false }
}

/// Every day at 9:30 in Istanbul since the start of the month.
fn standup() -> Value {
    json!({
        "id": "standup", "status": "confirmed", "iCalUID": "standup@google.com",
        "summary": "Standup", "htmlLink": "https://www.google.com/calendar/event?eid=x",
        "start": { "dateTime": "2026-12-01T09:30:00+03:00", "timeZone": "Europe/Istanbul" },
        "end": { "dateTime": "2026-12-01T09:45:00+03:00", "timeZone": "Europe/Istanbul" },
        "recurrence": ["RRULE:FREQ=WEEKLY;BYDAY=MO,TU,WE,TH,FR"],
        "hangoutLink": "https://meet.google.com/abc-defg-hij",
        "organizer": { "email": "me@example.com", "self": true },
        "aFieldFromTheFuture": { "x": [1] },
    })
}

#[test]
fn a_series_with_one_moved_and_one_cancelled_date() {
    let events = read(json!([
        standup(),
        {
            "id": "standup_22", "status": "confirmed", "iCalUID": "standup@google.com",
            "recurringEventId": "standup", "summary": "Late standup",
            "originalStartTime": { "dateTime": "2026-12-22T09:30:00+03:00" },
            "start": { "dateTime": "2026-12-22T11:00:00+03:00" },
            "end": { "dateTime": "2026-12-22T11:15:00+03:00" },
        },
        // Only these fields are promised for a cancelled date.
        {
            "id": "standup_23", "status": "cancelled", "recurringEventId": "standup",
            "iCalUID": "standup@google.com",
            "originalStartTime": { "dateTime": "2026-12-23T09:30:00+03:00" },
        },
    ]));
    let week = week(&events);
    let shown: Vec<String> =
        week.iter().map(|o| format!("{} {}", o.start.format("%d %H:%M"), o.title)).collect();
    assert_eq!(
        shown,
        ["21 06:30 Standup", "22 08:00 Late standup", "24 06:30 Standup", "25 06:30 Standup"]
    );
    assert_eq!(week[0].join_url.as_deref(), Some("https://meet.google.com/abc-defg-hij"));

    let remote = |i: usize| week[i].remote.clone().unwrap();
    assert_eq!((remote(0).id.as_str(), remote(0).series.as_deref()), ("standup", Some("standup")));
    assert_eq!(
        (remote(1).id.as_str(), remote(1).series.as_deref()),
        ("standup_22", Some("standup"))
    );
    assert!(remote(0).editable && remote(0).removable && !remote(0).guests);

    // Found by the date it was meant for, wherever it is now.
    let meant = utc("2026-12-22T06:30:00Z");
    assert_eq!(changed_date(&events, "standup", meant, IST).unwrap().id, "standup_22");
    assert_eq!(changed_date(&events, "standup", utc("2026-12-24T06:30:00Z"), IST), None);
}

#[test]
fn a_cancelled_date_without_its_uid_still_disappears() {
    let events = read(json!([standup(), {
        "id": "standup_23", "status": "cancelled", "recurringEventId": "standup",
        "originalStartTime": { "dateTime": "2026-12-23T09:30:00+03:00" },
    }]));
    assert_eq!(week(&events).len(), 4);
}

#[test]
fn changes_arrive_and_deleted_events_leave() {
    let mut events = read(json!([
        standup(),
        { "id": "standup_22", "status": "confirmed", "recurringEventId": "standup" },
        { "id": "lunch", "status": "confirmed", "summary": "Lunch",
          "start": { "date": "2026-12-24" }, "end": { "date": "2026-12-26" } },
    ]));
    let lunch = week(&events).into_iter().find(|o| o.title == "Lunch").unwrap();
    assert_eq!(lunch.all_day, Some(("2026-12-24".parse().unwrap(), "2026-12-26".parse().unwrap())));

    merge(
        &mut events,
        serde_json::from_value(json!([{ "id": "standup", "status": "cancelled" }])).unwrap(),
    );
    assert_eq!(events.keys().collect::<Vec<_>>(), ["lunch"]);
    merge(
        &mut events,
        serde_json::from_value(json!([{ "id": "lunch", "status": "cancelled" }])).unwrap(),
    );
    assert!(events.is_empty());
}

#[test]
fn who_may_change_what() {
    let event = |more: Value| {
        let mut event = json!({
            "id": "a", "status": "confirmed", "summary": "A",
            "start": { "dateTime": "2026-12-24T10:00:00Z" }, "end": { "dateTime": "2026-12-24T11:00:00Z" },
        });
        event.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        read(json!([event]))
    };
    let allowed = |more: Value| {
        let remote = week(&event(more))[0].remote.clone().unwrap();
        (remote.editable, remote.removable, remote.guests)
    };
    let others =
        json!([{ "self": true, "responseStatus": "accepted" }, { "responseStatus": "accepted" }]);
    assert_eq!(allowed(json!({})), (true, true, false));
    assert_eq!(
        allowed(json!({ "organizer": { "self": true }, "attendees": others })),
        (true, true, true)
    );
    // An invitation can be thrown away, but the meeting is not ours to move.
    assert_eq!(allowed(json!({ "organizer": {}, "attendees": others })), (false, true, true));
    assert_eq!(allowed(json!({ "organizer": {}, "guestsCanModify": true })), (true, true, false));
    // With many guests only the owner's own line is sent.
    assert_eq!(allowed(json!({ "attendeesOmitted": true })), (true, true, true));
    assert_eq!(allowed(json!({ "locked": true })), (false, true, false));
    assert_eq!(allowed(json!({ "eventType": "birthday" })), (false, false, false));

    let read_only = calendar(&event(json!({})), false, IST);
    let shown = read_only.between(utc("2026-12-24T00:00:00Z"), utc("2026-12-25T00:00:00Z"));
    assert!(!shown[0].remote.as_ref().unwrap().editable);

    let declined = json!({ "attendees": [{ "self": true, "responseStatus": "declined" }] });
    assert!(week(&event(declined)).is_empty());
    assert!(week(&event(json!({ "eventType": "workingLocation" }))).is_empty());
}

#[test]
fn an_invitation_to_one_date_has_no_series() {
    let events = read(json!([{
        "id": "s_1", "status": "confirmed", "recurringEventId": "s",
        "originalStartTime": { "dateTime": "2026-12-24T10:00:00Z" },
        "start": { "dateTime": "2026-12-24T10:00:00Z" }, "end": { "dateTime": "2026-12-24T11:00:00Z" },
    }]));
    assert_eq!(week(&events)[0].remote.as_ref().unwrap().series, None);
}

#[test]
fn zoom_links_from_the_conference_win() {
    let events = read(json!([{
        "id": "a", "status": "confirmed", "description": "https://meet.google.com/old-link-xyz",
        "start": { "dateTime": "2026-12-24T10:00:00Z" }, "end": { "dateTime": "2026-12-24T11:00:00Z" },
        "conferenceData": { "entryPoints": [
            { "entryPointType": "phone", "uri": "tel:+90" },
            { "entryPointType": "video", "uri": "https://us02web.zoom.us/j/123" },
        ] },
    }]));
    assert_eq!(week(&events)[0].join_url.as_deref(), Some("https://us02web.zoom.us/j/123"));
}

#[test]
fn what_is_kept_on_disk_reads_back_the_same() {
    let events = read(json!([standup()]));
    let kept = serde_json::to_string(&events).unwrap();
    assert!(!kept.contains("null") && !kept.contains("attendees"), "{kept}");
    assert_eq!(serde_json::from_str::<Events>(&kept).unwrap(), events);
}

#[test]
fn new_events() {
    let now = "2026-12-24T10:20:00".parse().unwrap();
    let body = |text: &str| new_event("abc12", &parse(text, now, Options::default()), IST);
    assert_eq!(
        body("dentist tomorrow 15:00 @ Moda"),
        json!({
            "id": "abc12", "summary": "Dentist", "location": "Moda",
            "start": { "date": null, "dateTime": "2026-12-25T15:00:00", "timeZone": "Europe/Istanbul" },
            "end": { "date": null, "dateTime": "2026-12-25T16:00:00", "timeZone": "Europe/Istanbul" },
        })
    );
    let holiday = body("holiday tomorrow");
    assert_eq!(holiday["start"]["date"], "2026-12-25");
    assert_eq!(holiday["end"]["date"], "2026-12-26");
    assert_eq!(body("standup every day 9:30")["recurrence"], json!(["RRULE:FREQ=DAILY"]));
}

#[test]
fn moving_a_whole_series_keeps_its_first_date_and_its_zone() {
    let mut series: Event = serde_json::from_value(standup()).unwrap();
    let edit =
        Edit { time: Some(span("2026-12-24T10:00:00", "2026-12-24T10:30:00")), ..Edit::default() };
    let was = utc("2026-12-24T06:30:00Z");
    let body = series_changes(&series, was, &edit, IST).unwrap();
    assert_eq!(body["start"]["dateTime"], "2026-12-01T10:00:00");
    assert_eq!(body["end"]["dateTime"], "2026-12-01T10:30:00");

    // Set up in New York before the clocks changed there, moved by someone in Istanbul.
    series.start = Some(Time {
        date_time: Some("2026-07-01T09:00:00-04:00".into()),
        time_zone: Some("America/New_York".into()),
        ..Time::default()
    });
    let was = utc("2026-12-24T14:00:00Z");
    let edit =
        Edit { time: Some(span("2026-12-24T18:00:00", "2026-12-24T18:30:00")), ..Edit::default() };
    let body = series_changes(&series, was, &edit, IST).unwrap();
    assert_eq!(
        body["start"],
        json!({ "date": null, "dateTime": "2026-07-01T10:00:00", "timeZone": "America/New_York" })
    );

    let whole_day = Span { all_day: true, ..span("2026-12-24T00:00:00", "2026-12-25T00:00:00") };
    let edit = Edit { time: Some(whole_day), ..Edit::default() };
    assert_eq!(series_changes(&series, was, &edit, IST), None);
    let edit = Edit { title: Some("Daily".into()), ..Edit::default() };
    assert_eq!(series_changes(&series, was, &edit, IST), Some(json!({ "summary": "Daily" })));
}

#[test]
fn an_edit_can_be_previewed_and_taken_back() {
    let events = read(json!([standup()]));
    let before = week(&events)[3].clone();
    let edit = Edit {
        title: Some("Longer".into()),
        time: Some(span("2026-12-24T14:00:00", "2026-12-24T15:00:00")),
        ..Edit::default()
    };
    let after = edit.apply(&before, IST);
    assert_eq!((after.title.as_str(), after.start), ("Longer", utc("2026-12-24T11:00:00Z")));
    assert_eq!(edit.undo(&before, IST).apply(&after, IST), before);

    let day = Span { all_day: true, ..span("2026-12-24T00:00:00", "2026-12-26T00:00:00") };
    let whole = Edit { time: Some(day), ..Edit::default() }.apply(&before, IST);
    assert_eq!(Span::of(&whole, IST), day);
    assert!(!day.fits_series(&Span::of(&before, IST)));
}

#[test]
fn calendars_of_an_account() {
    let list: Vec<Listed> = serde_json::from_value(json!([
        { "id": "me@example.com", "summary": "me@example.com", "summaryOverride": "Ben",
          "primary": true, "selected": true, "accessRole": "owner", "backgroundColor": "#9fe1e7" },
        { "id": "x", "summary": "Boss", "accessRole": "freeBusyReader" },
        { "id": "y", "summary": "Holidays", "accessRole": "reader", "backgroundColor": "#zz" },
    ]))
    .unwrap();
    assert_eq!((list[0].name(), list[0].color()), ("Ben", Some([0x9f, 0xe1, 0xe7])));
    assert!(list[0].readable() && list[0].writable());
    assert!(!list[1].readable());
    assert!(list[2].readable() && !list[2].writable() && list[2].color().is_none());
}
