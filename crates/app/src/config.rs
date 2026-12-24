//! Settings, and where files live.

use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use directories::ProjectDirs;
use nextup_core::lang::Lang;
use serde::{Deserialize, Serialize};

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

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SaveTo {
    Google,
    Local,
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
        self.save_to.unwrap_or_else(|| {
            if self.calendars.iter().any(|c| c.url.contains("calendar.google.com/")) {
                SaveTo::Google
            } else {
                SaveTo::Local
            }
        })
    }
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
        });
        assert_eq!(config.save_to(), SaveTo::Google);
        config.save_to = Some(SaveTo::Local);
        assert_eq!(config.save_to(), SaveTo::Local);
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
