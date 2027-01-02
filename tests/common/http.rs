use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, ErrorKind, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::process::Command;
use std::thread;
use std::time::Duration;

use serde_json::Value;

use super::{TOKEN, run};

pub struct Request {
    pub line: String,
    pub headers: BTreeMap<String, String>,
    pub body: Vec<u8>,
}

impl Request {
    fn read(stream: &TcpStream, token: &str) -> Self {
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let mut reader = BufReader::new(stream);
        let mut lines = reader.by_ref().lines();
        let line = lines.next().unwrap().unwrap();
        let mut headers = BTreeMap::new();
        for header in lines {
            let header = header.unwrap();
            if header.is_empty() {
                break;
            }
            let (name, value) = header.split_once(':').unwrap();
            assert!(
                headers
                    .insert(name.to_ascii_lowercase(), value.trim().to_owned())
                    .is_none()
            );
        }
        assert!(headers["authorization"] == format!("Bearer {token}"));
        assert!(!headers.contains_key("transfer-encoding"));
        let size = headers
            .get("content-length")
            .map_or(0, |n| n.parse().unwrap());
        let mut body = vec![0; size];
        reader.read_exact(&mut body).unwrap();
        Self {
            line,
            headers,
            body,
        }
    }
}

pub struct Mock {
    listener: TcpListener,
    pub token: &'static str,
}

impl Mock {
    pub fn new() -> Self {
        Self::with_token(TOKEN)
    }

    pub fn with_token(token: &'static str) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        Self { listener, token }
    }

    pub fn url(&self) -> String {
        format!("http://{}", self.listener.local_addr().unwrap())
    }

    pub fn exchange(
        &self,
        command: &mut Command,
        exit: i32,
        status: u16,
        body: Value,
    ) -> (String, Request) {
        let (output, [request]) = self.exchanges(command, exit, [(status, body)]);
        (output, request)
    }

    // Serve exactly the scripted requests while the subprocess runs. Returning
    // an error on an unexpected retry lets the child exit without a timeout.
    pub fn exchanges<const N: usize>(
        &self,
        command: &mut Command,
        exit: i32,
        responses: [(u16, Value); N],
    ) -> (String, [Request; N]) {
        let mut responses = responses.into_iter();
        let mut requests = Vec::new();
        let output = thread::scope(|scope| {
            let child = scope.spawn(|| run(command, exit));
            while !child.is_finished() {
                match self.listener.accept() {
                    Ok((mut stream, _)) => {
                        stream.set_nonblocking(false).unwrap();
                        requests.push(Request::read(&stream, self.token));
                        let (status, body) = responses.next().unwrap_or((500, Value::Null));
                        if status != 0 {
                            // Use null in the script for a response with no body.
                            let text = if body.is_null() {
                                String::new()
                            } else {
                                body.to_string()
                            };
                            write!(stream, "HTTP/1.1 {status} Mock\r\n").unwrap();
                            if status == 302 {
                                write!(stream, "Location: {}/redirected\r\n", self.url()).unwrap();
                            }
                            write!(stream, "Content-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{text}", text.len()).unwrap();
                        }
                    }
                    Err(error) if error.kind() == ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(5))
                    }
                    Err(error) => panic!("{error}"),
                }
            }
            child.join().unwrap()
        });
        assert!(!output.contains(self.token), "token leaked");
        self.assert_no_connections();
        let requests = requests
            .try_into()
            .unwrap_or_else(|requests: Vec<Request>| {
                panic!("expected {N} requests, got {}", requests.len())
            });
        (output, requests)
    }

    pub fn assert_no_connections(&self) {
        assert_eq!(
            self.listener.accept().unwrap_err().kind(),
            ErrorKind::WouldBlock
        );
    }
}

pub fn response(text: &str, ok: bool) -> Value {
    let mut envelope: Value = serde_json::from_str(text).unwrap();
    assert_eq!(envelope["ok"], ok);
    assert_eq!(envelope["schemaVersion"], 1);
    envelope[if ok { "data" } else { "error" }].take()
}
