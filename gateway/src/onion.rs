//! The onion listener: a second port for the traffic tor's onion service
//! forwards, and nothing else.
//!
//! Every onion visitor reaches the gateway from tor on the same host, so the
//! socket's address says nothing about who is asking. tor's
//! `HiddenServiceExportCircuitID haproxy` puts a PROXY protocol (version 1)
//! line in front of each connection, whose source address carries the ID
//! of the circuit the request came on:
//!
//! ```text
//! PROXY TCP6 fc00:dead:beef:4dad::0:2a ::1 42 80\r\n
//! ```
//!
//! That address is the onion client's key ([`ClientKey::circuit`]): a
//! circuit is one visitor as far as the gateway can tell. A circuit costs
//! little to replace, so the onion side's limits stand apart from the
//! clearnet side's: the listener serves its own [`AppState`], whose
//! per-client tables and global ceilings are its own, and a flood on one side
//! cannot fill the other's tables or spend its ceilings.
//!
//! On this listener `X-Forwarded-For` is never read: no peer is a trusted
//! proxy, and a connection without a PROXY line is closed unanswered.
//!
//! [`AppState`]: crate::http::AppState
//! [`ClientKey::circuit`]: crate::limit::ClientKey::circuit

use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

use axum::extract::connect_info::Connected;
use axum::extract::{ConnectInfo, Request};
use axum::middleware::Next;
use axum::response::Response;
use axum::serve::{IncomingStream, Listener};
use tokio::io::AsyncReadExt;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{Semaphore, mpsc};

/// The longest PROXY version 1 line, `\r\n` included (the protocol's own
/// bound).
pub const MAX_LINE: usize = 107;

/// How long a new connection has to send its PROXY line. tor sends it at
/// once, before any of the client's bytes.
pub const HEADER_TIMEOUT: Duration = Duration::from_secs(5);

/// Connections whose PROXY line is still awaited, at most.
const PENDING_MAX: usize = 1024;

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum ProxyError {
    #[error("not a PROXY version 1 line")]
    Malformed,
    #[error("a PROXY line with no source address (UNKNOWN)")]
    Unknown,
}

/// The source address of a PROXY version 1 line, `\r\n` included.
pub fn parse_v1(line: &[u8]) -> Result<SocketAddr, ProxyError> {
    let line = std::str::from_utf8(line).map_err(|_| ProxyError::Malformed)?;
    let line = line.strip_suffix("\r\n").ok_or(ProxyError::Malformed)?;
    if line.len() + 2 > MAX_LINE {
        return Err(ProxyError::Malformed);
    }
    let mut parts = line.split(' ');
    if parts.next() != Some("PROXY") {
        return Err(ProxyError::Malformed);
    }
    let family = parts.next().ok_or(ProxyError::Malformed)?;
    if family == "UNKNOWN" {
        return Err(ProxyError::Unknown);
    }
    let fields: Vec<&str> = parts.collect();
    let [src, dst, src_port, dst_port] = fields[..] else {
        return Err(ProxyError::Malformed);
    };
    let addr = |s: &str| s.parse::<IpAddr>().map_err(|_| ProxyError::Malformed);
    let (src, dst) = (addr(src)?, addr(dst)?);
    let family_matches = match family {
        "TCP4" => src.is_ipv4() && dst.is_ipv4(),
        "TCP6" => src.is_ipv6() && dst.is_ipv6(),
        _ => false,
    };
    if !family_matches {
        return Err(ProxyError::Malformed);
    }
    // Decimal, no sign, no leading zero (the protocol's own form).
    let port = |s: &str| {
        let canonical = !s.is_empty()
            && s.bytes().all(|b| b.is_ascii_digit())
            && (s == "0" || !s.starts_with('0'));
        canonical
            .then(|| s.parse::<u16>().ok())
            .flatten()
            .ok_or(ProxyError::Malformed)
    };
    let src_port = port(src_port)?;
    port(dst_port)?;
    Ok(SocketAddr::new(src, src_port))
}

/// Read a connection's PROXY line, and not one byte past it.
async fn read_header(stream: &mut TcpStream) -> Option<SocketAddr> {
    let mut line = Vec::with_capacity(MAX_LINE);
    let read = async {
        // One byte at a time: what follows the line is the client's
        // request, which must stay in the socket for the HTTP server.
        while line.len() < MAX_LINE {
            let byte = stream.read_u8().await.ok()?;
            line.push(byte);
            if line.ends_with(b"\r\n") {
                return Some(());
            }
        }
        None
    };
    tokio::time::timeout(HEADER_TIMEOUT, read).await.ok()??;
    parse_v1(&line).ok()
}

/// The address of an onion request's client as its PROXY line gave it: the
/// circuit's address, never the socket's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CircuitAddr(pub SocketAddr);

/// A listener that hands on only connections whose PROXY line was read,
/// each with the address the line gave. Lines are read off the accept
/// loop, so a connection that is slow to send one holds up no other.
pub struct OnionListener {
    local: SocketAddr,
    ready: mpsc::Receiver<(TcpStream, CircuitAddr)>,
}

impl OnionListener {
    pub fn new(listener: TcpListener) -> std::io::Result<Self> {
        let local = listener.local_addr()?;
        let (tx, ready) = mpsc::channel(PENDING_MAX);
        tokio::spawn(accept_loop(listener, tx));
        Ok(Self { local, ready })
    }
}

async fn accept_loop(listener: TcpListener, tx: mpsc::Sender<(TcpStream, CircuitAddr)>) {
    let pending = Arc::new(Semaphore::new(PENDING_MAX));
    loop {
        let Ok(permit) = pending.clone().acquire_owned().await else {
            return;
        };
        // The listener goes when the server does, not at the next
        // connection after it.
        let accepted = tokio::select! {
            accepted = listener.accept() => accepted,
            () = tx.closed() => return,
        };
        let mut stream = match accepted {
            Ok((stream, _)) => stream,
            Err(e) => {
                // As axum's own accept loop: a full descriptor table clears
                // as connections close.
                tracing::debug!(error = %e, "onion listener: accept failed");
                tokio::time::sleep(Duration::from_secs(1)).await;
                continue;
            }
        };
        let conn_tx = tx.clone();
        tokio::spawn(async move {
            let _permit = permit;
            // A connection with no PROXY line is closed unanswered: without
            // a circuit there is no client to charge.
            if let Some(addr) = read_header(&mut stream).await {
                let _ = conn_tx.send((stream, CircuitAddr(addr))).await;
            }
        });
    }
}

impl Listener for OnionListener {
    type Io = TcpStream;
    type Addr = CircuitAddr;

    async fn accept(&mut self) -> (Self::Io, Self::Addr) {
        match self.ready.recv().await {
            Some(conn) => conn,
            // The accept loop only ends when the server is gone.
            None => std::future::pending().await,
        }
    }

    fn local_addr(&self) -> std::io::Result<Self::Addr> {
        Ok(CircuitAddr(self.local))
    }
}

impl Connected<IncomingStream<'_, OnionListener>> for CircuitAddr {
    fn connect_info(stream: IncomingStream<'_, OnionListener>) -> Self {
        *stream.remote_addr()
    }
}

/// Give an onion request the circuit's address as its peer, where the
/// handlers read a peer from: they limit by it as the onion side's state
/// says ([`crate::http::AppState::client_key`]).
pub async fn circuit_as_peer(request: Request, next: Next) -> Response {
    let mut request = request;
    if let Some(ConnectInfo(CircuitAddr(addr))) = request
        .extensions()
        .get::<ConnectInfo<CircuitAddr>>()
        .copied()
    {
        request.extensions_mut().insert(ConnectInfo(addr));
    }
    next.run(request).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tors_header_gives_the_circuits_address() {
        let got = parse_v1(b"PROXY TCP6 fc00:dead:beef:4dad::0:2a ::1 42 80\r\n").unwrap();
        assert_eq!(
            got,
            "[fc00:dead:beef:4dad::2a]:42"
                .parse::<SocketAddr>()
                .unwrap()
        );
        let got = parse_v1(b"PROXY TCP4 192.0.2.1 192.0.2.2 56324 443\r\n").unwrap();
        assert_eq!(got, "192.0.2.1:56324".parse::<SocketAddr>().unwrap());
    }

    #[test]
    fn anything_else_is_refused() {
        for bad in [
            &b"PROXY TCP6 fc00:dead:beef:4dad::1 ::1 1 80"[..],
            b"PROXY TCP6 fc00:dead:beef:4dad::1 ::1 1 80\n",
            b"PROXY TCP4 fc00:dead:beef:4dad::1 ::1 1 80\r\n",
            b"PROXY TCP6 192.0.2.1 192.0.2.2 1 80\r\n",
            b"PROXY TCP6 fc00:dead:beef:4dad::1 ::1 01 80\r\n",
            b"PROXY TCP6 fc00:dead:beef:4dad::1 ::1 65536 80\r\n",
            b"PROXY TCP6 fc00:dead:beef:4dad::1 ::1 +1 80\r\n",
            b"PROXY TCP6 fc00:dead:beef:4dad::1 ::1 1\r\n",
            b"PROXY TCP6 fc00:dead:beef:4dad::1 ::1 1 80 9\r\n",
            b"PROXY  TCP6 fc00:dead:beef:4dad::1 ::1 1 80\r\n",
            b"proxy TCP6 fc00:dead:beef:4dad::1 ::1 1 80\r\n",
            b"GET / HTTP/1.1\r\n",
            b"\r\n",
        ] {
            assert_eq!(
                parse_v1(bad),
                Err(ProxyError::Malformed),
                "{:?}",
                String::from_utf8_lossy(bad)
            );
        }
        assert_eq!(parse_v1(b"PROXY UNKNOWN\r\n"), Err(ProxyError::Unknown));
    }

    #[tokio::test]
    async fn the_port_is_let_go_when_the_listener_is_dropped() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        drop(OnionListener::new(listener).unwrap());
        for _ in 0..100 {
            if TcpListener::bind(addr).await.is_ok() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("{addr} still bound after the listener was dropped");
    }

    #[tokio::test]
    async fn the_header_is_read_and_the_request_left_in_the_socket() {
        use tokio::io::AsyncWriteExt;
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let mut onion = OnionListener::new(listener).unwrap();
        // One connection that never sends a line holds up nothing.
        let _silent = TcpStream::connect(addr).await.unwrap();
        let mut garbage = TcpStream::connect(addr).await.unwrap();
        garbage.write_all(b"GET / HTTP/1.1\r\n\r\n").await.unwrap();
        let mut client = TcpStream::connect(addr).await.unwrap();
        client
            .write_all(b"PROXY TCP6 fc00:dead:beef:4dad::1:7 ::1 7 80\r\nGET /")
            .await
            .unwrap();
        let (mut stream, CircuitAddr(peer)) = onion.accept().await;
        assert_eq!(
            peer,
            "[fc00:dead:beef:4dad::1:7]:7"
                .parse::<SocketAddr>()
                .unwrap()
        );
        let mut rest = [0u8; 5];
        stream.read_exact(&mut rest).await.unwrap();
        assert_eq!(&rest, b"GET /");
        // The connection with no PROXY line was closed unanswered (reset,
        // when what it sent was left unread).
        let mut buf = [0u8; 1];
        match garbage.read(&mut buf).await {
            Ok(n) => assert_eq!(n, 0),
            Err(e) => assert_eq!(e.kind(), std::io::ErrorKind::ConnectionReset),
        }
    }
}
