//! The timeline window's server: answers this computer only, and refuses
//! changes without the page's secret token.

mod common;

use common::Fixture;
use serde_json::Value;
use std::io::{Read, Write};
use std::net::TcpStream;
use undone::History;

fn request(
    port: u16,
    method: &str,
    target: &str,
    host: &str,
    token: Option<&str>,
) -> (u16, String) {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
    let token = token
        .map(|token| format!("X-Undone-Token: {token}\r\n"))
        .unwrap_or_default();
    write!(
        stream,
        "{method} {target} HTTP/1.1\r\nHost: {host}\r\n{token}Content-Length: 0\r\n\r\n"
    )
    .unwrap();
    let mut reply = String::new();
    stream.read_to_string(&mut reply).unwrap();
    let status = reply[9..12].parse().unwrap();
    let body = reply.split_once("\r\n\r\n").unwrap().1.to_string();
    (status, body)
}

#[test]
fn the_timeline_works_and_refuses_strangers() {
    let fx = Fixture::new();
    fx.write("a.txt", "line 1\nline 2\n");
    let mut history = fx.open();
    history.protect(&fx.work, &[]).unwrap();
    fx.write("a.txt", "line 1\nline 2 changed\n");
    history.mark(Some("edit".into()), None).unwrap();
    drop(history);

    let server = undone::web::bind(0).unwrap();
    let (port, token) = (server.port(), server.token().to_string());
    let (data, sandbox) = (fx.data.clone(), fx.sandbox.clone());
    std::thread::spawn(move || server.serve(&|| History::open(&data, Some(&sandbox))));
    let host = format!("127.0.0.1:{port}");
    let get = |target: &str| -> Value {
        let (status, body) = request(port, "GET", target, &host, None);
        assert_eq!(status, 200, "{target}: {body}");
        serde_json::from_str(&body).unwrap()
    };

    let (status, page) = request(port, "GET", "/", &host, None);
    assert_eq!(status, 200);
    assert!(page.contains(&token));

    let state = get("/api/state");
    assert_eq!(state["points"].as_array().unwrap().len(), 2);
    let changes = get("/api/point?id=2");
    assert_eq!(changes["changes"][0]["path"], "a.txt");
    let root = changes["changes"][0]["root"].as_str().unwrap().to_string();
    let encoded: String = root.bytes().map(|b| format!("%{b:02X}")).collect();
    let file = get(&format!("/api/file?root={encoded}&path=a.txt&point=2"));
    assert_eq!(file["before"]["text"], "line 1\nline 2\n");
    assert_eq!(file["after"]["text"], "line 1\nline 2 changed\n");

    // Another web site (a different Host), a missing token or a wrong one: refused.
    assert_eq!(
        request(port, "GET", "/api/state", "evil.example:80", None).0,
        403
    );
    assert_eq!(request(port, "POST", "/api/undo?to=1", &host, None).0, 403);
    assert_eq!(
        request(port, "POST", "/api/undo?to=1", &host, Some("wrong")).0,
        403
    );
    assert_eq!(request(port, "GET", "/api/undo?to=1", &host, None).0, 400);
    assert_eq!(fx.read("a.txt"), "line 1\nline 2 changed\n");
    let (status, _) = request(
        port,
        "POST",
        &format!("/api/undo?to=1&root={encoded}&path=..%2Fx"),
        &host,
        Some(&token),
    );
    assert_eq!(status, 400);

    // With the token, going back and forth works.
    let (status, body) = request(port, "POST", "/api/undo?to=1", &host, Some(&token));
    assert_eq!(status, 200, "{body}");
    assert_eq!(fx.read("a.txt"), "line 1\nline 2\n");
    let (status, _) = request(port, "POST", "/api/redo", &host, Some(&token));
    assert_eq!(status, 200);
    assert_eq!(fx.read("a.txt"), "line 1\nline 2 changed\n");
}
