//! Tests protocol compatibility, gateway responses, and login against a local server.

use super::Session;
use crate::config::Settings;
use crate::net::Binding;
use crate::portal::PROFILES;
use crate::portal::auth::{self, LoginFields};
use crate::portal::response::{self, GatewayCode, PageField};
use crate::portal::transport::{self, Client};
use crate::status::NetworkStatus as State;
use std::io::{BufRead, BufReader, Write};
use std::net::{Ipv4Addr, TcpListener};
use std::thread;
use url::Url;

#[test]
fn route_target_matches_the_authentication_endpoint() {
    for profile in &PROFILES {
        let last = match profile.id {
            "main-campus" | "main-telecom" => 237,
            "dorm-mobile" | "dorm-telecom" => 235,
            "uestc-wifi" => 213,
            _ => panic!("missing portal route test for {}", profile.id),
        };
        assert_eq!(profile.portal_ip(), Ipv4Addr::new(10, 253, 0, last));
    }
}

#[test]
fn csharp_vector() {
    // The password exercises JSON escaping and multibyte encoding in the same request.
    let LoginFields {
        info,
        digest: hash,
        checksum,
    } = auth::login_fields("12345@dx", "X<&'中", "10.1.2.3", "1", "test-secret");
    assert_eq!(
        info,
        "{SRBX1}RIMko5UODefoN/Z7M7JzLjB4uvlY2mTSVM8cTYU6bwgcb+Kp1aiuFg889yWOvuWbQpAupThdhUXxeG5vjrNPwxmse2drO9Ow7Kd8b2DilmECaHGcVuQc1yBBJWvtACnd8t80H8SKsv3aBGUJrCN4Ov=="
    );
    assert_eq!(hash, "f947469473c8117af47956959ade8a80");
    assert_eq!(checksum, "e08735eda45a1550a8394962cb1362f519a7d366");
}

#[test]
fn wifi_fields() {
    let url = Url::parse("https://wifi.uestc.edu.cn/x?ac_id=9").unwrap();
    assert_eq!(response::access_id(&url, "").unwrap(), "9");
    assert_eq!(
        PageField::AccessController
            .extract("<input value='22' name='acid'>")
            .unwrap(),
        "22"
    );
    assert_eq!(
        PageField::AccessController
            .extract("config={ac_id:'53'}")
            .unwrap(),
        "53"
    );
    assert_eq!(
        PageField::ClientIp
            .extract("<input id=\"user_ip\" value=\"10.2.3.4\">")
            .unwrap(),
        "10.2.3.4"
    );
    assert_eq!(PageField::ClientIp.extract("ip:'127.0.0.1'"), None);
    assert_eq!(PageField::AccessController.extract("ac_id:'0'"), None);
    assert_eq!(
        PageField::ClientIp.extract("<input id='user_ip'><input value='10.0.0.1'>"),
        None
    );
    assert_eq!(
        PageField::ClientIp.extract("ip:'10.0.0.1'").as_deref(),
        Some("10.0.0.1")
    );
    assert!(response::parse_jsonp(r#"other({"error":"ok"})"#).is_err());
}

#[test]
fn gateway_codes_ignore_messages() {
    for (code, expected) in [
        ("ok", State::Online),
        ("not_online_error", State::Offline),
        ("speed_limit_error", State::RateLimited),
        ("password_error", State::Rejected),
        ("user_not_exist", State::Rejected),
        ("error", State::Unknown),
        ("future_code", State::Unknown),
    ] {
        for message in ["", "LDAP_BIND ERROR", "password_error", "ok"] {
            let body = serde_json::json!({"error":code, "error_msg":message, "suc_msg":message});
            assert_eq!(
                response::parse_jsonp(&format!("uestclink({body});"))
                    .unwrap()
                    .state(),
                expected
            );
        }
    }
    assert!(matches!(
        response::parse_jsonp(r#"{"error_msg":"password_error"}"#),
        Err(State::Unexpected)
    ));
    assert!(matches!(
        response::parse_jsonp(r#"{"error":null}"#),
        Err(State::Unexpected)
    ));
    assert!(matches!(
        response::parse_jsonp(r#"{"error":0}"#),
        Err(State::Unexpected)
    ));
    assert_eq!(
        response::parse_jsonp(r#"{"error":"ip_already_online_error"}"#)
            .unwrap()
            .error,
        GatewayCode::IpAlreadyOnlineError
    );
}

fn read_request(server: &TcpListener) -> (std::net::TcpStream, String, String) {
    let (stream, peer) = server.accept().unwrap();
    assert_eq!(peer.ip(), Ipv4Addr::LOCALHOST);
    let mut line = String::new();
    let mut reader = BufReader::new(&stream);
    reader.read_line(&mut line).unwrap();
    let headers = reader
        .lines()
        .map(Result::unwrap)
        .take_while(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
        .to_ascii_lowercase();
    (stream, line, headers)
}

#[tokio::test]
async fn redirects_share_cookies_only_within_one_probe() {
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let origin = Url::parse(&format!(
        "http://portal.invalid:{}/",
        server.local_addr().unwrap().port()
    ))
    .unwrap();
    let t = thread::spawn(move || {
        for i in 0..3 {
            let (mut stream, line, headers) = read_request(&server);
            assert_eq!(headers.contains("cookie: session=first"), i == 1);
            match i {
                0 => write!(stream, "HTTP/1.1 302 Found\r\nLocation: /login\r\nSet-Cookie: session=first; Path=/\r\nContent-Length: 0\r\n\r\n").unwrap(),
                1 => {
                    assert!(line.starts_with("GET /login "));
                    write!(stream, "HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok").unwrap();
                }
                _ => write!(stream, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n", transport::LIMIT + 1).unwrap(),
            }
        }
    });
    let session = || Session {
        origin: origin.clone(),
        profile: &PROFILES[0],
        client: Client::new(&transport::loopback(), Ipv4Addr::LOCALHOST).unwrap(),
    };
    let (url, body) = session().page(origin.clone()).await.unwrap();
    assert_eq!((url.path(), body.as_str()), ("/login", "ok"));
    assert!(matches!(
        session().send(origin.clone(), None).await,
        Err(State::Unreachable)
    ));
    t.join().unwrap();
}

#[tokio::test]
async fn local_portal() {
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let origin = Url::parse(&format!(
        "http://portal.invalid:{}/",
        server.local_addr().unwrap().port()
    ))
    .unwrap();
    let t = thread::spawn(move || {
        let replies = [
            ("rad_user_info", r#"{"error":"not_online_error"}"#),
            ("srun_portal_pc", "<input id='user_ip' value='10.1.2.3'>"),
            (
                "get_challenge",
                r#"uestclink({"error":"ok","challenge":"test-secret","client_ip":"10.1.2.3"});"#,
            ),
            ("srun_portal?", r#"{"error":"ok"}"#),
            ("rad_user_info", r#"{"error":"ok"}"#),
        ];
        for (i, (path, body)) in replies.into_iter().enumerate() {
            let (mut stream, line, headers) = read_request(&server);
            assert!(headers.contains("host: portal.invalid:"));
            assert_eq!(headers.contains("cookie: test=bound"), i > 0);
            assert!(line.contains(path));
            if path == "srun_portal?" {
                assert!(line.contains("chksum=e08735eda45a1550a8394962cb1362f519a7d366"));
                assert!(line.contains("username=12345%40dx"));
            }
            write!(
                stream,
                "HTTP/1.1 200 OK\r\nSet-Cookie: test=bound; Path=/\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            )
            .unwrap();
        }
    });
    let p = Session {
        origin,
        profile: &PROFILES[1],
        client: Client::new(&transport::loopback(), Ipv4Addr::LOCALHOST).unwrap(),
    };
    assert!(!p.allowed(&Url::parse("https://example.org").unwrap()));
    let mut s = Settings::for_kind(crate::config::Kind::Wired);
    s.username = "12345".into();
    s.password = "X<&'中".into();
    assert_eq!(p.run(Some(&s)).await, Ok(State::Online));
    t.join().unwrap();
}

#[tokio::test]
async fn failed_binding_never_uses_the_default_route() {
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    server.set_nonblocking(true).unwrap();
    let origin = Url::parse(&format!("http://{}", server.local_addr().unwrap())).unwrap();
    for binding in [
        Binding {
            id: "missing0".into(),
            ip: Ipv4Addr::LOCALHOST,
        },
        Binding {
            id: String::new(),
            ip: Ipv4Addr::LOCALHOST,
        },
        Binding {
            ip: Ipv4Addr::UNSPECIFIED,
            ..transport::loopback()
        },
    ] {
        let mut portal = Session {
            client: Client::new(&binding, Ipv4Addr::LOCALHOST).unwrap(),
            profile: &PROFILES[0],
            origin: origin.clone(),
        };
        assert!(matches!(
            portal.send(origin.clone(), None).await,
            Err(State::Unreachable)
        ));
        assert_eq!(
            server.accept().unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock
        );
    }
}
