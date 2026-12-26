use axum::http::{StatusCode, header};
use serde_json::json;

use crate::iris::{Iris, LOCALHOST, MAC, NETWORK_HOST, PHONE, text};

const EVIL_HOST: &str = "evil.example:7777";
const EVIL_ORIGIN: &str = "https://evil.example";

#[tokio::test]
async fn this_computer_needs_no_pairing() {
    let iris = Iris::new();
    for host in [LOCALHOST, "127.0.0.1:7777", "LocalHost:7777"] {
        let origin = format!("http://{host}");
        for headers in [
            &[(header::HOST, host)][..],
            &[(header::HOST, host), (header::ORIGIN, &origin)],
        ] {
            let status = iris.try_command(MAC, headers).await;
            assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{headers:?}");
        }
    }
}

#[tokio::test]
async fn cross_origin_requests_and_unknown_hosts_are_rejected() {
    let iris = Iris::new();
    for (from, host, origin) in [
        (MAC, LOCALHOST, EVIL_ORIGIN),
        (MAC, LOCALHOST, "null"),
        (MAC, LOCALHOST, "http://localhost:8000"),
        (MAC, LOCALHOST, "https://localhost:7777"),
        (MAC, EVIL_HOST, "http://evil.example:7777"),
        (PHONE, NETWORK_HOST, EVIL_ORIGIN),
        (PHONE, EVIL_HOST, "http://evil.example:7777"),
        (PHONE, LOCALHOST, "http://localhost:7777"),
    ] {
        let headers = [(header::HOST, host), (header::ORIGIN, origin)];
        let status = iris.try_command(from, &headers).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{host} from {origin}");
    }
    for headers in [&[(header::HOST, EVIL_HOST)][..], &[]] {
        let status = iris.try_command(MAC, headers).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{headers:?}");
    }
}

#[tokio::test]
async fn the_usual_port_may_be_left_out() {
    let iris = Iris::with_settings("server_port = 80", |_| {});
    let headers = [
        (header::HOST, "localhost"),
        (header::ORIGIN, "http://localhost"),
    ];
    let status = iris.try_command(MAC, &headers).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
}

#[tokio::test]
async fn only_this_computer_can_read_the_code() {
    let iris = Iris::new();
    for path in ["/tv", "/tv/pairing"] {
        for (from, host) in [(PHONE, NETWORK_HOST), (PHONE, LOCALHOST), (MAC, EVIL_HOST)] {
            let status = iris.get(from, host, path).await.status();
            assert_eq!(status, StatusCode::FORBIDDEN, "{path} at {host}");
        }
    }
}

#[tokio::test]
async fn a_phone_can_control_the_tv_only_after_pairing() {
    let iris = Iris::new();
    for host in ["my-mac.local:7777", NETWORK_HOST] {
        let html = text(iris.get(PHONE, host, "/rc").await).await;
        assert!(html.contains("Pair") && !html.contains("Films"));

        let origin = format!("http://{host}");
        let unpaired = [(header::HOST, host), (header::ORIGIN, origin.as_str())];
        let status = iris.try_command(PHONE, &unpaired).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
        let status = iris.get(PHONE, host, "/api/page").await.status();
        assert_eq!(status, StatusCode::UNAUTHORIZED);

        let request = json!({ "code": iris.code(), "name": "Phone" });
        let response = iris.post(PHONE, "/api/pair", &unpaired, request).await;
        assert_eq!(response.status(), StatusCode::NO_CONTENT);
        let cookie = response.headers()[header::SET_COOKIE].to_str().unwrap();
        for attribute in ["HttpOnly", "SameSite=Lax", "Path=/", "Max-Age=31536000"] {
            assert!(cookie.contains(attribute), "{attribute}");
        }

        let cookie = format!("other=1; {}", cookie.split(';').next().unwrap());
        let paired = [
            (header::HOST, host),
            (header::ORIGIN, origin.as_str()),
            (header::COOKIE, cookie.as_str()),
        ];
        let status = iris.try_command(PHONE, &paired).await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    }
}

#[tokio::test]
async fn made_up_tokens_are_rejected() {
    let iris = Iris::new();
    let headers = [
        (header::HOST, NETWORK_HOST),
        (header::COOKIE, "iris_token=made-up"),
    ];
    let status = iris.try_command(PHONE, &headers).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn access_is_checked_before_the_request_is_read() {
    let iris = Iris::new();
    let headers = [(header::HOST, NETWORK_HOST)];
    let response = iris.post(PHONE, "/api/command", &headers, "{").await;
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    let headers = [(header::HOST, EVIL_HOST)];
    for path in ["/api/command", "/api/pair"] {
        let response = iris.post(PHONE, path, &headers, "{").await;
        assert_eq!(response.status(), StatusCode::FORBIDDEN, "{path}");
    }
}

#[tokio::test]
async fn failed_pairing_says_what_to_do() {
    let iris = Iris::new();
    let headers = [(header::HOST, NETWORK_HOST)];
    let wrong = if iris.code() == "000000" {
        "000001"
    } else {
        "000000"
    };
    let long = "a".repeat(41);
    let mut attempts = vec![
        (" ", StatusCode::BAD_REQUEST, "Enter a name"),
        (&long, StatusCode::BAD_REQUEST, "Enter a name"),
    ];
    attempts.extend([("Phone", StatusCode::FORBIDDEN, "That code is wrong"); 4]);
    attempts.extend(
        [(
            "Phone",
            StatusCode::TOO_MANY_REQUESTS,
            "Too many wrong codes",
        ); 2],
    );
    for (name, status, message) in attempts {
        let request = json!({ "code": wrong, "name": name });
        let response = iris.post(PHONE, "/api/pair", &headers, request).await;
        assert_eq!(response.status(), status, "{name}");
        assert!(text(response).await.starts_with(message), "{name}");
    }
}
