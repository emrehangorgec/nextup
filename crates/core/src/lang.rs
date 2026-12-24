//! Languages, and the few phrases about time that need grammar rather than a lookup.

use chrono::{Datelike, NaiveDate, Weekday};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Lang {
    #[default]
    En,
    Tr,
}

impl Lang {
    /// From a locale such as `tr_TR.UTF-8`.
    pub fn from_locale(locale: &str) -> Lang {
        if locale.to_ascii_lowercase().starts_with("tr") { Lang::Tr } else { Lang::En }
    }

    /// "in 12 min", "12 dk sonra"
    pub fn starts_in(self, minutes: i64) -> String {
        match self {
            _ if minutes <= 0 => self.now().to_string(),
            Lang::En => format!("in {}", self.length(minutes)),
            Lang::Tr => format!("{} sonra", self.length(minutes)),
        }
    }

    /// "8 min left", "8 dk kaldı"
    pub fn time_left(self, minutes: i64) -> String {
        match self {
            Lang::En => format!("{} left", self.length(minutes)),
            Lang::Tr => format!("{} kaldı", self.length(minutes)),
        }
    }

    /// "1 h 5 min", "1 sa 5 dk"
    pub fn length(self, minutes: i64) -> String {
        let (hour, minute, day) = match self {
            Lang::En => ("h", "min", "d"),
            Lang::Tr => ("sa", "dk", "gün"),
        };
        let minutes = minutes.max(0);
        match (minutes / 60, minutes % 60) {
            (0, m) => format!("{m} {minute}"),
            (h, _) if h >= 48 => format!("{} {day}", h / 24),
            (h, 0) => format!("{h} {hour}"),
            (h, m) => format!("{h} {hour} {m} {minute}"),
        }
    }

    pub fn now(self) -> &'static str {
        match self {
            Lang::En => "now",
            Lang::Tr => "şimdi",
        }
    }

    pub fn month(self, month: u32) -> &'static str {
        let names = match self {
            Lang::En => [
                "January",
                "February",
                "March",
                "April",
                "May",
                "June",
                "July",
                "August",
                "September",
                "October",
                "November",
                "December",
            ],
            Lang::Tr => [
                "Ocak", "Şubat", "Mart", "Nisan", "Mayıs", "Haziran", "Temmuz", "Ağustos", "Eylül",
                "Ekim", "Kasım", "Aralık",
            ],
        };
        names[(month.clamp(1, 12) - 1) as usize]
    }

    pub fn month_short(self, month: u32) -> &'static str {
        let names = match self {
            Lang::En => {
                ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"]
            }
            Lang::Tr => {
                ["Oca", "Şub", "Mar", "Nis", "May", "Haz", "Tem", "Ağu", "Eyl", "Eki", "Kas", "Ara"]
            }
        };
        names[(month.clamp(1, 12) - 1) as usize]
    }

    pub fn weekday(self, day: Weekday) -> &'static str {
        let names = match self {
            Lang::En => {
                ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"]
            }
            Lang::Tr => ["Pazartesi", "Salı", "Çarşamba", "Perşembe", "Cuma", "Cumartesi", "Pazar"],
        };
        names[day.num_days_from_monday() as usize]
    }

    pub fn weekday_short(self, day: Weekday) -> &'static str {
        let names = match self {
            Lang::En => ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"],
            Lang::Tr => ["Pzt", "Sal", "Çar", "Per", "Cum", "Cmt", "Paz"],
        };
        names[day.num_days_from_monday() as usize]
    }

    /// "Fri, 25 Dec", "25 Ara Cum"
    pub fn date(self, date: NaiveDate) -> String {
        let (day, month) = (date.day(), self.month_short(date.month()));
        match self {
            Lang::En => format!("{}, {day} {month}", self.weekday_short(date.weekday())),
            Lang::Tr => format!("{day} {month} {}", self.weekday_short(date.weekday())),
        }
    }

    /// "today", "tomorrow", or the date.
    pub fn day(self, date: NaiveDate, today: NaiveDate) -> String {
        match ((date - today).num_days(), self) {
            (0, Lang::En) => "Today".into(),
            (0, Lang::Tr) => "Bugün".into(),
            (1, Lang::En) => "Tomorrow".into(),
            (1, Lang::Tr) => "Yarın".into(),
            _ => self.date(date),
        }
    }

    /// Makes the first letter a capital. Turkish has two letters i.
    pub fn capitalize(self, text: &str) -> String {
        let mut chars = text.chars();
        match chars.next() {
            Some('i') if self == Lang::Tr => format!("İ{}", chars.as_str()),
            Some(first) => first.to_uppercase().chain(chars).collect(),
            None => String::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lengths_read_naturally() {
        assert_eq!(Lang::En.starts_in(12), "in 12 min");
        assert_eq!(Lang::Tr.starts_in(65), "1 sa 5 dk sonra");
        assert_eq!(Lang::Tr.starts_in(0), "şimdi");
        assert_eq!(Lang::En.length(120), "2 h");
        assert_eq!(Lang::Tr.length(3 * 24 * 60 + 5), "3 gün");
        assert_eq!(Lang::En.time_left(8), "8 min left");
    }

    #[test]
    fn turkish_capital_i() {
        assert_eq!(Lang::Tr.capitalize("istanbul"), "İstanbul");
        assert_eq!(Lang::Tr.capitalize("ışık"), "Işık");
        assert_eq!(Lang::En.capitalize("inbox"), "Inbox");
        assert_eq!(Lang::Tr.capitalize(""), "");
    }

    #[test]
    fn locale_names() {
        assert_eq!(Lang::from_locale("tr_TR.UTF-8"), Lang::Tr);
        assert_eq!(Lang::from_locale("en-GB"), Lang::En);
        assert_eq!(Lang::from_locale(""), Lang::En);
    }
}
