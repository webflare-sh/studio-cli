//! Minimal HTTP/1.x for one GET per connection. Keep partial requests out of
//! the way of the watcher (browsers may open speculative connections).

use std::io::{self, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::time::{Duration, Instant};

const MAX_HEADERS: usize = 8192;
const WRITE_CHUNK: usize = 128 * 1024;
const TIMEOUT: Duration = Duration::from_secs(2);

#[derive(Default)]
pub(super) struct Connections {
    reading: Vec<Pending>,
    writing: Vec<Response>,
}

struct Pending {
    stream: TcpStream,
    headers: Vec<u8>,
    start: Instant,
}

pub(super) struct Response {
    stream: TcpStream,
    bytes: Vec<u8>,
    sent: usize,
    start: Instant,
}

impl Response {
    // At most one non-blocking write per connection per tick. Keep the
    // unwritten suffix for the next tick, with an absolute response deadline.
    fn pending(&mut self) -> bool {
        if self.start.elapsed() > TIMEOUT {
            return false;
        }
        let end = (self.sent + WRITE_CHUNK).min(self.bytes.len());
        match self.stream.write(&self.bytes[self.sent..end]) {
            Ok(0) => false,
            Ok(count) => {
                self.sent += count;
                self.sent < self.bytes.len()
            }
            Err(error) => matches!(
                error.kind(),
                io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
            ),
        }
    }
}

pub(super) fn poll(
    listener: &TcpListener,
    connections: &mut Connections,
    mut handle: impl FnMut(TcpStream, &str) -> Option<Response>,
) -> io::Result<()> {
    let Connections { reading, writing } = connections;
    while reading.len() + writing.len() < 32 {
        match listener.accept() {
            Ok((stream, _)) => {
                stream.set_nonblocking(true)?;
                reading.push(Pending {
                    stream,
                    headers: Vec::new(),
                    start: Instant::now(),
                });
            }
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => break,
            Err(error) => return Err(error),
        }
    }
    let mut buffer = [0; MAX_HEADERS];
    for index in (0..reading.len()).rev() {
        let request = &mut reading[index];
        if request.start.elapsed() > TIMEOUT {
            reading.swap_remove(index);
            continue;
        }
        match request.stream.read(&mut buffer) {
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => continue,
            Ok(0) | Err(_) => {
                reading.swap_remove(index);
                continue;
            }
            Ok(count) => request.headers.extend_from_slice(&buffer[..count]),
        }
        if request.headers.len() < MAX_HEADERS
            && !request.headers.windows(4).any(|s| s == b"\r\n\r\n")
        {
            continue;
        }
        let Pending {
            stream, headers, ..
        } = reading.swap_remove(index);
        if let Some(target) = target(&headers) {
            if let Some(response) = handle(stream, target) {
                writing.push(response);
            }
        } else {
            writing.push(bad_request(stream));
        }
    }
    writing.retain_mut(Response::pending);
    Ok(())
}

fn target(headers: &[u8]) -> Option<&str> {
    if headers.len() >= MAX_HEADERS {
        return None;
    }
    let mut lines = std::str::from_utf8(headers).ok()?.lines();
    let mut parts = lines.next()?.split_ascii_whitespace();
    if parts.next()? != "GET" {
        return None;
    }
    let target = parts.next()?;
    if !target.starts_with('/') || !matches!(parts.next()?, "HTTP/1.0" | "HTTP/1.1") {
        return None;
    }
    for line in lines.take_while(|line| !line.is_empty()) {
        let (key, value) = line.split_once(':')?;
        if key.eq_ignore_ascii_case("host") {
            let value = value.trim();
            let host = value
                .rsplit_once(':')
                .filter(|(_, port)| port.parse::<u16>().is_ok())
                .map_or(value, |(name, _)| name);
            if !host.eq_ignore_ascii_case("localhost")
                && host != "[::1]"
                && !host
                    .parse::<std::net::Ipv4Addr>()
                    .is_ok_and(|ip| ip.is_loopback())
            {
                return None;
            }
        }
    }
    Some(target)
}

fn send(stream: TcpStream, status: &str, mime: &str, body: &[u8]) -> Response {
    let mut bytes = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {mime}\r\nContent-Length: {}\r\n\
        Cache-Control: no-store\r\nConnection: close\r\nX-Content-Type-Options: nosniff\r\n\
        Content-Security-Policy: default-src 'self'; style-src 'self' 'unsafe-inline'; script-src 'unsafe-inline'; form-action 'none'; base-uri 'none'; frame-ancestors 'none'\r\n\r\n",
        body.len()
    ).into_bytes();
    bytes.extend_from_slice(body);
    Response {
        stream,
        bytes,
        sent: 0,
        start: Instant::now(),
    }
}

pub(super) fn ok(stream: TcpStream, mime: &str, body: &[u8]) -> Response {
    send(stream, "200 OK", mime, body)
}

pub(super) fn html(stream: TcpStream, status: &str, html: &str) -> Response {
    send(stream, status, "text/html; charset=utf-8", html.as_bytes())
}

pub(super) fn bad_request(stream: TcpStream) -> Response {
    send(stream, "400 Bad Request", "text/plain", b"Bad request")
}

pub(super) fn not_found(stream: TcpStream) -> Response {
    send(stream, "404 Not Found", "text/plain", b"Not found")
}

pub(super) fn start_events(stream: &mut TcpStream) -> io::Result<()> {
    stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n: connected\n\n")
}

pub(super) fn asset_type(path: &str) -> &'static str {
    match path.rsplit('.').next() {
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("webp") => "image/webp",
        Some("woff2") => "font/woff2",
        _ => "application/octet-stream",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pending_write_yields_to_another_response_and_expires() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let mut connections = Connections::default();
        let mut queue = |body: &[u8]| {
            let client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
            let (stream, _) = listener.accept().unwrap();
            stream.set_nonblocking(true).unwrap();
            connections.writing.push(ok(stream, "text/plain", body));
            client
        };
        let _slow = queue(&vec![0; WRITE_CHUNK * 2]);
        let mut fast = queue(b"ready");
        listener.set_nonblocking(true).unwrap();
        poll(&listener, &mut connections, |_, _| unreachable!()).unwrap();
        assert_eq!(connections.writing.len(), 1);
        let pending = &mut connections.writing[0];
        assert!((1..=WRITE_CHUNK).contains(&pending.sent));
        fast.set_read_timeout(Some(TIMEOUT)).unwrap();
        let mut response = String::new();
        fast.read_to_string(&mut response).unwrap();
        assert!(response.ends_with("ready"));

        pending.start -= TIMEOUT;
        poll(&listener, &mut connections, |_, _| unreachable!()).unwrap();
        assert!(connections.writing.is_empty());
    }
}
