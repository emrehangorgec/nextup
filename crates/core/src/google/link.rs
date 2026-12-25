//! Handing an event to Google Calendar without asking for access to the account:
//! its "create event" page can be opened with every field already filled in.

use chrono_tz::Tz;

use crate::quick::Parsed;

pub fn create_url(event: &Parsed, zone: Tz) -> String {
    let format = if event.all_day { "%Y%m%d" } else { "%Y%m%dT%H%M%S" };
    let dates = format!("{}/{}", event.start.format(format), event.end.format(format));
    let mut url = String::from("https://calendar.google.com/calendar/render?action=TEMPLATE");
    let mut add = |key: &str, value: &str| {
        url.push('&');
        url.push_str(key);
        url.push('=');
        encode(value, &mut url);
    };
    add("text", &event.title);
    add("dates", &dates);
    // Wall clock time and zone, not UTC, so that repeats survive clock changes.
    add("ctz", zone.name());
    if !event.location.is_empty() {
        add("location", &event.location);
    }
    if let Some(rule) = &event.rrule {
        add("recur", &format!("RRULE:{rule}"));
    }
    url
}

/// Percent-encodes everything that means something in an address.
pub fn encode(value: &str, out: &mut String) {
    for byte in value.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(byte as char)
            }
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::quick::{Options, parse};

    fn url(text: &str) -> String {
        let now = "2026-12-24T10:20:00".parse().unwrap();
        create_url(&parse(text, now, Options::default()), Tz::Europe__Istanbul)
    }

    #[test]
    fn fills_in_the_form() {
        assert_eq!(
            url("Dişçi & kahve yarın 15:00 @ Kadıköy"),
            "https://calendar.google.com/calendar/render?action=TEMPLATE\
             &text=Di%C5%9F%C3%A7i%20%26%20kahve&dates=20261225T150000%2F20261225T160000\
             &ctz=Europe%2FIstanbul&location=Kad%C4%B1k%C3%B6y"
        );
    }

    #[test]
    fn whole_days_and_repeats() {
        assert!(url("holiday tomorrow").contains("&dates=20261225%2F20261226&"));
        assert!(url("standup every day 9:30").ends_with("&recur=RRULE%3AFREQ%3DDAILY"));
    }
}
