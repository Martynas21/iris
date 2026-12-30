use std::time::Duration;

use axum::http::{StatusCode, header};
use iris::{
    browser::{DevTools, Session},
    config::Tile,
};
use serde_json::{Value, json};
use tokio::time::{sleep, timeout};

use crate::{
    fake_browser::{Call, FakeBrowser},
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
    let browser = FakeBrowser::start().await;
    let devtools = DevTools::new(browser.port).unwrap();
    Session::attach(devtools, HOME_URL.into()).await.unwrap();
    let mut calls = browser.take_calls();
    calls.retain(|(method, _)| method != "Target.getTargets");
    let expected = [
        (
            "Target.createTarget",
            json!({ "url": HOME_URL, "newWindow": true, "background": true }),
        ),
        ("Target.activateTarget", json!({ "targetId": "tab-1" })),
        // Not the service worker, which isn't a tab.
        ("Target.closeTarget", json!({ "targetId": "restored" })),
    ];
    assert_eq!(calls, expected.map(|(name, params)| (name.into(), params)));
}

#[tokio::test]
async fn opening_a_tile_closes_the_home_page_first() {
    let (iris, browser) = iris_with_tv().await;
    let open = json!({ "command": "open", "tile": "<B>films</B>" });
    assert_eq!(iris.command(open).await, Ok(json!("opened")));
    let calls = browser.take_calls();
    let position = |wanted: &str| calls.iter().position(|(method, _)| method == wanted);
    let script = calls[position("Runtime.evaluate").unwrap()].1["expression"].as_str();
    let script = script.unwrap();
    assert!(script.contains("closeIris()") && script.contains(HOME_URL));
    // The app is only shown once it's there.
    assert!(position("Runtime.evaluate") < position("Page.navigate"));
    assert!(position("Page.navigate") < position("Target.activateTarget"));
    assert_eq!(calls[position("Page.navigate").unwrap()].1["url"], TILE_URL);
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
async fn home_and_back_stop_an_app_or_a_search_from_opening() {
    let open = json!({ "command": "open", "tile": "<b>Films</b>" });
    let search = json!({ "command": "search", "query": "films" });
    let found = json!({ "navigate": "https://example.com/films" });
    for (command, slow_step, result, stop, stopped) in [
        (&open, "closeIris", json!(true), "home", "opened"),
        (&open, "closeIris", json!(true), "back", "done"),
        (&search, "search", found, "home", "opened"),
    ] {
        let (iris, browser) = iris_with_tv().await;
        browser.answer("Page.getNavigationHistory", history(0));
        browser.answer_late(slow_step, result, Duration::from_millis(300));
        browser.answer("reopenIris", json!(true));
        let (first, second) = tokio::join!(iris.command(command.clone()), async {
            sleep(Duration::from_millis(100)).await;
            iris.command(json!({ "command": stop })).await
        });
        assert_eq!(first, Ok(json!("done")), "{slow_step}, {stop}");
        assert_eq!(second, Ok(json!(stopped)));
        assert!(loaded(&browser).is_empty(), "{slow_step}, {stop}");
    }
}

#[tokio::test]
async fn home_stops_an_app_that_is_already_loading() {
    let (iris, browser) = iris_with_tv().await;
    let aborted = json!({ "errorText": "net::ERR_ABORTED" });
    browser.answer_late("Page.navigate", aborted, Duration::from_millis(300));
    browser.answer("reopenIris", json!(true));
    let open = json!({ "command": "open", "tile": "<b>Films</b>" });
    let (open, home) = tokio::join!(iris.command(open), async {
        sleep(Duration::from_millis(100)).await;
        iris.command(json!({ "command": "home" })).await
    });
    assert_eq!((open, home), (Ok(json!("done")), Ok(json!("opened"))));
    assert_eq!(browser.take("Page.stopLoading").len(), 1);
}

#[tokio::test]
async fn an_app_opens_even_if_the_home_page_is_stuck() {
    let (iris, browser) = iris_with_tv().await;
    browser.answer_late("closeIris", json!(true), Duration::from_mins(1));
    let open = iris.command(json!({ "command": "open", "tile": "<b>Films</b>" }));
    let status = timeout(Duration::from_secs(5), open).await.unwrap();
    assert_eq!(status, Ok(json!("opened")));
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
    let calls = browser.take_calls();
    // The home page may have been closing for an app.
    let script = calls.last().unwrap().1["expression"].as_str().unwrap();
    assert!(script.contains("reopenIris"));
    let left = |(method, _): &Call| method == "Page.navigateToHistoryEntry";
    assert!(!calls.iter().any(left));
}

#[tokio::test]
async fn a_closed_tab_is_opened_again_once() {
    let (iris, browser) = iris_with_tv().await;
    // Even when the new tab can't be brought to the front.
    browser.fail("Target.activateTarget", "failed");
    browser.answer("toggle", json!({ "done": "playing" }));
    browser.close_tabs().await;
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
async fn setting_or_restoring_the_volume_counts_as_the_users_own() {
    let (iris, browser) = iris_with_tv().await;
    let gestures = |browser: &FakeBrowser| -> Vec<Value> {
        let evaluated = browser.take("Runtime.evaluate").into_iter();
        evaluated
            .map(|mut params| params["userGesture"].take())
            .collect()
    };
    iris.get(MAC, LOCALHOST, "/api/page").await;
    assert_eq!(gestures(&browser), [false]);
    browser.answer("get_audio", json!({ "level": 50, "muted": true }));
    let volume_up = json!({ "command": "volume_up" });
    iris.command(volume_up).await.unwrap();
    iris.get(MAC, LOCALHOST, "/api/page").await;
    assert_eq!(gestures(&browser), [false, true, true]);
}

#[tokio::test]
async fn pages_may_choose_where_sound_plays_but_need_not_be_able_to() {
    let (iris, browser) = iris_with_tv().await;
    browser.fail("Browser.setPermission", "not supported");
    let skip = json!({ "command": "skip", "seconds": 10 });
    browser.answer("skip", json!({ "done": "done" }));
    assert!(iris.command(skip).await.is_ok());
    assert_eq!(
        browser.take("Browser.setPermission"),
        [json!({ "permission": { "name": "speaker-selection" }, "setting": "granted" })]
    );
}

#[tokio::test]
async fn volume_changes_from_two_phones_take_turns() {
    let (iris, browser) = iris_with_tv().await;
    let audio = json!({ "level": 50, "muted": false });
    browser.answer_late("get_audio", audio, Duration::from_millis(100));
    let volume_up = || iris.command(json!({ "command": "volume_up" }));
    let (first, second) = tokio::join!(volume_up(), volume_up());
    assert!(first.is_ok() && second.is_ok());
    let evaluated = browser.take("Runtime.evaluate").into_iter();
    // Only setting the volume counts as the user's own action.
    let is_setting: Vec<_> = evaluated
        .map(|params| params["userGesture"] == true)
        .collect();
    assert_eq!(is_setting, [false, true, false, true]);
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

fn scroll(by: f64) -> Value {
    json!({ "command": "scroll", "by": by })
}

fn wheel(by: f64) -> Value {
    json!({ "wheel": { "x": 3, "y": 4, "by": by } })
}

/// How far each turn of the wheel since the last look went.
fn turns(browser: &FakeBrowser) -> Vec<f64> {
    let events = browser.take("Input.dispatchMouseEvent").into_iter();
    events
        .filter(|event| event["type"] == "mouseWheel")
        .map(|event| {
            assert_eq!((&event["x"], &event["y"]), (&json!(3.0), &json!(4.0)));
            event["deltaY"].as_f64().unwrap()
        })
        .collect()
}

#[tokio::test]
async fn scrolling_is_spread_over_small_steps_that_add_up() {
    let (iris, browser) = iris_with_tv().await;
    browser.answer("wheel", wheel(200.0));
    for _ in 0..2 {
        assert_eq!(iris.command(scroll(0.2)).await, Ok(json!("done")));
    }
    sleep(Duration::from_secs(1)).await;
    let turns = turns(&browser);
    assert!(turns.len() > 5, "{turns:?}");
    assert!(
        turns.iter().all(|by| *by > 0.0 && *by <= 200.0),
        "{turns:?}"
    );
    assert!((turns.iter().sum::<f64>() - 400.0).abs() < 0.001);
}

#[tokio::test]
async fn scrolling_the_other_way_drops_what_was_left() {
    let (iris, browser) = iris_with_tv().await;
    browser.answer("wheel", wheel(5000.0));
    iris.command(scroll(1.0)).await.unwrap();
    browser.answer("wheel", wheel(-100.0));
    iris.command(scroll(-0.1)).await.unwrap();
    sleep(Duration::from_secs(1)).await;
    let turns = turns(&browser);
    let first_back = turns.iter().position(|by| *by < 0.0).unwrap();
    assert!(turns[first_back..].iter().all(|by| *by < 0.0), "{turns:?}");
    assert!((turns[first_back..].iter().sum::<f64>() + 100.0).abs() < 0.001);
}

#[tokio::test]
async fn a_tap_or_another_page_stops_the_scrolling() {
    for command in ["tap", "home"] {
        let (iris, browser) = iris_with_tv().await;
        browser.answer("wheel", wheel(5000.0));
        browser.answer("tap", json!({ "click": { "x": 3, "y": 4 } }));
        iris.command(scroll(1.0)).await.unwrap();
        iris.command(json!({ "command": command })).await.unwrap();
        turns(&browser);
        sleep(Duration::from_millis(200)).await;
        assert!(turns(&browser).is_empty(), "{command}");
    }
}

#[tokio::test]
async fn commands_share_one_connection_to_the_tab() {
    let (iris, browser) = iris_with_tv().await;
    browser.answer("point", json!({ "move_to": { "x": 3, "y": 4 } }));
    for _ in 0..3 {
        let point = json!({ "command": "point", "x": 0.1, "y": 0.1 });
        iris.command(point).await.unwrap();
    }
    assert_eq!(browser.connections(), 1);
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
        ("set_volume", json!({ "volume": 37 })),
        ("mute", json!("muted")),
    ] {
        let status = iris
            .command(json!({ "command": command, "level": 37 }))
            .await;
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
            "fullscreen": false,
            "searchable": false,
            "pad": false,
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
        expected["field"] = Value::Null;
        expected["ready"] = json!([]);
        expected["cast"] = Value::Null;
        let read: Value = serde_json::from_str(&text(response).await).unwrap();
        assert_eq!(read, expected);
    }
}

/// What the page was asked to do about filling the screen, and when the browser was brought forward.
fn fullscreen_steps(browser: &FakeBrowser) -> Vec<String> {
    let calls = browser.take_calls().into_iter();
    calls
        .filter_map(|(method, params)| {
            if method == "Target.activateTarget" {
                return Some("to front".to_owned());
            }
            let script = params["expression"].as_str()?;
            let (_, change) = script.rsplit_once(r#""action":"fullscreen","argument":""#)?;
            Some(change.split('"').next().unwrap().to_owned())
        })
        .collect()
}

fn page(fullscreen: bool) -> Value {
    json!({
        "url": "https://example.com/",
        "fullscreen": fullscreen,
        "searchable": false,
        "pad": false,
        "sections": [],
        "rows": [],
        "details": null,
        "player": null,
    })
}

#[tokio::test]
async fn the_browser_comes_to_the_front_only_if_it_refuses_to_fill_the_screen() {
    let (iris, browser) = iris_with_tv().await;
    let toggle = json!({ "command": "fullscreen" });
    browser.take_calls();
    browser.answer("fullscreen", json!({ "done": "fullscreen" }));
    assert_eq!(iris.command(toggle.clone()).await, Ok(json!("fullscreen")));
    assert_eq!(fullscreen_steps(&browser), ["toggle"]);

    browser.answer("fullscreen", json!({ "done": "refused" }));
    assert_eq!(iris.command(toggle).await, Ok(json!("refused")));
    let steps = fullscreen_steps(&browser);
    assert_eq!(steps[..3], ["toggle", "to front", "toggle"]);
    let is_front = |step: &&String| *step == "to front";
    assert_eq!(steps.iter().filter(is_front).count(), 1, "{steps:?}");
}

#[tokio::test]
async fn a_tap_that_the_browser_refused_to_fill_the_screen_for_is_retried() {
    let (iris, browser) = iris_with_tv().await;
    browser.answer("tap", json!({ "click": { "x": 3, "y": 4 } }));
    browser.answer("fullscreen", json!({ "done": "done" }));
    browser.take_calls();
    let tap = json!({ "command": "tap" });
    assert_eq!(iris.command(tap).await, Ok(json!("done")));
    assert_eq!(fullscreen_steps(&browser), ["retry"]);
}

#[tokio::test]
async fn new_pages_fill_the_screen_until_it_is_left() {
    let (iris, browser) = iris_with_tv().await;
    let look = || iris.get(MAC, LOCALHOST, "/api/page");
    browser.answer("read", page(false));
    look().await;
    assert!(
        fullscreen_steps(&browser)
            .iter()
            .all(|step| step != "restore")
    );

    // It doesn't matter whether Iris or the site itself filled the screen.
    browser.answer("read", page(true));
    look().await;
    browser.answer("read", page(false));
    browser.answer("fullscreen", json!({ "done": "fullscreen" }));
    let read: Value = serde_json::from_str(&text(look().await).await).unwrap();
    assert_eq!(read["fullscreen"], true);
    assert_eq!(fullscreen_steps(&browser), ["restore"]);

    browser.answer("fullscreen", json!({ "done": "windowed" }));
    look().await;
    look().await;
    assert_eq!(fullscreen_steps(&browser), ["restore"]);
}

fn page_with_video(video: &str, paused: bool) -> Value {
    let mut page = page(false);
    page["url"] = format!("https://example.com/{video}").into();
    page["player"] = json!({
        "title": video,
        "subtitle": "",
        "image": "",
        "position": 0.0,
        "duration": 60.0,
        "paused": paused,
        "seekable": true,
        "level": 50,
        "muted": false,
        "actions": [],
        "menus": [],
    });
    page
}

#[tokio::test]
async fn a_video_fills_the_screen_whenever_it_starts() {
    let (iris, browser) = iris_with_tv().await;
    let look = async |shown: Value| {
        browser.answer("read", shown);
        browser.take_calls();
        iris.get(MAC, LOCALHOST, "/api/page").await;
        fullscreen_steps(&browser)
    };
    browser.answer("fullscreen", json!({ "done": "fullscreen" }));
    assert!(look(page_with_video("a", true)).await.is_empty());
    assert_eq!(look(page_with_video("a", false)).await, ["fill"]);

    // Someone who leaves full screen during a video isn't put back into it.
    browser.answer("fullscreen", json!({ "done": "windowed" }));
    let toggle = json!({ "command": "fullscreen" });
    assert_eq!(iris.command(toggle).await, Ok(json!("windowed")));
    assert!(look(page_with_video("a", false)).await.is_empty());
    assert!(look(page_with_video("a", false)).await.is_empty());

    // Another video, or the same one after a pause, is a new start.
    browser.answer("fullscreen", json!({ "done": "refused" }));
    assert_eq!(
        look(page_with_video("b", false)).await[..2],
        ["fill", "to front"]
    );
    assert!(look(page_with_video("b", false)).await.is_empty());
    look(page_with_video("b", true)).await;
    browser.answer("fullscreen", json!({ "done": "fullscreen" }));
    assert_eq!(look(page_with_video("b", false)).await, ["fill"]);
}

#[tokio::test]
async fn resuming_a_video_fills_the_screen_without_waiting_for_a_phone_to_look() {
    let (iris, browser) = iris_with_tv().await;
    let press = json!({ "command": "play_pause" });
    browser.answer("fullscreen", json!({ "done": "fullscreen" }));
    browser.take_calls();
    browser.answer("toggle", json!({ "done": "paused" }));
    assert_eq!(iris.command(press.clone()).await, Ok(json!("paused")));
    assert!(fullscreen_steps(&browser).is_empty());

    browser.answer("toggle", json!({ "done": "playing" }));
    assert_eq!(iris.command(press.clone()).await, Ok(json!("playing")));
    assert_eq!(fullscreen_steps(&browser), ["fill"]);

    // The video plays even if it can't fill the screen.
    browser.fail("fullscreen", "no");
    assert_eq!(iris.command(press).await, Ok(json!("playing")));
}

#[tokio::test]
async fn failures_are_explained() {
    let (iris, browser) = iris_with_tv().await;
    let open = json!({ "command": "open", "tile": "Games" });
    assert_eq!(iris.command(open).await, Err("no tile named Games".into()));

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

/// Iris after a tap has opened another tab, `tab-2`.
async fn iris_with_new_tab() -> (Iris, FakeBrowser) {
    let (iris, browser) = iris_with_tv().await;
    browser.answer("tap", json!({ "click": { "x": 3, "y": 4 } }));
    browser.answer("fullscreen", json!({ "done": "done" }));
    browser.answer("point", json!({ "move_to": { "x": 3, "y": 4 } }));
    browser.open_tab_from("tab-1");
    let tap = json!({ "command": "tap" });
    assert_eq!(iris.command(tap).await, Ok(json!("done")));
    browser.take_calls();
    (iris, browser)
}

/// The tab that a command goes to, which is the last one that Iris connected to.
async fn tab_on_tv(iris: &Iris, browser: &FakeBrowser) -> String {
    let point = json!({ "command": "point", "x": 0.1, "y": 0.1 });
    iris.command(point).await.unwrap();
    browser.last_used_tab()
}

#[tokio::test]
async fn a_tab_that_a_tap_opens_is_followed() {
    let (iris, browser) = iris_with_new_tab().await;
    assert_eq!(tab_on_tv(&iris, &browser).await, "tab-2");
}

#[tokio::test]
async fn a_tab_that_opens_late_is_followed_when_the_page_is_read() {
    let (iris, browser) = iris_with_tv().await;
    browser.answer("point", json!({ "move_to": { "x": 3, "y": 4 } }));
    browser.answer("read", page(false));
    assert_eq!(tab_on_tv(&iris, &browser).await, "tab-1");
    browser.open_tab_from("tab-1");
    iris.get(MAC, LOCALHOST, "/api/page").await;
    assert_eq!(tab_on_tv(&iris, &browser).await, "tab-2");
}

#[tokio::test]
async fn tabs_from_elsewhere_are_not_followed() {
    let (iris, browser) = iris_with_tv().await;
    browser.answer("point", json!({ "move_to": { "x": 3, "y": 4 } }));
    browser.answer("read", page(false));
    browser.open_tab_from("restored");
    browser.open_tab();
    iris.get(MAC, LOCALHOST, "/api/page").await;
    assert_eq!(tab_on_tv(&iris, &browser).await, "tab-1");
    assert_eq!(browser.tabs(), ["tab-1", "tab-2", "tab-3"]);
}

#[tokio::test]
async fn only_one_of_several_new_tabs_stays() {
    let (iris, browser) = iris_with_tv().await;
    browser.answer("point", json!({ "move_to": { "x": 3, "y": 4 } }));
    browser.answer("read", page(false));
    browser.open_tab_from("tab-1");
    browser.open_tab_from("tab-1");
    iris.get(MAC, LOCALHOST, "/api/page").await;
    assert_eq!(browser.tabs(), ["tab-1", "tab-2"]);
    assert_eq!(tab_on_tv(&iris, &browser).await, "tab-2");
}

#[tokio::test]
async fn back_closes_a_tab_at_its_start_and_returns_to_its_opener() {
    let (iris, browser) = iris_with_new_tab().await;
    let entries = json!([{ "id": 7, "url": "https://example.com/car" }]);
    let start = json!({ "currentIndex": 0, "entries": entries });
    browser.answer("Page.getNavigationHistory", start);
    let back = json!({ "command": "back" });
    assert_eq!(iris.command(back).await, Ok(json!("done")));
    assert_eq!(browser.tabs(), ["tab-1"]);
    let calls = browser.take_calls();
    let activated: Vec<_> = calls
        .iter()
        .filter(|(method, _)| method == "Target.activateTarget")
        .map(|(_, params)| &params["targetId"])
        .collect();
    assert_eq!(activated, ["tab-1"]);
    let left = |(method, _): &Call| method == "Page.navigateToHistoryEntry";
    assert!(!calls.iter().any(left));
    assert_eq!(tab_on_tv(&iris, &browser).await, "tab-1");
}

#[tokio::test]
async fn back_inside_a_new_tab_goes_back_a_page() {
    let (iris, browser) = iris_with_new_tab().await;
    let entries = json!([
        { "id": 7, "url": "https://example.com/car" },
        { "id": 8, "url": "https://example.com/car/photos" },
    ]);
    let history = json!({ "currentIndex": 1, "entries": entries });
    browser.answer("Page.getNavigationHistory", history);
    iris.command(json!({ "command": "back" })).await.unwrap();
    let went = browser.take("Page.navigateToHistoryEntry");
    assert_eq!(went, [json!({ "entryId": 7 })]);
    assert_eq!(browser.tabs(), ["tab-1", "tab-2"]);
}

#[tokio::test]
async fn home_and_open_close_the_tabs_that_the_home_tab_opened() {
    for (command, left) in [
        (json!({ "command": "home" }), vec!["tab-1"]),
        (
            json!({ "command": "open", "tile": "<b>Films</b>" }),
            vec!["tab-1", "tab-3"],
        ),
    ] {
        let (iris, browser) = iris_with_new_tab().await;
        assert_eq!(iris.command(command).await, Ok(json!("opened")));
        assert_eq!(browser.tabs(), left);
        assert_eq!(tab_on_tv(&iris, &browser).await, *left.last().unwrap());
    }
}

#[tokio::test]
async fn a_tab_that_closes_itself_leads_back_to_its_opener() {
    let (iris, browser) = iris_with_new_tab().await;
    browser.close_tab("tab-2").await;
    assert_eq!(tab_on_tv(&iris, &browser).await, "tab-1");
    assert!(browser.take("Target.createTarget").is_empty());
    assert_eq!(browser.tabs(), ["tab-1"]);
}

fn field() -> Value {
    json!({ "id": "1:1", "label": "Make", "text": "Audi", "kind": "text" })
}

/// The keys and text that the page got, and when its script ran.
fn typed(browser: &FakeBrowser) -> Vec<Value> {
    let calls = browser.take_calls().into_iter();
    calls
        .filter_map(|(method, params)| match method.as_str() {
            "Runtime.evaluate" => Some(json!("script")),
            "Input.dispatchKeyEvent" | "Input.insertText" => Some(params),
            _ => None,
        })
        .collect()
}

#[tokio::test]
async fn typing_replaces_what_is_in_the_field() {
    let (iris, browser) = iris_with_tv().await;
    let all = json!({ "type": "rawKeyDown", "commands": ["selectAll"] });
    let delete = json!({ "type": "rawKeyDown", "commands": ["deleteBackward"] });
    // Inserting nothing would leave the old text.
    for (text, last) in [("BMW", json!({ "text": "BMW" })), ("", delete)] {
        browser.answer("type", json!({ "insert": text }));
        let command = json!({ "command": "type", "field": "1:1", "text": text });
        assert_eq!(iris.command(command).await, Ok(json!("done")));
        assert_eq!(typed(&browser), [json!("script"), all.clone(), last]);
    }
    browser.answer("type", json!({ "done": "no_field" }));
    let command = json!({ "command": "type", "field": "1:1", "text": "a" });
    assert_eq!(iris.command(command).await, Ok(json!("no_field")));
    assert_eq!(typed(&browser), ["script"]);
}

#[tokio::test]
async fn enter_is_a_real_key() {
    let (iris, browser) = iris_with_tv().await;
    browser.answer("enter", json!({ "press_enter": null }));
    let command = json!({ "command": "enter", "field": "1:1" });
    assert_eq!(iris.command(command).await, Ok(json!("done")));
    let key = json!({ "key": "Enter", "code": "Enter", "windowsVirtualKeyCode": 13 });
    let (mut down, mut up) = (key.clone(), key);
    down["type"] = "keyDown".into();
    down["text"] = "\r".into();
    up["type"] = "keyUp".into();
    assert_eq!(typed(&browser), [json!("script"), down, up]);
}

#[tokio::test]
async fn texts_from_two_requests_do_not_mix() {
    let (iris, browser) = iris_with_tv().await;
    browser.answer("type", json!({ "insert": "BMW" }));
    let slow = Duration::from_millis(50);
    browser.answer_late("Input.dispatchKeyEvent", json!({}), slow);
    let type_it = || iris.command(json!({ "command": "type", "field": "1:1", "text": "BMW" }));
    let (first, second) = tokio::join!(type_it(), type_it());
    assert!(first.is_ok() && second.is_ok());
    let steps = typed(&browser);
    assert_eq!(steps.len(), 6);
    assert_eq!(steps[..3], steps[3..]);
}

#[tokio::test]
async fn the_pointer_and_a_tap_answer_with_a_field() {
    let (iris, browser) = iris_with_tv().await;
    let over = json!({ "move_to": { "x": 3, "y": 4, "field": field() } });
    browser.answer("point", over);
    browser.answer("tap", json!({ "click": { "x": 3, "y": 4 } }));
    browser.answer("fullscreen", json!({ "done": "done" }));
    browser.answer("get_field", field());
    let answer = async |command: Value| -> Value {
        let headers = [(header::HOST, LOCALHOST)];
        let response = iris.post(MAC, "/api/command", &headers, command).await;
        serde_json::from_str(&text(response).await).unwrap()
    };
    let expected = json!({ "status": "done", "field": field() });
    let point = json!({ "command": "point", "x": 0.1, "y": 0.1 });
    assert_eq!(answer(point).await, expected);
    assert_eq!(answer(json!({ "command": "tap" })).await, expected);

    // A page that's leaving can't answer, but the tap has worked.
    browser.fail("get_field", "gone");
    let tap = answer(json!({ "command": "tap" })).await;
    assert_eq!(tap, json!({ "status": "done" }));
}

#[tokio::test]
async fn a_dropdown_is_answered_with_its_options_and_not_clicked() {
    let (iris, browser) = iris_with_tv().await;
    let option = json!({ "id": "option:1:1:0:Audi", "title": "Audi", "on": true });
    let menus = json!([{ "title": "Make", "options": [option] }]);
    browser.answer("tap", json!({ "choose": menus }));
    // It was focused before, and has nothing to do with the tap.
    browser.answer("get_field", field());
    let headers = [(header::HOST, LOCALHOST)];
    let tap = json!({ "command": "tap" });
    let response = iris.post(MAC, "/api/command", &headers, tap).await;
    let answer: Value = serde_json::from_str(&text(response).await).unwrap();
    assert_eq!(answer, json!({ "status": "done", "menus": menus }));
    assert!(browser.take("Input.dispatchMouseEvent").is_empty());
}

#[tokio::test]
async fn an_advert_that_opens_behind_a_followed_tab_is_closed() {
    let start =
        json!({ "currentIndex": 0, "entries": [{ "id": 7, "url": "https://example.com/car" }] });
    for (command, left) in [
        (None, vec!["tab-1", "tab-2"]),
        (Some("back"), vec!["tab-1"]),
        (Some("home"), vec!["tab-1"]),
    ] {
        let (iris, browser) = iris_with_new_tab().await;
        browser.answer("read", page(false));
        browser.answer("Page.getNavigationHistory", start.clone());
        browser.open_tab_from("tab-1");
        if let Some(command) = command {
            iris.command(json!({ "command": command })).await.unwrap();
        }
        iris.get(MAC, LOCALHOST, "/api/page").await;
        assert_eq!(browser.tabs(), left, "{command:?}");
        assert_eq!(tab_on_tv(&iris, &browser).await, *left.last().unwrap());
    }
}

#[tokio::test]
async fn home_closes_a_tab_that_was_not_followed_yet() {
    let (iris, browser) = iris_with_tv().await;
    browser.open_tab_from("tab-1");
    iris.command(json!({ "command": "home" })).await.unwrap();
    assert_eq!(browser.tabs(), ["tab-1"]);
}

#[tokio::test]
async fn of_several_new_tabs_the_one_on_the_same_site_stays() {
    let (iris, browser) = iris_with_tv().await;
    browser.answer("read", page(false));
    browser.set_url("tab-1", "https://www.cars.example/results");
    let advert = browser.open_tab_from("tab-1");
    let listing = browser.open_tab_from("tab-1");
    browser.set_url(&advert, "https://adverts.example/");
    browser.set_url(&listing, "https://m.cars.example/car");
    iris.get(MAC, LOCALHOST, "/api/page").await;
    assert_eq!(browser.tabs(), ["tab-1".to_owned(), listing]);
}

async fn open(iris: &Iris, tile: &str) -> Result<Value, String> {
    iris.command(json!({ "command": "open", "tile": tile }))
        .await
}

async fn go(iris: &Iris, command: &str) {
    iris.command(json!({ "command": command })).await.unwrap();
}

/// Iris with an app open in `tab-2`, in front of the home page in `tab-1`.
async fn iris_with_app() -> (Iris, FakeBrowser) {
    let (iris, browser) = iris_with_tv().await;
    browser.answer("reopenIris", json!(true));
    browser.answer("point", json!({ "move_to": { "x": 3, "y": 4 } }));
    browser.answer("read", page(false));
    assert_eq!(open(&iris, "<b>Films</b>").await, Ok(json!("opened")));
    (iris, browser)
}

/// Waits until a tab has been asked for something. A slow computer can take a while.
async fn until_called(browser: &FakeBrowser, tab: &str, name: &str) {
    let called = async {
        while !browser.calls_to(tab).iter().any(|call| call == name) {
            sleep(Duration::from_millis(5)).await;
        }
    };
    let result = timeout(Duration::from_secs(10), called).await;
    assert!(result.is_ok(), "{tab} was never asked for {name}");
}

/// The tabs that were brought forward since the last look, in order.
fn activated(browser: &FakeBrowser) -> Vec<Value> {
    let calls = browser.take("Target.activateTarget").into_iter();
    calls.map(|mut params| params["targetId"].take()).collect()
}

#[tokio::test]
async fn an_app_keeps_its_tab() {
    let (iris, browser) = iris_with_app().await;
    assert_eq!(activated(&browser), ["tab-2"]);
    go(&iris, "home").await;
    assert_eq!(activated(&browser), ["tab-1"]);
    assert_eq!(open(&iris, "<b>Films</b>").await, Ok(json!("opened")));
    assert!(!browser.calls_to("tab-1").contains(&"closeIris".to_owned()));
    let calls = browser.take_calls();
    let has = |wanted: &str| calls.iter().any(|(method, _)| method == wanted);
    assert!(!has("Page.navigate") && !has("Target.createTarget"));
    assert_eq!(browser.tabs(), ["tab-1", "tab-2"]);
    assert_eq!(tab_on_tv(&iris, &browser).await, "tab-2");
}

#[tokio::test]
async fn leaving_an_app_silences_it_until_it_is_shown_again() {
    let (iris, browser) = iris_with_app().await;
    browser.take_calls();
    go(&iris, "home").await;
    let quieted = |tab: &str| -> Vec<String> {
        let calls = browser.calls_to(tab).into_iter();
        calls.filter(|name| name.ends_with("quiet")).collect()
    };
    assert_eq!(quieted("tab-2"), ["quiet"]);
    assert_eq!(quieted("tab-1"), ["unquiet"]);
    let calls = browser.take_calls();
    let is_quieting = |(_, params): &Call| {
        let script = params["expression"].as_str().unwrap_or_default();
        script.contains("irisQuiet") && script.ends_with("(true)")
    };
    let is_activating = |(method, _): &Call| method == "Target.activateTarget";
    let quiet = calls.iter().position(is_quieting).unwrap();
    assert!(quiet < calls.iter().position(is_activating).unwrap());
    // Pages that it goes on to load are silent as well.
    let is_lasting = |(method, _): &Call| method == "Page.addScriptToEvaluateOnNewDocument";
    assert!(calls.iter().any(is_lasting));

    open(&iris, "<b>Films</b>").await.unwrap();
    assert_eq!(quieted("tab-2"), ["unquiet"]);
    assert_eq!(quieted("tab-1"), ["quiet"]);
}

#[tokio::test]
async fn each_app_has_its_own_tab() {
    let (iris, browser) = iris_with_app().await;
    assert_eq!(open(&iris, "Music").await, Ok(json!("opened")));
    assert_eq!(browser.tabs(), ["tab-1", "tab-2", "tab-3"]);
    assert_eq!(tab_on_tv(&iris, &browser).await, "tab-3");
    open(&iris, "<b>Films</b>").await.unwrap();
    assert_eq!(tab_on_tv(&iris, &browser).await, "tab-2");
}

#[tokio::test]
async fn an_app_keeps_the_tabs_it_opened() {
    let (iris, browser) = iris_with_app().await;
    let listing = browser.open_tab_from("tab-2");
    iris.get(MAC, LOCALHOST, "/api/page").await;
    go(&iris, "home").await;
    assert_eq!(tab_on_tv(&iris, &browser).await, "tab-1");
    open(&iris, "<b>Films</b>").await.unwrap();
    assert_eq!(tab_on_tv(&iris, &browser).await, listing);
    assert_eq!(browser.tabs(), ["tab-1", "tab-2", "tab-3"]);
}

#[tokio::test]
async fn back_leaves_an_app_at_its_first_page_without_closing_it() {
    let first = json!({ "id": 2, "url": TILE_URL });
    let blank = json!({ "id": 1, "url": "about:blank" });
    for (index, entries) in [(0, json!([first])), (1, json!([blank, first]))] {
        let (iris, browser) = iris_with_app().await;
        let history = json!({ "currentIndex": index, "entries": entries });
        browser.answer("Page.getNavigationHistory", history);
        let back = iris.command(json!({ "command": "back" })).await;
        assert_eq!(back, Ok(json!("done")));
        assert!(browser.take("Page.navigateToHistoryEntry").is_empty());
        assert_eq!(tab_on_tv(&iris, &browser).await, "tab-1");
        assert_eq!(browser.tabs(), ["tab-1", "tab-2"]);
    }
}

#[tokio::test]
async fn a_popup_from_a_hidden_app_is_closed() {
    let (iris, browser) = iris_with_app().await;
    go(&iris, "home").await;
    browser.open_tab_from("tab-2");
    browser.take_calls();
    iris.get(MAC, LOCALHOST, "/api/page").await;
    assert_eq!(browser.tabs(), ["tab-1", "tab-2"]);
    assert_eq!(activated(&browser), ["tab-1"]);
    assert_eq!(tab_on_tv(&iris, &browser).await, "tab-1");
}

#[tokio::test]
async fn an_app_that_does_not_answer_is_loaded_again() {
    let (iris, browser) = iris_with_app().await;
    go(&iris, "home").await;
    browser.take_calls();
    browser.answer_late_from("tab-2", "ping", json!(true), Duration::from_mins(1));
    assert_eq!(open(&iris, "<b>Films</b>").await, Ok(json!("opened")));
    assert_eq!(loaded(&browser), [TILE_URL]);
    assert_eq!(browser.tabs(), ["tab-1", "tab-3"]);
    assert_eq!(tab_on_tv(&iris, &browser).await, "tab-3");
}

#[tokio::test]
async fn leaving_a_stuck_app_does_not_wait_for_it() {
    let (iris, browser) = iris_with_app().await;
    browser.answer_late_from("tab-2", "quiet", json!(null), Duration::from_mins(1));
    let home = iris.command(json!({ "command": "home" }));
    let status = timeout(Duration::from_secs(5), home).await.unwrap();
    assert_eq!(status, Ok(json!("opened")));
    assert_eq!(tab_on_tv(&iris, &browser).await, "tab-1");
}

#[tokio::test]
async fn an_app_that_failed_to_load_is_loaded_again() {
    let (iris, browser) = iris_with_tv().await;
    browser.answer("point", json!({ "move_to": { "x": 3, "y": 4 } }));
    browser.answer("Page.navigate", json!({ "errorText": "net::ERR_FAILED" }));
    assert!(open(&iris, "Music").await.is_err());
    // The home page had closed for the app.
    let calls = browser.calls_to("tab-1");
    let is_script = |name: &&String| name.ends_with("Iris");
    assert_eq!(calls.iter().rfind(is_script).unwrap(), "reopenIris");
    assert_eq!(tab_on_tv(&iris, &browser).await, "tab-1");

    browser.answer("Page.navigate", json!({}));
    assert_eq!(open(&iris, "Music").await, Ok(json!("opened")));
    assert_eq!(tab_on_tv(&iris, &browser).await, "tab-2");
    assert_eq!(browser.tabs(), ["tab-1", "tab-2"]);
}

#[tokio::test]
async fn home_wins_over_an_app_that_is_still_loading() {
    let (iris, browser) = iris_with_tv().await;
    browser.answer("reopenIris", json!(true));
    browser.answer_late("Page.navigate", json!({}), Duration::from_millis(300));
    let (opened, ()) = tokio::join!(open(&iris, "Music"), async {
        until_called(&browser, "tab-2", "Page.navigate").await;
        go(&iris, "home").await;
    });
    assert_eq!(opened, Ok(json!("done")));
    assert!(activated(&browser).is_empty());

    // It has loaded in the meantime.
    assert_eq!(open(&iris, "Music").await, Ok(json!("opened")));
    assert!(loaded(&browser).is_empty());
}

#[tokio::test]
async fn an_app_whose_tab_was_closed_leads_to_the_home_page() {
    let (iris, browser) = iris_with_app().await;
    browser.close_tab("tab-2").await;
    assert_eq!(tab_on_tv(&iris, &browser).await, "tab-1");
    open(&iris, "<b>Films</b>").await.unwrap();
    assert_eq!(tab_on_tv(&iris, &browser).await, "tab-3");
}

/// The apps that a phone is told can be shown at once.
async fn ready(iris: &Iris) -> Value {
    let response = iris.get(MAC, LOCALHOST, "/api/page").await;
    let mut page: Value = serde_json::from_str(&text(response).await).unwrap();
    page["ready"].take()
}

async fn load_apps(iris: &Iris) {
    let session = iris.state.session.get().unwrap();
    session.load_apps(&iris.state.config.tiles).await;
}

#[tokio::test]
async fn apps_load_behind_the_home_page() {
    let (iris, browser) = iris_with_tv().await;
    browser.answer("read", page(false));
    load_apps(&iris).await;
    for tab in ["tab-2", "tab-3"] {
        let calls = browser.calls_to(tab);
        let position = |wanted: &str| calls.iter().position(|name| name == wanted);
        assert!(position("quiet").unwrap() < position("Page.navigate").unwrap());
        assert!(position("unquiet").is_none());
        // The next one waits until this one is there.
        assert!(position("loaded").is_some());
    }
    let calls = browser.take_calls();
    let activating = |(method, _): &Call| method == "Target.activateTarget";
    assert!(!calls.iter().any(activating));
    let urls = calls.iter().filter(|(method, _)| method == "Page.navigate");
    let urls: Vec<_> = urls.map(|(_, params)| &params["url"]).collect();
    assert_eq!(urls, [TILE_URL, "https://music.example/"]);
    assert_eq!(ready(&iris).await, json!(["<b>Films</b>", "Music"]));

    assert_eq!(open(&iris, "Music").await, Ok(json!("opened")));
    assert!(loaded(&browser).is_empty());
}

#[tokio::test]
async fn only_the_first_five_apps_load_at_the_start() {
    let (iris, browser) = iris_with_tv().await;
    let tiles: Vec<_> = (1..=7)
        .map(|number| Tile {
            name: format!("App {number}"),
            url: format!("https://app-{number}.example/").parse().unwrap(),
        })
        .collect();
    iris.state.session.get().unwrap().load_apps(&tiles).await;
    let expected = (1..=5).map(|number| json!(format!("https://app-{number}.example/")));
    assert_eq!(loaded(&browser), expected.collect::<Vec<_>>());
}

#[tokio::test]
async fn an_app_that_cannot_load_at_the_start_loads_when_opened() {
    let (iris, browser) = iris_with_tv().await;
    browser.answer("read", page(false));
    let offline = json!({ "errorText": "net::ERR_INTERNET_DISCONNECTED" });
    browser.answer("Page.navigate", offline);
    load_apps(&iris).await;
    assert_eq!(loaded(&browser).len(), 2);
    assert_eq!(ready(&iris).await, json!([]));

    browser.answer("Page.navigate", json!({}));
    assert_eq!(open(&iris, "Music").await, Ok(json!("opened")));
    browser.answer("point", json!({ "move_to": { "x": 3, "y": 4 } }));
    assert_eq!(tab_on_tv(&iris, &browser).await, "tab-3");
    assert_eq!(ready(&iris).await, json!(["Music"]));
}

#[tokio::test]
async fn opening_an_app_that_is_still_loading_shows_it_once() {
    let (iris, browser) = iris_with_tv().await;
    browser.answer("read", page(false));
    browser.answer("point", json!({ "move_to": { "x": 3, "y": 4 } }));
    let aborted = json!({ "errorText": "net::ERR_ABORTED" });
    browser.answer_late("Page.navigate", aborted, Duration::from_millis(400));
    let ((), opened) = tokio::join!(load_apps(&iris), async {
        until_called(&browser, "tab-2", "Page.navigate").await;
        browser.answer("Page.navigate", json!({}));
        open(&iris, "<b>Films</b>").await
    });
    assert_eq!(opened, Ok(json!("opened")));
    assert_eq!(activated(&browser), ["tab-2"]);
    assert_eq!(tab_on_tv(&iris, &browser).await, "tab-2");
    assert_eq!(ready(&iris).await, json!(["<b>Films</b>", "Music"]));
}

/// The changes to the window, and what the pages were asked to do about filling the screen.
fn window_steps(browser: &FakeBrowser) -> Vec<String> {
    let calls = browser.take_calls().into_iter();
    calls
        .filter_map(|(method, params)| {
            if method == "Browser.setWindowBounds" {
                assert_eq!(params["windowId"], 7);
                let state = params["bounds"]["windowState"].as_str().unwrap();
                return Some(format!("window {state}"));
            }
            let script = params["expression"].as_str()?;
            let (_, change) = script.rsplit_once(r#""action":"fullscreen","argument":""#)?;
            Some(format!("page {}", change.split('"').next().unwrap()))
        })
        .collect()
}

#[tokio::test]
async fn the_window_fills_the_screen_before_the_page_does_and_stays_full_between_apps() {
    let (iris, browser) = iris_with_app().await;
    browser.take_calls();
    browser.answer("fullscreen", json!({ "done": "fullscreen" }));
    go(&iris, "fullscreen").await;
    assert_eq!(window_steps(&browser), ["window fullscreen", "page toggle"]);

    go(&iris, "home").await;
    assert!(browser.calls_to("tab-1").contains(&"fullscreen".to_owned()));
    assert_eq!(window_steps(&browser), ["page restore"]);
    open(&iris, "<b>Films</b>").await.unwrap();
    assert!(browser.calls_to("tab-2").contains(&"fullscreen".to_owned()));
    assert_eq!(window_steps(&browser), ["page restore"]);
    browser.answer("Page.getNavigationHistory", history(0));
    go(&iris, "back").await;
    assert_eq!(window_steps(&browser), ["page restore"]);
}

#[tokio::test]
async fn the_window_is_restored_once_the_screen_is_not_filled() {
    let (iris, browser) = iris_with_app().await;
    browser.answer("fullscreen", json!({ "done": "fullscreen" }));
    go(&iris, "fullscreen").await;
    browser.take_calls();
    browser.answer("fullscreen", json!({ "done": "windowed" }));
    go(&iris, "fullscreen").await;
    assert_eq!(window_steps(&browser), ["page toggle", "window normal"]);

    // Nothing is left to restore in the next app.
    go(&iris, "home").await;
    assert!(window_steps(&browser).is_empty());

    browser.answer("fullscreen", json!({ "done": "refused" }));
    go(&iris, "fullscreen").await;
    let steps = window_steps(&browser);
    assert_eq!(steps.first().unwrap(), "window fullscreen");
    assert_eq!(steps.last().unwrap(), "window normal");
}

#[tokio::test]
async fn the_window_is_filled_after_a_switch_if_the_site_had_filled_the_screen_itself() {
    let (iris, browser) = iris_with_app().await;
    browser.answer("read", page(true));
    iris.get(MAC, LOCALHOST, "/api/page").await;
    browser.take_calls();
    browser.answer("fullscreen", json!({ "done": "fullscreen" }));
    go(&iris, "home").await;
    assert_eq!(
        window_steps(&browser),
        ["window fullscreen", "page restore"]
    );
}

#[tokio::test]
async fn a_window_that_cannot_fill_the_screen_does_not_stop_the_page() {
    let (iris, browser) = iris_with_app().await;
    browser.fail("Browser.setWindowBounds", "not supported");
    browser.answer("fullscreen", json!({ "done": "fullscreen" }));
    let toggled = iris.command(json!({ "command": "fullscreen" })).await;
    assert_eq!(toggled, Ok(json!("fullscreen")));
}

#[tokio::test]
async fn a_busy_page_is_still_told_to_be_silent_and_to_play_again() {
    let (iris, browser) = iris_with_app().await;
    browser.take_calls();
    // Its answers come once it's free again, which is too late to wait for.
    for method in ["Page.enable", "Page.disable"] {
        browser.answer_late_from("tab-2", method, json!({}), Duration::from_mins(1));
    }
    go(&iris, "home").await;
    assert!(browser.calls_to("tab-2").contains(&"quiet".to_owned()));
    open(&iris, "<b>Films</b>").await.unwrap();
    assert!(browser.calls_to("tab-2").contains(&"unquiet".to_owned()));
}

/// The order in which pages were frozen, unfrozen and brought forward.
fn freezing_steps(browser: &FakeBrowser) -> Vec<String> {
    let calls = browser.take_calls().into_iter();
    calls
        .filter_map(|(method, params)| match method.as_str() {
            "Page.setWebLifecycleState" => Some(params["state"].as_str().unwrap().to_owned()),
            "Target.activateTarget" => Some("to front".to_owned()),
            _ => None,
        })
        .collect()
}

#[tokio::test]
async fn an_app_is_frozen_while_it_is_hidden() {
    // Iris doesn't wait for a page to freeze.
    const STATE: &str = "Page.setWebLifecycleState";
    let (iris, browser) = iris_with_app().await;
    until_called(&browser, "tab-1", STATE).await;
    browser.take_calls();
    go(&iris, "home").await;
    until_called(&browser, "tab-2", STATE).await;
    // Freezing hides a page, so it waits until another one is shown.
    assert_eq!(freezing_steps(&browser), ["active", "to front", "frozen"]);

    // The home page's clock and pairing code have to stay up to date.
    browser.answer("home_check", json!(true));
    open(&iris, "<b>Films</b>").await.unwrap();
    // Anything sent to the home page before this has arrived by then.
    go(&iris, "home").await;
    let steps = freezing_steps(&browser);
    assert_eq!(steps[..2], ["active", "to front"]);
    assert_ne!(steps[2], "frozen");

    // Its tab may have led elsewhere, though.
    browser.answer("home_check", json!(false));
    browser.take_calls();
    open(&iris, "<b>Films</b>").await.unwrap();
    until_called(&browser, "tab-1", STATE).await;
    let steps = freezing_steps(&browser);
    assert_eq!(steps.last().unwrap(), "frozen");
}

#[tokio::test]
async fn an_app_that_shows_the_browsers_error_page_is_loaded_again() {
    let (iris, browser) = iris_with_app().await;
    browser.answer("ping", json!(false));
    browser.take_calls();
    // Even if it's the one on the TV.
    assert_eq!(open(&iris, "<b>Films</b>").await, Ok(json!("opened")));
    assert_eq!(loaded(&browser), [TILE_URL]);
    assert_eq!(tab_on_tv(&iris, &browser).await, "tab-3");
}

#[tokio::test]
async fn the_home_page_only_closes_if_it_is_on_the_tv() {
    let (iris, browser) = iris_with_app().await;
    browser.take_calls();
    open(&iris, "Music").await.unwrap();
    assert!(!browser.calls_to("tab-1").contains(&"closeIris".to_owned()));
}

#[tokio::test]
async fn the_home_page_is_not_black_when_an_apps_tab_goes_away() {
    let (iris, browser) = iris_with_app().await;
    browser.take_calls();
    browser.close_tab("tab-2").await;
    assert_eq!(tab_on_tv(&iris, &browser).await, "tab-1");
    assert!(browser.calls_to("tab-1").contains(&"reopenIris".to_owned()));
}

#[tokio::test]
async fn a_window_left_full_by_an_interrupted_change_is_restored() {
    let (iris, browser) = iris_with_app().await;
    browser.answer("read", page(false));
    // The video's page doesn't answer in time, which stops the change halfway.
    browser.answer("toggle", json!({ "done": "playing" }));
    browser.answer_late(
        "fullscreen",
        json!({ "done": "fullscreen" }),
        Duration::from_mins(1),
    );
    go(&iris, "play_pause").await;
    assert_eq!(window_steps(&browser), ["window fullscreen", "page fill"]);
    iris.get(MAC, LOCALHOST, "/api/page").await;
    assert_eq!(window_steps(&browser), ["window normal"]);
}
