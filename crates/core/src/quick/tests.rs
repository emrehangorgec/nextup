use super::*;

/// Thursday morning.
const NOW: &str = "2026-12-24T10:20:00";

fn read(text: &str, options: Options) -> String {
    let p = parse(text, NOW.parse().unwrap(), options);
    let when = if p.all_day {
        let last = p.end - Duration::days(1);
        if last == p.start {
            p.start.format("%a %d.%m.%y").to_string()
        } else {
            format!("{}..{}", p.start.format("%a %d.%m.%y"), last.format("%d.%m.%y"))
        }
    } else {
        format!("{}-{}", p.start.format("%a %d.%m.%y %H:%M"), p.end.format("%H:%M"))
    };
    let mut out = format!("{} | {when}", p.title);
    if !p.location.is_empty() {
        out += &format!(" | @{}", p.location);
    }
    if let Some(rule) = p.rrule {
        out += &format!(" | {rule}");
    }
    out
}

fn check(lang: Lang, cases: &[(&str, &str)]) {
    let options = Options { lang, ..Options::default() };
    let wrong: Vec<String> = cases
        .iter()
        .map(|(text, expected)| (text, expected, read(text, options)))
        .filter(|(_, expected, got)| *expected != got)
        .map(|(text, expected, got)| format!("{text}\n    want {expected}\n    got  {got}"))
        .collect();
    assert!(wrong.is_empty(), "{} wrong\n{}", wrong.len(), wrong.join("\n"));
}

#[test]
fn turkish() {
    check(
        Lang::Tr,
        &[
            ("yarın 3'te dişçi", "Dişçi | Fri 25.12.26 15:00-16:00"),
            ("YARIN 3'TE DİŞÇİ", "DİŞÇİ | Fri 25.12.26 15:00-16:00"),
            ("yarin 3te disci", "Disci | Fri 25.12.26 15:00-16:00"),
            ("dişçi yarın saat 15.30", "Dişçi | Fri 25.12.26 15:30-16:30"),
            ("bugün 14:00 toplantı", "Toplantı | Thu 24.12.26 14:00-15:00"),
            ("bu akşam 8'de Ayşe ile yemek", "Ayşe ile yemek | Thu 24.12.26 20:00-21:00"),
            ("akşam 8 sinema", "Sinema | Thu 24.12.26 20:00-21:00"),
            ("yarın sabah 9 koşu", "Koşu | Fri 25.12.26 09:00-10:00"),
            ("yarın sabah 6'da uçak", "Uçak | Fri 25.12.26 06:00-07:00"),
            ("yarın akşam yemeği 19:30", "Akşam yemeği | Fri 25.12.26 19:30-20:30"),
            ("öğleden sonra 3'te kahve", "Kahve | Thu 24.12.26 15:00-16:00"),
            ("pazartesi 10:00-11:30 sprint planlama", "Sprint planlama | Mon 28.12.26 10:00-11:30"),
            ("salı günü 9-10 İngilizce", "İngilizce | Tue 29.12.26 09:00-10:00"),
            ("haftaya salı 14:00 demo", "Demo | Tue 29.12.26 14:00-15:00"),
            ("haftaya cuma sunum", "Sunum | Fri 01.01.27"),
            ("cumaya rapor", "Rapor | Fri 25.12.26"),
            ("öbür gün 11'de kargo", "Kargo | Sat 26.12.26 11:00-12:00"),
            ("25 Aralık doğum günü", "Doğum günü | Fri 25.12.26"),
            ("3 Mart 2027 vize randevusu 10:15", "Vize randevusu | Wed 03.03.27 10:15-11:15"),
            ("5 ocak'ta tatil", "Tatil | Tue 05.01.27"),
            ("31.12 20:00 yılbaşı", "Yılbaşı | Thu 31.12.26 20:00-21:00"),
            ("1.2.2027 kira", "Kira | Mon 01.02.27"),
            ("2 saat sonra ilaç", "İlaç | Thu 24.12.26 12:20-13:20"),
            ("30 dk sonra çamaşır", "Çamaşır | Thu 24.12.26 10:50-11:50"),
            ("3 gün sonra 14:00 kontrol", "Kontrol | Sun 27.12.26 14:00-15:00"),
            ("yarın 14:00 toplantı 30 dk", "Toplantı | Fri 25.12.26 14:00-14:30"),
            ("yarın 2'de 1 saat 30 dk atölye", "Atölye | Fri 25.12.26 14:00-15:30"),
            ("yarın 10'da yarım saat görüşme", "Görüşme | Fri 25.12.26 10:00-10:30"),
            ("yarın 10'da bir buçuk saat görüşme", "Görüşme | Fri 25.12.26 10:00-11:30"),
            ("yarın 3 buçukta kuaför", "Kuaför | Fri 25.12.26 15:30-16:30"),
            ("yarın 3'ü çeyrek geçe servis", "Servis | Fri 25.12.26 15:15-16:15"),
            ("yarın 5'e 10 kala otobüs", "Otobüs | Fri 25.12.26 16:50-17:50"),
            ("yarın 9'dan 11'e kadar eğitim", "Eğitim | Fri 25.12.26 09:00-11:00"),
            (
                "her pazartesi 9:30 standup",
                "Standup | Mon 28.12.26 09:30-10:30 | FREQ=WEEKLY;BYDAY=MO",
            ),
            (
                "her salı ve perşembe 19:00 yoga",
                "Yoga | Thu 24.12.26 19:00-20:00 | FREQ=WEEKLY;BYDAY=TU,TH",
            ),
            ("her gün 8'de ilaç", "İlaç | Fri 25.12.26 08:00-09:00 | FREQ=DAILY"),
            (
                "hafta içi her gün 9:15 daily",
                "Daily | Fri 25.12.26 09:15-10:15 | FREQ=WEEKLY;BYDAY=MO,TU,WE,TH,FR",
            ),
            (
                "yarın 12:30 Mert ile öğle yemeği @ Kadıköy Çiya",
                "Mert ile öğle yemeği | Fri 25.12.26 12:30-13:30 | @Kadıköy Çiya",
            ),
            ("kahve @Moda Sahil yarın 11:00", "Kahve | Fri 25.12.26 11:00-12:00 | @Moda Sahil"),
            ("dişçi", "Dişçi | Thu 24.12.26 11:00-12:00"),
        ],
    );
}

#[test]
fn english() {
    check(
        Lang::En,
        &[
            ("dentist tomorrow at 3", "Dentist | Fri 25.12.26 15:00-16:00"),
            ("lunch with Sam fri 12:30", "Lunch with Sam | Fri 25.12.26 12:30-13:30"),
            (
                "lunch with Sam on friday at 12:30pm at the office",
                "Lunch with Sam at the office | Fri 25.12.26 12:30-13:30",
            ),
            ("call mom 5pm", "Call mom | Thu 24.12.26 17:00-18:00"),
            ("call mom at 9am", "Call mom | Fri 25.12.26 09:00-10:00"),
            ("Q1 planning mon 2-3pm", "Q1 planning | Mon 28.12.26 14:00-15:00"),
            ("workshop monday 11am-1pm", "Workshop | Mon 28.12.26 11:00-13:00"),
            ("workshop monday 11-1", "Workshop | Mon 28.12.26 11:00-13:00"),
            ("flight on dec 31 at 05:30", "Flight | Thu 31.12.26 05:30-06:30"),
            ("rent 1st of january", "Rent | Fri 01.01.27"),
            ("next tuesday 14:00 demo", "Demo | Tue 29.12.26 14:00-15:00"),
            ("day after tomorrow brunch 11:30", "Brunch | Sat 26.12.26 11:30-12:30"),
            ("standup in 20 minutes", "Standup | Thu 24.12.26 10:40-11:40"),
            ("retro tomorrow 4pm for 45 min", "Retro | Fri 25.12.26 16:00-16:45"),
            ("deep work tomorrow 9:00 for 2 hours", "Deep work | Fri 25.12.26 09:00-11:00"),
            ("dinner tonight at 8", "Dinner | Thu 24.12.26 20:00-21:00"),
            ("run tomorrow at 7 in the morning", "Run | Fri 25.12.26 07:00-08:00"),
            ("dinner tomorrow at 8 in the evening", "Dinner | Fri 25.12.26 20:00-21:00"),
            ("vacation from monday for 5 days", "Vacation | Mon 28.12.26..01.01.27"),
            (
                "standup every weekday 9:30am",
                "Standup | Fri 25.12.26 09:30-10:30 | FREQ=WEEKLY;BYDAY=MO,TU,WE,TH,FR",
            ),
            (
                "gym every thu and fri 9:00",
                "Gym | Fri 25.12.26 09:00-10:00 | FREQ=WEEKLY;BYDAY=TH,FR",
            ),
            ("gym every thursday 9:00", "Gym | Thu 31.12.26 09:00-10:00 | FREQ=WEEKLY;BYDAY=TH"),
            (
                "gym every mon and wed 18:00",
                "Gym | Mon 28.12.26 18:00-19:00 | FREQ=WEEKLY;BYDAY=MO,WE",
            ),
            ("party sat 10pm", "Party | Sat 26.12.26 22:00-23:00"),
            ("review tomorrow noon", "Review | Fri 25.12.26 12:00-13:00"),
            (
                "coffee @ Blue Bottle tomorrow 10am",
                "Coffee | Fri 25.12.26 10:00-11:00 | @Blue Bottle",
            ),
            ("night shift tomorrow 11pm-1am", "Night shift | Fri 25.12.26 23:00-01:00"),
            ("2026-12-30 14:00 release", "Release | Wed 30.12.26 14:00-15:00"),
        ],
    );
}

#[test]
fn words_about_time_that_are_not() {
    check(
        Lang::En,
        &[
            ("Read chapter 3 tomorrow", "Read chapter 3 | Fri 25.12.26"),
            ("buy 2 tickets tomorrow 5pm", "Buy 2 tickets | Fri 25.12.26 17:00-18:00"),
            ("watch the sun rise tomorrow", "Watch the sun rise | Fri 25.12.26"),
            ("cat sat on mat", "Cat sat on mat | Thu 24.12.26 11:00-12:00"),
            ("1:1 with Deniz tomorrow 14:00", "1:1 with Deniz | Fri 25.12.26 14:00-15:00"),
            ("morning run tomorrow 7am", "Morning run | Fri 25.12.26 07:00-08:00"),
            ("review PR 1234 tomorrow", "Review PR 1234 | Fri 25.12.26"),
            ("5 day plan", "5 day plan | Thu 24.12.26 11:00-12:00"),
            ("99:99 25:61 32.13", "99:99 25:61 32.13 | Thu 24.12.26 11:00-12:00"),
        ],
    );
}

#[test]
fn slashes_follow_the_locale() {
    let us = Options { month_first: true, ..Options::default() };
    assert_eq!(read("party 1/2", us), "Party | Sat 02.01.27");
    assert_eq!(read("party 1/2", Options::default()), "Party | Mon 01.02.27");
    assert_eq!(read("party 12/31", Options::default()), "Party | Thu 31.12.26");
}

#[test]
fn a_weekday_means_today_only_while_there_is_time_left() {
    assert_eq!(read("sync thursday 11:00", Options::default()), "Sync | Thu 24.12.26 11:00-12:00");
    assert_eq!(read("sync thursday 9:00", Options::default()), "Sync | Thu 31.12.26 09:00-10:00");
}

#[test]
fn reports_what_it_understood() {
    let text = "Çay yarın 3'te Ali ile";
    let parsed = parse(text, NOW.parse().unwrap(), Options::default());
    let marked: Vec<&str> = parsed.spans.iter().map(|s| &text[s.clone()]).collect();
    assert_eq!(marked, ["yarın 3'te"]);
}

#[test]
fn never_panics_on_nonsense() {
    let pieces = [
        "her",
        "every",
        "3'",
        "'te",
        "@",
        "@@",
        "-",
        "9-",
        "-9",
        ":",
        "3:",
        ".5",
        "saat",
        "at",
        "in",
        "for",
        "yarım",
        "half",
        "an",
        "buçuk",
        "ğ'ü",
        "0",
        "24:00",
        "31.02",
        "29 şubat",
        "next",
        "haftaya",
        "9999",
        "1.1.1",
        "99999999999",
        "akşam",
        "öğleden",
        "from",
        "to",
        "🎉",
        "İ",
        "pm",
        "12am",
        "12pm",
        "çeyrek",
        "geçe",
        "kala",
        "3'e",
        "sat",
        "of",
        "th",
        "1h30m",
        "1,5",
        "saat,",
        "9999 weeks",
    ];
    for a in pieces {
        for b in pieces {
            for c in pieces {
                let text = format!("{a} {b}  {c}");
                let p = parse(&text, NOW.parse().unwrap(), Options::default());
                assert!(p.end > p.start, "{text}: {p:?}");
                assert!(p.spans.iter().all(|s| text.get(s.clone()).is_some()), "{text}");
            }
        }
    }
}

#[test]
fn places_without_the_sign() {
    check(
        Lang::En,
        &[
            (
                "coffee with Mert tomorrow 4pm at Moda",
                "Coffee with Mert | Fri 25.12.26 16:00-17:00 | @Moda",
            ),
            (
                "dinner at Sam's Place tomorrow 7pm",
                "Dinner | Fri 25.12.26 19:00-20:00 | @Sam's Place",
            ),
            ("look at Docs", "Look at Docs | Thu 24.12.26 11:00-12:00"),
            ("look at the plan tomorrow", "Look at the plan | Fri 25.12.26"),
        ],
    );
}

#[test]
fn several_days() {
    check(
        Lang::En,
        &[
            ("trip 24-27 july", "Trip | Sat 24.07.27..27.07.27"),
            ("july 24-27 trip", "Trip | Sat 24.07.27..27.07.27"),
            ("trip 24 - 27 july 2028", "Trip | Mon 24.07.28..27.07.28"),
            ("trip 30 december - 3 january 2028", "Trip | Thu 30.12.27..03.01.28"),
            ("trip july 28 to august 3", "Trip | Wed 28.07.27..03.08.27"),
            ("ski 30 dec - 2 jan", "Ski | Wed 30.12.26..02.01.27"),
            ("call 9-10 dec 25", "Call | Fri 25.12.26 09:00-10:00"),
            ("25 december 9-10 call", "Call | Fri 25.12.26 09:00-10:00"),
        ],
    );
    check(
        Lang::Tr,
        &[
            ("24-27 temmuz tatil", "Tatil | Sat 24.07.27..27.07.27"),
            ("tatil 28 temmuz - 3 ağustos", "Tatil | Wed 28.07.27..03.08.27"),
        ],
    );
}

#[test]
fn a_new_time_for_an_event() {
    let at = |text: &str| -> NaiveDateTime { text.parse().unwrap() };
    let was =
        Span { start: at("2026-12-29T15:00:00"), end: at("2026-12-29T15:45:00"), all_day: false };
    let moved = |text: &str| {
        let (span, rest) = reschedule(text, &was, at(NOW), Options::default())?;
        let format = if span.all_day { "%a %d" } else { "%a %d %H:%M" };
        let times = format!("{} - {}", span.start.format(format), span.end.format(format));
        Some(if rest.is_empty() { times } else { format!("{times} ? {rest}") })
    };
    let expected = [
        ("16:30", Some("Tue 29 16:30 - Tue 29 17:15")),
        ("9:00", Some("Tue 29 09:00 - Tue 29 09:45")),
        ("16-18", Some("Tue 29 16:00 - Tue 29 18:00")),
        ("tomorrow 9:00", Some("Fri 25 09:00 - Fri 25 09:45")),
        ("30 December 15:00-15:45", Some("Wed 30 15:00 - Wed 30 15:45")),
        ("30 aralık 15:00", Some("Wed 30 15:00 - Wed 30 15:45")),
        ("30 December", Some("Wed 30 - Thu 31")),
        ("30 December 15:00 blah", Some("Wed 30 15:00 - Wed 30 15:45 ? Blah")),
        ("whenever", None),
        ("", None),
        ("every monday 9:00", None),
    ];
    for (text, time) in expected {
        assert_eq!(moved(text).as_deref(), time, "{text}");
    }
}

#[test]
fn a_written_time_reads_back_the_same() {
    let now: NaiveDateTime = NOW.parse().unwrap();
    for (start, end, all_day) in [
        ("2026-12-24T09:00:00", "2026-12-24T09:15:00", false),
        ("2026-12-24T22:30:00", "2026-12-25T01:00:00", false),
        ("2026-11-03T15:00:00", "2026-11-03T16:00:00", false),
        ("2028-02-29T00:00:00", "2028-02-29T00:30:00", false),
        ("2027-01-02T00:00:00", "2027-01-03T00:00:00", true),
        ("2026-12-30T00:00:00", "2027-01-04T00:00:00", true),
        ("2025-05-30T00:00:00", "2025-06-02T00:00:00", true),
        ("2025-12-30T00:00:00", "2026-01-04T00:00:00", true),
    ] {
        let span = Span { start: start.parse().unwrap(), end: end.parse().unwrap(), all_day };
        for lang in [Lang::En, Lang::Tr] {
            let text = write_time(&span, now.date(), lang);
            let options = Options { lang, ..Options::default() };
            let read = reschedule(&text, &span, now, options);
            assert_eq!(read, Some((span, String::new())), "{text}");
        }
    }
}
