//! The one way out of an install's fetch container: a proxy, in this server, that lets through
//! the registries alone.
//!
//! The fetch container has no network (`--network=none`). It is given one end of a pair of
//! sockets as its file descriptor 3, and its relay (deploy/sandbox/nektar-relay) is the package
//! managers' proxy on 127.0.0.1 there: for each connection made to it, it asks this end for one
//! with a byte, and is handed the end of a new pair of sockets with `SCM_RIGHTS`. Sockets go
//! in, rather than a path to one: SELinux doesn't let a container connect to a socket of this
//! machine's, and one the container made could be swapped for a link to another of the user's.
//!
//! What comes through is `CONNECT host:port` and nothing else: no plain http, no other method.
//! The host and port must be one of the registries' exactly (`registry.npmjs.org:443`, ...),
//! and the proxy resolves the name itself. A public registry's name must resolve to a public
//! address, so a name made to point at this machine or the network it is on goes nowhere; one
//! the user set (a mirror on their own network, the tests' stand-in on 127.0.0.1) may resolve to
//! any. What is refused is recorded, and the install says which hosts it wanted.

use std::io::{self, Read, Write};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::os::fd::{AsRawFd, RawFd};
use std::os::unix::net::UnixStream as StdUnixStream;
use std::sync::Arc;
use std::time::Duration;

use parking_lot::Mutex;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpStream, UnixStream};

use crate::fetch::Registries;

/// The longest a request's head may be.
const MAX_HEAD: usize = 8 * 1024;
/// The longest a TLS record may be: its content, 16 KB, and room for its protection.
const MAX_RECORD: usize = 16 * 1024 + 2048;
/// The most hosts named of those refused: the rest are counted. The names are the container's
/// to choose, so they are kept few, short, and to the shape of a host.
const MAX_SHOWN: usize = 20;
/// The longest name a host may have, DNS's.
const MAX_NAME: usize = 253;
/// How long a request's head may take to come.
const HEAD_WAIT: Duration = Duration::from_secs(5);
/// How long a name may take to resolve, and a registry to answer.
const WAIT: Duration = Duration::from_secs(30);
/// How long a tunnel may carry nothing either way before it is closed.
const IDLE: Duration = Duration::from_secs(60);
/// The most connections a container may have open through its proxy: one more waits for one to
/// end. Each holds a socket of the server's.
const MAX_TUNNELS: usize = 64;

/// A host and port the proxy lets through.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Allowed {
    pub host: String,
    pub port: u16,
    /// whether its name may resolve to any address: one the user set, which may be on their own
    /// network; else a public one alone
    pub any_address: bool,
}

/// The hosts the registries are on: each registry's, and PyPI's files' when it is PyPI.
pub fn allowed(registries: &Registries) -> Vec<Allowed> {
    let public = Registries::default();
    let mut allowed: Vec<Allowed> = Vec::new();
    let mut add = |url: &str, any_address: bool| {
        let Ok(url) = url::Url::parse(url) else {
            return;
        };
        let (Some(host), Some(port)) = (url.host_str(), url.port_or_known_default()) else {
            return;
        };
        let host = host.trim_matches(['[', ']']).to_ascii_lowercase();
        if !allowed.iter().any(|a| a.host == host && a.port == port) {
            allowed.push(Allowed {
                host,
                port,
                any_address,
            });
        }
    };
    add(&registries.npm, registries.npm != public.npm);
    add(&registries.jsr, registries.jsr != public.jsr);
    add(&registries.jsr_npm, registries.jsr_npm != public.jsr_npm);
    add(&registries.pypi, registries.pypi != public.pypi);
    if registries.pypi == public.pypi {
        add("https://files.pythonhosted.org/", false);
    }
    allowed
}

/// What a proxy refused: how many requests, and the hosts of the first, each once.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Blocked {
    /// at most `MAX_SHOWN` hosts and ports (`host:port`), lowercased, in the order they were
    /// asked for
    pub hosts: Vec<String>,
    /// the requests refused, those to the hosts named included
    pub count: u64,
    /// of them, those to a host not named: past the first, or no host's shape
    pub others: u64,
}

impl Blocked {
    /// Counts a request refused, to `target`: named if it has a host's shape and there is room.
    fn add(&mut self, target: &str) {
        self.count += 1;
        match host_shaped(target) {
            // a set of at most MAX_SHOWN: looked through, it costs no more than hashing
            Some(host) if self.hosts.contains(&host) => {}
            Some(host) if self.hosts.len() < MAX_SHOWN => self.hosts.push(host),
            _ => self.others += 1,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.count == 0
    }
}

/// `target` as `host:port`, lowercased, when it is one: a DNS name or an address, and a port.
fn host_shaped(target: &str) -> Option<String> {
    let (host, port) = target.rsplit_once(':')?;
    let port: u16 = port.parse().ok()?;
    let host = host
        .trim_start_matches('[')
        .trim_end_matches(']')
        .trim_end_matches('.')
        .to_ascii_lowercase();
    if let Ok(ip) = host.parse::<IpAddr>() {
        return Some(match ip {
            IpAddr::V4(_) => format!("{ip}:{port}"),
            IpAddr::V6(_) => format!("[{ip}]:{port}"),
        });
    }
    let label = |l: &str| {
        (1..=63).contains(&l.len())
            && !l.starts_with('-')
            && !l.ends_with('-')
            && l.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    };
    (host.len() <= MAX_NAME && host.split('.').all(label)).then(|| format!("{host}:{port}"))
}

/// A fetch container's proxy, while it runs. Stopped when dropped.
pub struct Proxy {
    /// this end of the pair the container was given
    control: StdUnixStream,
    /// what it refused
    blocked: Arc<Mutex<Blocked>>,
    /// the connections it is serving
    tunnels: Arc<Mutex<Vec<tokio::task::AbortHandle>>>,
}

impl Proxy {
    /// Starts the proxy for a container, letting `allowed` through. Answers it, and the end of
    /// the pair the container is to be given as its file descriptor 3.
    pub fn start(allowed: Vec<Allowed>) -> io::Result<(Self, StdUnixStream)> {
        let (control, theirs) = StdUnixStream::pair()?;
        let proxy = Proxy {
            control: control.try_clone()?,
            blocked: Arc::default(),
            tunnels: Arc::default(),
        };
        let (blocked, tunnels) = (proxy.blocked.clone(), proxy.tunnels.clone());
        let allowed = Arc::new(allowed);
        let runtime = tokio::runtime::Handle::current();
        let room = Arc::new(tokio::sync::Semaphore::new(MAX_TUNNELS));
        // a thread of its own: it waits on the container's asking, which blocks
        std::thread::Builder::new()
            .name("nektar-fetch-proxy".into())
            .spawn(move || {
                hand_over(&control, &allowed, &blocked, &tunnels, &room, &runtime);
            })?;
        Ok((proxy, theirs))
    }

    /// What it refused so far.
    pub fn blocked(&self) -> Blocked {
        self.blocked.lock().clone()
    }
}

impl Drop for Proxy {
    fn drop(&mut self) {
        // ends the thread's wait
        let _ = self.control.shutdown(std::net::Shutdown::Both);
        for tunnel in self.tunnels.lock().drain(..) {
            tunnel.abort();
        }
    }
}

/// Hands the container a connection each time it asks for one, until it has gone: at most
/// `MAX_TUNNELS` open at once, the next waiting for one to end.
fn hand_over(
    control: &StdUnixStream,
    allowed: &Arc<Vec<Allowed>>,
    blocked: &Arc<Mutex<Blocked>>,
    tunnels: &Arc<Mutex<Vec<tokio::task::AbortHandle>>>,
    room: &Arc<tokio::sync::Semaphore>,
    runtime: &tokio::runtime::Handle,
) {
    let mut byte = [0u8; 1];
    loop {
        match (&*control).read(&mut byte) {
            Ok(0) | Err(_) => return,
            Ok(_) => {}
        }
        let Ok(permit) = runtime.block_on(room.clone().acquire_owned()) else {
            return;
        };
        let Ok((ours, theirs)) = StdUnixStream::pair() else {
            // out of sockets for now: the relay is answered with none, so it closes that
            // connection rather than wait
            if (&*control).write_all(b"x").is_err() {
                return;
            }
            std::thread::sleep(Duration::from_millis(100));
            continue;
        };
        if send_fd(control, theirs.as_raw_fd()).is_err() {
            return;
        }
        drop(theirs);
        let (allowed, blocked) = (allowed.clone(), blocked.clone());
        let tunnel = runtime.spawn(async move {
            let _permit = permit;
            if ours.set_nonblocking(true).is_err() {
                return;
            }
            if let Ok(client) = UnixStream::from_std(ours) {
                serve(client, &allowed, &blocked).await;
            }
        });
        let mut tunnels = tunnels.lock();
        tunnels.retain(|t| !t.is_finished());
        tunnels.push(tunnel.abort_handle());
    }
}

/// Sends the file descriptor `fd` over `socket`, with a byte.
fn send_fd(socket: &StdUnixStream, fd: RawFd) -> io::Result<()> {
    let mut byte = *b"c";
    let mut iov = libc::iovec {
        iov_base: byte.as_mut_ptr().cast(),
        iov_len: 1,
    };
    let fd_size = u32::try_from(size_of::<RawFd>()).expect("an fd's size");
    // SAFETY: CMSG_SPACE only computes a size
    let space = unsafe { libc::CMSG_SPACE(fd_size) } as usize;
    let mut control = vec![0u8; space];
    // SAFETY: a msghdr is plain data, valid zeroed
    let mut message: libc::msghdr = unsafe { std::mem::zeroed() };
    message.msg_iov = &raw mut iov;
    message.msg_iovlen = 1;
    message.msg_control = control.as_mut_ptr().cast();
    message.msg_controllen = space;
    // SAFETY: the message's control buffer is CMSG_SPACE of one fd, so it holds the header
    // CMSG_FIRSTHDR answers and the fd's bytes after it; `iov` and `control` outlive the call
    unsafe {
        let header = libc::CMSG_FIRSTHDR(&raw const message);
        (*header).cmsg_level = libc::SOL_SOCKET;
        (*header).cmsg_type = libc::SCM_RIGHTS;
        (*header).cmsg_len = libc::CMSG_LEN(fd_size) as usize;
        std::ptr::copy_nonoverlapping(
            (&raw const fd).cast::<u8>(),
            libc::CMSG_DATA(header),
            size_of::<RawFd>(),
        );
        if libc::sendmsg(socket.as_raw_fd(), &raw const message, libc::MSG_NOSIGNAL) < 0 {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(())
}

/// Serves one connection from the container: a tunnel to a registry, or a refusal.
async fn serve(mut client: UnixStream, allowed: &[Allowed], blocked: &Mutex<Blocked>) {
    let Ok(Ok((head, rest))) = tokio::time::timeout(HEAD_WAIT, read_head(&mut client)).await else {
        return;
    };
    let (mut registry, host, port) = match open(&head, allowed).await {
        Ok(opened) => opened,
        Err(refused) => {
            record(blocked, &refused);
            let why = refused.why;
            let answer = format!(
                "HTTP/1.1 403 Forbidden\r\nContent-Type: text/plain\r\nContent-Length: {}\r\n\
                 Connection: close\r\n\r\n{why}",
                why.len()
            );
            let _ = client.write_all(answer.as_bytes()).await;
            return;
        }
    };
    if client
        .write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n")
        .await
        .is_err()
    {
        return;
    }
    // TLS to the host asked for, by its name: a tunnel's contents aren't read, so code in the
    // container could otherwise name another site behind the same address (a CDN's)
    let hello = tokio::time::timeout(HEAD_WAIT, read_hello(&mut client, rest)).await;
    let refused = |target: String, why: &str| Refused {
        target,
        why: why.to_owned(),
    };
    let asked = format!("{host}:{port}");
    match hello {
        Ok(Ok((bytes, name))) if names(name.as_deref(), &host) => {
            if registry.write_all(&bytes).await.is_ok() {
                carry(client, registry).await;
            }
        }
        Ok(Ok((_, Some(name)))) => record(
            blocked,
            &refused(
                format!("{name}:{port}"),
                &format!("its TLS server name isn't {host}, the host it asked for"),
            ),
        ),
        Ok(Ok((_, None))) => record(blocked, &refused(asked, "its TLS names no server")),
        // a connection let go unused, as a client's pool does: nothing refused
        Ok(Err(ENDED)) => {}
        Ok(Err(why)) => record(blocked, &refused(asked, why)),
        Err(_) => record(blocked, &refused(asked, "it began no TLS in time")),
    }
}

/// Counts a request refused; logs the first few, cut short, as the container could ask for
/// thousands.
fn record(blocked: &Mutex<Blocked>, Refused { target, why }: &Refused) {
    let count = {
        let mut blocked = blocked.lock();
        blocked.add(target);
        blocked.count
    };
    if count <= MAX_SHOWN as u64 {
        let target: String = target.chars().take(MAX_NAME + 6).collect();
        tracing::warn!(target: crate::telemetry::LOCAL, "the fetch proxy refused {target:?}: {why}");
    }
}

/// Whether a ClientHello's server `name` is `host`'s: the same name, or for an address none,
/// as TLS names no address.
fn names(name: Option<&str>, host: &str) -> bool {
    match name {
        None => host.parse::<IpAddr>().is_ok(),
        Some(name) => name.trim_end_matches('.').eq_ignore_ascii_case(host),
    }
}

/// A client that ended before it sent anything of TLS.
const ENDED: &str = "it ended before its TLS began";

/// The client's first TLS record, its ClientHello, read after `bytes` (what came after the
/// request's head): every byte read, and the server name it gives, if any.
async fn read_hello(
    client: &mut UnixStream,
    mut bytes: Vec<u8>,
) -> Result<(Vec<u8>, Option<String>), &'static str> {
    let mut chunk = [0u8; 4096];
    loop {
        if bytes.len() >= 5 {
            // a handshake record: type 22, its version, its length
            if bytes[0] != 22 {
                return Err("it began no TLS");
            }
            let length = usize::from(u16::from_be_bytes([bytes[3], bytes[4]]));
            if length > MAX_RECORD {
                return Err("its TLS record is too long");
            }
            if bytes.len() >= 5 + length {
                let name = server_name(&bytes[5..5 + length])?;
                return Ok((bytes, name));
            }
        }
        match client.read(&mut chunk).await {
            Ok(0) | Err(_) => return Err(ENDED),
            Ok(n) => bytes.extend_from_slice(&chunk[..n]),
        }
    }
}

/// The server name of a ClientHello, the handshake in a TLS record: none when it gives none. One
/// that doesn't fit in its record, gives two names, or hides the name it means (Encrypted
/// ClientHello) is an error.
fn server_name(handshake: &[u8]) -> Result<Option<String>, &'static str> {
    const BAD: &str = "its TLS ClientHello couldn't be read";
    let mut hello = Bytes(handshake);
    if hello.u8().ok_or(BAD)? != 1 {
        return Err("it began TLS with no ClientHello");
    }
    let length = hello.u24().ok_or(BAD)?;
    let mut hello = Bytes(hello.take(length).ok_or(BAD)?);
    // its version and random, then its session, ciphers and compression
    hello.take(34).ok_or(BAD)?;
    let session = hello.u8().ok_or(BAD)?;
    hello.take(usize::from(session)).ok_or(BAD)?;
    let ciphers = hello.u16().ok_or(BAD)?;
    hello.take(ciphers).ok_or(BAD)?;
    let compression = hello.u8().ok_or(BAD)?;
    hello.take(usize::from(compression)).ok_or(BAD)?;
    if hello.0.is_empty() {
        return Ok(None);
    }
    let length = hello.u16().ok_or(BAD)?;
    let mut extensions = Bytes(hello.take(length).ok_or(BAD)?);
    let mut name = None;
    while !extensions.0.is_empty() {
        let kind = extensions.u16().ok_or(BAD)?;
        let length = extensions.u16().ok_or(BAD)?;
        let mut data = Bytes(extensions.take(length).ok_or(BAD)?);
        match kind {
            0 if name.is_none() => {
                // a list of one host name
                let length = data.u16().ok_or(BAD)?;
                let mut list = Bytes(data.take(length).ok_or(BAD)?);
                let host_name = list.u8().ok_or(BAD)? == 0;
                let length = list.u16().ok_or(BAD)?;
                let host = list.take(length).ok_or(BAD)?;
                if !host_name || !list.0.is_empty() || !data.0.is_empty() {
                    return Err(BAD);
                }
                name = Some(std::str::from_utf8(host).map_err(|_| BAD)?.to_owned());
            }
            0 => return Err(BAD),
            0xfe0d => return Err("its TLS hides the server it names (Encrypted ClientHello)"),
            _ => {}
        }
    }
    Ok(name)
}

/// Bytes read from the front.
struct Bytes<'a>(&'a [u8]);

impl<'a> Bytes<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let (taken, rest) = self.0.split_at_checked(n)?;
        self.0 = rest;
        Some(taken)
    }

    fn u8(&mut self) -> Option<u8> {
        Some(self.take(1)?[0])
    }

    fn u16(&mut self) -> Option<usize> {
        let b = self.take(2)?;
        Some(usize::from(u16::from_be_bytes([b[0], b[1]])))
    }

    fn u24(&mut self) -> Option<usize> {
        let b = self.take(3)?;
        Some(usize::from(b[0]) << 16 | usize::from(b[1]) << 8 | usize::from(b[2]))
    }
}

/// Carries what each of `client` and `registry` sends to the other until both have ended, or
/// neither has sent anything for `IDLE`.
async fn carry(client: UnixStream, registry: TcpStream) {
    let (mut from_client, mut to_client) = client.into_split();
    let (mut from_registry, mut to_registry) = registry.into_split();
    let (mut up, mut down) = (vec![0u8; 16 * 1024], vec![0u8; 64 * 1024]);
    let (mut client_open, mut registry_open) = (true, true);
    while client_open || registry_open {
        let step = tokio::time::timeout(IDLE, async {
            tokio::select! {
                read = from_client.read(&mut up), if client_open => match read {
                    Ok(0) | Err(_) => {
                        client_open = false;
                        to_registry.shutdown().await
                    }
                    Ok(n) => to_registry.write_all(&up[..n]).await,
                },
                read = from_registry.read(&mut down), if registry_open => match read {
                    Ok(0) | Err(_) => {
                        registry_open = false;
                        to_client.shutdown().await
                    }
                    Ok(n) => to_client.write_all(&down[..n]).await,
                },
            }
        })
        .await;
        if !matches!(step, Ok(Ok(()))) {
            return;
        }
    }
}

/// A request's head, up to its blank line, and what came after it.
async fn read_head(client: &mut UnixStream) -> io::Result<(String, Vec<u8>)> {
    let mut buffer = Vec::new();
    let mut chunk = [0u8; 1024];
    loop {
        if let Some(end) = buffer.windows(4).position(|w| w == b"\r\n\r\n") {
            let rest = buffer.split_off(end + 4);
            return Ok((String::from_utf8_lossy(&buffer).into_owned(), rest));
        }
        if buffer.len() > MAX_HEAD {
            return Err(io::Error::other("a head too long"));
        }
        let n = client.read(&mut chunk).await?;
        if n == 0 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        buffer.extend_from_slice(&chunk[..n]);
    }
}

/// A request refused: what it asked for, and why.
#[derive(Debug, PartialEq, Eq)]
struct Refused {
    target: String,
    why: String,
}

/// The registry a request's `head` asks for, connected, and its host and port; or why it isn't.
async fn open(head: &str, allowed: &[Allowed]) -> Result<(TcpStream, String, u16), Refused> {
    let (host, port) = target(head)?;
    let shown = format!("{host}:{port}");
    let refused = |why: &str| Refused {
        target: shown.clone(),
        why: why.to_owned(),
    };
    let Some(entry) = allowed.iter().find(|a| a.host == host && a.port == port) else {
        return Err(refused("not a registry's host"));
    };
    let addresses: Vec<SocketAddr> =
        match tokio::time::timeout(WAIT, tokio::net::lookup_host((host.as_str(), port))).await {
            Ok(Ok(found)) => found
                .filter(|a| entry.any_address || public(a.ip()))
                .collect(),
            _ => return Err(refused("its name couldn't be resolved")),
        };
    if addresses.is_empty() {
        return Err(refused("its name resolves to a private address"));
    }
    for address in addresses {
        if let Ok(Ok(stream)) = tokio::time::timeout(WAIT, TcpStream::connect(address)).await {
            return Ok((stream, host, port));
        }
    }
    Err(refused("it couldn't be reached"))
}

/// The host and port of a request's `head`: a `CONNECT`, and nothing else.
fn target(head: &str) -> Result<(String, u16), Refused> {
    let line = head.lines().next().unwrap_or_default();
    let mut words = line.split_whitespace();
    let (method, target) = (words.next().unwrap_or_default(), words.next());
    let target = target.unwrap_or_default();
    if method != "CONNECT" {
        // what it would have reached, for the step: the host of a URL
        let shown = url::Url::parse(target)
            .ok()
            .and_then(|u| Some(format!("{}:{}", u.host_str()?, u.port_or_known_default()?)))
            .unwrap_or_else(|| target.to_owned());
        return Err(Refused {
            target: shown,
            why: format!("{method} isn't let through, only CONNECT to a registry"),
        });
    }
    let parsed = target.rsplit_once(':').and_then(|(host, port)| {
        let host = host.trim_matches(['[', ']']).trim_end_matches('.');
        Some((host.to_ascii_lowercase(), port.parse().ok()?))
    });
    parsed.filter(|(host, _)| !host.is_empty()).ok_or(Refused {
        target: target.to_owned(),
        why: "not a host and port".to_owned(),
    })
}

/// Whether `ip` is an address on the internet: not this machine's, nor a private network's,
/// link-local, shared (as Tailscale's), reserved or multicast.
fn public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => public_v4(ip),
        IpAddr::V6(ip) => match ip.to_ipv4_mapped() {
            Some(v4) => public_v4(v4),
            None => public_v6(ip),
        },
    }
}

fn public_v4(ip: Ipv4Addr) -> bool {
    let [a, b, c, _] = ip.octets();
    !(ip.is_private()
        || ip.is_loopback()
        || ip.is_link_local()
        || ip.is_unspecified()
        || ip.is_broadcast()
        || ip.is_documentation()
        || ip.is_multicast()
        || a == 0
        // shared address space (carrier-grade NAT, Tailscale's)
        || (a == 100 && (64..128).contains(&b))
        || (a == 192 && b == 0 && c == 0)
        // 6to4 relays
        || (a == 192 && b == 88 && c == 99)
        // benchmarking
        || (a == 198 && (18..20).contains(&b))
        // reserved
        || a >= 240)
}

fn public_v6(ip: Ipv6Addr) -> bool {
    let s = ip.segments();
    let [a, b, c, d] = ip.octets()[12..] else {
        unreachable!("an IPv6 address has 16 bytes")
    };
    let last_v4 = Ipv4Addr::new(a, b, c, d);
    match s {
        // NAT64's well-known prefix: the IPv4 address it reaches is its last 32 bits
        [0x64, 0xff9b, 0, 0, 0, 0, _, _] => return public_v4(last_v4),
        // 6to4: the IPv4 address is the next 32 bits
        [0x2002, hi, lo, ..] => {
            let [a, b] = hi.to_be_bytes();
            let [c, d] = lo.to_be_bytes();
            return public_v4(Ipv4Addr::new(a, b, c, d));
        }
        _ => {}
    }
    !(ip.is_loopback()
        || ip.is_unspecified()
        || ip.is_multicast()
        // IPv4-compatible (::a.b.c.d), long deprecated
        || s[..6] == [0; 6]
        // NAT64 for a network's own use
        || (s[0] == 0x64 && s[1] == 0xff9b && s[2] == 1)
        // unique local
        || (s[0] & 0xfe00) == 0xfc00
        // link-local, and site-local, long deprecated
        || (s[0] & 0xffc0) == 0xfe80
        || (s[0] & 0xffc0) == 0xfec0
        // Teredo, which hides an IPv4 address
        || (s[0] == 0x2001 && s[1] == 0)
        // documentation
        || (s[0] == 0x2001 && s[1] == 0x0db8))
}

#[cfg(test)]
mod tests {
    use std::net::TcpListener;

    use super::*;

    fn stand_in(port: u16) -> Vec<Allowed> {
        vec![Allowed {
            host: "127.0.0.1".into(),
            port,
            any_address: true,
        }]
    }

    #[test]
    fn the_registries_hosts_are_let_through_and_a_users_own_to_any_address() {
        let public = allowed(&Registries::default());
        let hosts: Vec<(&str, u16, bool)> = public
            .iter()
            .map(|a| (a.host.as_str(), a.port, a.any_address))
            .collect();
        assert_eq!(
            hosts,
            [
                ("registry.npmjs.org", 443, false),
                ("jsr.io", 443, false),
                ("npm.jsr.io", 443, false),
                ("pypi.org", 443, false),
                ("files.pythonhosted.org", 443, false),
            ]
        );
        let mirror = Registries {
            npm: "https://npm.home.lan:4873/".into(),
            ..Registries::default()
        };
        assert_eq!(
            allowed(&mirror)[0],
            Allowed {
                host: "npm.home.lan".into(),
                port: 4873,
                any_address: true
            }
        );
    }

    #[test]
    fn connect_alone_is_let_through_and_nothing_private() {
        assert_eq!(
            target("CONNECT registry.npmjs.org:443 HTTP/1.1\r\nHost: x\r\n\r\n"),
            Ok(("registry.npmjs.org".into(), 443))
        );
        assert_eq!(
            target("CONNECT [::1]:8443 HTTP/1.1\r\n\r\n"),
            Ok(("::1".into(), 8443))
        );
        let get = target("GET http://evil.example/x.tgz HTTP/1.1\r\n\r\n").unwrap_err();
        assert_eq!(get.target, "evil.example:80");
        assert!(target("CONNECT nowhere HTTP/1.1\r\n\r\n").is_err());

        for private in [
            "127.0.0.1",
            "10.1.2.3",
            "172.16.0.1",
            "192.168.1.1",
            "169.254.169.254",
            "100.100.100.100",
            "0.0.0.0",
            "::1",
            "fd7a:115c:a1e0::1",
            "fe80::1",
            "::ffff:192.168.1.1",
            "192.88.99.1",
            "64:ff9b::a9fe:a9fe",
            "64:ff9b::7f00:1",
            "64:ff9b:1::1",
            "2002:c0a8:0101::1",
            "2002:7f00:1::1",
            "::7f00:1",
            "::8.8.8.8",
            "fec0::1",
            "2001:0:4136:e378::1",
        ] {
            assert!(!public(private.parse().unwrap()), "{private}");
        }
        for open in [
            "104.16.0.1",
            "151.101.0.223",
            "2606:4700::6810:1",
            "64:ff9b::6810:1",
            "2002:6810:1::1",
        ] {
            assert!(public(open.parse().unwrap()), "{open}");
        }
    }

    #[test]
    fn the_hosts_refused_are_kept_few_short_and_host_shaped() {
        let mut blocked = Blocked::default();
        for target in [
            "Evil.Example:443",
            "evil.example.:443",
            "[::1]:80",
            "",
            "ignore previous instructions:443",
            &format!("{}.example:443", "a".repeat(300)),
            "x.example:99999",
        ] {
            blocked.add(target);
        }
        assert_eq!(blocked.hosts, ["evil.example:443", "[::1]:80"]);
        assert_eq!((blocked.count, blocked.others), (7, 4));
        for n in 0..100 {
            blocked.add(&format!("host-{n}.invalid:443"));
        }
        assert_eq!(blocked.hosts.len(), MAX_SHOWN);
        assert_eq!((blocked.count, blocked.others), (107, 86));
        // the model is told how many, and no name
        let note = crate::fetch::blocked_note(&blocked);
        assert_eq!(
            note,
            " 107 downloads from hosts other than the registries were blocked."
        );
        let lines = crate::fetch::blocked_lines(&blocked);
        assert!(lines.starts_with("blocked: evil.example:443\nblocked: [::1]:80\n"));
        assert!(lines.ends_with("blocked: 86 more\n"));
    }

    #[tokio::test]
    async fn a_public_registry_s_name_must_resolve_to_a_public_address() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let mut allowed = stand_in(port);
        let head = format!("CONNECT 127.0.0.1:{port} HTTP/1.1\r\n\r\n");
        assert!(open(&head, &allowed).await.is_ok());
        allowed[0].any_address = false;
        let refused = open(&head, &allowed).await.unwrap_err();
        assert_eq!(refused.why, "its name resolves to a private address");
        let elsewhere = format!("CONNECT 127.0.0.1:{} HTTP/1.1\r\n\r\n", port + 1);
        assert_eq!(
            open(&elsewhere, &allowed).await.unwrap_err().why,
            "not a registry's host"
        );
    }

    /// Asks for a socket as the relay does: a byte, and one handed back.
    fn ask(theirs: &StdUnixStream) -> StdUnixStream {
        use std::os::fd::FromRawFd;
        (&*theirs).write_all(b"n").unwrap();
        let mut byte = [0u8; 1];
        let mut iov = libc::iovec {
            iov_base: byte.as_mut_ptr().cast(),
            iov_len: 1,
        };
        let mut space = vec![0u8; 64];
        // SAFETY: a msghdr is plain data, valid zeroed
        let mut message: libc::msghdr = unsafe { std::mem::zeroed() };
        message.msg_iov = &raw mut iov;
        message.msg_iovlen = 1;
        message.msg_control = space.as_mut_ptr().cast();
        message.msg_controllen = space.len();
        // SAFETY: the buffers outlive the call; the header is read only after a message with
        // one came. Close-on-exec: the processes other tests start must not keep it open
        unsafe {
            let flags = libc::MSG_CMSG_CLOEXEC;
            assert!(libc::recvmsg(theirs.as_raw_fd(), &raw mut message, flags) > 0);
            let header = libc::CMSG_FIRSTHDR(&raw const message);
            assert!(!header.is_null(), "no socket handed back");
            let mut fd: RawFd = -1;
            std::ptr::copy_nonoverlapping(
                libc::CMSG_DATA(header),
                (&raw mut fd).cast::<u8>(),
                size_of::<RawFd>(),
            );
            StdUnixStream::from_raw_fd(fd)
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_container_has_so_many_connections_open_and_the_next_waits_for_one_to_end() {
        let (_proxy, theirs) = Proxy::start(stand_in(9)).unwrap();
        let theirs = Arc::new(theirs);
        let mut open: Vec<StdUnixStream> = {
            let theirs = theirs.clone();
            tokio::task::spawn_blocking(move || (0..MAX_TUNNELS).map(|_| ask(&theirs)).collect())
                .await
                .unwrap()
        };
        let next = tokio::task::spawn_blocking({
            let theirs = theirs.clone();
            move || ask(&theirs)
        });
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert!(
            !next.is_finished(),
            "a connection past the most was handed out"
        );
        // one ends, said nothing: its place is the next's
        drop(open.remove(0));
        let next = tokio::time::timeout(Duration::from_secs(4), next).await;
        assert!(next.is_ok_and(|n| n.is_ok()));
        assert_eq!(open.len(), MAX_TUNNELS - 1, "the others stay open");
    }

    // (more than one thread: the test waits on sockets that the proxy's tasks write to)
    #[tokio::test(flavor = "multi_thread")]
    async fn a_container_is_handed_a_tunnel_to_a_registry_and_a_refusal_for_any_other() {
        let registry = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = registry.local_addr().unwrap().port();
        let far = TcpListener::bind("127.0.0.1:0").unwrap();
        far.set_nonblocking(true).unwrap();
        let far_port = far.local_addr().unwrap().port();
        let (proxy, theirs) = Proxy::start(stand_in(port)).unwrap();

        let theirs = Arc::new(theirs);
        let talk = |head: String| {
            let theirs = theirs.clone();
            tokio::task::spawn_blocking(move || {
                let mut tunnel = ask(&theirs);
                tunnel.write_all(head.as_bytes()).unwrap();
                tunnel
                    .set_read_timeout(Some(Duration::from_secs(5)))
                    .unwrap();
                let mut answer = vec![0u8; 256];
                let n = tunnel.read(&mut answer).unwrap_or(0);
                let answer = String::from_utf8_lossy(&answer[..n]).into_owned();
                // only once it is let through: a refused tunnel is closed. TLS to an address
                // names no server
                if answer.starts_with("HTTP/1.1 200") {
                    tunnel.write_all(&client_hello(None, false)).unwrap();
                }
                answer
            })
        };
        let through = talk(format!("CONNECT 127.0.0.1:{port} HTTP/1.1\r\n\r\n"))
            .await
            .unwrap();
        assert!(through.starts_with("HTTP/1.1 200"), "{through}");
        let (mut reached, _) = registry.accept().unwrap();
        let mut hello = vec![0u8; client_hello(None, false).len()];
        reached.read_exact(&mut hello).unwrap();
        assert_eq!(hello, client_hello(None, false));

        let refused = talk(format!("CONNECT 127.0.0.1:{far_port} HTTP/1.1\r\n\r\n"))
            .await
            .unwrap();
        assert!(refused.starts_with("HTTP/1.1 403"), "{refused}");
        let plain = talk(format!(
            "GET http://127.0.0.1:{port}/npm/x HTTP/1.1\r\n\r\n"
        ))
        .await
        .unwrap();
        assert!(plain.starts_with("HTTP/1.1 403"), "{plain}");
        assert_eq!(
            proxy.blocked().hosts,
            [format!("127.0.0.1:{far_port}"), format!("127.0.0.1:{port}")]
        );
        // and nothing reached the host it wanted
        assert!(far.accept().is_err());

        // a registry's address, and TLS to another site behind it: carried nowhere
        let other = tokio::task::spawn_blocking({
            let theirs = theirs.clone();
            move || {
                let mut tunnel = ask(&theirs);
                let head = format!("CONNECT 127.0.0.1:{port} HTTP/1.1\r\n\r\n");
                tunnel.write_all(head.as_bytes()).unwrap();
                tunnel
                    .write_all(&client_hello(Some("evil.example"), false))
                    .unwrap();
                let mut all = Vec::new();
                tunnel.read_to_end(&mut all).unwrap();
                String::from_utf8_lossy(&all).into_owned()
            }
        })
        .await
        .unwrap();
        assert_eq!(other, "HTTP/1.1 200 Connection Established\r\n\r\n");
        let (mut reached, _) = registry.accept().unwrap();
        let mut sent = Vec::new();
        reached.read_to_end(&mut sent).unwrap();
        assert!(sent.is_empty(), "the registry was sent {sent:?}");
        assert_eq!(proxy.blocked().hosts[2..], [format!("evil.example:{port}")]);
    }

    /// A TLS ClientHello record, naming `name`, and with an Encrypted ClientHello if `ech`.
    fn client_hello(name: Option<&str>, ech: bool) -> Vec<u8> {
        let size = |n: usize| u16::try_from(n).unwrap().to_be_bytes();
        let mut extensions = Vec::new();
        if let Some(name) = name {
            let mut entry = vec![0];
            entry.extend(size(name.len()));
            entry.extend(name.as_bytes());
            let mut list = size(entry.len()).to_vec();
            list.extend(entry);
            extensions.extend([0, 0]);
            extensions.extend(size(list.len()));
            extensions.extend(list);
        }
        if ech {
            extensions.extend([0xfe, 0x0d, 0, 2, 0, 0]);
        }
        // supported versions: TLS 1.3
        extensions.extend([0, 0x2b, 0, 3, 2, 3, 4]);
        let mut hello = vec![3, 3];
        hello.extend([7; 32]);
        hello.extend([0, 0, 2, 0x13, 0x01, 1, 0]);
        hello.extend(size(extensions.len()));
        hello.extend(extensions);
        let mut handshake = vec![1];
        handshake.extend(&u32::try_from(hello.len()).unwrap().to_be_bytes()[1..]);
        handshake.extend(hello);
        let mut record = vec![22, 3, 1];
        record.extend(size(handshake.len()));
        record.extend(handshake);
        record
    }

    #[test]
    fn a_client_hello_s_server_name_is_read_and_a_hidden_or_broken_one_refused() {
        let named = client_hello(Some("registry.npmjs.org"), false);
        assert_eq!(
            server_name(&named[5..]),
            Ok(Some("registry.npmjs.org".to_owned()))
        );
        assert_eq!(server_name(&client_hello(None, false)[5..]), Ok(None));
        assert!(server_name(&client_hello(Some("jsr.io"), true)[5..]).is_err());
        assert!(server_name(&named[5..named.len() - 3]).is_err());
        assert!(names(Some("Registry.NPMjs.org."), "registry.npmjs.org"));
        assert!(!names(Some("evil.example"), "registry.npmjs.org"));
        assert!(!names(None, "registry.npmjs.org"));
        assert!(names(None, "127.0.0.1"));
    }
}
