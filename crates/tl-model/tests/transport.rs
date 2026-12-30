use std::{
    io::{BufRead, BufReader, Read, Write},
    net::TcpListener,
    thread,
    time::Duration,
};
use tl_model::{chat_body, transport::HttpSender, Protocol, SendError, Sender};
fn server(replies: Vec<(u16, String)>) -> (String, thread::JoinHandle<Vec<(String, String)>>) {
    let socket = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", socket.local_addr().unwrap());
    let redirect = url.clone();
    let handle = thread::spawn(move || {
        let mut received = vec![];
        for (status, body) in replies {
            let (mut stream, _) = socket.accept().unwrap();
            let mut input = BufReader::new(&mut stream);
            let mut headers = String::new();
            while !headers.ends_with("\r\n\r\n") {
                assert!(input.read_line(&mut headers).unwrap() > 0)
            }
            let len = headers
                .to_lowercase()
                .lines()
                .find_map(|line| {
                    line.strip_prefix("content-length: ")
                        .and_then(|n| n.parse().ok())
                })
                .unwrap_or(0);
            let mut data = vec![0; len];
            input.read_exact(&mut data).unwrap();
            received.push((headers, String::from_utf8(data).unwrap()));
            if status == 0 {
                continue;
            }
            if status == 408 {
                thread::sleep(Duration::from_millis(500));
                continue;
            }
            let _=write!(stream,"HTTP/1.1 {status} test\r\nLocation: {redirect}/other\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",body.len());
        }
        thread::sleep(Duration::from_millis(15));
        socket.set_nonblocking(true).unwrap();
        assert!(socket.accept().is_err(), "发生未授权的重定向或重试");
        received
    });
    (url, handle)
}
#[test]
fn both_protocols_send_only_frozen_bytes_and_bearer_header() {
    let sender = HttpSender::default();
    for (protocol, path, reply) in [
        (
            Protocol::Openai,
            "/v1/chat/completions",
            r#"{"choices":[{"message":{"content":"{}"}}]}"#,
        ),
        (
            Protocol::Ollama,
            "/api/chat",
            r#"{"message":{"content":"{}"},"done":true}"#,
        ),
    ] {
        let (url, handle) = server(vec![(200, reply.into())]);
        let body = chat_body("demo", "指令", "片段1", "合成\n内容");
        assert_eq!(
            sender
                .send(
                    protocol,
                    &format!("{url}{path}"),
                    &body,
                    Some("synthetic-only")
                )
                .unwrap(),
            "{}"
        );
        let (head, actual) = handle.join().unwrap().remove(0);
        assert!(head.starts_with(&format!("POST {path} HTTP/1.1")));
        assert!(head
            .to_lowercase()
            .contains("authorization: bearer synthetic-only\r\n"));
        assert_eq!(head.matches("synthetic-only").count(), 1);
        assert_eq!(actual.as_bytes(), body.as_bytes());
    }
}
#[test]
fn redirect_timeout_disconnect_size_and_invalid_json_are_terminal() {
    for (status, reply, error) in [
        (302, "".into(), SendError::Rejected),
        (408, "".into(), SendError::Unknown),
        (0, "".into(), SendError::Unknown),
        (200, "x".repeat(1_100_000), SendError::InvalidResponse),
        (200, "bad data".into(), SendError::InvalidResponse),
    ] {
        let (url, handle) = server(vec![(status, reply)]);
        let sender = HttpSender::new(Duration::from_millis(200));
        assert_eq!(
            sender
                .send(
                    Protocol::Openai,
                    &format!("{url}/chat/completions"),
                    "{}",
                    None
                )
                .unwrap_err(),
            error
        );
        assert_eq!(handle.join().unwrap().len(), 1);
    }
}
#[test]
fn local_ollama_needs_loopback_cloud_disabled_and_a_real_local_model() {
    let sender = HttpSender::default();
    assert!(sender
        .verify_local("https://model.example.com/api/chat", "demo")
        .is_err());
    let good = r#"{"cloud":{"disabled":true}}"#;
    for (status, tags, valid) in [
        (
            good,
            r#"{"models":[{"name":"demo:latest","digest":"abc","size":21}]}"#,
            true,
        ),
        (
            good,
            r#"{"models":[{"name":"demo","digest":"abc","size":21,"remote_model":"remote"}]}"#,
            false,
        ),
        (good, "{}", false),
        ("{}", "", false),
    ] {
        let mut replies = vec![(200, status.into())];
        if !tags.is_empty() {
            replies.push((200, tags.into()))
        }
        let (url, h) = server(replies);
        assert_eq!(
            sender
                .verify_local(&format!("{url}/api/chat"), "demo")
                .is_ok(),
            valid
        );
        let requests = h.join().unwrap();
        assert!(requests[0].0.starts_with("GET /api/status "));
        if !tags.is_empty() {
            assert!(requests[1].0.starts_with("GET /api/tags "))
        }
        assert!(requests
            .iter()
            .all(|(head, body)| body.is_empty() && !head.to_lowercase().contains("authorization")));
    }
}
