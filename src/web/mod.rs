//! The timeline window: a small web page served on this computer only
//! (127.0.0.1), opened in the browser.
//!
//! Protection: it listens on 127.0.0.1 only, answers only requests addressed
//! to 127.0.0.1/localhost (so other web sites cannot reach it through DNS
//! tricks), and every action that changes files needs a secret token that
//! is only inside the page it served.

use crate::engine::{Error, History, Result, display_path};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::time::Duration;

const PAGE: &str = include_str!("page.html");
/// Larger files are not shown in the window.
const MAX_PREVIEW: u64 = 2 * 1024 * 1024;

pub struct Server {
    listener: TcpListener,
    token: String,
    port: u16,
}

/// Starts listening. Port 0 picks a free port.
pub fn bind(port: u16) -> Result<Server> {
    let listener = TcpListener::bind(("127.0.0.1", port))
        .map_err(|error| Error(format!("cannot listen on 127.0.0.1:{port}: {error}")))?;
    let port = listener.local_addr()?.port();
    let seed = format!(
        "{:?} {} {:p} {port}",
        std::time::SystemTime::now(),
        std::process::id(),
        &listener
    );
    let token = blake3::hash(seed.as_bytes()).to_hex()[..32].to_string();
    Ok(Server {
        listener,
        token,
        port,
    })
}

impl Server {
    pub fn url(&self) -> String {
        format!("http://127.0.0.1:{}/", self.port)
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    pub fn token(&self) -> &str {
        &self.token
    }

    /// Answers requests until the program is stopped. The history is opened
    /// per request, so agents and other commands keep working meanwhile.
    pub fn serve(&self, open: &dyn Fn() -> Result<History>) -> Result<()> {
        for stream in self.listener.incoming().flatten() {
            let _ = self.handle(stream, open);
        }
        Ok(())
    }

    fn handle(&self, stream: TcpStream, open: &dyn Fn() -> Result<History>) -> std::io::Result<()> {
        stream.set_read_timeout(Some(Duration::from_secs(5)))?;
        let mut reader = BufReader::new(stream.try_clone()?);
        let mut request = String::new();
        reader.read_line(&mut request)?;
        let mut parts = request.split_whitespace();
        let method = parts.next().unwrap_or("").to_string();
        let target = parts.next().unwrap_or("").to_string();
        let (mut host, mut token, mut length) = (String::new(), String::new(), 0usize);
        loop {
            let mut header = String::new();
            if reader.read_line(&mut header)? == 0 {
                break;
            }
            let header = header.trim_end();
            if header.is_empty() {
                break;
            }
            if let Some((name, value)) = header.split_once(':') {
                let value = value.trim().to_string();
                match name.trim().to_ascii_lowercase().as_str() {
                    "host" => host = value,
                    "x-undone-token" => token = value,
                    "content-length" => length = value.parse().unwrap_or(0),
                    _ => {}
                }
            }
        }
        if length > 0 {
            let mut body = vec![0u8; length.min(1 << 20)];
            let _ = reader.read_exact(&mut body);
        }
        let mut stream = stream;
        let allowed = [
            format!("127.0.0.1:{}", self.port),
            format!("localhost:{}", self.port),
        ];
        if !allowed.contains(&host) {
            return respond(
                &mut stream,
                403,
                "application/json",
                br#"{"error":"forbidden"}"#,
            );
        }
        let (path, query) = target.split_once('?').unwrap_or((&target, ""));
        let post = match method.as_str() {
            "GET" => false,
            "POST" => true,
            _ => {
                return respond(
                    &mut stream,
                    405,
                    "application/json",
                    br#"{"error":"method not allowed"}"#,
                );
            }
        };
        if !post && (path == "/" || path == "/index.html") {
            let page = PAGE.replace("__TOKEN__", &self.token);
            return respond(
                &mut stream,
                200,
                "text/html; charset=utf-8",
                page.as_bytes(),
            );
        }
        if post && token != self.token {
            return respond(
                &mut stream,
                403,
                "application/json",
                br#"{"error":"missing or wrong token"}"#,
            );
        }
        let params = parse_query(query);
        let (status, body) =
            match open().and_then(|mut history| route(&mut history, post, path, &params)) {
                Ok(value) => (200, value),
                Err(error) => (400, json!({ "error": error.to_string() })),
            };
        respond(
            &mut stream,
            status,
            "application/json",
            body.to_string().as_bytes(),
        )
    }
}

fn route(
    history: &mut History,
    post: bool,
    path: &str,
    params: &HashMap<String, String>,
) -> Result<Value> {
    let number = |name: &str| -> Result<u64> {
        params
            .get(name)
            .and_then(|value| value.parse().ok())
            .ok_or_else(|| Error(format!("missing number: {name}")))
    };
    let text = |name: &str| -> Result<&String> {
        params
            .get(name)
            .ok_or_else(|| Error(format!("missing: {name}")))
    };
    match (post, path) {
        (false, "/api/state") => {
            let status = history.status()?;
            let roots: Vec<String> = status.roots.iter().map(|root| root.path.clone()).collect();
            Ok(
                json!({ "sandbox": status.sandbox, "roots": roots, "alarm_files": history.config.alarm_files, "points": history.log(usize::MAX)? }),
            )
        }
        (false, "/api/point") => Ok(json!({ "changes": history.point_changes(number("id")?)? })),
        (false, "/api/pending") => {
            if history.last_point() == 0 {
                return Ok(json!({ "since": 0, "changes": [] }));
            }
            let (since, items, _) = history.diff(None)?;
            Ok(json!({ "since": since, "changes": items }))
        }
        (false, "/api/file") => {
            let (root, rel, point) = (text("root")?, text("path")?, number("point")?);
            let view = |point: u64| -> Value {
                match history.content_at(root, rel, point, MAX_PREVIEW) {
                    Ok(None) => Value::Null,
                    Ok(Some(bytes)) => match String::from_utf8(bytes) {
                        Ok(text) => json!({ "text": text }),
                        Err(error) => json!({ "binary": true, "size": error.as_bytes().len() }),
                    },
                    Err(error) => json!({ "error": error.to_string() }),
                }
            };
            Ok(json!({ "before": view(point.saturating_sub(1)), "after": view(point) }))
        }
        (true, "/api/undo") => {
            let to = number("to")?;
            let mut only = Vec::new();
            if let (Some(root), Some(rel)) = (params.get("root"), params.get("path")) {
                let Some(root) = history
                    .config
                    .roots
                    .iter()
                    .find(|r| display_path(&r.path) == *root)
                else {
                    return Err(Error("unknown protected folder".to_string()));
                };
                if rel
                    .split('/')
                    .any(|part| part.is_empty() || part == "." || part == "..")
                {
                    return Err(Error("not a valid path".to_string()));
                }
                let mut path = PathBuf::from(&root.path);
                path.extend(rel.split('/'));
                only.push(path);
            }
            Ok(serde_json::to_value(history.undo(
                Some(to),
                &only,
                false,
            )?)?)
        }
        (true, "/api/redo") => Ok(serde_json::to_value(history.redo()?)?),
        _ => Err(Error("not found".to_string())),
    }
}

fn respond(stream: &mut TcpStream, status: u16, kind: &str, body: &[u8]) -> std::io::Result<()> {
    let reason = match status {
        200 => "OK",
        400 => "Bad Request",
        403 => "Forbidden",
        405 => "Method Not Allowed",
        _ => "Error",
    };
    let policy = if kind.starts_with("text/html") {
        "Content-Security-Policy: default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; connect-src 'self'\r\n"
    } else {
        ""
    };
    write!(
        stream,
        "HTTP/1.1 {status} {reason}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\nX-Frame-Options: DENY\r\n{policy}Connection: close\r\n\r\n",
        body.len()
    )?;
    stream.write_all(body)?;
    stream.flush()
}

fn parse_query(query: &str) -> HashMap<String, String> {
    query
        .split('&')
        .filter(|pair| !pair.is_empty())
        .map(|pair| {
            let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
            (decode(key), decode(value))
        })
        .collect()
}

fn decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => out.push(b' '),
            b'%' if i + 2 < bytes.len() => {
                if let Some(byte) = std::str::from_utf8(&bytes[i + 1..i + 3])
                    .ok()
                    .and_then(|hex| u8::from_str_radix(hex, 16).ok())
                {
                    out.push(byte);
                    i += 3;
                    continue;
                }
                out.push(b'%');
            }
            byte => out.push(byte),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}
