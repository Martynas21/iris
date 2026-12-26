use std::time::Duration;

use axum::http::{StatusCode, header};
use serde_json::{Value, json};
use tokio::time::{sleep, timeout};

use crate::{
    fake_browser::FakeBrowser,
    iris::{HOME_URL, Iris, LOCALHOST, MAC, text},
};

const TILE_URL: &str = "https://example.com/";

async fn iris_with_tv() -> (Iris, FakeBrowser) {
    let browser = FakeBrowser::start().await;
    (Iris::with_tv(&browser).await, browser)
}

/// The URLs that the browser was told to load since the last look.
fn loaded(browser: &FakeBrowser) -> Vec<Value> {
    let loads = browser.take("Page.navigate").into_iter();
    loads.map(|mut params| params["url"].take()).collect()
}

fn history(current: usize) -> Value {
    json!({
        "currentIndex": current,
        "entries": [
            { "id": 1, "url": HOME_URL },
            { "id": 2, "url": "https://example.com/browse" },
        ],
    })
}

#[tokio::test]
async fn starting_replaces_the_restored_tabs_with_the_home_page() {
    let (_iris, browser) = iris_with_tv().await;
    assert_eq!(browser.tabs(), ["tab-1"]);
}

#[tokio::test]
async fn opening_a_tile_closes_the_home_page_first() {
    let (iris, browser) = iris_with_tv().await;
    let open = json!({ "command": "open", "tile": "<B>films</B>" });
    assert_eq!(iris.command(open).await, Ok(json!("opened")));
    let calls = browser.take_calls();
    let methods: Vec<_> = calls.iter().map(|(method, _)| method.as_str()).collect();
    assert_eq!(methods, ["Runtime.evaluate", "Page.navigate"]);
    let script = calls[0].1["expression"].as_str().unwrap();
    assert!(script.contains("closeIris()") && script.contains(HOME_URL));
    assert_eq!(calls[1].1["url"], TILE_URL);
}

#[tokio::test]
async fn an_app_opens_even_if_the_home_page_cannot_close() {
    let (iris, browser) = iris_with_tv().await;
    browser.fail("closeIris", "no such function");
    let open = json!({ "command": "open", "tile": "<b>Films</b>" });
    assert_eq!(iris.command(open).await, Ok(json!("opened")));
    assert_eq!(loaded(&browser), [TILE_URL]);
}

#[tokio::test]
async fn pressing_home_stops_an_app_or_a_search_from_opening() {
    for (command, slow_step, result) in [
        (
            json!({ "command": "open", "tile": "<b>Films</b>" }),
            "closeIris",
            json!(true),
        ),
        (
            json!({ "command": "search", "query": "films" }),
            "search",
            json!({ "navigate": "https://example.com/films" }),
        ),
    ] {
        let (iris, browser) = iris_with_tv().await;
        browser.answer_late(slow_step, result, Duration::from_millis(300));
        browser.answer("reopenIris", json!(true));
        let (first, home) = tokio::join!(iris.command(command), async {
            sleep(Duration::from_millis(100)).await;
            iris.command(json!({ "command": "home" })).await
        });
        assert_eq!(first, Ok(json!("done")), "{slow_step}");
        assert_eq!(home, Ok(json!("opened")));
        assert!(loaded(&browser).is_empty(), "{slow_step}");
    }
}

#[tokio::test]
async fn home_reloads_only_a_page_that_is_not_home_already() {
    let (iris, browser) = iris_with_tv().await;
    let home = json!({ "command": "home" });
    browser.answer("reopenIris", json!(true));
    assert_eq!(iris.command(home.clone()).await, Ok(json!("opened")));
    assert!(loaded(&browser).is_empty());

    browser.answer("reopenIris", json!(false));
    assert_eq!(iris.command(home).await, Ok(json!("opened")));
    assert_eq!(loaded(&browser), [HOME_URL]);
}

#[tokio::test]
async fn asking_for_the_code_shows_the_home_page() {
    let (iris, browser) = iris_with_tv().await;
    let status = iris.command(json!({ "command": "show_pairing" })).await;
    assert_eq!(status, Ok(json!("pairing_shown")));
    assert_eq!(loaded(&browser), [HOME_URL]);
}

#[tokio::test]
async fn back_stops_at_the_home_page() {
    let (iris, browser) = iris_with_tv().await;
    let back = json!({ "command": "back" });
    let entries = |browser: &FakeBrowser| browser.take("Page.navigateToHistoryEntry");

    browser.answer("Page.getNavigationHistory", history(1));
    assert_eq!(iris.command(back.clone()).await, Ok(json!("done")));
    assert_eq!(entries(&browser), [json!({ "entryId": 1 })]);

    browser.answer("Page.getNavigationHistory", history(0));
    assert_eq!(iris.command(back).await, Ok(json!("done")));
    assert!(entries(&browser).is_empty());
}

#[tokio::test]
async fn a_closed_tab_is_opened_again_once() {
    let (iris, browser) = iris_with_tv().await;
    // Even when the new tab can't be brought to the front.
    browser.fail("Target.activateTarget", "failed");
    browser.answer("toggle", json!({ "done": "playing" }));
    browser.close_tabs();
    for _ in 0..2 {
        let status = iris.command(json!({ "command": "play_pause" })).await;
        assert_eq!(status, Ok(json!("playing")));
    }
    assert_eq!(browser.tabs(), ["tab-2"]);
}

#[tokio::test]
async fn only_actions_that_can_start_a_video_count_as_the_users_own() {
    let (iris, browser) = iris_with_tv().await;
    for (action, command, expected) in [
        ("toggle", json!({ "command": "play_pause" }), true),
        ("select", json!({ "command": "select", "card": "a" }), true),
        ("seek", json!({ "command": "seek", "seconds": 5 }), true),
        ("skip", json!({ "command": "skip", "seconds": -10 }), true),
        (
            "search",
            json!({ "command": "search", "query": "a" }),
            false,
        ),
        (
            "scroll_to",
            json!({ "command": "scroll_to", "card": "a" }),
            false,
        ),
    ] {
        browser.answer(action, json!({ "done": "done" }));
        assert_eq!(iris.command(command).await, Ok(json!("done")), "{action}");
        let evaluated = browser.take("Runtime.evaluate");
        assert_eq!(evaluated.len(), 1, "{action}");
        assert_eq!(evaluated[0]["userGesture"], expected, "{action}");
    }
}

#[tokio::test]
async fn the_page_can_leave_navigating_and_the_mouse_to_iris() {
    let (iris, browser) = iris_with_tv().await;
    browser.answer("select", json!({ "navigate": "https://example.com/films" }));
    let select = json!({ "command": "select", "card": "films" });
    assert_eq!(iris.command(select).await, Ok(json!("opened")));
    assert_eq!(loaded(&browser), ["https://example.com/films"]);

    let button =
        |kind| json!({ "type": kind, "x": 3.0, "y": 4.0, "button": "left", "clickCount": 1 });
    let moved = json!({ "type": "mouseMoved", "x": 3.0, "y": 4.0 });
    for (action, command, reaction, expected) in [
        (
            "point",
            json!({ "command": "point", "x": 0.1, "y": 0.1 }),
            json!({ "move_to": { "x": 3, "y": 4 } }),
            vec![moved.clone()],
        ),
        (
            "tap",
            json!({ "command": "tap" }),
            json!({ "click": { "x": 3, "y": 4 } }),
            vec![moved, button("mousePressed"), button("mouseReleased")],
        ),
        (
            "wheel",
            json!({ "command": "scroll", "by": 0.5 }),
            json!({ "wheel": { "x": 3, "y": 4, "by": 360 } }),
            vec![json!({ "type": "mouseWheel", "x": 3.0, "y": 4.0, "deltaX": 0, "deltaY": 360.0 })],
        ),
    ] {
        browser.answer(action, reaction);
        assert_eq!(iris.command(command).await, Ok(json!("done")), "{action}");
        assert_eq!(
            browser.take("Input.dispatchMouseEvent"),
            expected,
            "{action}"
        );
    }
}

#[tokio::test]
async fn volume_changes_are_remembered_for_the_next_page() {
    let (iris, browser) = iris_with_tv().await;
    let scripts = |browser: &FakeBrowser| -> String {
        let evaluated = browser.take("Runtime.evaluate");
        evaluated
            .iter()
            .map(|params| {
                let script = params["expression"].as_str().unwrap();
                script.rsplit_once(")(").unwrap().1.to_owned()
            })
            .collect()
    };
    browser.answer("get_audio", json!({ "level": 50, "muted": false }));
    for (command, expected) in [
        ("volume_up", json!({ "volume": 60 })),
        ("volume_down", json!({ "volume": 40 })),
        ("mute", json!("muted")),
    ] {
        let status = iris.command(json!({ "command": command })).await;
        assert_eq!(status, Ok(expected), "{command}");
    }
    let sent = scripts(&browser);
    assert!(sent.contains(r#""action":"set_audio","argument":{"level":60,"muted":false}"#));

    iris.get(MAC, LOCALHOST, "/api/page").await;
    let sent = scripts(&browser);
    assert!(sent.contains(r#""action":"read","argument":{"level":50,"muted":true}"#));
}

#[tokio::test]
async fn volume_needs_a_video() {
    let (iris, browser) = iris_with_tv().await;
    let status = iris.command(json!({ "command": "volume_up" })).await;
    assert_eq!(status, Ok(json!("no_video")));
    assert_eq!(browser.take("Runtime.evaluate").len(), 1);
}

#[tokio::test]
async fn phones_can_read_the_page_and_tell_whether_it_is_home() {
    let (iris, browser) = iris_with_tv().await;
    for (url, is_home) in [(HOME_URL, true), ("https://example.com/", false)] {
        let page = json!({
            "url": url,
            "searchable": false,
            "sections": [],
            "rows": [],
            "details": null,
            "player": null,
        });
        browser.answer("read", page.clone());
        let response = iris.get(MAC, LOCALHOST, "/api/page").await;
        assert_eq!(response.status(), StatusCode::OK);
        let mut expected = page;
        expected["home"] = is_home.into();
        let read: Value = serde_json::from_str(&text(response).await).unwrap();
        assert_eq!(read, expected);
    }
}

#[tokio::test]
async fn failures_are_explained() {
    let (iris, browser) = iris_with_tv().await;
    let open = json!({ "command": "open", "tile": "Music" });
    assert_eq!(iris.command(open).await, Err("no tile named Music".into()));

    browser.answer("Page.navigate", json!({ "errorText": "net::ERR_FAILED" }));
    let open = json!({ "command": "open", "tile": "<b>Films</b>" });
    let error = iris.command(open).await.unwrap_err();
    assert_eq!(error, format!("could not open {TILE_URL}: net::ERR_FAILED"));

    let toggle = json!({ "command": "play_pause" });
    let exception = json!({ "description": "NotAllowedError: play() failed\n    at <anonymous>" });
    let details = json!({ "text": "Uncaught", "exception": exception });
    browser.answer(
        "toggle",
        json!({ "result": {}, "exceptionDetails": details }),
    );
    let error = iris.command(toggle.clone()).await.unwrap_err();
    assert_eq!(
        error,
        "the page refused the command: NotAllowedError: play() failed"
    );

    browser.fail("toggle", "Target crashed");
    let error = iris.command(toggle).await.unwrap_err();
    assert_eq!(error, "Runtime.evaluate failed: Target crashed");
}

#[tokio::test]
async fn a_command_finishes_even_if_the_phone_disconnects() {
    let (iris, browser) = iris_with_tv().await;
    browser.answer_late(
        "tap",
        json!({ "click": { "x": 3, "y": 4 } }),
        Duration::from_millis(200),
    );
    let headers = [(header::HOST, LOCALHOST)];
    let tap = iris.post(MAC, "/api/command", &headers, json!({ "command": "tap" }));
    let answer = timeout(Duration::from_millis(100), tap).await;
    assert!(answer.is_err(), "the tap finished too soon to test this");
    sleep(Duration::from_millis(400)).await;
    assert_eq!(browser.take("Input.dispatchMouseEvent").len(), 3);
}
