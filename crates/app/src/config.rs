//! Settings, and where files live.

use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use directories::ProjectDirs;
use nextup_core::google::Listed;
use nextup_core::lang::Lang;
use serde::{Deserialize, Serialize};

use crate::google::auth::decode;

/// The calendar kept on this computer. It always exists.
pub const LOCAL: &str = "local";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Source {
    pub id: String,
    pub name: String,
    /// Address of an iCalendar feed. For Google this is the "secret address", which works
    /// like a password, so it must never reach a log or an error message.
    pub url: String,
    pub color: usize,
    #[serde(default)]
    pub hidden: bool,
    /// Set for calendars of a signed-in account, which have no `url`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub google: Option<InAccount>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct InAccount {
    /// The address of the account.
    pub account: String,
    /// Google's name for the calendar.
    pub calendar: String,
    pub writable: bool,
    pub primary: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Theme {
    #[default]
    System,
    Light,
    Dark,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum View {
    Day,
    #[default]
    Week,
    Month,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SaveTo {
    /// Google's own page in the browser, which works without signing in.
    Google,
    Local,
    /// A calendar of a signed-in account, by the `id` of its `Source`.
    Calendar(String),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub calendars: Vec<Source>,
    pub lang: Option<Lang>,
    pub theme: Theme,
    pub view: View,
    pub week_starts_sunday: bool,
    /// Minutes before an event. `None` turns reminders off.
    pub remind: Option<i64>,
    pub shortcut: String,
    pub open_at_login: bool,
    /// Where Enter puts a new event. Until chosen: Google once a Google calendar is
    /// connected, this computer before that.
    pub save_to: Option<SaveTo>,
    pub local_hidden: bool,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            calendars: Vec::new(),
            lang: None,
            theme: Theme::System,
            view: View::Week,
            week_starts_sunday: false,
            remind: Some(5),
            shortcut: "Alt+Shift+C".into(),
            open_at_login: false,
            save_to: None,
            local_hidden: false,
        }
    }
}

impl Config {
    pub fn lang(&self) -> Lang {
        self.lang
            .unwrap_or_else(|| Lang::from_locale(&sys_locale::get_locale().unwrap_or_default()))
    }

    pub fn save_to(&self) -> SaveTo {
        match &self.save_to {
            Some(SaveTo::Local) => SaveTo::Local,
            Some(SaveTo::Calendar(id)) if self.writable().any(|c| c.id == *id) => {
                SaveTo::Calendar(id.clone())
            }
            Some(SaveTo::Google) => self.google(),
            _ if self
                .calendars
                .iter()
                .any(|c| c.google.is_some() || c.url.contains("calendar.google.com/")) =>
            {
                self.google()
            }
            _ => SaveTo::Local,
        }
    }

    /// The best way to put something in Google Calendar.
    pub fn google(&self) -> SaveTo {
        let primary = self.writable().find(|c| c.google.as_ref().is_some_and(|g| g.primary));
        primary.map_or(SaveTo::Google, |c| SaveTo::Calendar(c.id.clone()))
    }

    /// Calendars nextup can add events to directly.
    pub fn writable(&self) -> impl Iterator<Item = &Source> {
        self.calendars.iter().filter(|c| c.google.as_ref().is_some_and(|g| g.writable))
    }

    pub fn source(&self, id: &str) -> Option<&Source> {
        self.calendars.iter().find(|c| c.id == id)
    }

    /// Makes the calendars of a signed-in account look like `list`. Returns whether
    /// anything changed, and which calendars are gone.
    pub fn adopt(
        &mut self,
        account: &str,
        list: &[Listed],
        color: impl Fn([u8; 3]) -> usize,
    ) -> (bool, Vec<String>) {
        let before = self.calendars.clone();
        let of_account = |source: &Source| {
            source.google.as_ref().filter(|g| g.account == account).map(|g| g.calendar.clone())
        };
        let mut list: Vec<&Listed> = list.iter().filter(|c| c.readable()).collect();
        list.sort_by_key(|c| !c.primary);
        for listed in &list {
            let google = Some(InAccount {
                account: account.to_string(),
                calendar: listed.id.clone(),
                writable: listed.writable(),
                primary: listed.primary,
            });
            let name = listed.name().to_string();
            let known = |source: &&mut Source| match of_account(source) {
                Some(id) => id == listed.id,
                // The secret address has done its work.
                None => secret_address_of(&source.url)
                    .is_some_and(|id| id.eq_ignore_ascii_case(&listed.id)),
            };
            if let Some(source) = self.calendars.iter_mut().find(known) {
                source.url.clear();
                (source.name, source.google) = (name, google);
            } else {
                self.calendars.push(Source {
                    id: new_id(),
                    name,
                    url: String::new(),
                    color: listed.color().map_or(self.calendars.len(), &color),
                    hidden: !listed.selected && !listed.primary,
                    google,
                });
            }
        }
        self.calendars.retain(|source| {
            of_account(source).is_none_or(|id| list.iter().any(|listed| listed.id == id))
        });
        let kept = |source: &&Source| self.calendars.iter().any(|c| c.id == source.id);
        let gone = before.iter().filter(|c| !kept(c)).map(|c| c.id.clone()).collect();
        (before != self.calendars, gone)
    }

    /// The signed-in accounts, in the order they were added.
    pub fn accounts(&self) -> Vec<String> {
        let mut accounts: Vec<String> = Vec::new();
        for google in self.calendars.iter().filter_map(|c| c.google.as_ref()) {
            if !accounts.contains(&google.account) {
                accounts.push(google.account.clone());
            }
        }
        accounts
    }
}

/// The calendar a secret address belongs to:
/// `https://calendar.google.com/calendar/ical/me%40gmail.com/private-…/basic.ics`
fn secret_address_of(url: &str) -> Option<String> {
    let (_, path) = url.split_once("calendar.google.com/calendar/ical/")?;
    Some(decode(path.split('/').next()?))
}

/// Month first is an American habit.
pub fn month_first() -> bool {
    sys_locale::get_locale().is_some_and(|l| l.eq_ignore_ascii_case("en-us") || l == "en_US")
}

#[derive(Clone, Debug)]
pub struct Paths {
    config: PathBuf,
    data: PathBuf,
    cache: PathBuf,
}

impl Paths {
    /// Everything in one folder.
    pub fn at(root: PathBuf) -> Paths {
        Paths { config: root.clone(), data: root.clone(), cache: root.join("cache") }
    }

    pub fn new() -> io::Result<Paths> {
        // Lets tests, and people who want two separate setups, choose a folder.
        let paths = if let Some(root) = std::env::var_os("NEXTUP_HOME").filter(|r| !r.is_empty()) {
            Paths::at(root.into())
        } else {
            let dirs = ProjectDirs::from("", "", "nextup")
                .ok_or_else(|| io::Error::other("no home directory"))?;
            Paths {
                config: dirs.config_dir().into(),
                data: dirs.data_dir().into(),
                cache: dirs.cache_dir().into(),
            }
        };
        for dir in [&paths.config, &paths.data, &paths.cache] {
            private_dir(dir)?;
        }
        Ok(paths)
    }

    pub fn config(&self) -> PathBuf {
        self.config.join("config.json")
    }

    pub fn local_calendar(&self) -> PathBuf {
        self.data.join("local.ics")
    }

    pub fn instance(&self) -> PathBuf {
        self.data.join("instance")
    }

    /// The last good copy of a calendar.
    pub fn cached(&self, id: &str) -> PathBuf {
        self.cache.join(format!("{id}.ics"))
    }

    /// The same for a calendar of a signed-in account.
    pub fn cached_events(&self, id: &str) -> PathBuf {
        self.cache.join(format!("{id}.json"))
    }

    /// The tokens of signed-in accounts.
    pub fn accounts(&self) -> PathBuf {
        self.data.join("google.json")
    }

    /// For people who build nextup themselves. See CONTRIBUTING.md.
    pub fn google_client(&self) -> PathBuf {
        self.config.join("google-client.json")
    }

    pub fn load(&self) -> io::Result<Config> {
        match fs::read(self.config()) {
            Ok(bytes) => serde_json::from_slice(&bytes)
                .map_err(|e| io::Error::other(format!("{}: {e}", self.config().display()))),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Config::default()),
            Err(e) => Err(e),
        }
    }

    pub fn save(&self, config: &Config) -> io::Result<()> {
        write_private(&self.config(), &serde_json::to_vec_pretty(config)?)
    }
}

fn private_dir(dir: &Path) -> io::Result<()> {
    fs::create_dir_all(dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

/// Replaces a file in one step, readable by the owner only. A crash halfway leaves the
/// old file in place.
pub fn write_private(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let temporary = path.with_extension(format!("tmp{}", std::process::id()));
    let mut options = fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let result = options.open(&temporary).and_then(|mut file| {
        file.write_all(bytes)?;
        file.sync_all()
    });
    result.and_then(|()| fs::rename(&temporary, path)).inspect_err(|_| {
        let _ = fs::remove_file(&temporary);
    })
}

/// An identifier that has not been used before on this computer.
pub fn new_id() -> String {
    use std::sync::atomic::{AtomicU32, Ordering};
    static COUNT: AtomicU32 = AtomicU32::new(0);
    let now = chrono::Utc::now().timestamp_nanos_opt().unwrap_or_default();
    format!("{now:x}{:x}{:x}", std::process::id(), COUNT.fetch_add(1, Ordering::Relaxed))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_and_missing_settings_are_fine() {
        let config: Config =
            serde_json::from_str(r#"{"remind":null,"from_the_future":1}"#).unwrap();
        assert_eq!(config.remind, None);
        assert_eq!(config.shortcut, Config::default().shortcut);
    }

    #[test]
    fn google_becomes_the_default_once_connected() {
        let mut config = Config::default();
        assert_eq!(config.save_to(), SaveTo::Local);
        config.calendars.push(Source {
            id: "a".into(),
            name: "Work".into(),
            url: "https://calendar.google.com/calendar/ical/x/private-y/basic.ics".into(),
            color: 0,
            hidden: false,
            google: None,
        });
        assert_eq!(config.save_to(), SaveTo::Google);

        // Signing in replaces the browser, whatever was chosen before.
        let calendar = |id: &str, primary: bool, writable: bool| Source {
            id: id.into(),
            name: id.into(),
            url: String::new(),
            color: 0,
            hidden: false,
            google: Some(InAccount {
                account: "me@example.com".into(),
                calendar: id.into(),
                writable,
                primary,
            }),
        };
        config.calendars.push(calendar("holidays", false, false));
        config.calendars.push(calendar("team", false, true));
        assert_eq!(config.save_to(), SaveTo::Google);
        config.calendars.push(calendar("me", true, true));
        let me = SaveTo::Calendar("me".into());
        assert_eq!(config.save_to(), me);
        config.save_to = Some(SaveTo::Google);
        assert_eq!(config.save_to(), me);
        config.save_to = Some(SaveTo::Calendar("team".into()));
        assert_eq!(config.save_to(), SaveTo::Calendar("team".into()));
        assert_eq!(config.accounts(), ["me@example.com"]);
        let kept = serde_json::to_string(&config).unwrap();
        assert_eq!(serde_json::from_str::<Config>(&kept).unwrap(), config);

        // A calendar that is gone or read-only now cannot be the place.
        config.save_to = Some(SaveTo::Calendar("holidays".into()));
        assert_eq!(config.save_to(), me);
        config.save_to = Some(SaveTo::Local);
        assert_eq!(config.save_to(), SaveTo::Local);
    }

    #[test]
    fn signing_in_brings_the_calendars_of_the_account() {
        let listed = |id: &str, role: &str| Listed {
            id: id.into(),
            summary: format!("Name of {id}"),
            access_role: role.into(),
            background_color: "#ff0000".into(),
            ..Listed::default()
        };
        let mut config = Config::default();
        let secret =
            "https://calendar.google.com/calendar/ical/me%40example.com/private-x/basic.ics";
        let feed = |id: &str, url: &str| Source {
            id: id.into(),
            name: "Mine".into(),
            url: url.into(),
            color: 7,
            hidden: false,
            google: None,
        };
        config.calendars.push(feed("old", secret));
        config.calendars.push(feed("football", "https://example.com/football.ics"));

        let holidays = Listed { selected: false, ..listed("holidays", "reader") };
        let me = Listed { primary: true, selected: true, ..listed("me@example.com", "owner") };
        let busy = listed("boss", "freeBusyReader");
        let mut list = vec![holidays, me, busy];
        assert_eq!(config.adopt("me@example.com", &list, |_| 3), (true, vec![]));
        assert_eq!(config.adopt("me@example.com", &list, |_| 3), (false, vec![]));

        // The secret address is gone; its color and place stay.
        assert_eq!(config.calendars.len(), 3);
        let mine = &config.calendars[0];
        assert_eq!((mine.id.as_str(), mine.url.as_str(), mine.color), ("old", "", 7));
        assert_eq!(mine.name, "Name of me@example.com");
        assert_eq!(config.save_to(), SaveTo::Calendar("old".into()));
        assert_eq!((config.calendars[2].color, config.calendars[2].hidden), (3, true));

        // Another account does not touch the first one.
        let id = config.calendars[2].id.clone();
        config.adopt("work@example.com", &[listed("holidays", "reader")], |_| 0);
        assert_eq!(config.calendars.len(), 4);
        list.remove(0);
        list[0].summary = "Renamed".into();
        assert_eq!(config.adopt("me@example.com", &list, |_| 3), (true, vec![id]));
        assert_eq!(config.calendars[0].name, "Renamed");
        assert_eq!(config.accounts(), ["me@example.com", "work@example.com"]);
    }

    #[cfg(unix)]
    #[test]
    fn files_with_secrets_are_private() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(new_id());
        private_dir(&dir).unwrap();
        let path = dir.join("config.json");
        write_private(&path, b"one").unwrap();
        write_private(&path, b"two").unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"two");
        assert_eq!(fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
        fs::remove_dir_all(dir).unwrap();
    }
}
