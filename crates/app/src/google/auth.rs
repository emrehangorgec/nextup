//! Signing in with Google, the way Google asks desktop programs to: the browser does it,
//! and sends the answer to a port on this computer (RFC 8252, with PKCE).
//!
//! nextup never sees a password. What it keeps is a token that works for calendars only,
//! and that stops working when it is removed in the settings or in the Google account.

use std::collections::BTreeMap;
use std::io::{self, Read, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use base64::Engine;
use base64::prelude::BASE64_URL_SAFE_NO_PAD;
use nextup_core::google::encode;
use ring::rand::SecureRandom;
use serde_json::Value;

use crate::config::{Paths, write_private};

/// Seeing and changing events, and the list of calendars. Nothing about mail, files or
/// contacts, and not the right to share or delete whole calendars.
pub const SCOPES: [&str; 2] = [
    "https://www.googleapis.com/auth/calendar.events",
    "https://www.googleapis.com/auth/calendar.calendarlist.readonly",
];

const PAGE: &str = "https://accounts.google.com/o/oauth2/v2/auth";
/// Long enough to look for a second factor.
const PATIENCE: Duration = Duration::from_secs(10 * 60);

/// What tells Google which program is asking. Google's terms do not allow these in open
/// source code, so official builds get them from the build server, and everyone else can
/// put their own next to the settings.
#[derive(Clone)]
pub struct Keys {
    pub id: String,
    pub secret: String,
}

impl Keys {
    pub fn find(paths: &Paths) -> Option<Keys> {
        Keys::from_file(&std::fs::read(paths.google_client()).unwrap_or_default()).or_else(|| {
            let id = option_env!("NEXTUP_GOOGLE_CLIENT_ID")?.trim();
            let secret = option_env!("NEXTUP_GOOGLE_CLIENT_SECRET").unwrap_or_default().trim();
            // The build server passes on an empty text when it has none.
            (!id.is_empty()).then(|| Keys { id: id.into(), secret: secret.into() })
        })
    }

    /// The file Google Cloud offers for download when a client is created.
    fn from_file(json: &[u8]) -> Option<Keys> {
        let file: Value = serde_json::from_slice(json).ok()?;
        let text = |name: &str| file["installed"][name].as_str().map(str::to_string);
        Some(Keys { id: text("client_id")?, secret: text("client_secret").unwrap_or_default() })
    }
}

/// The token of each signed-in account, by its address.
pub struct Accounts(BTreeMap<String, String>);

impl Accounts {
    /// Read every time, because the command line and the window both use it.
    pub fn load(paths: &Paths) -> Accounts {
        let bytes = std::fs::read(paths.accounts()).unwrap_or_default();
        Accounts(serde_json::from_slice(&bytes).unwrap_or_default())
    }

    pub fn token(&self, account: &str) -> Option<&str> {
        self.0.get(account).map(String::as_str)
    }

    pub fn set(&mut self, paths: &Paths, account: &str, token: String) -> io::Result<()> {
        self.0.insert(account.to_string(), token);
        self.save(paths)
    }

    pub fn remove(&mut self, paths: &Paths, account: &str) -> Option<String> {
        let token = self.0.remove(account)?;
        let _ = self.save(paths);
        Some(token)
    }

    fn save(&self, paths: &Paths) -> io::Result<()> {
        write_private(&paths.accounts(), &serde_json::to_vec_pretty(&self.0)?)
    }
}

/// Random letters and digits, `0-9a-f`, that nobody can guess.
pub fn random() -> io::Result<String> {
    let mut bytes = [0; 32];
    ring::rand::SystemRandom::new()
        .fill(&mut bytes)
        .map_err(|_| io::Error::other("no source of random numbers"))?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

/// A sign-in that waits for the browser.
pub struct SignIn {
    listener: TcpListener,
    state: String,
    pub answer: Answer,
    /// The page to open.
    pub url: String,
}

/// What is needed to turn the browser's answer into a token.
#[derive(Clone, Debug, Default)]
pub struct Answer {
    pub code: String,
    pub verifier: String,
    pub redirect: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// Cancelled in nextup, or nothing came back.
    GaveUp,
    /// "Cancel" on Google's page.
    Denied,
}

impl SignIn {
    /// `account` is who to suggest, when someone has to sign in again.
    pub fn new(keys: &Keys, account: Option<&str>) -> io::Result<SignIn> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        listener.set_nonblocking(true)?;
        let redirect = format!("http://127.0.0.1:{}", listener.local_addr()?.port());
        let (state, verifier) = (random()?, random()?);
        let digest = ring::digest::digest(&ring::digest::SHA256, verifier.as_bytes());
        let mut parameters = vec![
            ("client_id", keys.id.clone()),
            ("redirect_uri", redirect.clone()),
            ("response_type", "code".into()),
            ("scope", SCOPES.join(" ")),
            ("code_challenge", BASE64_URL_SAFE_NO_PAD.encode(digest)),
            ("code_challenge_method", "S256".into()),
            ("state", state.clone()),
            ("access_type", "offline".into()),
            // Without "consent" a permission left out once is never asked for again.
            ("prompt", "select_account consent".into()),
        ];
        if let Some(account) = account {
            parameters.push(("login_hint", account.into()));
        }
        let url = format!("{PAGE}?{}", query(&parameters));
        let answer = Answer { code: String::new(), verifier, redirect };
        Ok(SignIn { listener, state, answer, url })
    }

    /// Blocks until the browser comes back or `cancelled` is set. `goodbye` is what the
    /// browser shows then.
    pub fn wait(self, cancelled: &AtomicBool, goodbye: &str) -> Result<Answer, Refusal> {
        let started = Instant::now();
        while !cancelled.load(Ordering::Relaxed) && started.elapsed() < PATIENCE {
            let Ok((stream, _)) = self.listener.accept() else {
                std::thread::sleep(Duration::from_millis(100));
                continue;
            };
            // Browsers also ask for an icon, and other programs may knock.
            match self.read(stream, goodbye) {
                Some(Ok(code)) => return Ok(Answer { code, ..self.answer }),
                Some(Err(refusal)) => return Err(refusal),
                None => {}
            }
        }
        Err(Refusal::GaveUp)
    }

    fn read(&self, mut stream: TcpStream, goodbye: &str) -> Option<Result<String, Refusal>> {
        stream.set_nonblocking(false).ok()?;
        stream.set_read_timeout(Some(Duration::from_secs(2))).ok()?;
        stream.set_write_timeout(Some(Duration::from_secs(2))).ok()?;
        let mut request = Vec::new();
        let mut buffer = [0; 2048];
        while !request.windows(4).any(|w| w == b"\r\n\r\n") && request.len() < 32 * 1024 {
            match stream.read(&mut buffer) {
                Ok(0) | Err(_) => break,
                Ok(n) => request.extend_from_slice(&buffer[..n]),
            }
        }
        let request = String::from_utf8_lossy(&request);
        let path = request.strip_prefix("GET ")?.split(' ').next()?;
        let values = path.split_once('?').map(|(_, q)| parse_query(q)).unwrap_or_default();
        let known = values.get("state").is_some_and(|state| *state == self.state);
        let result = match (known, values.get("code"), values.get("error")) {
            (true, Some(code), _) => Some(Ok(code.clone())),
            (true, None, Some(_)) => Some(Err(Refusal::Denied)),
            _ => None,
        };
        let (status, body) = match result {
            Some(_) => ("200 OK", page(goodbye)),
            None => ("404 Not Found", String::new()),
        };
        let _ = write!(
            stream,
            "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\n\
             Content-Length: {}\r\nCache-Control: no-store\r\nReferrer-Policy: no-referrer\r\n\
             Connection: close\r\n\r\n{body}",
            body.len()
        );
        result
    }
}

fn page(text: &str) -> String {
    format!(
        "<!doctype html><meta charset=utf-8><title>nextup</title>\
         <meta name=viewport content=\"width=device-width\"><style>:root{{color-scheme:light dark}}\
         body{{font:18px system-ui,sans-serif;display:grid;place-items:center;height:90vh;margin:0 24px}}\
         </style><p>{text}</p>"
    )
}

pub fn query(parameters: &[(&str, String)]) -> String {
    let mut out = String::new();
    for (name, value) in parameters {
        if !out.is_empty() {
            out.push('&');
        }
        out.push_str(name);
        out.push('=');
        encode(value, &mut out);
    }
    out
}

fn parse_query(query: &str) -> BTreeMap<String, String> {
    let pairs = query.split('&').filter_map(|pair| pair.split_once('='));
    pairs.map(|(name, value)| (name.to_string(), decode(value))).collect()
}

pub fn decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        let hex = |i: usize| bytes.get(i).and_then(|b| char::from(*b).to_digit(16));
        match (bytes[at], hex(at + 1), hex(at + 2)) {
            (b'%', Some(high), Some(low)) => {
                out.push((high * 16 + low) as u8);
                at += 2;
            }
            (b'+', ..) => out.push(b' '),
            (byte, ..) => out.push(byte),
        }
        at += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keys() -> Keys {
        Keys { id: "id.apps.googleusercontent.com".into(), secret: "s".into() }
    }

    fn visit(url: &str, path: &str) -> String {
        let mut stream = TcpStream::connect(url.trim_start_matches("http://")).unwrap();
        write!(stream, "GET {path} HTTP/1.1\r\nHost: x\r\n\r\n").unwrap();
        let mut reply = String::new();
        let _ = stream.read_to_string(&mut reply);
        reply
    }

    fn values(url: &str) -> BTreeMap<String, String> {
        parse_query(url.split_once('?').unwrap().1)
    }

    #[test]
    fn asks_google_for_calendars_only() {
        let sign_in = SignIn::new(&keys(), Some("me@example.com")).unwrap();
        assert!(sign_in.url.starts_with("https://accounts.google.com/o/oauth2/v2/auth?client_id="));
        let values = values(&sign_in.url);
        assert_eq!(values["scope"], SCOPES.join(" "));
        assert_eq!(values["login_hint"], "me@example.com");
        assert_eq!(values["redirect_uri"], sign_in.answer.redirect);
        // The example in RFC 7636 fixes how the challenge is made; its length is a check.
        assert_eq!(values["code_challenge"].len(), 43);
        assert!((43..=128).contains(&sign_in.answer.verifier.len()));
        assert!(!sign_in.url.contains(&sign_in.answer.verifier));
    }

    #[test]
    fn takes_only_the_answer_it_asked_for() {
        let sign_in = SignIn::new(&keys(), None).unwrap();
        let (redirect, state) = (sign_in.answer.redirect.clone(), sign_in.state.clone());
        let thread = std::thread::spawn(move || sign_in.wait(&AtomicBool::new(false), "Bye"));
        assert!(visit(&redirect, "/favicon.ico").starts_with("HTTP/1.1 404"));
        assert!(visit(&redirect, "/?state=guess&code=evil").starts_with("HTTP/1.1 404"));
        let reply = visit(&redirect, &format!("/?state={state}&code=4%2F0Ab+c&scope=x"));
        assert!(reply.starts_with("HTTP/1.1 200") && reply.contains("Bye"));
        assert_eq!(thread.join().unwrap().unwrap().code, "4/0Ab c");
    }

    #[test]
    fn saying_no_and_giving_up() {
        let sign_in = SignIn::new(&keys(), None).unwrap();
        let (redirect, state) = (sign_in.answer.redirect.clone(), sign_in.state.clone());
        let thread = std::thread::spawn(move || sign_in.wait(&AtomicBool::new(false), "Bye"));
        visit(&redirect, &format!("/?error=access_denied&state={state}"));
        assert_eq!(thread.join().unwrap().unwrap_err(), Refusal::Denied);

        let sign_in = SignIn::new(&keys(), None).unwrap();
        assert_eq!(sign_in.wait(&AtomicBool::new(true), "").unwrap_err(), Refusal::GaveUp);
    }

    #[test]
    fn reads_the_file_from_google_cloud() {
        let file = br#"{"installed":{"client_id":"a","project_id":"p","client_secret":"b"}}"#;
        let keys = Keys::from_file(file).unwrap();
        assert_eq!((keys.id.as_str(), keys.secret.as_str()), ("a", "b"));
        assert!(Keys::from_file(b"").is_none());
        assert!(Keys::from_file(br#"{"web":{"client_id":"a"}}"#).is_none());
    }
}
