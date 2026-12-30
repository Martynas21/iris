//! Showing the TV's tab on a TV that isn't connected with a cable.

use std::time::Duration;

use axum::http::StatusCode;
use serde_json::{Value, json};
use tokio::time::{Instant, sleep};

use crate::{
    fake_browser::FakeBrowser,
    iris::{Iris, LOCALHOST, MAC, NETWORK_HOST, PHONE, text},
};

const TV: &str = r#"77" OLED"#;

async fn iris_with_tvs() -> (Iris, FakeBrowser) {
    let browser = FakeBrowser::start().await;
    browser.set_tvs(&[("dial", TV), ("cast", TV)]);
    browser.answer("read", page(false));
    let iris = Iris::with_tv(&browser).await;
    // The same TV is often found in two ways. This one is listed first until the other one is.
    browser.set_tvs(&[("cast", TV), ("dial", TV), ("dial", "Old TV")]);
    (iris, browser)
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

async fn read(iris: &Iris) -> Value {
    let response = iris.get(MAC, LOCALHOST, "/api/page").await;
    serde_json::from_str(&text(response).await).unwrap()
}

async fn tvs(iris: &Iris) -> Value {
    let response = iris.get(MAC, LOCALHOST, "/api/tvs").await;
    serde_json::from_str(&text(response).await).unwrap()
}

async fn until(mut is_true: impl AsyncFnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(8);
    while !is_true().await {
        assert!(Instant::now() < end, "it never happened");
        sleep(Duration::from_millis(20)).await;
    }
}

async fn until_state(iris: &Iris, state: &str) {
    let expected = json!({ "tv": TV, "state": state });
    until(async || read(iris).await["cast"] == expected).await;
}

async fn cast(iris: &Iris) {
    let command = json!({ "command": "cast", "tv": TV });
    assert_eq!(iris.command(command).await, Ok(json!("done")));
}

async fn iris_on_tv() -> (Iris, FakeBrowser) {
    let (iris, browser) = iris_with_tvs().await;
    cast(&iris).await;
    until_state(&iris, "on").await;
    browser.take_calls();
    (iris, browser)
}

async fn stop(iris: &Iris) {
    let command = json!({ "command": "stop_casting" });
    assert_eq!(iris.command(command).await, Ok(json!("done")));
}

fn shows(browser: &FakeBrowser, tab: &str) -> bool {
    browser.cast() == Some((tab.to_owned(), TV.to_owned()))
}

#[tokio::test]
async fn phones_can_choose_from_the_tvs_that_can_show_a_tab() {
    let (iris, _browser) = iris_with_tvs().await;
    until(async || tvs(&iris).await == json!([TV])).await;
}

#[tokio::test]
async fn only_paired_phones_can_look_for_tvs() {
    let (iris, _browser) = iris_with_tvs().await;
    let response = iris.get(PHONE, NETWORK_HOST, "/api/tvs").await;
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn nothing_looks_for_tvs_until_someone_asks() {
    let (iris, browser) = iris_with_tvs().await;
    read(&iris).await;
    sleep(Duration::from_millis(100)).await;
    let calls = browser.take_calls();
    assert!(!calls.iter().any(|(name, _)| name.starts_with("Cast.")));
    assert_eq!(read(&iris).await["cast"], Value::Null);
}

#[tokio::test]
async fn the_tab_is_cast_without_making_the_phone_wait() {
    let (iris, browser) = iris_with_tvs().await;
    let delay = Duration::from_millis(400);
    browser.answer_late("Cast.startTabMirroring", json!({}), delay);
    cast(&iris).await;
    assert_eq!(read(&iris).await["cast"]["state"], "connecting");
    until_state(&iris, "on").await;
    assert!(shows(&browser, "tab-1"));
}

#[tokio::test]
async fn the_tv_follows_to_another_app_and_back() {
    let (iris, browser) = iris_on_tv().await;
    iris.command(json!({ "command": "open", "tile": "Music" }))
        .await
        .unwrap();
    until(async || shows(&browser, "tab-2")).await;
    until_state(&iris, "on").await;
    iris.command(json!({ "command": "home" })).await.unwrap();
    until(async || shows(&browser, "tab-1")).await;
}

#[tokio::test]
async fn the_tv_follows_to_a_new_tab_and_back_when_it_closes() {
    let (iris, browser) = iris_on_tv().await;
    let new = browser.open_tab_from("tab-1");
    read(&iris).await;
    until(async || shows(&browser, &new)).await;
    until_state(&iris, "on").await;
    browser.close_tab(&new).await;
    until(async || {
        read(&iris).await;
        shows(&browser, "tab-1")
    })
    .await;
    until_state(&iris, "on").await;
}

#[tokio::test]
async fn stopping_pauses_the_video_so_that_the_computer_stays_quiet() {
    let (iris, browser) = iris_on_tv().await;
    stop(&iris).await;
    assert!(browser.calls_to("tab-1").contains(&"pause".to_owned()));
    assert_eq!(read(&iris).await["cast"], Value::Null);
    until(async || browser.cast().is_none()).await;
}

#[tokio::test]
async fn stopping_while_it_connects_leaves_nothing_on_the_tv() {
    let (iris, browser) = iris_with_tvs().await;
    let delay = Duration::from_millis(300);
    browser.answer_late("Cast.startTabMirroring", json!({}), delay);
    cast(&iris).await;
    until(async || browser.cast().is_some()).await;
    stop(&iris).await;
    assert_eq!(read(&iris).await["cast"], Value::Null);
    until(async || browser.cast().is_none()).await;
    sleep(delay * 2).await;
    assert_eq!(browser.cast(), None);
}

#[tokio::test]
async fn a_tv_that_goes_away_is_not_connected_again_by_itself() {
    let (iris, browser) = iris_on_tv().await;
    browser.end_cast();
    until_state(&iris, "lost").await;
    iris.command(json!({ "command": "open", "tile": "Music" }))
        .await
        .unwrap();
    sleep(Duration::from_millis(500)).await;
    assert_eq!(browser.cast(), None);
    assert_eq!(read(&iris).await["cast"]["state"], "lost");

    cast(&iris).await;
    until_state(&iris, "on").await;
    assert!(shows(&browser, "tab-2"));
}

#[tokio::test]
async fn a_tv_that_refuses_is_reported() {
    let (iris, browser) = iris_with_tvs().await;
    browser.fail("Cast.startTabMirroring", "Route request timed out");
    cast(&iris).await;
    until_state(&iris, "failed").await;
}

#[tokio::test]
async fn two_tvs_with_one_name_cannot_be_told_apart() {
    let (iris, browser) = iris_with_tvs().await;
    browser.set_tvs(&[("cast", TV), ("cast", TV)]);
    cast(&iris).await;
    until_state(&iris, "failed").await;
    assert_eq!(browser.cast(), None);
}

/// The window's states that were asked for, and the changes to the page's full screen.
fn steps(browser: &FakeBrowser) -> Vec<String> {
    let calls = browser.take_calls().into_iter();
    calls
        .filter_map(|(method, params)| match method.as_str() {
            "Browser.setWindowBounds" => {
                params["bounds"]["windowState"].as_str().map(str::to_owned)
            }
            "Cast.startTabMirroring" => Some("cast".to_owned()),
            _ => {
                let script = params["expression"].as_str()?;
                let (_, change) = script.rsplit_once(r#""action":"fullscreen","argument":""#)?;
                Some(change.split('"').next().unwrap().to_owned())
            }
        })
        .collect()
}

#[tokio::test]
async fn the_computers_window_stays_as_it_is_while_the_page_fills_the_tv() {
    let (iris, browser) = iris_on_tv().await;
    browser.answer("fullscreen", json!({ "done": "fullscreen" }));
    iris.command(json!({ "command": "fullscreen" }))
        .await
        .unwrap();
    assert_eq!(steps(&browser), ["toggle"]);

    // The next page fills it only once it's on the TV, or it would fill the computer's screen.
    iris.command(json!({ "command": "open", "tile": "Music" }))
        .await
        .unwrap();
    assert_eq!(steps(&browser), ["cast", "restore"]);
}

#[tokio::test]
async fn a_full_screen_page_leaves_it_until_it_is_on_the_tv() {
    let (iris, browser) = iris_with_tvs().await;
    browser.answer("fullscreen", json!({ "done": "fullscreen" }));
    iris.command(json!({ "command": "fullscreen" }))
        .await
        .unwrap();
    browser.take_calls();
    browser.answer("fullscreen", json!({ "done": "windowed" }));
    cast(&iris).await;
    browser.answer("fullscreen", json!({ "done": "fullscreen" }));
    until_state(&iris, "on").await;
    let mut steps = steps(&browser);
    steps.dedup();
    assert_eq!(steps, ["leave", "normal", "cast", "restore"]);
}

#[tokio::test]
async fn the_window_gets_the_shape_of_a_tv() {
    let (iris, browser) = iris_with_tvs().await;
    browser.answer(
        "screen",
        json!({ "width": 1728, "height": 1000, "around": 80 }),
    );
    cast(&iris).await;
    let bounds = json!({ "width": 1635, "height": 1000 });
    until(async || {
        let changes = browser.take("Browser.setWindowBounds");
        changes.iter().any(|params| params["bounds"] == bounds)
    })
    .await;
}

#[tokio::test]
async fn a_lost_tv_does_not_leave_the_video_to_the_computer() {
    let (iris, browser) = iris_on_tv().await;
    browser.answer("fullscreen", json!({ "done": "fullscreen" }));
    iris.command(json!({ "command": "fullscreen" }))
        .await
        .unwrap();
    browser.take_calls();
    browser.end_cast();
    // No phone has to be looking.
    until(async || browser.calls_to("tab-1").contains(&"pause".to_owned())).await;
    until_state(&iris, "lost").await;
    read(&iris).await;
    iris.command(json!({ "command": "open", "tile": "Music" }))
        .await
        .unwrap();
    assert_eq!(steps(&browser), ["leave"]);
}
