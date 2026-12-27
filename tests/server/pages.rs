use std::time::Instant;

use axum::http::{StatusCode, header};
use iris::protocol::TvCommand;
use qrcode::{QrCode, render::svg};
use serde_json::{Value, json};

use crate::iris::{Iris, LOCALHOST, MAC, NETWORK_HOST, PHONE, text};

#[tokio::test]
async fn pages_show_tiles_with_escaped_names_and_cannot_be_framed() {
    let iris = Iris::new();
    for path in ["/tv", "/rc"] {
        let response = iris.get(MAC, LOCALHOST, path).await;
        assert_eq!(response.status(), StatusCode::OK);
        let policy = &response.headers()[header::CONTENT_SECURITY_POLICY];
        assert_eq!(policy, "frame-ancestors 'none'");
        let html = text(response).await;
        assert!(html.contains("Films"));
        assert!(!html.contains("<b>Films"));
    }
}

#[tokio::test]
async fn pages_have_the_theme_and_the_tv_page_the_locale_if_it_is_known() {
    let iris = Iris::new();
    let html = text(iris.get(MAC, LOCALHOST, "/tv").await).await;
    assert!(html.contains(r#"data-theme="hills""#));
    assert!(!html.contains("data-locale"));

    let iris = Iris::with_settings("server_port = 7777\ntheme = \"sea\"", |state| {
        state.locale = Some("en-GB".into());
    });
    let html = text(iris.get(MAC, LOCALHOST, "/tv").await).await;
    assert!(html.contains(r#"data-theme="sea""#));
    assert!(html.contains(r#"data-locale="en-GB""#));
    // The remote, and the form to pair.
    for (from, host) in [(MAC, LOCALHOST), (PHONE, NETWORK_HOST)] {
        let html = text(iris.get(from, host, "/rc").await).await;
        assert!(html.contains(r#"data-theme="sea""#), "{host}");
    }
}

/// The values of an attribute in a page.
fn attributes<'a>(html: &'a str, name: &str) -> Vec<&'a str> {
    html.split(&format!(r#" {name}=""#))
        .skip(1)
        .map(|rest| rest.split_once('"').unwrap().0)
        .collect()
}

#[tokio::test]
async fn the_files_that_pages_load_exist() {
    let iris = Iris::new();
    for page in ["/tv", "/rc"] {
        let html = text(iris.get(MAC, LOCALHOST, page).await).await;
        let mut paths = attributes(&html, "src");
        paths.extend(attributes(&html, "href"));
        paths.retain(|path| path.starts_with('/'));
        let mut paths: Vec<_> = paths.into_iter().map(str::to_owned).collect();
        assert!(!paths.is_empty(), "{page}");
        while let Some(path) = paths.pop() {
            let response = iris.get(PHONE, "192.168.1.10:7777", &path).await;
            assert_eq!(response.status(), StatusCode::OK, "{path}");
            let (folder, name) = path.rsplit_once('/').unwrap();
            let kind = match name.rsplit_once('.').unwrap().1 {
                "css" => "text/css",
                "js" => "text/javascript",
                other => panic!("unexpected {other} file"),
            };
            assert_eq!(response.headers()[header::CONTENT_TYPE], kind, "{path}");
            let script = text(response).await;
            let elsewhere = script.split(r#"from "/"#).skip(1);
            paths.extend(elsewhere.map(|rest| format!("/{}", rest.split_once('"').unwrap().0)));
            let imports = script.split(r#"from "./"#).skip(1);
            paths.extend(imports.map(|rest| {
                let (name, _) = rest.split_once('"').unwrap();
                format!("{folder}/{name}")
            }));
        }
    }
}

#[tokio::test]
async fn the_code_and_its_picture_are_shown_however_many_phones_are_paired() {
    let iris = Iris::new();
    for name in ["First", "Second", "Third"] {
        let code = iris.code();
        let body = text(iris.get(MAC, LOCALHOST, "/tv/pairing").await).await;
        let shown: Value = serde_json::from_str(&body).unwrap();
        assert_eq!(shown["code"], code);
        let url = iris.state.remote_urls().pop().unwrap();
        let link = QrCode::new(format!("{url}#{code}")).unwrap();
        assert_eq!(shown["qr"], link.render::<svg::Color>().build());
        let now = Instant::now();
        iris.state.pairing.pair(&code, name, now).unwrap();
    }
}

#[tokio::test]
async fn the_remotes_buttons_send_commands_that_exist() {
    let iris = Iris::new();
    let html = text(iris.get(MAC, LOCALHOST, "/rc").await).await;
    let commands = attributes(&html, "data-command");
    for name in ["home", "back", "play_pause", "mute", "skip", "open"] {
        assert!(commands.contains(&name), "{name}");
    }
    for name in commands {
        let command = json!({ "command": name, "tile": "", "card": "", "seconds": 0 });
        assert!(
            serde_json::from_value::<TvCommand>(command).is_ok(),
            "{name}"
        );
    }
}
