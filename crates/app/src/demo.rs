//! A made-up week, for looking around without connecting anything.

use chrono::{Datelike, Duration, NaiveDateTime, NaiveTime, Timelike};
use chrono_tz::Tz;
use nextup_core::ics::Calendar;
use nextup_core::lang::Lang;

use crate::config::{Config, Source};
use crate::store::Store;

/// Fills an empty store. `now` decides which meeting is about to start.
pub fn fill(store: &mut Store, config: &mut Config, now: NaiveDateTime, lang: Lang) {
    let tr = lang == Lang::Tr;
    let names = if tr { ["İş", "Kişisel", "Ekip"] } else { ["Work", "Personal", "Team"] };
    let mut files = [String::new(), String::new(), String::new()];
    let monday = now.date() - Duration::days(now.weekday().num_days_from_monday().into());
    let mut count = 0;
    // Weekly from a while back, so other weeks are not empty.
    let mut add =
        |which: usize, day: i64, from: f64, to: f64, en: &str, tr_title: &str, more: &str| {
            let at = |hour: f64| {
                (monday + Duration::days(day - 56)).and_time(NaiveTime::MIN)
                    + Duration::minutes((hour * 60.0) as i64)
            };
            count += 1;
            let more = format!("RRULE:FREQ=WEEKLY\n{more}");
            files[which] += &event(count, at(from), at(to), if tr { tr_title } else { en }, &more);
        };

    const MEET: &str = "LOCATION:https://meet.google.com/abc-defg-hij\n";
    const ZOOM: &str = "DESCRIPTION:https://zoom.us/j/93412345678\n";
    for day in 0..5 {
        add(2, day, 9.5, 9.75, "Standup", "Günlük toplantı", MEET);
    }
    add(0, 0, 10.0, 11.5, "Sprint planning", "Sprint planlama", ZOOM);
    add(0, 0, 14.0, 15.0, "1:1 with Deniz", "Deniz ile birebir", MEET);
    add(1, 0, 18.5, 19.5, "Gym", "Spor", "");
    add(0, 1, 11.0, 12.0, "Hiring sync", "İşe alım görüşmesi", MEET);
    add(1, 1, 12.5, 13.5, "Lunch with Ayşe", "Ayşe ile öğle yemeği", "LOCATION:Kadıköy\n");
    add(0, 1, 15.0, 17.0, "Deep work", "Odaklanma", "");
    add(2, 2, 14.0, 15.0, "Architecture review", "Mimari değerlendirme", ZOOM);
    add(0, 2, 13.5, 14.5, "Customer call", "Müşteri görüşmesi", ZOOM);
    add(1, 2, 16.0, 16.5, "Dentist", "Dişçi", "LOCATION:Moda\n");
    add(0, 3, 10.0, 11.0, "Roadmap", "Yol haritası", MEET);
    add(2, 3, 13.5, 14.5, "Demo day", "Demo günü", ZOOM);
    add(1, 3, 20.0, 22.0, "Concert", "Konser", "LOCATION:Zorlu PSM\n");
    add(0, 4, 11.0, 12.0, "Retro", "Retrospektif", MEET);
    add(0, 4, 14.0, 16.0, "Deep work", "Odaklanma", "");
    add(1, 5, 11.0, 13.0, "Brunch", "Kahvaltı", "LOCATION:Moda\n");
    add(1, 6, 17.0, 18.0, "Run", "Koşu", "");

    // The star of the show: something you can join in a moment.
    let soon = now + Duration::minutes(12);
    let soon = soon
        - Duration::minutes((soon.minute() % 5).into())
        - Duration::seconds(soon.second().into());
    let title = if tr { "Tasarım değerlendirmesi" } else { "Design review" };
    files[0] += &event(100, soon, soon + Duration::minutes(45), title, MEET);

    files[1] += &whole_day(
        101,
        monday + Duration::days(4),
        3,
        if tr { "Kapadokya" } else { "Trip to Cappadocia" },
    );
    files[2] += &whole_day(
        102,
        monday + Duration::days(1),
        1,
        if tr { "Sürüm 2.0" } else { "Release 2.0" },
    );

    store.pretend(true);
    config.calendars.clear();
    for (color, (name, body)) in names.iter().zip(files).enumerate() {
        let id = format!("demo-{color}");
        let file = format!("BEGIN:VCALENDAR\nX-WR-CALNAME:{name}\n{body}END:VCALENDAR\n");
        // The zone is only a label here: times are written without one.
        if let Ok(calendar) = Calendar::parse(file.as_bytes(), store.zone) {
            store.put(&id, calendar);
        }
        config.calendars.push(Source {
            id,
            name: name.to_string(),
            url: String::new(),
            color,
            hidden: false,
            google: None,
        });
    }
}

fn event(id: usize, from: NaiveDateTime, to: NaiveDateTime, title: &str, more: &str) -> String {
    let format = "%Y%m%dT%H%M%S";
    format!(
        "BEGIN:VEVENT\nUID:demo{id}\nDTSTART:{}\nDTEND:{}\nSUMMARY:{title}\n{more}END:VEVENT\n",
        from.format(format),
        to.format(format)
    )
}

fn whole_day(id: usize, first: chrono::NaiveDate, days: i64, title: &str) -> String {
    format!(
        "BEGIN:VEVENT\nUID:demo{id}\nDTSTART;VALUE=DATE:{}\nDTEND;VALUE=DATE:{}\nSUMMARY:{title}\nEND:VEVENT\n",
        first.format("%Y%m%d"),
        (first + Duration::days(days)).format("%Y%m%d")
    )
}

/// The time the made-up week is seen from.
pub fn now(zone: &Tz) -> NaiveDateTime {
    chrono::Utc::now().with_timezone(zone).naive_local()
}
