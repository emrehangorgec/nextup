//! "yarın 3'te dişçi", "lunch with Sam fri 12:30 @ Kadıköy".
//!
//! Both languages are always understood, whatever the interface speaks. The approach is
//! deliberately simple: recognise words about time, take them out, and what is left is
//! the title. The caller shows the result while typing, so a wrong guess is visible
//! before it is saved.

use std::ops::Range;

use chrono::{Datelike, Duration, NaiveDate, NaiveDateTime, NaiveTime, Timelike, Weekday};

use crate::edit::Span;
use crate::lang::Lang;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Parsed {
    pub title: String,
    pub location: String,
    pub start: NaiveDateTime,
    /// For all-day events this is midnight after the last day.
    pub end: NaiveDateTime,
    pub all_day: bool,
    pub rrule: Option<String>,
    /// Whether the text says which day.
    pub dated: bool,
    /// Byte ranges of the input that were understood, for highlighting.
    pub spans: Vec<Range<usize>>,
}

#[derive(Clone, Copy, Debug)]
pub struct Options {
    pub lang: Lang,
    /// Read 3/4 as March 4th.
    pub month_first: bool,
    /// Length of an event whose end was not given.
    pub default_minutes: i64,
}

impl Default for Options {
    fn default() -> Self {
        Options { lang: Lang::En, month_first: false, default_minutes: 60 }
    }
}

struct Token {
    span: Range<usize>,
    /// Lower case, Turkish letters replaced by their plain forms, suffix after an
    /// apostrophe removed.
    word: String,
    suffix: String,
    used: bool,
}

#[derive(Clone, Copy, PartialEq)]
enum Part {
    Morning,
    Noon,
    Afternoon,
    Evening,
    Night,
}

#[derive(Default)]
struct Found {
    date: Option<NaiveDate>,
    /// The date was a bare weekday that could still mean today.
    could_be_today: bool,
    start: Option<NaiveTime>,
    end: Option<NaiveTime>,
    instant: Option<NaiveDateTime>,
    length: Option<Duration>,
    part: Option<Part>,
    rrule: Option<String>,
    /// The days a weekly repeat falls on.
    repeat_days: Vec<Weekday>,
}

/// Tries to read something at a position and says how many words it used.
type Step = fn(&[Token], usize, &mut Found, NaiveDateTime, Options) -> usize;

/// Understands `text` as an event, as of the local time `now`. Always returns something:
/// with no hint about time, the event is at the next full hour.
pub fn parse(text: &str, now: NaiveDateTime, options: Options) -> Parsed {
    let mut tokens = tokenize(text);
    let mut location = take_location(text, &mut tokens);
    let mut found = Found::default();

    // Dates go first: whether "2-3" is a time depends on there being a day.
    let steps: [Step; 5] = [repeats, relative, dates, lengths, times];
    for step in steps {
        let mut at = 0;
        while at < tokens.len() {
            let count =
                if tokens[at].used { 0 } else { step(&tokens, at, &mut found, now, options) };
            for token in tokens.iter_mut().skip(at).take(count) {
                token.used = true;
            }
            at += count.max(1);
        }
    }

    if location.is_empty() {
        location = place_after_at(text, &mut tokens);
    }
    let title = title(text, &tokens, options.lang);
    let spans = merge(text, &tokens);
    let (start, end, all_day) = settle(&found, now, options);
    let dated = found.date.is_some() || found.instant.is_some();
    Parsed { title, location, start, end, all_day, rrule: found.rrule, dated, spans }
}

/// Understands `text` as a new time for an event that was at `was`: "friday", "16:00",
/// "24 December 15:00-17:00". Also returns the words that mean nothing. `None` if there
/// is no time in it at all.
pub fn reschedule(
    text: &str,
    was: &Span,
    now: NaiveDateTime,
    options: Options,
) -> Option<(Span, String)> {
    // It keeps its length unless the text says otherwise.
    let minutes = if was.all_day { 60 } else { (was.end - was.start).num_minutes() };
    let options = Options { default_minutes: minutes, ..options };
    let mut parsed = parse(text, now, options);
    if !parsed.dated {
        // "16:00" is about the same day, not about the next time it is four o'clock.
        let day = write_day(was.start.date(), now.date(), options.lang);
        parsed = parse(&format!("{day} {text}"), now, options);
        if parsed.all_day {
            return None;
        }
    }
    if parsed.rrule.is_some() {
        return None;
    }
    let span = Span { start: parsed.start, end: parsed.end, all_day: parsed.all_day };
    Some((span, format!("{} {}", parsed.title, parsed.location).trim().to_string()))
}

fn write_day(date: NaiveDate, today: NaiveDate, lang: Lang) -> String {
    let text = format!("{} {}", date.day(), lang.month(date.month()));
    // Without a year, a day means the next one with that name.
    let near = (0..300).contains(&(date - today).num_days());
    if near { text } else { format!("{text} {}", date.year()) }
}

/// Writes a time the way `reschedule` reads it.
pub fn write_time(span: &Span, today: NaiveDate, lang: Lang) -> String {
    let day = |date: NaiveDate| write_day(date, today, lang);
    let first = span.start.date();
    if span.all_day {
        let last = span.end.date() - Duration::days(1);
        return if last > first { format!("{} - {}", day(first), day(last)) } else { day(first) };
    }
    format!("{} {}-{}", day(first), span.start.format("%H:%M"), span.end.format("%H:%M"))
}

fn settle(
    found: &Found,
    now: NaiveDateTime,
    options: Options,
) -> (NaiveDateTime, NaiveDateTime, bool) {
    let length = found.length.unwrap_or(Duration::minutes(options.default_minutes));
    if let Some(instant) = found.instant {
        return (instant, instant + length, false);
    }
    let start = found.start.or_else(|| {
        // "tomorrow evening" is a time too, just a vague one.
        let hour = match found.part? {
            Part::Morning => 9,
            Part::Noon => 12,
            Part::Afternoon => 14,
            Part::Evening => 19,
            Part::Night => 21,
        };
        NaiveTime::from_hms_opt(hour, 0, 0)
    });

    let Some(time) = start else {
        if found.date.is_none() && found.rrule.is_none() {
            let hour = now.date().and_hms_opt(now.hour(), 0, 0).unwrap_or(now) + Duration::hours(1);
            return (hour, hour + length, false);
        }
        let first = found.date.unwrap_or(now.date());
        // "3 days off from Monday" has a length but no time of day.
        let days = found.length.map_or(1, |l| l.num_days()).max(1);
        if found.length.is_some_and(|l| l < Duration::days(1)) {
            let nine = first.and_hms_opt(9, 0, 0).unwrap_or(now);
            return (nine, nine + length, false);
        }
        let midnight = first.and_time(NaiveTime::MIN);
        return (midnight, midnight + Duration::days(days), true);
    };

    let date = match found.date {
        Some(date) if !found.repeat_days.is_empty() => (0..=7)
            .map(|ahead| date + Duration::days(ahead))
            .find(|day| found.repeat_days.contains(&day.weekday()) && day.and_time(time) > now)
            .unwrap_or(date),
        Some(date) if found.could_be_today && date == now.date() && date.and_time(time) <= now => {
            date + Duration::days(7)
        }
        Some(date) => date,
        None if now.date().and_time(time) > now => now.date(),
        None => now.date() + Duration::days(1),
    };
    let start = date.and_time(time);
    let end = match found.end {
        Some(end) => {
            let end = date.and_time(end);
            if end > start { end } else { end + Duration::days(1) }
        }
        None => start + length,
    };
    (start, end, false)
}

// ---------------------------------------------------------------- words

/// Lower case without Turkish letters, so "Salı", "salı", "SALI" and "sali" are one word.
fn plain(text: &str) -> String {
    text.chars()
        .flat_map(|c| {
            match c {
                'I' | 'İ' | 'ı' => 'i',
                'Ş' | 'ş' => 's',
                'Ğ' | 'ğ' => 'g',
                'Ü' | 'ü' | 'Û' | 'û' => 'u',
                'Ö' | 'ö' => 'o',
                'Ç' | 'ç' => 'c',
                'Â' | 'â' => 'a',
                '–' | '—' => '-',
                other => other,
            }
            .to_lowercase()
        })
        .collect()
}

fn tokenize(text: &str) -> Vec<Token> {
    let mut tokens = Vec::new();
    let mut start = None;
    for (at, c) in text.char_indices().chain([(text.len(), ' ')]) {
        match (c.is_whitespace(), start) {
            (false, None) => start = Some(at),
            (true, Some(from)) => {
                let raw = plain(&text[from..at]);
                let raw = raw.trim_matches([',', ';', '!', '?', '(', ')']);
                let raw = raw.trim_end_matches(['.', ':']);
                let (word, suffix) =
                    raw.split_once(['\'', '’', '‘']).or_else(|| hurried(raw)).unwrap_or((raw, ""));
                tokens.push(Token {
                    span: from..at,
                    word: word.to_string(),
                    suffix: suffix.to_string(),
                    used: false,
                });
                start = None;
            }
            _ => {}
        }
    }
    tokens
}

/// "3te", "15:00de": the apostrophe is the first thing to go when typing fast.
fn hurried(raw: &str) -> Option<(&str, &str)> {
    let (word, suffix) = raw.split_at_checked(raw.len().checked_sub(2)?)?;
    (locative(suffix) && clock(word).is_some()).then_some((word, suffix))
}

/// "@ Kadıköy" runs to the end or to the next word about time.
fn take_location(text: &str, tokens: &mut [Token]) -> String {
    let Some(at) = tokens.iter().position(|t| text[t.span.clone()].starts_with('@')) else {
        return String::new();
    };
    let own = text[tokens[at].span.clone()].trim_start_matches('@');
    // "@3" and "@15:00" mean "at".
    if own.starts_with(|c: char| c.is_ascii_digit())
        || (own.is_empty() && tokens.get(at + 1).is_none_or(|t| clock(&t.word).is_some()))
    {
        return String::new();
    }
    let mut end = at + 1;
    while end < tokens.len()
        && !(end > at + usize::from(own.is_empty()) && starts_time(&tokens[end..]))
    {
        end += 1;
    }
    for token in &mut tokens[at..end] {
        token.used = true;
    }
    let from = tokens[at].span.start + 1;
    text[from..tokens[end - 1].span.end].trim().trim_end_matches([',', '.']).to_string()
}

/// "Coffee tomorrow at 4 at Moda". Only for names, and only next to a time: "look at Docs"
/// is a title.
fn place_after_at(text: &str, tokens: &mut [Token]) -> String {
    let raw = |t: &Token| &text[t.span.clone()];
    let is_name = |t: &Token| !t.used && raw(t).starts_with(|c: char| c.is_uppercase());
    let Some(at) = tokens.iter().rposition(|t| !t.used && raw(t) == "at") else {
        return String::new();
    };
    let has_time = tokens.iter().any(|t| t.used);
    let has_title = tokens[..at].iter().any(|t| !t.used);
    if !has_time || !has_title || !tokens.get(at + 1).is_some_and(is_name) {
        return String::new();
    }
    let rest = tokens[at..].iter().position(|t| t.used).map_or(tokens.len(), |n| at + n);
    for token in &mut tokens[at..rest] {
        token.used = true;
    }
    let place = &text[tokens[at + 1].span.start..tokens[rest - 1].span.end];
    place.trim_end_matches([',', '.']).to_string()
}

/// Whether these words begin something about time, used only to end a location.
fn starts_time(tokens: &[Token]) -> bool {
    let word = tokens[0].word.as_str();
    let next = tokens.get(1).map_or("", |t| t.word.as_str());
    matches!(
        word,
        "bugun"
            | "yarin"
            | "today"
            | "tomorrow"
            | "tonight"
            | "tmrw"
            | "haftaya"
            | "saat"
            | "sabah"
            | "aksam"
            | "ogle"
            | "oglen"
            | "ogleden"
            | "every"
            | "her"
            | "noon"
            | "midnight"
    ) || weekday(word).is_some()
        || clock(word).is_some_and(|c| c.explicit)
        || (number(word).is_some() && (month(next).is_some() || unit(next).is_some()))
        || (number(word).is_some() && locative(&tokens[0].suffix))
        || (matches!(word, "at" | "on" | "in" | "for" | "from")
            && tokens.len() > 1
            && (starts_time(&tokens[1..]) || clock(next).is_some()))
        || numeric_date(word, false).is_some()
}

fn title(text: &str, tokens: &[Token], lang: Lang) -> String {
    let words: Vec<&str> =
        tokens.iter().filter(|t| !t.used).map(|t| &text[t.span.clone()]).collect();
    let joined = words.join(" ");
    lang.capitalize(joined.trim_matches([' ', ',', '-', '–', ':', ';']))
}

fn merge(text: &str, tokens: &[Token]) -> Vec<Range<usize>> {
    let mut spans: Vec<Range<usize>> = Vec::new();
    for token in tokens.iter().filter(|t| t.used) {
        match spans.last_mut() {
            Some(last) if text[last.end..token.span.start].trim().is_empty() => {
                last.end = token.span.end;
            }
            _ => spans.push(token.span.clone()),
        }
    }
    spans
}

fn word(tokens: &[Token], at: usize) -> &str {
    match tokens.get(at) {
        Some(token) if !token.used => &token.word,
        _ => "",
    }
}

/// The endings of "3'te", "5'de", "9'da", "10'ta".
fn locative(suffix: &str) -> bool {
    matches!(suffix, "te" | "de" | "ta" | "da")
}

/// "15:00'ten", "9'dan"
fn ablative(suffix: &str) -> bool {
    matches!(suffix, "ten" | "den" | "tan" | "dan")
}

/// "11'e", "16'ya", "10'a kadar"
fn dative(suffix: &str) -> bool {
    matches!(suffix, "e" | "a" | "ye" | "ya")
}

fn number(word: &str) -> Option<u32> {
    if !word.is_empty() && word.len() <= 4 && word.bytes().all(|b| b.is_ascii_digit()) {
        return word.parse().ok();
    }
    Some(match word {
        "bir" | "one" | "an" => 1,
        "iki" | "two" => 2,
        "uc" | "three" => 3,
        "dort" | "four" => 4,
        "bes" | "five" => 5,
        "alti" | "six" => 6,
        "yedi" | "seven" => 7,
        "sekiz" | "eight" => 8,
        "dokuz" | "nine" => 9,
        "on" | "ten" => 10,
        "on bir" | "eleven" => 11,
        "on iki" | "twelve" => 12,
        "yirmi" | "twenty" => 20,
        "otuz" | "thirty" => 30,
        _ => return None,
    })
}

/// "25", "25th"
fn ordinal(word: &str) -> Option<u32> {
    let plain = ["st", "nd", "rd", "th"].iter().find_map(|end| word.strip_suffix(end));
    number(plain.unwrap_or(word)).filter(|_| word.starts_with(|c: char| c.is_ascii_digit()))
}

/// Looks a word up, and if it is unknown, again without a Turkish case ending:
/// "cumaya", "aralıkta".
fn inflected<T>(word: &str, look_up: impl Fn(&str) -> Option<T>) -> Option<T> {
    look_up(word).or_else(|| {
        ["ya", "ye", "a", "e", "da", "de", "ta", "te"]
            .iter()
            .filter_map(|end| word.strip_suffix(end))
            // "marta", but not "maya" for May or "sune" for Sunday.
            .filter(|stem| stem.len() >= 4)
            .find_map(&look_up)
    })
}

fn weekday(word: &str) -> Option<Weekday> {
    inflected(word, plain_weekday)
}

fn month(word: &str) -> Option<u32> {
    inflected(word, plain_month)
}

fn plain_weekday(word: &str) -> Option<Weekday> {
    Some(match word {
        "pazartesi" | "monday" | "mon" => Weekday::Mon,
        "sali" | "tuesday" | "tue" | "tues" => Weekday::Tue,
        "carsamba" | "wednesday" | "wed" => Weekday::Wed,
        "persembe" | "thursday" | "thu" | "thur" | "thurs" => Weekday::Thu,
        "cuma" | "friday" | "fri" => Weekday::Fri,
        "cumartesi" | "saturday" => Weekday::Sat,
        "pazar" | "sunday" => Weekday::Sun,
        _ => return None,
    })
}

fn plain_month(word: &str) -> Option<u32> {
    Some(match word {
        "ocak" | "january" | "jan" => 1,
        "subat" | "february" | "feb" => 2,
        "mart" | "march" | "mar" => 3,
        "nisan" | "april" | "apr" => 4,
        "mayis" | "may" => 5,
        "haziran" | "june" | "jun" => 6,
        "temmuz" | "july" | "jul" => 7,
        "agustos" | "august" | "aug" => 8,
        "eylul" | "september" | "sep" | "sept" => 9,
        "ekim" | "october" | "oct" => 10,
        "kasim" | "november" | "nov" => 11,
        "aralik" | "december" | "dec" => 12,
        _ => return None,
    })
}

/// Length of a unit of time in minutes.
fn unit(word: &str) -> Option<i64> {
    Some(match word {
        "dk" | "dakika" | "dakikalik" | "min" | "mins" | "minute" | "minutes" | "m" => 1,
        "saat" | "saatlik" | "sa" | "hour" | "hours" | "hr" | "hrs" | "h" => 60,
        "gun" | "gunluk" | "day" | "days" => 24 * 60,
        "hafta" | "haftalik" | "week" | "weeks" => 7 * 24 * 60,
        _ => return None,
    })
}

// ---------------------------------------------------------------- repeats

fn repeats(
    tokens: &[Token],
    at: usize,
    found: &mut Found,
    now: NaiveDateTime,
    _: Options,
) -> usize {
    if found.rrule.is_some() {
        return 0;
    }
    let first = word(tokens, at);
    let second = word(tokens, at + 1);
    let mut set = |rule: String, count: usize| {
        found.rrule = Some(rule);
        count
    };
    match (first, second) {
        ("her" | "every", "gun" | "day") => return set("FREQ=DAILY".into(), 2),
        ("her" | "every", "hafta" | "week") => return set("FREQ=WEEKLY".into(), 2),
        ("her" | "every", "ay" | "month") => return set("FREQ=MONTHLY".into(), 2),
        ("her" | "every", "yil" | "sene" | "year") => return set("FREQ=YEARLY".into(), 2),
        ("daily", _) => return set("FREQ=DAILY".into(), 1),
        ("weekly", _) => return set("FREQ=WEEKLY".into(), 1),
        ("monthly", _) => return set("FREQ=MONTHLY".into(), 1),
        ("every", "weekday") | ("hafta", "ici") => {
            let count =
                if word(tokens, at + 2) == "her" && word(tokens, at + 3) == "gun" { 4 } else { 2 };
            let weekend = matches!(now.weekday(), Weekday::Sat | Weekday::Sun);
            found.date =
                Some(if weekend { upcoming(now.date(), Weekday::Mon) } else { now.date() });
            found.repeat_days =
                vec![Weekday::Mon, Weekday::Tue, Weekday::Wed, Weekday::Thu, Weekday::Fri];
            found.rrule = Some("FREQ=WEEKLY;BYDAY=MO,TU,WE,TH,FR".into());
            return count;
        }
        _ => {}
    }
    if !matches!(first, "her" | "every") {
        return 0;
    }
    // "every mon and wed", "her salı ve perşembe"
    let mut days: Vec<Weekday> = Vec::new();
    let mut count = 1;
    while let Some(day) = short_weekday(word(tokens, at + count)) {
        days.push(day);
        count += 1;
        let joined = matches!(word(tokens, at + count), "ve" | "and" | "&");
        if joined && short_weekday(word(tokens, at + count + 1)).is_some() {
            count += 1;
        }
    }
    if days.is_empty() {
        return 0;
    }
    if word(tokens, at + count) == "gunu" {
        count += 1;
    }
    found.date = days.iter().map(|&day| upcoming(now.date(), day)).min();
    days.sort_by_key(|d| d.num_days_from_monday());
    days.dedup();
    let names: Vec<&str> = days
        .iter()
        .map(|d| ["MO", "TU", "WE", "TH", "FR", "SA", "SU"][d.num_days_from_monday() as usize])
        .collect();
    found.rrule = Some(format!("FREQ=WEEKLY;BYDAY={}", names.join(",")));
    found.repeat_days = days;
    count
}

/// "sat" and "sun" are ordinary words, so they count only next to a hint.
fn short_weekday(word: &str) -> Option<Weekday> {
    weekday(word).or(match word {
        "sat" => Some(Weekday::Sat),
        "sun" => Some(Weekday::Sun),
        _ => None,
    })
}

/// The next such day, today included.
fn upcoming(today: NaiveDate, day: Weekday) -> NaiveDate {
    let ahead = (7 + day.num_days_from_monday() - today.weekday().num_days_from_monday()) % 7;
    today + Duration::days(ahead.into())
}

// ---------------------------------------------------------------- "in 2 hours"

fn relative(
    tokens: &[Token],
    at: usize,
    found: &mut Found,
    now: NaiveDateTime,
    _: Options,
) -> usize {
    if found.date.is_some() || found.instant.is_some() {
        return 0;
    }
    let english = word(tokens, at) == "in";
    let from = at + usize::from(english);
    let Some((minutes, count)) = amount(tokens, from) else { return 0 };
    let turkish = matches!(word(tokens, from + count), "sonra" | "sonraya" | "icinde");
    let count = match (english, turkish) {
        (true, _) => count + 1,
        (false, true) => count + 1,
        (false, false) if matches!(word(tokens, from + count), "later") => count + 1,
        (false, false)
            if word(tokens, from + count) == "from" && word(tokens, from + count + 1) == "now" =>
        {
            count + 2
        }
        _ => return 0,
    };
    if minutes % (24 * 60) == 0 {
        found.date = Some(now.date() + Duration::minutes(minutes));
    } else {
        // Whole minutes; nobody plans in seconds.
        let base = now.with_second(0).and_then(|n| n.with_nanosecond(0)).unwrap_or(now);
        found.instant = Some(base + Duration::minutes(minutes));
    }
    count
}

/// "2 hours", "30dk", "1.5 saat", "yarım saat", "bir buçuk saat", "1 saat 30 dk",
/// "half an hour". Returns minutes and how many words it took.
fn amount(tokens: &[Token], at: usize) -> Option<(i64, usize)> {
    let first = word(tokens, at);
    // "saat 3" is a time, never a length.
    match (first, word(tokens, at + 1), word(tokens, at + 2)) {
        ("yarim", "saat" | "saatlik", _) => return Some((30, 2)),
        ("half", "an", "hour") => return Some((30, 3)),
        ("half", "hour", _) => return Some((30, 2)),
        ("an" | "a", "hour", _) => return Some((60, 2)),
        ("a", next, _) if unit(next).is_some_and(|u| u >= 60) => return Some((unit(next)?, 2)),
        _ => {}
    }
    let (mut minutes, mut count) = if let Some(minutes) = glued_amount(first) {
        (minutes, 1)
    } else {
        let half = word(tokens, at + 1) == "bucuk";
        let of = unit(word(tokens, at + 1 + usize::from(half)))?;
        let value = match number(first) {
            Some(n) => i64::from(n) * of,
            None => decimal(first, of)?,
        };
        (value + if half { of / 2 } else { 0 }, 2 + usize::from(half))
    };
    // "1 saat 30 dk", but not "1 saat 15:00"
    if minutes % 60 == 0
        && minutes < 24 * 60
        && let Some(more) = glued_amount(word(tokens, at + count))
            .filter(|m| *m < 60)
            .map(|m| (m, 1))
            .or_else(|| {
                let n = number(word(tokens, at + count))?;
                (unit(word(tokens, at + count + 1)) == Some(1) && n < 60).then_some((n.into(), 2))
            })
    {
        minutes += more.0;
        count += more.1;
    }
    (minutes > 0).then_some((minutes, count))
}

/// "30dk", "2h", "1h30m", "90min"
fn glued_amount(word: &str) -> Option<i64> {
    let split = word.find(|c: char| !c.is_ascii_digit() && c != '.' && c != ',')?;
    let (value, rest) = word.split_at(split);
    if value.is_empty() {
        return None;
    }
    let end = rest.find(|c: char| c.is_ascii_digit()).unwrap_or(rest.len());
    let of = unit(&rest[..end])?;
    let minutes = match number(value) {
        Some(n) => i64::from(n) * of,
        None => decimal(value, of)?,
    };
    match &rest[end..] {
        "" => Some(minutes),
        more => Some(minutes + glued_amount(more)?),
    }
}

/// "1.5" or "1,5" of a unit, in minutes.
fn decimal(word: &str, of: i64) -> Option<i64> {
    let (whole, part) = word.split_once(['.', ','])?;
    let (whole, tenths) = (number(whole)?, number(part).filter(|_| part.len() == 1)?);
    Some(i64::from(whole) * of + i64::from(tenths) * of / 10)
}

fn lengths(tokens: &[Token], at: usize, found: &mut Found, _: NaiveDateTime, _: Options) -> usize {
    if found.length.is_some() {
        return 0;
    }
    let lead = usize::from(word(tokens, at) == "for");
    let Some((minutes, mut count)) = amount(tokens, at + lead) else { return 0 };
    // "5 days" alone may well be part of the title ("5 day plan"); hours rarely are.
    if minutes >= 24 * 60 && lead == 0 && found.date.is_none() {
        return 0;
    }
    if matches!(word(tokens, at + lead + count), "boyunca" | "surecek" | "long") {
        count += 1;
    }
    found.length = Some(Duration::minutes(minutes));
    lead + count
}

// ---------------------------------------------------------------- dates

fn dates(
    tokens: &[Token],
    at: usize,
    found: &mut Found,
    now: NaiveDateTime,
    options: Options,
) -> usize {
    if found.date.is_some() || found.instant.is_some() {
        return 0;
    }
    let today = now.date();
    let lead = usize::from(matches!(word(tokens, at), "on" | "by" | "from" | "starting"));
    let first = word(tokens, at + lead);
    let second = word(tokens, at + lead + 1);
    let third = word(tokens, at + lead + 2);
    let next_week = today + Duration::days(7 - i64::from(today.weekday().num_days_from_monday()));

    let simple = match (first, second, third) {
        ("obur" | "ertesi", "gun", _) => Some((2, 2)),
        ("day", "after", "tomorrow") => Some((2, 3)),
        ("bugun" | "today", ..) => Some((0, 1)),
        ("yarin" | "tomorrow" | "tmrw" | "tmr", ..) => Some((1, 1)),
        _ => None,
    };
    if let Some((days, count)) = simple {
        found.date = Some(today + Duration::days(days));
        return lead + count;
    }
    match (first, second) {
        ("bu", "aksam")
        | ("bu", "gece")
        | ("bu", "sabah")
        | ("this", "evening" | "morning" | "afternoon") => {
            found.date = Some(today);
            // The part of the day itself is read with the times.
            return lead + 1;
        }
        ("tonight", _) => {
            found.date = Some(today);
            found.part = Some(Part::Evening);
            return lead + 1;
        }
        _ => {}
    }

    // Weekdays, with or without "next".
    let (skip, following) = match (first, second) {
        ("haftaya", _) if weekday(second).is_some() => (1, true),
        ("gelecek" | "onumuzdeki", "hafta") if weekday(third).is_some() => (2, true),
        ("next", _) if short_weekday(second).is_some() => (1, true),
        ("bu" | "this" | "onumuzdeki" | "gelecek", _) if short_weekday(second).is_some() => {
            (1, false)
        }
        ("haftaya", _) => {
            let count = 1 + usize::from(second == "bugun");
            found.date = Some(today + Duration::days(7));
            return lead + count;
        }
        ("next", "week") | ("gelecek" | "onumuzdeki", "hafta") => {
            found.date = Some(next_week);
            return lead + 2;
        }
        _ => (0, false),
    };
    let named = word(tokens, at + lead + skip);
    let hinted = skip > 0
        || lead > 0
        || clock(word(tokens, at + lead + skip + 1)).is_some_and(|c| c.explicit)
        || word(tokens, at + lead + skip + 1) == "at";
    if let Some(day) = if hinted { short_weekday(named) } else { weekday(named) } {
        found.date = Some(if following {
            next_week + Duration::days(day.num_days_from_monday().into())
        } else {
            upcoming(today, day)
        });
        found.could_be_today = !following;
        let more = usize::from(matches!(word(tokens, at + lead + skip + 1), "gunu"));
        return lead + skip + 1 + more;
    }

    if let Some((start, days, count)) = date_range(tokens, at + lead, today) {
        found.date = Some(start);
        found.length = Some(Duration::days(days));
        return lead + count;
    }

    // "25 aralık 2026", "dec 25", "25th of december"
    let year_at = |index: usize| {
        number(word(tokens, index)).filter(|y| (2000..2200).contains(y)).map(|y| y as i32)
    };
    let of = usize::from(second == "of");
    let written = if let (Some(day), Some(month)) =
        (ordinal(first), month(word(tokens, at + lead + 1 + of)))
    {
        Some((day, month, 2 + of))
    } else if let (Some(month), Some(day)) = (month(first), ordinal(second)) {
        // "may 5 people come" is a risk worth taking; "mart 3" is far more common.
        Some((day, month, 2))
    } else {
        None
    };
    if let Some((day, month, count)) = written {
        let year = year_at(at + lead + count);
        if let Some(date) = future_date(today, year, month, day) {
            found.date = Some(date);
            return lead + count + usize::from(year.is_some());
        }
    }

    // "25.12", "25/12/2026", "2026-12-25". A time such as 15.30 is not a month.
    let token = tokens.get(at + lead);
    if let Some((year, month, day)) = numeric_date(first, options.month_first)
        && !token.is_some_and(|t| locative(&t.suffix) && year.is_none())
        && !(at > 0 && matches!(tokens[at - 1].word.as_str(), "saat" | "at"))
        && let Some(date) = future_date(today, year, month, day)
    {
        found.date = Some(date);
        return lead + 1;
    }
    0
}

/// "24-27 july", "july 24-27", "28 temmuz - 3 ağustos". Returns the first day, how many
/// days and how many words.
fn date_range(tokens: &[Token], at: usize, today: NaiveDate) -> Option<(NaiveDate, i64, usize)> {
    let day = |i: usize| ordinal(word(tokens, i)).filter(|d| (1..=31).contains(d));
    let month = |i: usize| month(word(tokens, i));
    let both = |i: usize| {
        let (a, b) = word(tokens, i).split_once('-')?;
        Some((ordinal(a)?, ordinal(b)?)).filter(|(a, b)| a < b && *b <= 31)
    };
    let dash = |i: usize| word(tokens, i) == "-";
    let joined = |i: usize| dash(i) || matches!(word(tokens, i), "to" | "until" | "till");
    let year =
        |i: usize| number(word(tokens, i)).filter(|y| (2000..2200).contains(y)).map(|y| y as i32);
    // "30 december 2026 - 3 january 2027": the first year, and what comes after it.
    let own_year = year(at + 2);
    let then = at + 2 + usize::from(own_year.is_some());

    // First and last day, each with its month, and the number of words.
    let ((from, from_month), (to, to_month), count) =
        if let (Some((a, b)), Some(m), None) = (both(at), month(at + 1), day(at + 2)) {
            // "9-10 dec 25" is an hour on the 25th, which is why nothing may follow.
            ((a, m), (b, m), 2)
        } else if let (Some(m), Some((a, b))) = (month(at), both(at + 1)) {
            ((a, m), (b, m), 2)
        } else if let (Some(a), true, Some(b), Some(m)) =
            (day(at), dash(at + 1), day(at + 2), month(at + 3))
        {
            ((a, m), (b, m), 4)
        } else if let (Some(a), Some(m), true, Some(b), Some(n)) =
            (day(at), month(at + 1), joined(then), day(then + 1), month(then + 2))
        {
            ((a, m), (b, n), then + 3 - at)
        } else if let (Some(m), Some(a), true, Some(n), Some(b)) =
            (month(at), day(at + 1), joined(at + 2), month(at + 3), day(at + 4))
        {
            ((a, m), (b, n), 5)
        } else {
            return None;
        };
    let last_year = year(at + count);
    let start = match (own_year, last_year) {
        (None, Some(last)) if from_month > to_month => {
            NaiveDate::from_ymd_opt(last - 1, from_month, from)?
        }
        (own, last) => future_date(today, own.or(last), from_month, from)?,
    };
    let end = future_date(start, None, to_month, to)?;
    let days = (end - start).num_days() + 1;
    // Half a year is more likely a misreading than a holiday.
    (days <= 180).then_some((start, days, count + usize::from(last_year.is_some())))
}

/// Without a year, the next time that date comes around.
fn future_date(today: NaiveDate, year: Option<i32>, month: u32, day: u32) -> Option<NaiveDate> {
    if let Some(year) = year {
        return NaiveDate::from_ymd_opt(year, month, day);
    }
    // Eight years, because of 29 February.
    (0..=8)
        .filter_map(|ahead| NaiveDate::from_ymd_opt(today.year() + ahead, month, day))
        .find(|date| *date >= today)
}

fn numeric_date(word: &str, month_first: bool) -> Option<(Option<i32>, u32, u32)> {
    let separator = ['.', '/', '-'].into_iter().find(|&c| word.contains(c))?;
    let parts: Vec<&str> = word.split(separator).collect();
    if parts.iter().any(|p| p.is_empty() || !p.bytes().all(|b| b.is_ascii_digit())) {
        return None;
    }
    let value = |i: usize| parts[i].parse::<u32>().ok();
    let year = |i: usize| -> Option<i32> {
        let year: i32 = parts[i].parse().ok()?;
        match parts[i].len() {
            2 => Some(2000 + year),
            4 => Some(year),
            _ => None,
        }
    };
    let (y, a, b) = match parts.len() {
        3 if parts[0].len() == 4 => return Some((Some(year(0)?), value(1)?, value(2)?)),
        3 => (Some(year(2)?), value(0)?, value(1)?),
        // "9-10" is a range of hours.
        2 if separator != '-' => (None, value(0)?, value(1)?),
        _ => return None,
    };
    // Only slashes are ever month first.
    let swap = separator == '/' && ((month_first && a <= 12) || b > 12);
    let (day, month) = if swap { (b, a) } else { (a, b) };
    ((1..=12).contains(&month) && (1..=31).contains(&day)).then_some((y, month, day))
}

// ---------------------------------------------------------------- times

#[derive(Clone, Copy)]
struct Clock {
    hour: u32,
    minute: u32,
    /// am or pm was given.
    half: Option<bool>,
    /// It can only be a time: it had minutes, or am/pm.
    explicit: bool,
}

impl Clock {
    fn time(self, part: Option<Part>) -> Option<NaiveTime> {
        let hour = match (self.half, self.hour) {
            (Some(false), 12) => 0,
            (Some(true), h) if h < 12 => h + 12,
            (Some(_), h) => h,
            (None, h) => match part {
                Some(Part::Morning) => h,
                Some(Part::Noon) if h < 5 => h + 12,
                Some(Part::Afternoon) if h < 12 => h + 12,
                Some(Part::Evening) if (4..12).contains(&h) => h + 12,
                Some(Part::Night) if (7..12).contains(&h) => h + 12,
                Some(Part::Night) if h == 12 => 0,
                Some(_) => h,
                // Nobody has a dentist at three in the morning.
                None if (1..=6).contains(&h) => h + 12,
                None => h,
            },
        };
        // 24:00 is the end of a day.
        NaiveTime::from_hms_opt(if hour == 24 { 0 } else { hour }, self.minute, 0)
    }
}

/// "15:00", "15.30", "3pm", "3:30pm", "15"
fn clock(word: &str) -> Option<Clock> {
    let (body, half) = match word {
        w if w.ends_with("am") => (&w[..w.len() - 2], Some(false)),
        w if w.ends_with("pm") => (&w[..w.len() - 2], Some(true)),
        w => (w, None),
    };
    let (hour, minute, split) = match body.split_once([':', '.']) {
        Some((h, m)) if m.len() == 2 => (h, m.parse().ok()?, true),
        Some(_) => return None,
        None => (body, 0, false),
    };
    if hour.is_empty() || hour.len() > 2 || !hour.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let hour: u32 = hour.parse().ok()?;
    let valid = minute < 60 && if half.is_some() { (1..=12).contains(&hour) } else { hour <= 24 };
    // "05:30" was typed by someone who means the morning.
    let early = split && half.is_none() && body.starts_with('0');
    valid.then_some(Clock {
        hour,
        minute,
        half: half.or(early.then_some(false).filter(|_| hour != 0)),
        explicit: split || half.is_some(),
    })
}

fn part(word: &str) -> Option<Part> {
    Some(match word {
        "sabah" | "sabahleyin" | "sabaha" | "morning" => Part::Morning,
        "ogle" | "oglen" | "ogleyin" => Part::Noon,
        "ogleden" | "afternoon" => Part::Afternoon,
        "aksam" | "aksamustu" | "aksama" | "evening" => Part::Evening,
        "gece" | "geceleyin" | "night" => Part::Night,
        _ => return None,
    })
}

fn times(tokens: &[Token], at: usize, found: &mut Found, _: NaiveDateTime, _: Options) -> usize {
    if found.instant.is_some() {
        return 0;
    }
    let first = word(tokens, at);
    if first == "noon" && found.start.is_none() {
        found.start = NaiveTime::from_hms_opt(12, 0, 0);
        return 1;
    }
    if first == "midnight" && found.start.is_none() {
        found.start = Some(NaiveTime::MIN);
        return 1;
    }

    // "akşam 8'de", "sabah", "in the morning", "öğleden sonra 3"
    if found.part.is_none() && found.start.is_none() {
        let lead = match (first, word(tokens, at + 1)) {
            ("in" | "at", "the") => 2,
            ("at" | "in", _) => 1,
            _ => 0,
        };
        if let Some(named) = part(word(tokens, at + lead)) {
            let mut count = lead + 1;
            if named == Part::Afternoon && word(tokens, at + lead) == "ogleden" {
                if word(tokens, at + lead + 1) == "sonra" {
                    count += 1;
                } else {
                    // "öğleden önce" is before noon.
                    found.part = Some(Part::Morning);
                    return count + usize::from(word(tokens, at + lead + 1) == "once");
                }
            }
            // "akşam yemeği" is a dinner. The word stays in the title when the time is
            // given elsewhere, and a bare "gece" or "akşam" needs a day next to it.
            let clock_next = clock(word(tokens, at + count)).is_some()
                || matches!(word(tokens, at + count), "saat" | "at");
            let after_day = at > 0 && tokens[at - 1].used;
            if clock_next || (after_day && !noun_follows(word(tokens, at + count))) || lead > 0 {
                found.part = Some(named);
                return count;
            }
            return 0;
        }
    }
    // "8 in the evening": the time came first.
    if let (Some(start), Some(named)) = (found.start, part(word(tokens, at + 2)))
        && first == "in"
        && word(tokens, at + 1) == "the"
        && found.part.is_none()
    {
        found.part = Some(named);
        let clock =
            Clock { hour: start.hour() % 12, minute: start.minute(), half: None, explicit: true };
        found.start = clock.time(Some(named));
        return 3;
    }
    if found.start.is_some() {
        return 0;
    }

    let lead = usize::from(matches!(first, "saat" | "at" | "from" | "@" | "around" | "saati"));
    let here = at + lead;
    let raw = word(tokens, here).trim_start_matches('@').to_string();
    let marked = lead > 0 || word(tokens, here).starts_with('@');
    let suffix = tokens.get(here).map(|t| t.suffix.clone()).unwrap_or_default();

    // "3'ü çeyrek geçe", "5'e 10 kala"
    if let Some(hour) = clock(&raw).filter(|c| !c.explicit) {
        let minutes = match word(tokens, here + 1) {
            "ceyrek" => Some(15),
            other => number(other).filter(|m| *m < 60),
        };
        let past = matches!(word(tokens, here + 2), "gece" | "geciyor");
        let to = matches!(word(tokens, here + 2), "kala" | "var");
        if let Some(minutes) = minutes.filter(|_| !suffix.is_empty() && (past || to))
            && let Some(time) = hour.time(found.part)
        {
            let shift = Duration::minutes(if past { minutes.into() } else { -i64::from(minutes) });
            found.start = Some(time.overflowing_add_signed(shift).0);
            return lead + 3;
        }
    }

    // "14:00-15:30", "2-3pm", "9-10"
    if let Some((a, b)) = raw.split_once('-')
        && let (Some(mut a), Some(b)) = (clock(a), clock(b))
        && (a.explicit || b.explicit || marked || found.date.is_some() || !suffix.is_empty())
    {
        return span(&mut a, b, found)
            .map_or(0, |()| lead + 1 + usize::from(word(tokens, here + 1) == "arasi"));
    }

    // "3 pm", "3 buçukta", "8 buçuk"
    let mut count = 1;
    let mut time = clock(&raw);
    if time.is_none() && marked {
        time = number(&raw).filter(|h| *h <= 24).map(|hour| Clock {
            hour,
            minute: 0,
            half: None,
            explicit: false,
        });
    }
    let Some(mut time) = time else { return 0 };
    let mut sure = time.explicit || marked || locative(&suffix) || ablative(&suffix);
    match word(tokens, here + 1) {
        half @ ("am" | "pm") if !time.explicit || time.half.is_none() => {
            time.half = Some(half == "pm");
            sure = true;
            count += 1;
        }
        "bucuk" | "bucukta" if !time.explicit => {
            time.minute = 30;
            // "2 buçuk saat" was a length and is gone by now.
            sure = true;
            count += 1;
        }
        _ => {}
    }
    // "akşam 8" said it already.
    sure |= found.part.is_some() && at > 0 && tokens[at - 1].used;

    // "9 - 10", "from 9 to 10", "9'dan 11'e kadar", "14:00 15:30 arası"
    let joined = matches!(word(tokens, here + count), "-" | "to" | "until" | "till" | "ile");
    let until = here + count + usize::from(joined);
    if let Some(mut end) = clock(word(tokens, until)) {
        let ends = tokens.get(until).is_some_and(|t| dative(&t.suffix));
        if (joined && (sure || end.explicit || found.date.is_some())) || (ablative(&suffix) && ends)
        {
            let mut taken = until + 1;
            if let half @ ("am" | "pm") = word(tokens, taken) {
                end.half = Some(half == "pm");
                taken += 1;
            }
            taken += usize::from(matches!(word(tokens, taken), "kadar" | "arasi" | "arasinda"));
            return span(&mut time, end, found).map_or(0, |()| taken - at);
        }
    }
    if !sure {
        return 0;
    }
    let Some(time) = time.time(found.part) else { return 0 };
    found.start = Some(time);
    lead + count
}

/// "2-3pm": the pm belongs to both. "9-3" crosses noon.
fn span(start: &mut Clock, end: Clock, found: &mut Found) -> Option<()> {
    if start.half.is_none() && !start.explicit && end.half.is_some() {
        start.half = if start.hour <= end.hour || end.hour == 12 { end.half } else { Some(false) };
        if end.half == Some(true) && start.hour == 12 {
            start.half = Some(true);
        }
    }
    let from = start.time(found.part)?;
    let mut to = end.time(found.part)?;
    // "10-11:30" and "11-1": the end is the first such time after the start.
    if to <= from && end.half.is_none() && end.hour < 12 {
        let later = to + Duration::hours(12);
        if later > from {
            to = later;
        }
    }
    found.start = Some(from);
    found.end = Some(to);
    Some(())
}

/// Words that turn a part of the day into a thing: "akşam yemeği", "morning run".
fn noun_follows(word: &str) -> bool {
    matches!(
        word,
        "yemegi"
            | "yemek"
            | "kahvaltisi"
            | "kosusu"
            | "molasi"
            | "toplantisi"
            | "run"
            | "walk"
            | "coffee"
            | "meeting"
            | "standup"
            | "sync"
            | "class"
    )
}

#[cfg(test)]
mod tests;
