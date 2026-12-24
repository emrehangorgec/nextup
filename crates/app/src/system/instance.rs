//! One nextup at a time. A second start brings the first one's window to the front.
//!
//! The running copy listens on a loopback port and writes the port and a random word to
//! a file only the user can read. Whoever knows the word may ask for the window or for a
//! fresh look at the calendar, and that is all that can be asked.

use std::io::{BufRead, BufReader, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::time::Duration;

use crate::config::{Paths, write_private};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Request {
    Show,
    QuickAdd,
    /// The calendar on this computer was changed from the command line.
    Reload,
}

impl Request {
    fn word(self) -> &'static str {
        match self {
            Request::Show => "show",
            Request::QuickAdd => "quick",
            Request::Reload => "reload",
        }
    }
}

const PATIENCE: Duration = Duration::from_millis(800);

/// Asks a running copy for its window. `false` means there is none.
pub fn ask(paths: &Paths, request: Request) -> bool {
    let Ok(text) = std::fs::read_to_string(paths.instance()) else { return false };
    let Some((port, secret)) = text.trim().split_once(' ') else { return false };
    let Ok(port) = port.parse::<u16>() else { return false };
    let Ok(mut stream) = TcpStream::connect_timeout(&(Ipv4Addr::LOCALHOST, port).into(), PATIENCE)
    else {
        return false;
    };
    let _ = stream.set_read_timeout(Some(PATIENCE));
    let _ = stream.set_write_timeout(Some(PATIENCE));
    let mut answer = String::new();
    // Another program may have the port by now. Only nextup answers like this.
    writeln!(stream, "{secret} {}", request.word()).is_ok()
        && BufReader::new(stream).read_line(&mut answer).is_ok()
        && answer.trim() == "nextup"
}

/// Listens for later starts. Failure costs only this convenience.
pub fn listen(paths: &Paths, on_request: impl Fn(Request) + Send + 'static) -> std::io::Result<()> {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
    let secret = random_word();
    let line = format!("{} {secret}\n", listener.local_addr()?.port());
    write_private(&paths.instance(), line.as_bytes())?;
    std::thread::Builder::new().name("instance".into()).spawn(move || {
        for stream in listener.incoming().flatten() {
            if let Some(request) = answer(stream, &secret) {
                on_request(request);
            }
        }
    })?;
    Ok(())
}

fn answer(mut stream: TcpStream, secret: &str) -> Option<Request> {
    stream.set_read_timeout(Some(PATIENCE)).ok()?;
    stream.set_write_timeout(Some(PATIENCE)).ok()?;
    let mut line = String::new();
    let limited = std::io::Read::take(stream.try_clone().ok()?, 200);
    BufReader::new(limited).read_line(&mut line).ok()?;
    let (word, request) = line.trim().split_once(' ')?;
    if word != secret {
        return None;
    }
    let request = [Request::Show, Request::QuickAdd, Request::Reload]
        .into_iter()
        .find(|known| known.word() == request)?;
    writeln!(stream, "nextup").ok()?;
    Some(request)
}

/// The standard library seeds its hash maps from the system's random source.
fn random_word() -> String {
    use std::hash::{BuildHasher, Hasher};
    let part = || std::collections::hash_map::RandomState::new().build_hasher().finish();
    format!("{:016x}{:016x}", part(), part())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::channel;

    #[test]
    fn only_the_right_word_opens_the_window() {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let (sender, receiver) = channel();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                sender.send(answer(stream, "word")).unwrap();
            }
        });
        let say = |line: &str| {
            let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
            writeln!(stream, "{line}").unwrap();
            let mut reply = String::new();
            let _ = BufReader::new(stream).read_line(&mut reply);
            (receiver.recv().unwrap(), reply)
        };
        assert_eq!(say("word quick"), (Some(Request::QuickAdd), "nextup\n".into()));
        assert_eq!(say("guess show"), (None, String::new()));
        assert_eq!(say("GET / HTTP/1.1"), (None, String::new()));
        assert_eq!(say("word delete"), (None, String::new()));
    }
}
