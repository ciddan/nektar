//! Ports for servers that tests start later, or never.

use std::io;
use std::net::{Ipv4Addr, SocketAddr};
use std::sync::Mutex;

use tokio::net::TcpSocket;

/// What holds the ports given out, until the process ends.
static HELD: Mutex<Vec<TcpSocket>> = Mutex::new(Vec::new());

/// A loopback port where nothing answers, and that nothing else is given while this process runs:
/// a socket bound to it, which never listens, keeps it. A connection there is refused. A server
/// told to can still listen on it, as servers do on a port that was in use a moment ago.
pub fn held_port() -> io::Result<u16> {
    let socket = TcpSocket::new_v4()?;
    socket.set_reuseaddr(true)?;
    socket.bind(SocketAddr::from((Ipv4Addr::LOCALHOST, 0)))?;
    let port = socket.local_addr()?.port();
    HELD.lock().unwrap().push(socket);
    Ok(port)
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;
    use std::net::{TcpListener, TcpStream};

    use super::*;

    #[test]
    fn a_held_port_refuses_until_a_server_told_to_listens_there() {
        let port = held_port().unwrap();
        let address = (Ipv4Addr::LOCALHOST, port);
        let refused = TcpStream::connect(address).unwrap_err();
        assert_eq!(refused.kind(), io::ErrorKind::ConnectionRefused);
        for _ in 0..2 {
            let server = TcpListener::bind(address).unwrap();
            TcpStream::connect(address).unwrap();
            drop(server);
            TcpStream::connect(address).unwrap_err();
        }
    }

    #[test]
    fn a_held_port_is_given_to_nobody_else() {
        let held: HashSet<u16> = (0..200).map(|_| held_port().unwrap()).collect();
        assert_eq!(held.len(), 200);
        // often enough that a port free to take would come up
        for _ in 0..5000 {
            let other = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
            assert!(!held.contains(&other.local_addr().unwrap().port()));
        }
    }
}
