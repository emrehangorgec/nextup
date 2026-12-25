//! Google Calendar's API: reading what changed, and changing events.

pub mod auth;

use std::collections::HashMap;
use std::fs;
use std::time::{Duration, Instant};

use chrono::{DateTime, Utc};
use chrono_tz::Tz;
use nextup_core::edit::Edit;
use nextup_core::google::{self, Event, Events, FIELDS, LIST_FIELDS, Listed};
use nextup_core::ics::Calendar;
use nextup_core::quick::Parsed;
use nextup_core::{Occurrence, tz};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use ureq::http;

use crate::config::{InAccount, Paths, Source, write_private};
use crate::sync::{LARGEST, Problem, agent};
use auth::{Accounts, Answer, Keys, SCOPES, query};

/// Goes up when `FIELDS` changes, so that old copies are fetched again.
const FORMAT: u32 = 1;

/// The copy of a calendar on this computer.
#[derive(Default, Serialize, Deserialize)]
struct Copy {
    format: u32,
    zone: String,
    /// Where the server left off.
    token: String,
    events: Events,
}

impl Copy {
    fn load(paths: &Paths, source: &Source) -> Option<Copy> {
        let bytes = fs::read(paths.cached_events(&source.id)).ok()?;
        serde_json::from_slice(&bytes).ok().filter(|copy: &Copy| copy.format == FORMAT)
    }

    fn save(&self, paths: &Paths, source: &Source) {
        // Without the copy the next start is slower and offline shows less, nothing worse.
        let _ = serde_json::to_vec(self)
            .map_err(std::io::Error::other)
            .and_then(|bytes| write_private(&paths.cached_events(&source.id), &bytes));
    }

    fn zone(&self, local: Tz) -> Tz {
        tz::resolve(&self.zone).unwrap_or(local)
    }

    fn calendar(&self, at: &InAccount, local: Tz) -> Calendar {
        google::calendar(&self.events, at.writable, self.zone(local))
    }
}

/// The last known events, without asking anyone.
pub fn load(paths: &Paths, source: &Source, local: Tz) -> Option<Calendar> {
    Some(Copy::load(paths, source)?.calendar(source.google.as_ref()?, local))
}

/// Which event to change.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    pub id: String,
    pub series: Option<String>,
    /// When it starts. For one date of a series, when it was meant to start.
    pub start: DateTime<Utc>,
    /// Every date of the series.
    pub whole: bool,
}

impl Target {
    pub fn of(event: &Occurrence, whole: bool) -> Option<Target> {
        let remote = event.remote.as_ref()?;
        Some(Target {
            id: remote.id.clone(),
            series: remote.series.clone(),
            start: event.start,
            whole,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Change {
    /// With an `id` from `auth::random`.
    Add {
        id: String,
        event: Parsed,
    },
    Edit {
        target: Target,
        edit: Edit,
    },
    Remove {
        target: Target,
    },
}

/// Where to reach Google. Another place in tests.
#[derive(Clone)]
struct Servers {
    token: String,
    revoke: String,
    api: String,
}

impl Servers {
    fn new() -> Servers {
        #[cfg(debug_assertions)]
        if let Ok(test) = std::env::var("NEXTUP_TEST_GOOGLE") {
            return Servers::at(&test);
        }
        Servers {
            token: "https://oauth2.googleapis.com/token".into(),
            revoke: "https://oauth2.googleapis.com/revoke".into(),
            api: "https://www.googleapis.com/calendar/v3".into(),
        }
    }

    #[cfg(debug_assertions)]
    fn at(root: &str) -> Servers {
        Servers {
            token: format!("{root}/token"),
            revoke: format!("{root}/revoke"),
            api: format!("{root}/calendar/v3"),
        }
    }
}

#[derive(Deserialize)]
struct Token {
    access_token: String,
    #[serde(default)]
    expires_in: u64,
    refresh_token: Option<String>,
    #[serde(default)]
    scope: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Page<T> {
    #[serde(default = "Vec::new")]
    items: Vec<T>,
    next_page_token: Option<String>,
    next_sync_token: Option<String>,
    time_zone: Option<String>,
}

pub struct Google {
    agent: ureq::Agent,
    servers: Servers,
    paths: Paths,
    /// Short-lived, so they stay in memory.
    access: HashMap<String, (String, Instant)>,
}

/// Problems carry no detail on purpose: what the libraries and the server say can
/// contain addresses and tokens.
impl Google {
    pub fn new(paths: &Paths) -> Google {
        Google {
            agent: agent(),
            servers: Servers::new(),
            paths: paths.clone(),
            access: HashMap::new(),
        }
    }

    // ------------------------------------------------------------ accounts

    /// Turns the browser's answer into an account and its calendars.
    pub fn sign_in(&mut self, answer: &Answer) -> Result<(String, Vec<Listed>), Problem> {
        let keys = Keys::find(&self.paths).ok_or(Problem::SignedOut)?;
        let token = self.token(&[
            ("grant_type", "authorization_code".into()),
            ("code", answer.code.clone()),
            ("code_verifier", answer.verifier.clone()),
            ("redirect_uri", answer.redirect.clone()),
            ("client_id", keys.id),
            ("client_secret", keys.secret),
        ])?;
        // Google lets people leave out single permissions, and nothing works without both.
        let granted: Vec<&str> = token.scope.split(' ').collect();
        if !SCOPES.iter().all(|scope| granted.contains(scope)) {
            return Err(Problem::PermissionMissing);
        }
        let refresh = token.refresh_token.clone().ok_or(Problem::Refused)?;

        // The account's own calendar is named after its address. Asking for the address
        // itself would take another permission.
        const NEW: &str = "";
        self.keep(NEW, token);
        let list = self.calendars(NEW);
        let access = self.access.remove(NEW);
        let list = list?;
        let account = list.iter().find(|c| c.primary).ok_or(Problem::Refused)?.id.clone();
        self.access.extend(access.map(|access| (account.clone(), access)));
        Accounts::load(&self.paths)
            .set(&self.paths, &account, refresh)
            .map_err(|_| Problem::Disk)?;
        Ok((account, list))
    }

    /// Forgets an account here and tells Google that the token is not needed any more.
    pub fn sign_out(&mut self, account: &str) {
        self.access.remove(account);
        if let Some(token) = Accounts::load(&self.paths).remove(&self.paths, account) {
            let _ = self.agent.post(&self.servers.revoke).send_form([("token", token)]);
        }
    }

    fn keep(&mut self, account: &str, token: Token) {
        // A minute early, so it does not run out on the way.
        let good_for = Duration::from_secs(token.expires_in.saturating_sub(60));
        self.access.insert(account.to_string(), (token.access_token, Instant::now() + good_for));
    }

    fn token(&self, form: &[(&str, String)]) -> Result<Token, Problem> {
        let form = form.iter().map(|(name, value)| (*name, value.as_str()));
        let mut response =
            self.agent.post(&self.servers.token).send_form(form).map_err(|_| Problem::Offline)?;
        let body = response.body_mut().read_to_vec().map_err(|_| Problem::Offline)?;
        match response.status().as_u16() {
            200..=299 => serde_json::from_slice(&body).map_err(|_| Problem::Server(200)),
            status @ (429 | 500..) => Err(Problem::Server(status)),
            // "invalid_grant": taken back, unused for months, or a changed password.
            _ => Err(Problem::SignedOut),
        }
    }

    fn access(&mut self, account: &str) -> Result<String, Problem> {
        if let Some((token, until)) = self.access.get(account)
            && Instant::now() < *until
        {
            return Ok(token.clone());
        }
        let accounts = Accounts::load(&self.paths);
        let refresh = accounts.token(account).ok_or(Problem::SignedOut)?;
        let keys = Keys::find(&self.paths).ok_or(Problem::SignedOut)?;
        let token = self.token(&[
            ("grant_type", "refresh_token".into()),
            ("refresh_token", refresh.into()),
            ("client_id", keys.id),
            ("client_secret", keys.secret),
        ])?;
        let access = token.access_token.clone();
        self.keep(account, token);
        Ok(access)
    }

    // ------------------------------------------------------------ requests

    /// Sends a request and returns the status and the answer. The statuses returned are
    /// success and the ones that say something about the event: 404, 409 and 410.
    fn call(
        &mut self,
        account: &str,
        method: http::Method,
        path: &str,
        parameters: &[(&str, String)],
        body: Option<&Value>,
    ) -> Result<(u16, Vec<u8>), Problem> {
        let url = format!("{}/{path}?{}", self.servers.api, query(parameters));
        for last in [false, true] {
            let access = self.access(account)?;
            let request = http::Request::builder()
                .method(method.clone())
                .uri(&url)
                .header("Authorization", format!("Bearer {access}"));
            let sent = match body {
                Some(body) => request
                    .header("Content-Type", "application/json")
                    .body(body.to_string())
                    .map(|request| self.agent.run(request)),
                None => request.body(()).map(|request| self.agent.run(request)),
            };
            let mut response = sent.map_err(|_| Problem::Refused)?.map_err(|_| Problem::Offline)?;
            let status = response.status().as_u16();
            let answer = response
                .body_mut()
                .with_config()
                .limit(LARGEST)
                .read_to_vec()
                .map_err(|_| Problem::Offline)?;
            match status {
                200..=299 | 404 | 409 | 410 => return Ok((status, answer)),
                // Taken back early. A new one may still be available.
                401 if !last => {
                    self.access.remove(account);
                }
                401 => return Err(Problem::SignedOut),
                403 => return Err(forbidden(&answer)),
                429 | 500.. => return Err(Problem::Server(status)),
                _ => return Err(Problem::Refused),
            }
        }
        Err(Problem::SignedOut)
    }

    pub fn calendars(&mut self, account: &str) -> Result<Vec<Listed>, Problem> {
        let mut all = Vec::new();
        let mut next = None;
        loop {
            let mut parameters = vec![
                ("maxResults", "250".to_string()),
                ("fields", format!("nextPageToken,items({LIST_FIELDS})")),
            ];
            parameters.extend(next.map(|token| ("pageToken", token)));
            let (status, answer) =
                self.call(account, http::Method::GET, "users/me/calendarList", &parameters, None)?;
            let page: Page<Listed> = read(status, &answer)?;
            all.extend(page.items);
            next = page.next_page_token;
            if next.is_none() {
                return Ok(all);
            }
        }
    }

    // ------------------------------------------------------------ events

    /// `None` means nothing changed since the last time.
    pub fn fetch(&mut self, source: &Source, local: Tz) -> Result<Option<Calendar>, Problem> {
        let at = source.google.as_ref().ok_or(Problem::BadAddress)?;
        // A copy without a token is only good for looking at.
        let known = Copy::load(&self.paths, source).filter(|copy| !copy.token.is_empty());
        let mut copy = known.unwrap_or_default();
        let mut changed = copy.token.is_empty();
        let mut next: Option<String> = None;
        loop {
            // Apart from the tokens these have to be the same every time.
            let mut parameters = vec![
                ("maxResults", "2500".to_string()),
                ("maxAttendees", "1".into()),
                ("fields", format!("nextPageToken,nextSyncToken,timeZone,items({FIELDS})")),
            ];
            if !copy.token.is_empty() {
                parameters.push(("syncToken", copy.token.clone()));
            }
            parameters.extend(next.map(|token| ("pageToken", token)));
            let path = events_path(at);
            let (status, answer) =
                self.call(&at.account, http::Method::GET, &path, &parameters, None)?;
            if status == 410 && !copy.token.is_empty() {
                // Too long ago for the server to know what changed.
                copy = Copy::default();
                (changed, next) = (true, None);
                continue;
            }
            let page: Page<Event> = read(status, &answer)?;
            changed |= !page.items.is_empty();
            google::merge(&mut copy.events, page.items);
            if let Some(zone) = page.time_zone {
                changed |= zone != copy.zone;
                copy.zone = zone;
            }
            next = page.next_page_token;
            if next.is_none() {
                copy.token = page.next_sync_token.unwrap_or_default();
                break;
            }
        }
        copy.format = FORMAT;
        copy.save(&self.paths, source);
        Ok(changed.then(|| copy.calendar(at, local)))
    }

    /// Changes an event in Google Calendar and returns the calendar with the change in it.
    pub fn apply(
        &mut self,
        source: &Source,
        change: &Change,
        local: Tz,
    ) -> Result<Calendar, Problem> {
        let at = source.google.as_ref().ok_or(Problem::Refused)?;
        let mut copy = Copy::load(&self.paths, source).unwrap_or_default();
        let result = match change {
            Change::Add { id, event } => {
                let body = google::new_event(id, event, local);
                match self.write(at, http::Method::POST, "", Some(&body))? {
                    // It arrived the first time, only the answer got lost.
                    (409, _) => self.event(at, id)?,
                    (status, answer) => read(status, &answer)?,
                }
            }
            Change::Edit { target, edit } => {
                let zone = copy.zone(local);
                let (id, body) = match &target.series {
                    Some(series) if target.whole => {
                        let first = self.event(at, series)?;
                        let body = google::series_changes(&first, target.start, edit, local)
                            .ok_or(Problem::Refused)?;
                        (series.clone(), body)
                    }
                    _ => {
                        let id = self.find(at, &copy.events, target, zone)?.id;
                        (id, google::changes(edit, local))
                    }
                };
                let (status, answer) = self.write(at, http::Method::PATCH, &id, Some(&body))?;
                read(status, &answer)?
            }
            Change::Remove { target } => {
                let mut event = match &target.series {
                    Some(series) if target.whole => {
                        Event { id: series.clone(), ..Event::default() }
                    }
                    _ => self.find(at, &copy.events, target, copy.zone(local))?,
                };
                // Already gone is as good as deleted.
                self.write(at, http::Method::DELETE, &event.id, None)?;
                event.status = "cancelled".into();
                event
            }
        };
        google::merge(&mut copy.events, vec![result]);
        copy.format = FORMAT;
        copy.save(&self.paths, source);
        Ok(copy.calendar(at, local))
    }

    fn event(&mut self, at: &InAccount, id: &str) -> Result<Event, Problem> {
        let parameters = [("maxAttendees", "1".to_string()), ("fields", FIELDS.to_string())];
        let path = format!("{}/{}", events_path(at), encoded(id));
        let (status, answer) =
            self.call(&at.account, http::Method::GET, &path, &parameters, None)?;
        read(status, &answer)
    }

    /// The event itself, or the one date of a series.
    fn find(
        &mut self,
        at: &InAccount,
        known: &Events,
        target: &Target,
        zone: Tz,
    ) -> Result<Event, Problem> {
        let series = match &target.series {
            Some(series) if *series == target.id => series,
            _ => {
                let known = known.get(&target.id).cloned();
                return Ok(
                    known.unwrap_or_else(|| Event { id: target.id.clone(), ..Event::default() })
                );
            }
        };
        if let Some(event) = google::changed_date(known, series, target.start, zone) {
            return Ok(event.clone());
        }
        let [from, to] = google::around(target.start);
        let parameters = [
            ("timeMin", from),
            ("timeMax", to),
            ("maxAttendees", "1".into()),
            ("fields", format!("items({FIELDS})")),
        ];
        let path = format!("{}/{}/instances", events_path(at), encoded(series));
        let (status, answer) =
            self.call(&at.account, http::Method::GET, &path, &parameters, None)?;
        let page: Page<Event> = read(status, &answer)?;
        page.items.into_iter().find(|e| e.is_at(target.start, zone)).ok_or(Problem::Gone)
    }

    fn write(
        &mut self,
        at: &InAccount,
        method: http::Method,
        id: &str,
        body: Option<&Value>,
    ) -> Result<(u16, Vec<u8>), Problem> {
        let mut path = events_path(at);
        if !id.is_empty() {
            path = format!("{path}/{}", encoded(id));
        }
        let mut parameters = vec![("sendUpdates", "all".to_string())];
        if body.is_some() {
            parameters.push(("maxAttendees", "1".into()));
            parameters.push(("fields", FIELDS.into()));
        }
        self.call(&at.account, method, &path, &parameters, body)
    }
}

fn encoded(text: &str) -> String {
    let mut out = String::new();
    google::encode(text, &mut out);
    out
}

fn events_path(at: &InAccount) -> String {
    format!("calendars/{}/events", encoded(&at.calendar))
}

fn read<T: serde::de::DeserializeOwned>(status: u16, answer: &[u8]) -> Result<T, Problem> {
    match status {
        200..=299 => serde_json::from_slice(answer).map_err(|_| Problem::Server(status)),
        _ => Err(Problem::Gone),
    }
}

/// 403 stands for very different things.
fn forbidden(answer: &[u8]) -> Problem {
    let answer: Value = serde_json::from_slice(answer).unwrap_or(json!({}));
    match answer["error"]["errors"][0]["reason"].as_str().unwrap_or_default() {
        "rateLimitExceeded"
        | "userRateLimitExceeded"
        | "quotaExceeded"
        | "dailyLimitExceeded"
        | "calendarUsageLimitsExceeded" => Problem::Server(403),
        "accessNotConfigured" => Problem::NotSetUp,
        "insufficientPermissions" => Problem::PermissionMissing,
        _ => Problem::Refused,
    }
}

#[cfg(test)]
mod tests;
