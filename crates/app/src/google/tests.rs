use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::mpsc::{Receiver, channel};

use nextup_core::edit::Span;
use nextup_core::quick::{Options, parse};

use super::*;

const IST: Tz = Tz::Europe__Istanbul;

/// A server that gives these answers, one per connection, and says what it was asked:
/// "GET /path", with parameters decoded, and the body on the next line.
fn server(answers: Vec<(u16, Value)>) -> (Google, Receiver<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let root = format!("http://{}", listener.local_addr().unwrap());
    let (sender, asked) = channel();
    std::thread::spawn(move || {
        for (status, answer) in answers {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = Vec::new();
            let mut buffer = [0; 4096];
            let text = loop {
                let n = stream.read(&mut buffer).unwrap();
                request.extend(&buffer[..n]);
                let text = String::from_utf8_lossy(&request).into_owned();
                let Some((head, body)) = text.split_once("\r\n\r\n") else { continue };
                let length = head
                    .lines()
                    .find_map(|l| l.to_lowercase().strip_prefix("content-length: ")?.parse().ok());
                if body.len() >= length.unwrap_or(0) {
                    break text;
                }
            };
            let (head, body) = text.split_once("\r\n\r\n").unwrap();
            let line = head.lines().next().unwrap().trim_end_matches(" HTTP/1.1");
            sender.send(auth::decode(&format!("{line}\n{body}"))).unwrap();
            let answer = if answer.is_null() { String::new() } else { answer.to_string() };
            write!(
                stream,
                "HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{answer}",
                answer.len()
            )
            .unwrap();
        }
    });
    let folder = std::env::temp_dir().join(format!("nextup-google-{}", crate::config::new_id()));
    fs::create_dir_all(folder.join("cache")).unwrap();
    let paths = Paths::at(folder);
    fs::write(paths.google_client(), r#"{"installed":{"client_id":"id","client_secret":"s"}}"#)
        .unwrap();
    Accounts::load(&paths).set(&paths, "me@example.com", "refresh".into()).unwrap();
    let google = Google { servers: Servers::at(&root), ..Google::new(&paths) };
    (google, asked)
}

fn source() -> Source {
    Source {
        id: "s".into(),
        name: "Me".into(),
        url: String::new(),
        color: 0,
        hidden: false,
        google: Some(InAccount {
            account: "me@example.com".into(),
            calendar: "me@example.com".into(),
            writable: true,
            primary: true,
        }),
    }
}

fn token() -> (u16, Value) {
    (200, json!({ "access_token": "access", "expires_in": 3599 }))
}

fn event(id: &str, title: &str, start: &str) -> Value {
    let end = format!("{}30:00Z", &start[..14]);
    json!({ "id": id, "status": "confirmed", "iCalUID": format!("{id}@google.com"), "summary": title,
            "start": { "dateTime": start }, "end": { "dateTime": end } })
}

fn titles(calendar: &Calendar) -> Vec<String> {
    let day = |d: &str| format!("2026-12-{d}T00:00:00Z").parse().unwrap();
    calendar.between(day("20"), day("30")).into_iter().map(|e| e.title).collect()
}

#[test]
fn reads_everything_once_and_then_only_changes() {
    let page = |items: Value, more: Value| {
        let mut page = json!({ "items": items, "timeZone": "Europe/Istanbul" });
        page.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        (200, page)
    };
    let (mut google, asked) = server(vec![
        token(),
        page(json!([event("a", "One", "2026-12-24T10:00:00Z")]), json!({ "nextPageToken": "p2" })),
        page(json!([event("b", "Two", "2026-12-25T10:00:00Z")]), json!({ "nextSyncToken": "t1" })),
        page(json!([]), json!({ "nextSyncToken": "t2" })),
        page(json!([{ "id": "a", "status": "cancelled" }]), json!({ "nextSyncToken": "t3" })),
        (410, json!({ "error": { "errors": [{ "reason": "fullSyncRequired" }] } })),
        page(
            json!([event("c", "Three", "2026-12-26T10:00:00Z")]),
            json!({ "nextSyncToken": "t4" }),
        ),
        (503, json!({})),
    ]);
    let source = source();
    assert_eq!(titles(&google.fetch(&source, IST).unwrap().unwrap()), ["One", "Two"]);
    assert!(google.fetch(&source, IST).unwrap().is_none());
    assert_eq!(titles(&google.fetch(&source, IST).unwrap().unwrap()), ["Two"]);
    assert_eq!(titles(&load(&google.paths, &source, IST).unwrap()), ["Two"]);
    // The server forgot where we were, so what we had is worth nothing.
    assert_eq!(titles(&google.fetch(&source, IST).unwrap().unwrap()), ["Three"]);
    assert_eq!(google.fetch(&source, IST).unwrap_err(), Problem::Server(503));
    assert_eq!(titles(&load(&google.paths, &source, IST).unwrap()), ["Three"]);

    let asked: Vec<String> = asked.iter().collect();
    assert!(asked[0].starts_with("POST /token\ngrant_type=refresh_token&refresh_token=refresh"));
    assert!(
        asked[1].starts_with("GET /calendar/v3/calendars/me@example.com/events?maxResults=2500")
    );
    assert!(!asked[1].contains("syncToken="), "{}", asked[1]);
    assert!(asked[2].contains("&pageToken=p2"));
    assert!(asked[3].contains("&syncToken=t1") && asked[4].contains("&syncToken=t2"));
    assert!(asked[5].contains("&syncToken=t3") && !asked[6].contains("&syncToken="));
}

#[test]
fn adding_twice_after_a_lost_answer_adds_once() {
    let added = event("abc12", "Dentist", "2026-12-25T12:00:00Z");
    let (mut google, asked) = server(vec![token(), (409, json!({ "error": {} })), (200, added)]);
    let now = "2026-12-24T10:00:00".parse().unwrap();
    let event = parse("dentist tomorrow 15:00", now, Options::default());
    let change = Change::Add { id: "abc12".into(), event };
    assert_eq!(titles(&google.apply(&source(), &change, IST).unwrap()), ["Dentist"]);
    let asked: Vec<String> = asked.iter().collect();
    assert!(
        asked[1].starts_with("POST /calendar/v3/calendars/me@example.com/events?sendUpdates=all")
    );
    assert!(asked[1].contains(r#""id":"abc12""#) && asked[1].contains("2026-12-25T15:00:00"));
    assert!(asked[2].starts_with("GET /calendar/v3/calendars/me@example.com/events/abc12?"));
}

fn standup() -> Value {
    let mut event = event("st", "Standup", "2026-12-21T06:00:00Z");
    event["recurrence"] = json!(["RRULE:FREQ=DAILY;COUNT=4"]);
    event["start"]["timeZone"] = json!("Europe/Istanbul");
    event
}

fn target(whole: bool) -> Target {
    let start = "2026-12-23T06:00:00Z".parse().unwrap();
    Target { id: "st".into(), series: Some("st".into()), start, whole }
}

#[test]
fn one_date_of_a_series_is_changed_and_deleted_on_its_own() {
    let mut date = event("st_23", "Standup", "2026-12-23T06:00:00Z");
    date["recurringEventId"] = json!("st");
    date["iCalUID"] = json!("st@google.com");
    date["originalStartTime"] = json!({ "dateTime": "2026-12-23T09:00:00+03:00" });
    let mut neighbour = date.clone();
    neighbour["id"] = json!("st_22");
    neighbour["originalStartTime"] = json!({ "dateTime": "2026-12-22T09:00:00+03:00" });
    let mut renamed = date.clone();
    renamed["summary"] = json!("Long standup");

    let (mut google, asked) = server(vec![
        token(),
        (200, json!({ "items": [standup()], "nextSyncToken": "t" })),
        (200, json!({ "items": [neighbour, date] })),
        (200, renamed),
        (410, json!({ "error": { "errors": [{ "reason": "deleted" }] } })),
    ]);
    google.fetch(&source(), IST).unwrap();
    let edit = Edit { title: Some("Long standup".into()), ..Edit::default() };
    let change = Change::Edit { target: target(false), edit };
    let after = google.apply(&source(), &change, IST).unwrap();
    assert_eq!(titles(&after), ["Standup", "Standup", "Long standup", "Standup"]);
    // The changed date is known by now, so nobody has to look for it. That it is gone
    // already is fine too.
    let after = google.apply(&source(), &Change::Remove { target: target(false) }, IST).unwrap();
    assert_eq!(titles(&after), ["Standup", "Standup", "Standup"]);

    let asked: Vec<String> = asked.iter().collect();
    assert!(
        asked[2]
            .contains("/events/st/instances?timeMin=2026-12-22T04:00:00Z&timeMax=2026-12-24T08")
    );
    assert!(asked[3].starts_with("PATCH /calendar/v3/calendars/me@example.com/events/st_23?"));
    assert!(asked[3].ends_with(r#"{"summary":"Long standup"}"#), "{}", asked[3]);
    assert!(asked[4].starts_with("DELETE /calendar/v3/calendars/me@example.com/events/st_23?"));
}

#[test]
fn a_whole_series_moves_from_its_first_date() {
    let mut moved = standup();
    moved["start"]["dateTime"] = json!("2026-12-21T07:00:00Z");
    let (mut google, asked) =
        server(vec![token(), (200, standup()), (200, moved), (204, Value::Null)]);
    let time = Span {
        start: "2026-12-23T10:00:00".parse().unwrap(),
        end: "2026-12-23T10:15:00".parse().unwrap(),
        all_day: false,
    };
    let edit = Edit { time: Some(time), ..Edit::default() };
    let change = Change::Edit { target: target(true), edit };
    assert_eq!(titles(&google.apply(&source(), &change, IST).unwrap()).len(), 4);
    let after = google.apply(&source(), &Change::Remove { target: target(true) }, IST).unwrap();
    assert!(titles(&after).is_empty());
    let asked: Vec<String> = asked.iter().collect();
    assert!(asked[2].contains(r#""dateTime":"2026-12-21T10:00:00""#), "{}", asked[2]);
    assert!(asked[3].contains("/events/st?sendUpdates=all"));
}

#[test]
fn problems_are_told_apart() {
    let refusal = |reason: &str| (403, json!({ "error": { "errors": [{ "reason": reason }] } }));
    let (mut google, asked) = server(vec![
        token(),
        // A token taken back early is replaced once.
        (401, json!({})),
        token(),
        (200, json!({ "items": [] })),
        refusal("forbiddenForNonOrganizer"),
        refusal("rateLimitExceeded"),
        refusal("accessNotConfigured"),
        (404, json!({})),
        (401, json!({})),
        (400, json!({ "error": "invalid_grant", "error_description": "Token has been expired" })),
    ]);
    let mut list = || google.calendars("me@example.com").map(|l| l.len());
    assert_eq!(list(), Ok(0));
    assert_eq!(list(), Err(Problem::Refused));
    assert_eq!(list(), Err(Problem::Server(403)));
    assert_eq!(list(), Err(Problem::NotSetUp));
    assert_eq!(list(), Err(Problem::Gone));
    assert_eq!(list(), Err(Problem::SignedOut));
    assert_eq!(asked.iter().count(), 10);
    assert_eq!(google.calendars("nobody@example.com"), Err(Problem::SignedOut));
}

#[test]
fn signing_in_and_out() {
    let scopes = SCOPES.join(" ");
    let granted = |scope: &str| {
        (
            200,
            json!({ "access_token": "a", "expires_in": 3599, "refresh_token": "r", "scope": scope }),
        )
    };
    let (mut google, asked) = server(vec![
        granted(SCOPES[0]),
        granted(&scopes),
        (
            200,
            json!({ "items": [
            { "id": "holidays", "summary": "Holidays", "accessRole": "reader" },
            { "id": "new@example.com", "primary": true, "accessRole": "owner" },
        ] }),
        ),
        (200, json!({})),
    ]);
    let answer =
        Answer { code: "4/x".into(), verifier: "v".into(), redirect: "http://127.0.0.1:1".into() };
    assert_eq!(google.sign_in(&answer).unwrap_err(), Problem::PermissionMissing);
    let (account, list) = google.sign_in(&answer).unwrap();
    assert_eq!((account.as_str(), list.len()), ("new@example.com", 2));
    let paths = google.paths.clone();
    assert_eq!(Accounts::load(&paths).token("new@example.com"), Some("r"));
    assert_eq!(Accounts::load(&paths).token("me@example.com"), Some("refresh"));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(paths.accounts()).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }
    google.sign_out("new@example.com");
    assert_eq!(Accounts::load(&paths).token("new@example.com"), None);
    let asked: Vec<String> = asked.iter().collect();
    assert!(asked[1].contains("code=4/x&code_verifier=v&redirect_uri=http://127.0.0.1:1"));
    assert_eq!(asked[3], "POST /revoke\ntoken=r");
}
