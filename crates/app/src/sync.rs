//! Fetching calendars in the background, and sending changes.

use std::collections::{HashMap, VecDeque};
use std::fs;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, TryRecvError};
use std::time::{Duration, Instant};

use chrono_tz::Tz;
use nextup_core::google::Listed;
use nextup_core::ics::Calendar;

use crate::config::{Paths, Source, write_private};
use crate::google::auth::{Answer, Refusal};
use crate::google::{Change, Google};
use crate::store::local_zone;

const EVERY: Duration = Duration::from_secs(5 * 60);
/// Twenty years of a busy life is a few megabytes.
pub const LARGEST: u64 = 64 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Problem {
    /// Anything between here and the server.
    Offline,
    /// The address is wrong or was reset (401, 403, 404, 410).
    NotFound,
    /// The server is having trouble.
    Server(u16),
    /// Something came back, but not a calendar.
    NotACalendar,
    BadAddress,
    /// Google wants the account's owner to sign in again.
    SignedOut,
    /// Not everything nextup needs was allowed.
    PermissionMissing,
    /// Google does not allow this change.
    Refused,
    /// The event or the calendar does not exist any more.
    Gone,
    /// Whoever built this copy has not turned on the calendar API for it.
    NotSetUp,
    /// The sign-in could not be saved.
    Disk,
}

pub enum Command {
    Sources(Vec<Source>),
    Now,
    /// The browser came back from Google's page.
    SignIn(Result<Answer, Refusal>),
    SignOut(String),
    /// `ticket` comes back in the report.
    Change {
        ticket: u64,
        source: Source,
        change: Box<Change>,
    },
}

pub enum Report {
    Started,
    Loaded {
        id: String,
        calendar: Calendar,
    },
    Unchanged {
        id: String,
    },
    /// `id` is a calendar, or an account whose calendars cannot be reached.
    Failed {
        id: String,
        problem: Problem,
    },
    Finished,
    /// The account and its calendars. `Err(None)` when nobody came back.
    SignedIn(Result<(String, Vec<Listed>), Option<Problem>>),
    /// What the account's list of calendars looks like now.
    Calendars {
        account: String,
        list: Vec<Listed>,
    },
    Changed {
        ticket: u64,
        id: String,
        result: Result<Calendar, Problem>,
    },
}

enum Job {
    List(String),
    Fetch(Source),
}

/// Runs until the command channel closes. `notify` is called after every report.
pub fn run(paths: Paths, commands: Receiver<Command>, reports: Sender<Report>, notify: impl Fn()) {
    let send = |report| {
        let _ = reports.send(report);
        notify();
    };
    let mut client = Client::new(&paths);
    let mut sources: Vec<Source> = Vec::new();
    let mut jobs: VecDeque<Job> = VecDeque::new();
    let mut next = Instant::now() + EVERY;
    loop {
        // Commands go first. A change should not wait for ten calendars to be fetched.
        let command = if jobs.is_empty() {
            match commands.recv_timeout(next.saturating_duration_since(Instant::now())) {
                Ok(command) => Some(command),
                Err(RecvTimeoutError::Timeout) => Some(Command::Now),
                Err(RecvTimeoutError::Disconnected) => return,
            }
        } else {
            match commands.try_recv() {
                Ok(command) => Some(command),
                Err(TryRecvError::Empty) => None,
                Err(TryRecvError::Disconnected) => return,
            }
        };
        // Asked every time, because laptops travel.
        let zone = local_zone();
        match command {
            Some(command @ (Command::Sources(_) | Command::Now)) => {
                if let Command::Sources(new) = command {
                    sources = new;
                }
                next = Instant::now() + EVERY;
                jobs = round(&sources);
                if !jobs.is_empty() {
                    send(Report::Started);
                }
            }
            Some(Command::SignIn(answer)) => send(Report::SignedIn(match answer {
                Ok(answer) => client.google.sign_in(&answer).map_err(Some),
                Err(Refusal::Denied) => Err(Some(Problem::PermissionMissing)),
                Err(Refusal::GaveUp) => Err(None),
            })),
            Some(Command::SignOut(account)) => client.google.sign_out(&account),
            Some(Command::Change { ticket, source, change }) => {
                let result = client.google.apply(&source, &change, zone);
                let worked = result.is_ok();
                send(Report::Changed { ticket, id: source.id.clone(), result });
                if worked {
                    // Changing a series can change more than the event that was sent.
                    jobs.push_front(Job::Fetch(source));
                }
            }
            None => {
                match jobs.pop_front() {
                    Some(Job::List(account)) => match client.google.calendars(&account) {
                        Ok(list) => send(Report::Calendars { account, list }),
                        Err(problem) => {
                            jobs.retain(|job| !job.belongs_to(&account));
                            send(Report::Failed { id: account, problem });
                        }
                    },
                    Some(Job::Fetch(source)) => {
                        let result = client.fetch(&paths, &source, zone);
                        let id = source.id;
                        send(match result {
                            Ok(Some(calendar)) => Report::Loaded { id, calendar },
                            Ok(None) => Report::Unchanged { id },
                            Err(problem) => Report::Failed { id, problem },
                        });
                    }
                    None => {}
                }
                if jobs.is_empty() {
                    send(Report::Finished);
                }
            }
        }
    }
}

impl Job {
    fn belongs_to(&self, account: &str) -> bool {
        let Job::Fetch(source) = self else { return false };
        source.google.as_ref().is_some_and(|g| g.account == account)
    }
}

/// Everything to look at. Each account's list of calendars comes before its calendars,
/// so that an account that cannot be reached is asked only once.
fn round(sources: &[Source]) -> VecDeque<Job> {
    let mut jobs = VecDeque::new();
    let mut accounts = Vec::new();
    for source in sources {
        if let Some(google) = &source.google {
            if !accounts.contains(&&google.account) {
                accounts.push(&google.account);
                jobs.push_back(Job::List(google.account.clone()));
            }
            // People follow dozens of calendars and look at five.
            if source.hidden {
                continue;
            }
        }
        jobs.push_back(Job::Fetch(source.clone()));
    }
    jobs
}

/// What every connection has in common.
pub fn agent() -> ureq::Agent {
    // The other provider needs a C toolchain with CMake on every system.
    // Fails only if one is installed already, which is just as good.
    #[allow(deprecated, reason = "deprecated for lacking post-quantum key exchange")]
    let _ = rustls::crypto::ring::default_provider().install_default();
    let tls = ureq::tls::TlsConfig::builder()
        .provider(ureq::tls::TlsProvider::Rustls)
        // Company networks often have certificates of their own.
        .root_certs(ureq::tls::RootCerts::PlatformVerifier)
        .build();
    ureq::Agent::config_builder()
        .tls_config(tls)
        .timeout_global(Some(Duration::from_secs(60)))
        .timeout_connect(Some(Duration::from_secs(15)))
        .http_status_as_error(false)
        .user_agent(concat!("nextup/", env!("CARGO_PKG_VERSION")))
        .build()
        .into()
}

pub struct Client {
    agent: ureq::Agent,
    /// What the server said identifies the version we have.
    tags: HashMap<String, (Option<String>, Option<String>)>,
    pub google: Google,
}

impl Client {
    pub fn new(paths: &Paths) -> Client {
        Client { agent: agent(), tags: HashMap::new(), google: Google::new(paths) }
    }

    /// `None` means nothing changed since the last fetch.
    ///
    /// Problems carry no detail on purpose. The library's messages can contain the
    /// address, and the address is a secret.
    pub fn fetch(
        &mut self,
        paths: &Paths,
        source: &Source,
        zone: Tz,
    ) -> Result<Option<Calendar>, Problem> {
        if source.google.is_some() {
            return self.google.fetch(source, zone);
        }
        let url = address(&source.url).ok_or(Problem::BadAddress)?;
        let mut request = self.agent.get(&url).header("Accept", "text/calendar, */*;q=0.1");
        if let Some((etag, modified)) = self.tags.get(&source.id) {
            if let Some(etag) = etag {
                request = request.header("If-None-Match", etag);
            }
            if let Some(modified) = modified {
                request = request.header("If-Modified-Since", modified);
            }
        }
        let mut response = request.call().map_err(|e| match e {
            ureq::Error::BadUri(_) | ureq::Error::Http(_) => Problem::BadAddress,
            _ => Problem::Offline,
        })?;
        match response.status().as_u16() {
            200..=299 => {}
            304 => return Ok(None),
            401 | 403 | 404 | 410 => return Err(Problem::NotFound),
            status => return Err(Problem::Server(status)),
        }
        let header = |name: &str| {
            response.headers().get(name).and_then(|v| v.to_str().ok()).map(str::to_string)
        };
        let tags = (header("etag"), header("last-modified"));
        let bytes = response
            .body_mut()
            .with_config()
            .limit(LARGEST)
            .read_to_vec()
            .map_err(|_| Problem::Offline)?;

        // Many servers send neither tag. Comparing saves parsing the same file again.
        let cached = paths.cached(&source.id);
        let same = self.tags.contains_key(&source.id)
            && fs::read(&cached).is_ok_and(|old| without_stamps(&old) == without_stamps(&bytes));
        let calendar = Calendar::parse(&bytes, zone).map_err(|_| Problem::NotACalendar)?;
        self.tags.insert(source.id.clone(), tags);
        if same {
            return Ok(None);
        }
        // Without the copy the next start is slower and offline shows less, nothing worse.
        let _ = write_private(&cached, &bytes);
        Ok(Some(calendar))
    }
}

/// Google writes the time of the request into every event.
fn without_stamps(bytes: &[u8]) -> Vec<&[u8]> {
    bytes.split(|&b| b == b'\n').filter(|line| !line.starts_with(b"DTSTAMP")).collect()
}

/// Accepts what people paste: `webcal://`, spaces around it, and Google's public page
/// address, which holds the calendar's name.
pub fn address(text: &str) -> Option<String> {
    let text = text.trim().trim_matches(['<', '>', '"']);
    let lower = text.to_ascii_lowercase();
    let url = if let Some(rest) = lower.strip_prefix("webcal://") {
        format!("https://{}", &text[text.len() - rest.len()..])
    } else if lower.starts_with("https://") || lower.starts_with("http://") {
        text.to_string()
    } else {
        return None;
    };
    let host = url.split("://").nth(1)?.split(['/', '?', '#']).next()?;
    (!host.is_empty() && !url.contains(char::is_whitespace)).then_some(url)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::mpsc::channel;

    #[test]
    fn addresses_people_paste() {
        let good = |text: &str| address(text).unwrap();
        assert_eq!(good(" webcal://p1.icloud.com/x "), "https://p1.icloud.com/x");
        assert_eq!(good("https://a.example/B.ics"), "https://a.example/B.ics");
        for bad in ["", "me@example.com", "https://", "file:///etc/passwd", "https://a b/c"] {
            assert_eq!(address(bad), None, "{bad}");
        }
    }

    /// Answers each connection with the next response and hands back the requests.
    fn server(responses: Vec<String>) -> (String, std::thread::JoinHandle<Vec<String>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/private-secret/basic.ics", listener.local_addr().unwrap());
        let thread = std::thread::spawn(move || {
            responses
                .into_iter()
                .map(|response| {
                    let (mut stream, _) = listener.accept().unwrap();
                    let mut request = Vec::new();
                    let mut buffer = [0; 1024];
                    while !request.windows(4).any(|w| w == b"\r\n\r\n") {
                        let n = stream.read(&mut buffer).unwrap();
                        request.extend(&buffer[..n]);
                    }
                    stream.write_all(response.as_bytes()).unwrap();
                    String::from_utf8(request).unwrap().to_lowercase()
                })
                .collect()
        });
        (url, thread)
    }

    fn respond(status: &str, headers: &str, body: &str) -> String {
        format!(
            "HTTP/1.1 {status}\r\n{headers}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
    }

    fn calendar(stamp: &str, title: &str) -> String {
        format!(
            "BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\nUID:1\r\nDTSTAMP:{stamp}\r\n\
             DTSTART:20260101T090000Z\r\nSUMMARY:{title}\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n"
        )
    }

    fn temporary() -> Paths {
        let root = std::env::temp_dir().join(format!("nextup-test-{}", crate::config::new_id()));
        fs::create_dir_all(root.join("cache")).unwrap();
        Paths::at(root)
    }

    fn source(url: &str) -> Source {
        Source {
            id: "s".into(),
            name: "n".into(),
            url: url.into(),
            color: 0,
            hidden: false,
            google: None,
        }
    }

    #[test]
    fn fetches_keeps_a_copy_and_notices_when_nothing_changed() {
        let (url, thread) = server(vec![
            respond("200 OK", "ETag: \"v1\"\r\n", &calendar("20260101T000000Z", "One")),
            respond("304 Not Modified", "", ""),
            respond("200 OK", "", &calendar("20260102T000000Z", "One")),
            respond("200 OK", "", &calendar("20260102T000000Z", "Two")),
            respond("500 Oops", "", "x"),
            respond("404 Not Found", "", "x"),
            respond("200 OK", "", "<html>Sign in</html>"),
        ]);
        let paths = temporary();
        let mut client = Client::new(&paths);
        let mut fetch = || client.fetch(&paths, &source(&url), Tz::UTC);
        assert_eq!(fetch().unwrap().unwrap().len(), 1);
        assert!(fetch().unwrap().is_none());
        // Only the time stamp moved.
        assert!(fetch().unwrap().is_none());
        assert!(fetch().unwrap().is_some());
        assert_eq!(fetch().unwrap_err(), Problem::Server(500));
        assert_eq!(fetch().unwrap_err(), Problem::NotFound);
        assert_eq!(fetch().unwrap_err(), Problem::NotACalendar);

        let copy = fs::read_to_string(paths.cached("s")).unwrap();
        assert!(copy.contains("SUMMARY:Two"), "a failed fetch must not replace the copy");
        let requests = thread.join().unwrap();
        assert!(!requests[0].contains("if-none-match"));
        assert!(requests[1].contains("if-none-match: \"v1\""));
    }

    #[test]
    fn being_offline_is_reported_as_that() {
        let port = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let url = format!("http://127.0.0.1:{port}/x.ics");
        let paths = temporary();
        let result = Client::new(&paths).fetch(&paths, &source(&url), Tz::UTC);
        assert_eq!(result.unwrap_err(), Problem::Offline);
    }

    #[test]
    fn the_worker_reports_and_stops() {
        let (url, thread) = server(vec![respond("200 OK", "", &calendar("20260101T000000Z", "A"))]);
        let (commands, command_receiver) = channel();
        let (report_sender, reports) = channel();
        let paths = temporary();
        let worker = std::thread::spawn(move || run(paths, command_receiver, report_sender, || {}));
        commands.send(Command::Sources(vec![source(&url)])).unwrap();
        let wait = || reports.recv_timeout(Duration::from_secs(10)).unwrap();
        assert!(matches!(wait(), Report::Started));
        assert!(matches!(wait(), Report::Loaded { id, .. } if id == "s"));
        assert!(matches!(wait(), Report::Finished));
        drop(commands);
        worker.join().unwrap();
        thread.join().unwrap();
    }
}
