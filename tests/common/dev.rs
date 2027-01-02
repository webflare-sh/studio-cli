use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::Duration;

use serde_json::Value;

pub struct Process(Child);

impl Process {
    pub fn start(dir: &Path, args: &[&str]) -> (Self, SocketAddr) {
        Self::start_command(dir, &["theme", "dev", "--host", "localhost"], args)
    }

    pub fn start_command(dir: &Path, command_args: &[&str], args: &[&str]) -> (Self, SocketAddr) {
        let mut command = Command::new(env!("CARGO_BIN_EXE_webflare-studio"));
        command.env_clear();
        // Winsock requires SystemRoot to load mswsock.dll on Windows.
        #[cfg(windows)]
        if let Some(root) = std::env::var_os("SystemRoot") {
            command.env("SystemRoot", root);
        }
        let mut process = Self(
            command
                .current_dir(dir)
                .args(command_args)
                .args(["--json", "--port", "0"])
                .args(args)
                .stdout(Stdio::piped())
                .spawn()
                .unwrap(),
        );
        let mut start = String::new();
        BufReader::new(process.0.stdout.take().unwrap())
            .read_line(&mut start)
            .unwrap();
        let message: Value = serde_json::from_str(&start).unwrap();
        let url = message["data"]["url"].as_str().unwrap();
        let addr: SocketAddr = url
            .strip_prefix("http://")
            .unwrap()
            .trim_end_matches('/')
            .parse()
            .unwrap();
        assert!(addr.ip().is_loopback());
        assert_ne!(addr.port(), 0);

        (process, addr)
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.0.kill();
        self.0.wait().unwrap();
    }
}

pub fn request(addr: SocketAddr, path: &str) -> BufReader<TcpStream> {
    let mut stream = TcpStream::connect(addr).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(15)))
        .unwrap();
    write!(stream, "GET {path} HTTP/1.1\r\nHost: {addr}\r\n\r\n").unwrap();
    BufReader::new(stream)
}

pub fn line(reader: &mut BufReader<TcpStream>) -> String {
    let mut line = String::new();
    assert_ne!(reader.read_line(&mut line).unwrap(), 0, "unexpected EOF");
    line.trim_end().into()
}

#[track_caller]
pub fn get(addr: SocketAddr, path: &str, status: u16, mime: &str) -> Vec<u8> {
    let mut reader = request(addr, path);
    let response = line(&mut reader);
    assert!(
        response.starts_with(&format!("HTTP/1.1 {status} ")),
        "{path}: {response}"
    );
    let mut headers = Vec::new();
    loop {
        let header = line(&mut reader);
        if header.is_empty() {
            break;
        }
        headers.push(header);
    }
    assert!(
        headers
            .iter()
            .any(|h| h.starts_with(&format!("Content-Type: {mime}"))),
        "{headers:?}"
    );
    let mut body = Vec::new();
    reader.read_to_end(&mut body).unwrap();
    body
}

#[track_caller]
pub fn html(addr: SocketAddr, path: &str, status: u16) -> String {
    String::from_utf8(get(addr, path, status, "text/html")).unwrap()
}

pub fn css(addr: SocketAddr, path: &str) -> String {
    String::from_utf8(get(addr, path, 200, "text/css")).unwrap()
}
