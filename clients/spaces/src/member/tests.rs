use super::*;
use serde_json::json;
use std::{
    io::{BufRead, BufReader, Read, Write},
    net::TcpListener,
    sync::mpsc,
    time::Duration,
};

fn test_key() -> String {
    format!("sat_{}", "a1".repeat(32))
}

#[test]
fn server_is_a_single_secure_origin() {
    for invalid in [
        "",
        "file:///tmp/x",
        "ws://localhost",
        "http://example.test",
        "http://localhost.example",
        "https://alice@team.test",
        "https://name:password@team.test",
        "https://team.test/path",
        "https://team.test//",
        "https://team.test/group/..",
        "https://team.test?key=sat_fake",
        "https://team.test/#page-1",
        "https://team.test\\@example.test",
        "https://team.test\n.header",
        "https://%61.test",
    ] {
        assert_eq!(
            origin(invalid).as_deref().err().map(String::as_str),
            Some(ORIGIN)
        );
    }
    assert_eq!(
        origin(" HTTPS://Board.Test:443/ ").unwrap(),
        "https://board.test"
    );
    assert_eq!(origin("http://[::1]:7490").unwrap(), "http://[::1]:7490");
    assert_eq!(
        origin("http://localhost:9000").unwrap(),
        "http://localhost:9000"
    );
    assert_eq!(
        origin("http://127.0.0.1:7490/").unwrap(),
        "http://127.0.0.1:7490"
    );
}

#[test]
fn credentials_are_strict_and_errors_are_safe_to_display() {
    let address = "https://team.test";
    let key = test_key();
    for invalid in [
        "",
        "machine-token",
        &key[1..],
        &key[..67],
        &key.to_ascii_uppercase(),
        &format!("{key}\nAuthorization: other"),
    ] {
        assert!(Member::new(address, invalid).is_err());
    }
    assert!(Member::new(address, &format!(" {key}\n")).is_ok());
    let secret_url = format!("{address}?token={key}");
    assert!(Member::new(&secret_url, &key).is_err_and(|e| !e.contains(&key)));
    assert_eq!(Resource::Docs.path(), "/hub/docs");
    assert_eq!(Resource::Issues.path(), "/hub/issues");
}

#[test]
fn status_and_json_validation_do_not_echo_remote_error_payloads() {
    assert_eq!(status(409).unwrap_err(), CONFLICT);
    assert_eq!(status(401).unwrap_err(), ACCESS_DENIED);
    for code in [301, 302, 307, 308, 400, 404, 429, 500] {
        assert!(status(code).is_err());
    }
    assert!(decode(b"[]").is_err());
    assert!(decode(b"not-json").is_err());
    assert_eq!(decode(br#"{"pages":[]}"#).unwrap(), json!({"pages":[]}));
    assert_eq!(decode(&vec![0; MAX_REPLY + 1]).unwrap_err(), OVERSIZED);
}

fn response(headers: &'static str, body: &'static str) -> Result<Value, String> {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let client = Member::new(&origin, &test_key()).unwrap();
    let (tx, rx) = mpsc::channel();
    client
        .request(Resource::Docs, json!({"action":"list"}), move |answer| {
            tx.send(answer).unwrap()
        })
        .unwrap();
    let (mut stream, _) = listener.accept().unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(3)))
        .unwrap();
    let mut read = BufReader::new(&stream);
    let mut request = String::new();
    while !request.ends_with("\r\n\r\n") {
        assert!(request.len() < 8192 && read.read_line(&mut request).unwrap() > 0);
    }
    assert!(request.starts_with("POST /hub/docs HTTP/1.1\r\n"));
    assert!(request.contains(&format!("authorization: Bearer {}\r\n", test_key())));
    assert!(request.contains("cache-control: no-store\r\n"));
    let mut data = [0; 17];
    read.read_exact(&mut data).unwrap();
    assert_eq!(&data, br#"{"action":"list"}"#);
    write!(
        stream,
        "HTTP/1.1 {headers}\r\nConnection: close\r\n\r\n{body}"
    )
    .unwrap();
    drop(stream);
    // Keep the listener alive to catch any second request or redirect.
    let answer = rx.recv_timeout(Duration::from_secs(3)).unwrap();
    listener.set_nonblocking(true).unwrap();
    assert!(
        listener
            .accept()
            .is_err_and(|e| e.kind() == std::io::ErrorKind::WouldBlock)
    );
    answer
}

#[test]
fn member_posts_only_to_the_chosen_resource_without_following_a_redirect() {
    assert!(response("307 Temporary Redirect\r\nLocation: /rpc", "").is_err());
    assert_eq!(
        response("401 Unauthorized", "a private server error").unwrap_err(),
        ACCESS_DENIED
    );
    assert_eq!(
        response("200 OK\r\nContent-Length: 33554433", "").unwrap_err(),
        OVERSIZED
    );
    assert_eq!(
        response("200 OK", r#"{"pages":[]}"#).unwrap(),
        json!({"pages":[]})
    );
}
