//! Deciding what "next" means.

use chrono::{DateTime, Duration, Utc};

use crate::Occurrence;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    /// Starts in this many minutes, rounded up. "In 1 min" lasts until it starts.
    Upcoming(i64),
    /// Running, with this many minutes left, rounded up.
    Running(i64),
}

/// People join late, so a meeting stays in focus this long after it starts, even when
/// another one is close.
const JOINABLE: Duration = Duration::minutes(10);
/// From this point the next event is more interesting than the one running.
const SOON: Duration = Duration::minutes(15);

/// The one event worth showing at `now`. All-day events never qualify: a birthday
/// should not hide the 10 o'clock.
pub fn focus(events: &[Occurrence], now: DateTime<Utc>) -> Option<(&Occurrence, Phase)> {
    let timed = || events.iter().filter(|e| e.all_day.is_none());
    let next = timed().filter(|e| e.start > now).min_by_key(|e| (e.start, e.end));
    let running = timed()
        .filter(|e| e.start <= now && e.end > now)
        .max_by_key(|e| (e.start, std::cmp::Reverse(e.end)));

    let pick_running = match (running, next) {
        (Some(running), Some(next)) => {
            now - running.start < JOINABLE && next.start - now > Duration::minutes(2)
                || next.start - now > SOON
        }
        (running, _) => running.is_some(),
    };
    if pick_running {
        running.map(|e| (e, Phase::Running(minutes_up(e.end - now))))
    } else {
        next.map(|e| (e, Phase::Upcoming(minutes_up(e.start - now))))
    }
}

fn minutes_up(span: Duration) -> i64 {
    (span.num_seconds() + 59).div_euclid(60)
}

/// Events whose reminder, `lead` before the start, falls in `(since, now]`.
pub fn due(
    events: &[Occurrence],
    since: DateTime<Utc>,
    now: DateTime<Utc>,
    lead: Duration,
) -> impl Iterator<Item = &Occurrence> {
    events.iter().filter(move |e| {
        let at = e.start - lead;
        // After sleep `since` can be hours ago. A reminder for something over is noise.
        e.all_day.is_none() && at > since && at <= now && e.end.max(e.start + JOINABLE) > now
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(clock: &str) -> DateTime<Utc> {
        format!("2026-12-24T{clock}:00Z").parse().unwrap()
    }

    fn event(title: &str, start: &str, end: &str) -> Occurrence {
        Occurrence {
            uid: title.into(),
            title: title.into(),
            location: String::new(),
            notes: String::new(),
            start: at(start),
            end: at(end),
            all_day: None,
            join_url: None,
            remote: None,
        }
    }

    fn focused(events: &[Occurrence], now: &str) -> Option<(String, Phase)> {
        focus(events, at(now)).map(|(e, phase)| (e.title.clone(), phase))
    }

    #[test]
    fn moves_through_a_morning() {
        let day = [event("standup", "09:00", "09:30"), event("review", "10:00", "11:00")];
        let expect = |now, title: &str, phase| {
            assert_eq!(focused(&day, now), Some((title.into(), phase)), "{now}");
        };
        expect("08:48", "standup", Phase::Upcoming(12));
        expect("09:00", "standup", Phase::Running(30));
        expect("09:29", "standup", Phase::Running(1));
        expect("09:30", "review", Phase::Upcoming(30));
        assert_eq!(focused(&day, "11:00"), None);
    }

    #[test]
    fn a_long_block_gives_way_to_what_is_next() {
        let day = [event("focus", "09:00", "12:00"), event("call", "10:00", "10:30")];
        assert_eq!(focused(&day, "09:30").unwrap().0, "focus");
        assert_eq!(focused(&day, "09:45").unwrap().0, "call");
        assert_eq!(focused(&day, "10:05").unwrap().0, "call");
        assert_eq!(focused(&day, "10:30").unwrap().0, "focus");
    }

    #[test]
    fn back_to_back_meetings_stay_joinable() {
        let day = [event("a", "09:00", "09:12"), event("b", "09:12", "09:30")];
        assert_eq!(focused(&day, "09:05").unwrap().0, "a");
        assert_eq!(focused(&day, "09:10").unwrap().0, "b");
    }

    #[test]
    fn birthdays_are_not_next() {
        let mut birthday = event("birthday", "00:00", "23:59");
        birthday.all_day = Some((at("00:00").date_naive(), at("00:00").date_naive()));
        assert_eq!(focused(&[birthday], "09:00"), None);
    }

    #[test]
    fn seconds_round_up() {
        let day = [event("a", "09:00", "09:30")];
        let now = "2026-12-24T08:59:01Z".parse().unwrap();
        assert_eq!(focus(&day, now).unwrap().1, Phase::Upcoming(1));
    }

    #[test]
    fn reminders_fire_once_and_not_for_the_past() {
        let day = [event("a", "09:00", "09:30"), event("b", "09:30", "10:00")];
        let lead = Duration::minutes(5);
        let fired = |since, now| -> Vec<&str> {
            due(&day, at(since), at(now), lead).map(|e| e.title.as_str()).collect()
        };
        assert_eq!(fired("08:54", "08:55"), ["a"]);
        assert!(fired("08:55", "08:56").is_empty());
        // The laptop was closed all morning.
        assert_eq!(fired("07:00", "09:28"), ["a", "b"]);
        assert!(fired("07:00", "13:00").is_empty());
    }
}
