//! A service that doesn't do as it should, for the tests of what Nektar says of one: whatever it
//! is asked, it answers in the one way it is told to ([`Broken`]).

use std::io::{Read, Write};
use std::net::{Ipv4Addr, Shutdown, SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// How the service answers.
#[derive(Clone, Copy, Debug)]
pub enum Broken {
    /// with this status and body
    Answers(u16, &'static str),
    /// that it is elsewhere, at this address
    Redirects(&'static str),
    /// with the start of a body, and then nothing more
    BreaksOff,
    /// not at all: it hangs up
    HangsUp,
}

/// The stand-in, answering on threads of its own until dropped.
pub struct BrokenService {
    pub addr: SocketAddr,
    how: Arc<Mutex<Broken>>,
    gone: Arc<AtomicBool>,
}

impl BrokenService {
    pub fn start(how: Broken) -> std::io::Result<Self> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        let addr = listener.local_addr()?;
        let how = Arc::new(Mutex::new(how));
        let gone = Arc::new(AtomicBool::new(false));
        std::thread::spawn({
            let (how, gone) = (how.clone(), gone.clone());
            move || {
                for stream in listener.incoming().map_while(Result::ok) {
                    if gone.load(Ordering::Relaxed) {
                        return;
                    }
                    let how = *how.lock().expect("no test panics holding it");
                    // the client may have gone: a test's request can be given up
                    std::thread::spawn(move || answer(stream, how));
                }
            }
        });
        Ok(Self { addr, how, gone })
    }

    pub fn url(&self) -> String {
        format!("http://{}", self.addr)
    }

    /// Has it answer another way from now on.
    pub fn now(&self, how: Broken) {
        *self.how.lock().expect("no test panics holding it") = how;
    }
}

impl Drop for BrokenService {
    fn drop(&mut self) {
        self.gone.store(true, Ordering::Relaxed);
        // its thread waits for a connection: this one tells it
        let _ = TcpStream::connect(self.addr);
    }
}

/// Reads one request whole, so that hanging up after it isn't a reset, and answers it.
fn answer(mut stream: TcpStream, how: Broken) -> std::io::Result<()> {
    stream.set_read_timeout(Some(Duration::from_secs(10)))?;
    let mut asked = Vec::new();
    let mut piece = [0; 4096];
    loop {
        if let Some(head) = asked.windows(4).position(|w| w == b"\r\n\r\n") {
            let text = String::from_utf8_lossy(&asked[..head]).to_ascii_lowercase();
            let body: usize = text
                .lines()
                .find_map(|line| line.strip_prefix("content-length:"))
                .and_then(|n| n.trim().parse().ok())
                .unwrap_or(0);
            if asked.len() >= head + 4 + body {
                break;
            }
        }
        match stream.read(&mut piece)? {
            0 => return Ok(()),
            n => asked.extend_from_slice(&piece[..n]),
        }
        // a client that speaks TLS is answered in plain HTTP, as by a server without it
        if asked.first() == Some(&0x16) {
            break;
        }
    }
    let answer = match how {
        Broken::Answers(status, body) => format!(
            "HTTP/1.1 {status} Said\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\
             Connection: close\r\n\r\n{body}",
            body.len()
        ),
        Broken::Redirects(to) => format!(
            "HTTP/1.1 302 Found\r\nLocation: {to}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
        ),
        Broken::BreaksOff => {
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 1000\r\n\
             Connection: close\r\n\r\n{\"half\": "
                .to_owned()
        }
        Broken::HangsUp => return stream.shutdown(Shutdown::Write),
    };
    stream.write_all(answer.as_bytes())?;
    stream.shutdown(Shutdown::Write)
}
