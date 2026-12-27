use super::*;
use std::{io::{BufRead, BufReader}, net::TcpListener, time::Duration};

#[test]
fn rejects_credentials_redirect_tricks_and_weak_validators() {
    for url in ["http://127.0.0.1.example/a", "http://localhost/a", "https://user:pw@example.org/a", "https://example.org/a?key=x", "https://example.org/a\nb"] {
        assert!(WebDav::new(url, None).is_err());
    }
    for tag in ["", "v1", "W/\"v1\"", "\"a\",\"b\"", "\"a\r\nb\""] { assert!(!strong(tag)); }
}

#[test]
fn loopback_webdav_conditional_create_update_and_race() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let client = WebDav::new(&format!("http://{}/dialogue.json", listener.local_addr().unwrap()), None).unwrap();
    let server = std::thread::spawn(move || {
        let mut value = Vec::new();
        let mut version = 0;
        for _ in 0..7 {
            let (mut socket, _) = listener.accept().unwrap();
            socket.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
            let mut reader = BufReader::new(&socket);
            let mut head = String::new();
            while !head.ends_with("\r\n\r\n") { assert_ne!(reader.read_line(&mut head).unwrap(), 0); }
            let mut body = Vec::new();
            let code = if head.starts_with("GET /dialogue.json ") {
                body.clone_from(&value);
                if version == 0 { 404 } else { 200 }
            } else {
                assert!(head.starts_with("PUT /dialogue.json "));
                let size = head.lines().find_map(|l| l.strip_prefix("Content-Length: ")).unwrap().parse().unwrap();
                let mut next = vec![0; size];
                reader.read_exact(&mut next).unwrap();
                let precondition = if version == 0 { "If-None-Match: *".to_string() } else { format!("If-Match: \"v{version}\"") };
                if head.lines().any(|l| l == precondition) {
                    version += 1;
                    value = next;
                    201
                } else { 412 }
            };
            write!(socket, "HTTP/1.1 {code} Test\r\nContent-Length: {}\r\nETag: \"v{version}\"\r\nConnection: close\r\n\r\n", body.len()).unwrap();
            socket.write_all(&body).unwrap();
        }
    });
    assert!(client.pull().unwrap().is_none());
    client.push("台本\n".as_bytes(), None).unwrap();
    assert!(client.push(b"another creator", None).is_err());
    let first = client.pull().unwrap().unwrap();
    assert_eq!(first.bytes, "台本\n".as_bytes());
    assert_eq!(first.etag, "\"v1\"");
    client.push(b"replacement", Some(&first.etag)).unwrap();
    assert!(client.push(b"stale", Some(&first.etag)).is_err());
    assert_eq!(client.pull().unwrap().unwrap().bytes, b"replacement");
    server.join().unwrap();
}
