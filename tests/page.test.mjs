// Runs the script that reads the TV's pages against made-up pages in a real browser.
// Usage: node --test tests/page.test.mjs

import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { after, before, test } from "node:test";
import { launchChrome } from "./support/chrome.mjs";

const YOUTUBE = "https://www.youtube.com/watch?v=abcdefghijk";
const YOUTUBE_MUSIC = "https://music.youtube.com/";
const NETFLIX = "https://www.netflix.com/browse";
const OTHER = "https://app.example/";
const FALLBACK = "On the TV";

const source = (name) => readFile(new URL(`../src/browser/scripts/${name}`, import.meta.url), "utf8");
const [script, youtube, youtubeMusic, netflix, google, screen, fields] = await Promise.all(["page.js", "youtube.js", "youtube_music.js", "netflix.js", "google.js", "screen.js", "fields.js"].map(source));
const quietScript = await source("quiet.js");
const PAGE = `(request) => (${script})(request, [${youtube},${youtubeMusic},${netflix},${google}],${screen},${fields})`;

let chrome;
let tab;
let html = "";

const act = (action, argument) => tab.evaluate(`(${PAGE})(${JSON.stringify({ action, argument })})`);
async function read(audio = null) {
  const page = await act("read", audio);
  checkShape(page);
  return page;
}
const titles = (page) => page.rows.flatMap((row) => row.cards.map((card) => card.title));
const clicked = () => tab.evaluate("window.clicked");

async function open(url, body) {
  html = `<!doctype html><style>body { margin: 0 } button, a { display: inline-block; min-width: 80px; min-height: 30px }</style>${body}`;
  await tab.command("Page.navigate", { url: "about:blank" });
  await tab.command("Page.navigate", { url });
  const isLoaded = await tab.waitFor((url) => location.href === url && document.readyState === "complete", 5000, url);
  assert.ok(isLoaded, `${url} didn't load`);
}

// Iris rejects a whole page if anything in it is missing or has another type, so each one has to look
// like the example, which a test in src/protocol.rs keeps up to date.
// Except for what only Iris itself knows.
const { home, ready, cast, ...EXAMPLE } = JSON.parse(await readFile(new URL("fixtures/page.json", import.meta.url), "utf8"));

function checkShape(value, example = EXAMPLE, path = "page") {
  if (value === null && ["page.details", "page.field", "page.player"].includes(path)) return;
  if (Array.isArray(example)) {
    assert.ok(Array.isArray(value), `${path} isn't a list`);
    value.forEach((item, index) => checkShape(item, example[0], `${path}[${index}]`));
  } else if (typeof example === "object") {
    for (const [name, inner] of Object.entries(example)) checkShape(value?.[name], inner, `${path}.${name}`);
  } else {
    assert.equal(typeof value, typeof example, path);
  }
}

// Reads the page as often as a phone would, until it has had time to settle.
async function settle() {
  await read();
  await tab.evaluate("{ const now = Date.now; Date.now = () => now() + 2100; }");
  return read();
}

async function select(page, title) {
  const card = page.rows.flatMap((row) => row.cards).find((card) => card.title === title);
  assert.ok(card, `${title} isn't on the phone`);
  const reaction = await act("select", card.id);
  const mouse = (type, params) => tab.command("Input.dispatchMouseEvent", { type, ...params });
  if (reaction.wheel) {
    const { x, y, by } = reaction.wheel;
    await mouse("mouseWheel", { x, y, deltaX: 0, deltaY: by });
  }
  if (reaction.click) {
    for (const type of ["mousePressed", "mouseReleased"]) await mouse(type, { ...reaction.click, button: "left", clickCount: 1 });
  }
  return reaction;
}

before(async () => {
  chrome = await launchChrome();
  // Every request gets the page that's being tested, whatever its address.
  tab = await chrome.openTab((method, { requestId, resourceType }) => {
    if (method !== "Fetch.requestPaused") return;
    tab.command("Fetch.fulfillRequest", {
      requestId,
      responseCode: 200,
      responseHeaders: [{ name: "content-type", value: "text/html; charset=utf-8" }],
      body: Buffer.from(resourceType === "Document" ? html : "").toString("base64"),
    }).catch(() => {});
  });
  await tab.resize({ width: 1280, height: 720 });
  await tab.command("Fetch.enable", { patterns: [{ urlPattern: "http*" }] });
});

after(() => chrome?.close());

const CATALOGUE = `
  <div data-uia="carousel-row-section-0"><h2>Popular</h2>
    <a href="/watch/1" aria-label="First film"><img width="200" height="100"></a>
    <a href="/watch/2" aria-label="Second film"><img width="200" height="100"></a>
  </div>`;
const POPUP = `
  <div style="position:fixed;inset:0;background:#0008"></div>
  <div style="position:fixed;left:400px;top:200px;width:400px;height:300px;background:#fff">
    <p>We changed our terms</p>
    <button onclick="window.clicked = 'accept'">Accept</button>
  </div>`;

for (const [name, profiles] of [
  ["old", `<a class="profile-link" href="/SwitchProfile"><img alt=""><span>Ana</span></a>`],
  ["new", `<button data-uia="profile-selector+tile-ABC"><img alt=""><span>Ana</span></button>`],
]) {
  test(`Netflix's ${name} profile page shows only the profiles`, async () => {
    await open(NETFLIX, `${profiles}<button data-uia="profile-gate-screen+manage">Manage</button>`);
    const page = await read();
    assert.deepEqual(titles(page), ["Ana"]);
    assert.deepEqual(page.sections, []);
    assert.equal(page.searchable, false);
  });
}

test("a screen the site's script doesn't know shows what's on it, once it has had time to load", async () => {
  await open(NETFLIX, `<button>Not now</button><button onclick="window.clicked = 'go'">Continue</button>`);
  assert.deepEqual((await read()).rows, []);
  const page = await settle();
  assert.equal(page.rows[0].title, FALLBACK);
  assert.deepEqual(titles(page), ["Not now", "Continue"]);
  await select(page, "Continue");
  assert.equal(await clicked(), "go");
});

test("a known page stays as it is", async () => {
  await open(NETFLIX, CATALOGUE);
  const page = await settle();
  assert.equal(page.rows[0].title, "Popular");
  assert.deepEqual(titles(page), ["First film", "Second film"]);
});

test("a popup over a known page shows only the popup", async () => {
  await open(NETFLIX, CATALOGUE + POPUP);
  const page = await settle();
  assert.deepEqual(titles(page), ["Accept"]);
  await select(page, "Accept");
  assert.equal(await clicked(), "accept");
});

test("labels drawn over each card aren't taken for a popup", async () => {
  const card = (id) => `<div style="position:relative;display:inline-block"><a href="/watch/${id}" aria-label="Film ${id}"><img width="200" height="100"></a><div style="position:absolute;inset:0"></div></div>`;
  await open(NETFLIX, `<div data-uia="carousel-row-section-0"><h2>Popular</h2>${card(1)}${card(2)}</div>`);
  assert.deepEqual(titles(await settle()), ["Film 1", "Film 2"]);
});

test("a dialog over a video shows up under the player", async () => {
  await open("https://www.netflix.com/watch/1", `
    <video style="position:fixed;inset:0;width:100vw;height:100vh"></video>
    <button style="position:fixed;left:0;top:0">Player button</button>
    <div role="dialog" style="position:fixed;left:400px;top:200px;width:480px;height:300px;background:#fff"><button>Keep watching</button></div>`);
  const page = await settle();
  assert.ok(page.player);
  assert.deepEqual(titles(page), ["Keep watching"]);
});

test("a video alone doesn't list the player's own buttons", async () => {
  await open("https://www.netflix.com/watch/1", `<video style="width:100vw;height:100vh"></video><button style="position:fixed;left:0;top:0">Player button</button>`);
  assert.deepEqual((await settle()).rows, []);
});

test("a site's script that fails leaves the page usable", async () => {
  await open(NETFLIX, `${CATALOGUE}<button>Continue</button><script>Element.prototype.closest = () => { throw new Error("changed"); };</script>`);
  assert.ok(titles(await settle()).includes("Continue"));
});

test("a site without a script shows what's on it", async () => {
  await open(OTHER, `<a href="/live">Live</a><div style="cursor:pointer;width:100px;height:40px">News</div>`);
  assert.deepEqual(titles(await settle()), ["Live", "News"]);
});

test("only what can be clicked is listed, and only once", async () => {
  await open(OTHER, `
    <a href="/one"><img alt="One" width="200" height="100"></a><a href="/one">One</a>
    <button style="visibility:hidden">Hidden</button>
    <button disabled>Disabled</button>
    <button></button>
    <div tabindex="0"><button>Inside</button></div>
    <p>Text</p>`);
  assert.deepEqual(titles(await settle()), ["One", "Inside"]);
});

test("buttons are called what they say on the screen", async () => {
  await open(OTHER, `<button aria-label="Reject the use of cookies">Reject all</button><button aria-label="Close">×</button>`);
  assert.deepEqual(titles(await settle()), ["Reject all", "Close"]);
});

test("buttons in web components are found", async () => {
  await open(OTHER, `<cookie-bar></cookie-bar><script>
    document.querySelector("cookie-bar").attachShadow({ mode: "open" }).innerHTML = "<button onclick='window.clicked = 1'>Reject all</button>";
  </script>`);
  const page = await settle();
  assert.deepEqual(titles(page), ["Reject all"]);
  await select(page, "Reject all");
  assert.equal(await clicked(), 1);
});

test("a button that has changed since isn't pressed", async () => {
  await open(OTHER, `<button onclick="window.clicked = 'wrong'">Cancel</button>`);
  const page = await settle();
  await tab.evaluate(`document.querySelector("button").textContent = "Buy"`);
  assert.deepEqual(await select(page, "Cancel"), { done: "no_card" });
  assert.equal(await clicked(), undefined);
});

test("links that would open a new tab open in the TV's own", async () => {
  await open(OTHER, `<a href="/film" target="_blank">Film</a>`);
  assert.deepEqual(await select(await settle(), "Film"), { navigate: "https://app.example/film" });
});

test("a long page can be scrolled to reach the rest", async () => {
  await open(OTHER, `<button>Top</button><div style="height:900px"></div><button>Bottom</button>`);
  const page = await settle();
  assert.deepEqual(titles(page), ["Top", "Scroll down"]);
  await select(page, "Scroll down");
  assert.ok(await tab.waitFor(() => innerHeight + scrollY >= document.documentElement.scrollHeight - 1, 3000));
  assert.deepEqual(titles(await read()), ["Bottom", "Scroll up"]);
});

// Rows of three videos, and what the page's scroll position was on every frame.
const VIDEOS = (count) => Array.from({ length: count }, (_, i) =>
  `<a href="/watch?v=${String(i).padStart(11, "0")}" style="width:30%;height:200px;margin:0 0 40px">Video ${i}</a>`).join("");
const RECORDER = `<script>
  window.frames = [];
  const record = () => { frames.push((document.querySelector("#area") ?? document.scrollingElement).scrollTop); requestAnimationFrame(record); };
  record();
</script>`;
const video = (i) => `https://www.youtube.com/watch?v=${String(i).padStart(11, "0")}`;
const scrollToVideo = (i, progress = 0) => act("scroll_to", { card: video(i), next: video(i + 1), progress });
const middleOfVideo = (i) => tab.run((i) => {
  const { top, height } = document.querySelectorAll("a")[i].getBoundingClientRect();
  return top + height / 2;
}, i);
const stopped = async () => assert.ok(await tab.waitFor(() => window.frames.length > 10 && new Set(window.frames.slice(-10)).size === 1, 5000));

test("the page follows the phone without stopping or jumping", async () => {
  await open("https://www.youtube.com/", VIDEOS(60) + RECORDER);
  await scrollToVideo(6);
  await stopped();
  await tab.evaluate("window.frames = []");
  // As a phone would send them, through 18 cards, which are six rows.
  for (let i = 0; i < 36; i++) {
    await scrollToVideo(6 + Math.floor(i / 2), (i % 2) / 2);
    await new Promise((resolve) => setTimeout(resolve, 50));
  }
  await stopped();
  const frames = await tab.evaluate("window.frames");
  const steps = frames.slice(1).map((at, index) => at - frames[index]);
  const total = frames.at(-1) - frames[0];
  assert.ok(total > 1000, `${total}`);
  assert.ok(steps.every((step) => step >= 0), "it went back");
  // A row is 240 pixels.
  assert.ok(Math.max(...steps) < 80, `it jumped by ${Math.max(...steps)}`);
  const moving = steps.slice(steps.findIndex(Boolean), steps.findLastIndex(Boolean));
  assert.ok(moving.filter((step) => !step).length < moving.length / 10, "it stopped on the way");
});

test("the page settles on the phone's row, also after changing direction", async () => {
  await open("https://www.youtube.com/", VIDEOS(60) + RECORDER);
  await scrollToVideo(50);
  await new Promise((resolve) => setTimeout(resolve, 100));
  for (const i of [30, 31, 32]) {
    await scrollToVideo(i, 0.5);
    await stopped();
    const distance = Math.abs((await middleOfVideo(i)) - 360);
    assert.ok(distance <= 120, `video ${i} is ${distance} away from the middle`);
  }
});

test("cards in an area that scrolls inside the page are followed too", async () => {
  await open("https://www.youtube.com/", `<div id="area" style="height:600px;overflow-y:auto">${VIDEOS(60)}</div>${RECORDER}`);
  await scrollToVideo(31, 0.5);
  await stopped();
  assert.ok(Math.abs((await middleOfVideo(31)) - 300) < 2);
  assert.equal(await tab.evaluate("scrollY"), 0);
});

test("Netflix's rows are followed, and a card that's gone is ignored", async () => {
  const row = (i) => `<div data-uia="carousel-row-section-${i}"><h2>Row ${i}</h2>${[1, 2, 3].map((n) => `<a href="/watch/${i}${n}"><img width="200" height="100"></a>`).join("")}</div>`;
  await open(NETFLIX, Array.from({ length: 20 }, (_, i) => row(i)).join("") + RECORDER);
  await act("scroll_to", { card: "title:10:101", next: "title:11:111", progress: 0.5 });
  await stopped();
  assert.ok(Math.abs((await middleOfVideo(30)) - 360) < 2);
  const before = await tab.evaluate("scrollY");
  assert.deepEqual(await act("scroll_to", { card: "title:99:1", next: null, progress: 0 }), { done: "done" });
  await stopped();
  assert.equal(await tab.evaluate("scrollY"), before);
});

// A video, and a stand-in for YouTube's own player around it, which keeps what it's told in `window.calls`.
const YOUTUBE_PLAYER = `
  <style>#movie_player, video { display: block; width: 100vw; height: 90vh }</style>
  <div id="movie_player"><video></video></div>
  <ytd-video-owner-renderer><a href="/@maker">Maker</a></ytd-video-owner-renderer>`;
const START_YOUTUBE_PLAYER = `
  window.calls = [];
  Object.defineProperty(document.querySelector("video"), "duration", { value: 100 });
  const state = { volume: 30, muted: false, rate: 1, subtitles: false, track: undefined };
  const tracks = [{ vss_id: ".en", displayName: "English" }, { vss_id: "a.lt", displayName: "Lithuanian (auto)" }];
  Object.assign(document.querySelector("#movie_player"), {
    getVideoData: () => ({ title: "A video", author: "Maker", isLive: false, video_id: "abcdefghijk" }),
    getDuration: () => 100,
    getVolume: () => state.volume,
    setVolume: (level) => { state.volume = level; },
    isMuted: () => state.muted,
    mute: () => { state.muted = true; },
    unMute: () => { state.muted = false; },
    getPlaybackRate: () => state.rate,
    setPlaybackRate: (rate) => { state.rate = rate; },
    getAvailablePlaybackRates: () => [1, 1.5, 2],
    getOption: (module, name) => (name === "tracklist" ? tracks : state.track),
    setOption: (module, name, track) => { state.track = track; },
    isSubtitlesOn: () => state.subtitles,
    toggleSubtitles: () => { state.subtitles = !state.subtitles; },
    toggleSubtitlesOn: () => { state.subtitles = true; },
    playVideo: () => window.calls.push("play"),
    pauseVideo: () => window.calls.push("pause"),
    seekTo: (seconds) => window.calls.push(["seek", seconds]),
    nextVideo: () => window.calls.push("next"),
  });`;

const calls = () => tab.evaluate("window.calls.splice(0)");
const chosen = (page, title) => page.player.menus.find((menu) => menu.title === title).options.filter(({ on }) => on).map(({ title }) => title);

async function openYouTube() {
  await open(YOUTUBE, YOUTUBE_PLAYER);
  await tab.evaluate(`{ ${START_YOUTUBE_PLAYER} }`);
}

test("YouTube's player can be read and controlled", async () => {
  await openYouTube();
  const { player } = await read();
  assert.equal(player.title, "A video");
  assert.equal(player.subtitle, "Maker");
  assert.equal(player.level, 30);
  assert.deepEqual(player.actions.map(({ id }) => id), ["next", "channel", "fill"]);
  assert.deepEqual(await act("toggle"), { done: "playing" });
  // Unlike a toggle, this never starts it.
  for (let i = 0; i < 2; i++) assert.deepEqual(await act("pause"), { done: "paused" });
  assert.deepEqual(await act("toggle"), { done: "playing" });
  await act("seek", 40.5);
  await act("seek", 1000);
  await act("skip", -10);
  await act("select", "next");
  assert.deepEqual(await calls(), ["play", "play", ["seek", 40.5], ["seek", 100], ["seek", 0], "next"]);
  assert.deepEqual(await act("select", "channel"), { navigate: "https://www.youtube.com/@maker" });
});

test("YouTube's subtitles and speed can be chosen", async () => {
  await openYouTube();
  let page = await read();
  assert.deepEqual([chosen(page, "Subtitles"), chosen(page, "Speed")], [["Off"], ["1×"]]);
  await act("select", "captions:a.lt");
  await act("select", "speed:1.5");
  page = await read();
  assert.deepEqual([chosen(page, "Subtitles"), chosen(page, "Speed")], [["Lithuanian (auto)"], ["1.5×"]]);
  await act("select", "captions:");
  assert.deepEqual(chosen(await read(), "Subtitles"), ["Off"]);
});

test("YouTube's ads can only be skipped with their button", async () => {
  await openYouTube();
  await tab.evaluate(`{
    document.querySelector("#movie_player").classList.add("ad-showing");
    document.body.insertAdjacentHTML("beforeend", '<button class="ytp-skip-ad-button" style="position:fixed;left:100px;top:200px;width:80px;height:40px">Skip</button>');
  }`);
  const { player } = await read();
  assert.equal(player.subtitle, "Ad");
  assert.equal(player.seekable, false);
  assert.equal(player.actions[0].id, "skip_ad");
  assert.deepEqual(await act("skip", 10), { done: "no_video" });
  assert.deepEqual(await act("select", "skip_ad"), { click: { x: 140, y: 220 } });
});

test("a YouTube video fills the screen until it's told not to or left", async () => {
  await openYouTube();
  const fills = () => tab.evaluate(`document.documentElement.classList.contains("iris-fill")`);
  await act("point", { x: 0, y: 0 });
  assert.equal(await fills(), false);
  await read();
  assert.equal(await fills(), true);
  await act("select", "fill");
  assert.equal((await read()).player.actions.at(-1).title, "Fill the screen");
  assert.equal(await fills(), false);
  await act("select", "fill");
  await read();
  await tab.evaluate(`history.pushState(null, "", "/feed/history")`);
  await read();
  assert.equal(await fills(), false);
});

test("YouTube's page stays as it is if its video can't be played", async () => {
  await openYouTube();
  await tab.evaluate(`document.querySelector("video").remove()`);
  assert.equal((await read()).player, null);
  assert.equal(await tab.evaluate(`document.documentElement.classList.contains("iris-fill")`), false);
});

test("the remembered volume reaches YouTube's player even if it starts after the video", async () => {
  await open(YOUTUBE, YOUTUBE_PLAYER);
  const audio = { level: 80, muted: true };
  assert.equal((await read(audio)).player.level, 80);
  await tab.evaluate(`{ ${START_YOUTUBE_PLAYER} }`);
  await read(audio);
  assert.deepEqual(await act("get_audio"), audio);
  // From then on the volume is the user's to change.
  await act("set_audio", { level: 20, muted: false });
  await read(audio);
  assert.deepEqual(await act("get_audio"), { level: 20, muted: false });
});

test("the remembered volume carries over to the next video on the same page", async () => {
  await open("https://www.netflix.com/watch/1", `<video style="width:100vw;height:100vh"></video>`);
  const audio = { level: 40, muted: false };
  await read(audio);
  assert.deepEqual(await act("get_audio"), audio);
  await tab.evaluate(`document.querySelector("video").replaceWith(document.querySelector("video").cloneNode())`);
  assert.equal((await act("get_audio")).level, 100);
  assert.equal((await read(audio)).player.level, 40);
});

test("sound goes to the TV over HDMI, and back to the default when it's unplugged", async () => {
  await open(OTHER, `<video style="width:100vw;height:100vh"></video>`);
  await tab.evaluate(`{
    const output = (deviceId, label) => ({ kind: "audiooutput", deviceId, label });
    window.outputs = [output("default", "Default - TV (HDMI)"), output("speakers", "Speakers (Built-in)"), output("tv", "TV (HDMI)")];
    navigator.mediaDevices.enumerateDevices = async () => window.outputs;
    window.changes = 0;
    HTMLMediaElement.prototype.setSinkId = async function (id) {
      window.changes++;
      Object.defineProperty(this, "sinkId", { value: id, configurable: true });
    };
  }`);
  const playsOn = (id) => tab.waitFor((id) => [...document.querySelectorAll("video")].every((video) => video.sinkId === id), 1000, id);
  await read();
  assert.ok(await playsOn("tv"));
  await read();
  assert.equal(await tab.evaluate("window.changes"), 1);
  // A video that's added later is sent there too.
  await tab.evaluate(`document.body.append(document.createElement("video"))`);
  await read();
  assert.ok(await playsOn("tv"));
  await tab.evaluate("window.outputs.pop()");
  await read();
  assert.ok(await playsOn(""));
});

test("a page without a video has no player", async () => {
  await open(OTHER, "<p>Text</p>");
  assert.equal((await read()).player, null);
  assert.equal(await act("get_audio"), null);
  for (const [action, argument] of [["toggle"], ["pause"], ["seek", 1], ["skip", 1]]) assert.deepEqual(await act(action, argument), { done: "no_video" });
});

test("Netflix's player can be read and controlled", async () => {
  await open("https://www.netflix.com/watch/1", `
    <video style="width:100vw;height:90vh"></video>
    <div data-uia="video-title"><h4>A series</h4><div>S1:E2</div><div>The episode</div></div>
    <button data-uia="player-skip-intro" onclick="window.clicked = 'intro'">Skip Intro</button>
    <button data-uia="something-else">Other</button>`);
  await tab.evaluate(`{
    window.calls = [];
    const tracks = [{ trackId: "T:1", displayName: "Off" }, { trackId: "T:2", displayName: "English" }];
    let track = tracks[0];
    const player = {
      getCurrentTime: () => 5000, getDuration: () => 60000,
      getTimedTextTrackList: () => tracks, getTimedTextTrack: () => track, setTimedTextTrack: (next) => { track = next; },
      getAudioTrackList: () => [tracks[1]], getAudioTrack: () => tracks[1],
      play: () => window.calls.push("play"), seek: (ms) => window.calls.push(ms),
    };
    const videoPlayer = { getAllPlayerSessionIds: () => ["motion-1", "watch-1"], getVideoPlayerBySessionId: (id) => id === "watch-1" && player };
    window.netflix = { appContext: { state: { playerApp: { getAPI: () => ({ videoPlayer }) } } } };
  }`);
  const page = await read();
  assert.equal(page.player.title, "A series");
  assert.equal(page.player.position, 5);
  assert.deepEqual(page.player.actions, [{ id: "player:Skip intro", title: "Skip intro" }]);
  // There's nothing to choose with only one audio track.
  assert.deepEqual(page.player.menus.map(({ title }) => title), ["Subtitles"]);
  await act("skip", 10);
  await act("skip", 100);
  assert.deepEqual(await calls(), [15000, 60000]);
  await act("select", "subtitles:T:2");
  assert.deepEqual(chosen(await read(), "Subtitles"), ["English"]);
  await act("select", "player:Skip intro");
  assert.equal(await clicked(), "intro");
});

test("Netflix's details show the film, its episodes and what's similar", async () => {
  await open("https://www.netflix.com/browse?jbv=1", `${CATALOGUE}
    <div data-uia="DETAIL_MODAL" style="position:fixed;inset:50px;background:#fff">
      <button data-uia="play-button">Play</button>
      <button data-uia="add-to-my-list" onclick="window.clicked = 'list'">+</button>
      <button data-uia="previewModal-closebtn">×</button>
      <p data-uia="preview-modal-synopsis"> Things happen. </p>
      <div data-uia="episode-selector"><button data-uia="dropdown-toggle">Season 1</button>
        <button data-uia="dropdown-menu-item">Season 1</button><button data-uia="dropdown-menu-item">Season 2</button></div>
      <div class="episode-item" aria-label="Pilot"><span class="duration">42m</span></div>
      <div data-uia="titleCard--container" aria-label="Alike">Alike</div>
    </div>`);
  const { details, rows } = await settle();
  assert.equal(details.title, "First film");
  assert.equal(details.synopsis, "Things happen.");
  assert.deepEqual(details.actions.map(({ title }) => title), ["Play", "Add to My List", "Season 1", "Close"]);
  assert.deepEqual(details.menus[0].options.map(({ title }) => title), ["Season 1", "Season 2"]);
  assert.deepEqual(rows.map(({ title, cards }) => [title, cards[0].title, cards[0].detail]), [["Episodes", "Pilot", "42m"], ["More like this", "Alike", ""]]);
  assert.deepEqual(await act("select", "list"), { done: "opened" });
  assert.equal(await clicked(), "list");
});

test("YouTube's videos and shorts are listed apart", async () => {
  const video = (href, title) => `<div><a href="${href}" style="display:block;width:200px;height:100px">3:21</a><h3>${title}</h3><span>Maker</span></div>`;
  await open("https://www.youtube.com/", video("/watch?v=abcdefghijk", "A video") + video("/shorts/ABCDEFGHIJK", "A short"));
  const { rows } = await read();
  assert.deepEqual(rows.map(({ title, strip, cards }) => [title, strip, cards[0].title]), [["", false, "A video"], ["Shorts", true, "A short"]]);
  assert.equal(rows[0].cards[0].detail, "Maker · 3:21");
  assert.equal(rows[0].cards[0].image, "https://i.ytimg.com/vi/abcdefghijk/mqdefault.jpg");
  assert.deepEqual(await act("select", rows[0].cards[0].id), { done: "opened" });
});

test("sections and searches lead to the site's own pages", async () => {
  await open(NETFLIX, CATALOGUE);
  assert.deepEqual(await act("select", "section:films"), { navigate: "https://www.netflix.com/browse/genre/34399" });
  assert.deepEqual(await act("search", "a & b"), { navigate: "https://www.netflix.com/search?q=a%20%26%20b" });
  assert.deepEqual(await act("select", "title:0:99"), { done: "no_card" });
});

test("the pointer starts in the middle and stays on the screen", async () => {
  await open(OTHER, "<p>Text</p>");
  assert.deepEqual(await act("tap"), { click: { x: 640, y: 360 } });
  assert.deepEqual(await act("point", { x: 0.1, y: -0.1 }), { move_to: { x: 768, y: 232, field: null } });
  assert.deepEqual(await act("point", { x: 5, y: 5 }), { move_to: { x: 1279, y: 719, field: null } });
  assert.deepEqual(await act("wheel", 0.5), { wheel: { x: 1279, y: 719, by: 360 } });
});

test("the page fills the screen, and fills it again only if it wasn't left here", async () => {
  await open(OTHER, "<p>Text</p>");
  // The browser allows it only on behalf of the user, as Iris asks for it.
  const change = async (argument, userGesture = true) => {
    const expression = `(${PAGE})(${JSON.stringify({ action: "fullscreen", argument })})`;
    const { result } = await tab.command("Runtime.evaluate", { expression, userGesture, awaitPromise: true, returnByValue: true });
    return result.value;
  };
  assert.deepEqual(await change("toggle", false), { done: "refused" });
  assert.equal((await read()).fullscreen, false);
  assert.deepEqual(await change("toggle"), { done: "fullscreen" });
  assert.equal((await read()).fullscreen, true);
  assert.deepEqual(await change("restore"), { done: "fullscreen" });
  assert.deepEqual(await change("toggle"), { done: "windowed" });
  assert.deepEqual(await change("restore"), { done: "windowed" });
  // A video that starts fills it anyway, and one that already does carries on.
  assert.deepEqual(await change("fill"), { done: "fullscreen" });
  assert.deepEqual(await change("fill"), { done: "fullscreen" });
  await change("toggle");
  await open(NETFLIX, "<p>Text</p>");
  assert.deepEqual(await change("restore"), { done: "fullscreen" });
  await change("toggle");
});

test("full screen can be left for a while, and is then restored", async () => {
  await open(OTHER, "<p>Page</p>");
  const change = async (argument) => {
    const expression = `(${PAGE})(${JSON.stringify({ action: "fullscreen", argument })})`;
    const { result } = await tab.command("Runtime.evaluate", { expression, userGesture: true, awaitPromise: true, returnByValue: true });
    return result.value;
  };
  await change("toggle");
  assert.deepEqual(await change("leave"), { done: "windowed" });
  assert.equal((await read()).fullscreen, false);
  assert.deepEqual(await change("leave"), { done: "windowed" });
  assert.deepEqual(await change("restore"), { done: "fullscreen" });
  await change("toggle");
});

test("a tap on a site's own fullscreen button is retried with the same element, with the pointer in it", async () => {
  // Without a user, the browser refuses the button's request like it does for an app in the background.
  await open(OTHER, `<div id="player" style="width:600px;height:300px">Video</div>`);
  const retry = async () => {
    const expression = `(${PAGE})({ action: "fullscreen", argument: "retry" })`;
    const { result } = await tab.command("Runtime.evaluate", { expression, userGesture: true, awaitPromise: true, returnByValue: true });
    return result.value;
  };
  await act("tap");
  assert.deepEqual(await retry(), { done: "done" });
  await open(OTHER, `<div id="player" style="width:600px;height:300px">Video</div>`);
  await act("tap");
  await tab.evaluate("document.querySelector('#player').requestFullscreen().catch(() => {})");
  assert.deepEqual(await retry(), { done: "fullscreen" });
  assert.equal(await tab.evaluate("document.fullscreenElement.id"), "player");
  await act("point", { x: 0, y: 0 });
  assert.equal(await tab.evaluate("document.querySelector('#iris-pointer').parentElement.id"), "player");
  await tab.evaluate("document.exitFullscreen()");
});

const FIELD = `<label for="price">Max price</label><input id="price" type="number" value="12000">`;
const focus = (selector) => tab.run((selector) => document.querySelector(selector).focus(), selector);

test("the focused field is described", async () => {
  await open(OTHER, FIELD);
  assert.equal((await read()).field, null);
  await focus("#price");
  const { id, ...field } = (await read()).field;
  assert.deepEqual(field, { label: "Max price", text: "12000", kind: "decimal" });
  assert.equal((await read()).field.id, id);
  assert.deepEqual(await act("get_field"), { id, ...field });
});

test("a field on another page has another ID", async () => {
  const ids = [];
  for (const url of [OTHER, `${OTHER}next`]) {
    await open(url, FIELD);
    await focus("#price");
    ids.push((await read()).field.id);
  }
  assert.notEqual(ids[0], ids[1]);
});

test("fields are named by what's around them", async () => {
  const names = [
    [`<input aria-label="By label" aria-labelledby="other" placeholder="no"><b id="other">no</b>`, "By label"],
    [`<b id="other">By another</b><input aria-labelledby="other" placeholder="no">`, "By another"],
    [`<label>Around <input placeholder="no"></label>`, "Around"],
    [`<input placeholder="Inside" title="no">`, "Inside"],
    [`<input title="On hover" name="no">`, "On hover"],
    [`<input name="q">`, "q"],
    [`<input>`, ""],
  ];
  for (const [body, label] of names) {
    await open(OTHER, body);
    await focus("input");
    assert.equal((await read()).field.label, label);
  }
});

test("a password's text stays in the page", async () => {
  await open(OTHER, `<input type="password" value="secret">`);
  await focus("input");
  const { field } = await read();
  assert.equal(field.kind, "password");
  assert.equal(field.text, "");
  assert.deepEqual(await act("type", { field: field.id, text: "a" }), { done: "no_field" });
});

test("only what can be typed into is a field", async () => {
  const types = ["checkbox", "radio", "button", "submit", "range", "color", "file", "date"];
  const others = [...types.map((type) => `<input type="${type}">`), "<input readonly>", "<button>Go</button>", `<p tabindex="0">Text</p>`];
  for (const body of others) {
    await open(OTHER, body);
    await focus("input, button, p");
    assert.equal((await read()).field, null, body);
  }
  for (const [body, text, kind] of [
    ["<textarea>One</textarea>", "One", "text"],
    ["<p contenteditable>Two</p>", "Two", "text"],
    [`<input type="search" value="Three">`, "Three", "search"],
    [`<input inputmode="numeric" value="4">`, "4", "numeric"],
  ]) {
    await open(OTHER, body);
    await focus("textarea, p, input");
    const { field } = await read();
    assert.deepEqual([field?.text, field?.kind], [text, kind], body);
  }
  await open(OTHER, `<search-box></search-box><script>
    document.querySelector("search-box").attachShadow({ mode: "open" }).innerHTML = "<input value='Inside'>";
    document.querySelector("search-box").shadowRoot.querySelector("input").focus();
  </script>`);
  assert.equal((await read()).field.text, "Inside");
});

test("the pointer says which field it's over", async () => {
  await open(OTHER, `
    <input aria-label="Make" style="position:fixed;left:600px;top:340px;width:80px;height:40px">
    <label for="model" style="position:fixed;left:600px;top:500px;width:80px;height:40px">Model</label><input id="model">
    <input disabled style="position:fixed;left:200px;top:340px;width:80px;height:40px">`);
  const over = async (x, y) => (await act("point", { x: x / 1280, y: y / 1280 })).move_to.field?.label;
  assert.equal(await over(0, 0), "Make");
  assert.equal(await over(0, 160), "Model");
  assert.equal(await over(-400, -160), undefined);
  assert.equal(await over(200, 0), undefined);
});

test("text is typed only into the field it's for", async () => {
  await open(OTHER, `${FIELD}<input id="other">`);
  await focus("#price");
  const { id } = (await read()).field;
  await focus("#other");
  assert.deepEqual(await act("type", { field: id, text: "BMW" }), { insert: "BMW" });
  assert.equal(await tab.evaluate("document.activeElement.id"), "price");
  assert.deepEqual(await act("enter", id), { press_enter: null });
  await tab.evaluate(`document.querySelector("#price").remove()`);
  assert.deepEqual(await act("type", { field: id, text: "BMW" }), { done: "no_field" });
  assert.deepEqual(await act("enter", id), { done: "no_field" });
});

test("a focused frame can be typed into", async () => {
  await open(OTHER, `<iframe sandbox srcdoc="<input>"></iframe><button>Other</button>`);
  await focus("iframe");
  assert.deepEqual((await read()).field, { id: "frame", label: "", text: "", kind: "frame" });
  assert.deepEqual(await act("type", { field: "frame", text: "a" }), { insert: "a" });
  assert.deepEqual(await act("enter", "frame"), { press_enter: null });
  await focus("button");
  assert.deepEqual(await act("type", { field: "frame", text: "a" }), { done: "no_field" });
});

const DROPDOWN = (options, attributes = "") => `
  <label for="make">Make</label>
  <select id="make" ${attributes} style="position:fixed;left:600px;top:340px;width:100px;height:40px">${options}</select>
  <script>window.events = []; for (const type of ["input", "change"]) document.body.addEventListener(type, () => events.push(type + ":" + make.value));</script>`;
const MAKES = "<option>Any</option><option>Audi</option><option selected>BMW</option><option disabled>Lada</option><option hidden>Saab</option>";
const picked = () => tab.evaluate("[make.value, ...events]");

test("a tap on a dropdown gives its options instead of a click", async () => {
  await open(OTHER, DROPDOWN(MAKES));
  const { choose } = await act("tap");
  assert.deepEqual(choose.map(({ title }) => title), ["Make"]);
  assert.deepEqual(choose[0].options.map(({ title, on }) => [title, on]), [["Any", false], ["Audi", false], ["BMW", true]]);
  assert.deepEqual(await act("select", choose[0].options[1].id), { done: "done" });
  assert.deepEqual(await picked(), ["Audi", "input:Audi", "change:Audi"]);
});

test("groups of options stay apart", async () => {
  await open(OTHER, DROPDOWN(`<option>Any</option><optgroup label="German"><option>Audi</option></optgroup><optgroup label="Swedish"><option></option></optgroup><optgroup label="Old" disabled><option>Saab</option></optgroup>`));
  const { choose } = await act("tap");
  assert.deepEqual(choose.map(({ title, options }) => [title, ...options.map(({ title }) => title)]), [["Make", "Any"], ["Make · German", "Audi"], ["Make · Swedish", "–"]]);
});

test("an option that has changed since isn't chosen", async () => {
  await open(OTHER, DROPDOWN(MAKES));
  const { choose } = await act("tap");
  await tab.evaluate(`make.innerHTML = "<option>Any</option><option>Volvo</option>"`);
  assert.deepEqual(await act("select", choose[0].options[1].id), { done: "no_card" });
  assert.deepEqual(await picked(), ["Any"]);
});

test("lists that are always open and disabled dropdowns are clicked as usual", async () => {
  for (const attributes of ["multiple", `size="4"`, "disabled"]) {
    await open(OTHER, DROPDOWN(MAKES, attributes));
    assert.deepEqual(await act("tap"), { click: { x: 640, y: 360 } }, attributes);
  }
});

const GOOGLE = "https://www.google.com/";
const searchFor = async (text) => (await act("search", text)).navigate;

test("other sites are searched with Google", async () => {
  for (const url of [OTHER, GOOGLE]) {
    await open(url, "<p>Text</p>");
    assert.equal((await read()).searchable, true);
    assert.equal(await searchFor("bmw 320d & more"), "https://www.google.com/search?q=bmw%20320d%20%26%20more");
  }
  await open("https://www.youtube.com/", "");
  assert.equal(await searchFor("autoplius.lt"), "https://www.youtube.com/results?search_query=autoplius.lt");
});

test("an address is opened, and what only looks like one is searched for", async () => {
  await open(OTHER, "<p>Text</p>");
  for (const [text, address] of [
    ["autoplius.lt", "https://autoplius.lt/"],
    ["www.autoplius.lt/skelbimai?x=1", "https://www.autoplius.lt/skelbimai?x=1"],
    ["http://example.com/", "http://example.com/"],
    ["HTTPS://Example.com", "https://example.com/"],
    ["example.com:8080", "https://example.com:8080/"],
    ["http://192.168.1.5:8123/lights", "http://192.168.1.5:8123/lights"],
  ]) {
    assert.equal(await searchFor(text), address);
  }
  for (const text of ["1.9 tdi", "id.3", "golf 1.5", "1.9tdi", "bmw", "a@example.com", "javascript:alert(1)", "file:///etc/passwd", "https://", "http://bmw x5", "e.g. bmw"]) {
    assert.equal(await searchFor(text), `https://www.google.com/search?q=${encodeURIComponent(text)}`);
  }
});

test("Google's results have sections", async () => {
  await open(GOOGLE, "<p>Text</p>");
  assert.deepEqual((await read()).sections, []);
  await open(`${GOOGLE}search?q=bmw%20x5&udm=2`, "<p>Text</p>");
  const { sections } = await read();
  assert.deepEqual(sections.map(({ title }) => title), ["All", "Images", "Videos", "News"]);
  const addresses = [];
  for (const { id } of sections) addresses.push((await act("select", id)).navigate);
  assert.deepEqual(addresses, ["", "&udm=2", "&udm=7", "&tbm=nws"].map((rest) => `${GOOGLE}search?q=bmw%20x5${rest}`));
});

test("Google and sites without a script are best used with the touchpad", async () => {
  for (const [url, pad] of [[GOOGLE, true], [OTHER, true], ["https://www.youtube.com/", false], [YOUTUBE_MUSIC, false], [NETFLIX, false]]) {
    await open(url, "<p>Text</p>");
    assert.equal((await read()).pad, pad, url);
  }
});

test("what's on Google can still be listed", async () => {
  await open(`${GOOGLE}search?q=bmw`, `<a href="https://cars.example/">Cars</a>`);
  assert.deepEqual(titles(await settle()), ["Cars"]);
});

test("a label around a dropdown is read without its options", async () => {
  await open(OTHER, `<label>Make <select style="position:fixed;left:600px;top:340px;width:100px;height:40px"><option>Any</option></select></label>`);
  assert.equal((await act("tap")).choose[0].title, "Make");
});

test("a password that's shown on the TV still stays in the page", async () => {
  await open(OTHER, `<input type="password" value="secret">`);
  await focus("input");
  await read();
  await tab.evaluate(`document.querySelector("input").type = "text"`);
  assert.deepEqual([(await read()).field.kind, (await read()).field.text], ["password", ""]);
  await open(OTHER, `<input autocomplete="current-password" value="secret">`);
  await focus("input");
  assert.equal((await read()).field.text, "");
});

test("nothing is typed into a field that can't be focused", async () => {
  await open(OTHER, `${FIELD}<input id="other">`);
  await focus("#price");
  const { id } = (await read()).field;
  await tab.evaluate(`document.querySelector("#price").style.display = "none"`);
  await focus("#other");
  assert.deepEqual(await act("type", { field: id, text: "1" }), { done: "no_field" });
});

test("a page that another tab covered fills the screen again", async () => {
  await open(OTHER, "<p>Text</p>");
  const change = async (argument) => {
    const expression = `(${PAGE})(${JSON.stringify({ action: "fullscreen", argument })})`;
    const { result } = await tab.command("Runtime.evaluate", { expression, userGesture: true, awaitPromise: true, returnByValue: true });
    return result.value;
  };
  await change("toggle");
  await tab.evaluate("document.exitFullscreen()");
  await tab.evaluate(`{
    Object.defineProperty(document, "visibilityState", { value: "hidden", configurable: true });
    document.dispatchEvent(new Event("visibilitychange"));
    delete document.visibilityState;
  }`);
  assert.deepEqual(await change("restore"), { done: "fullscreen" });
  await change("toggle");
});

const VIDEO = `<video id="film" muted style="width:100vw;height:100vh"></video><script>
  const canvas = document.createElement("canvas");
  setInterval(() => canvas.getContext("2d").fillRect(0, 0, 9, 9), 20);
  window.addVideo = (video) => { video.muted = true; video.srcObject = canvas.captureStream(); return video; };
  addVideo(film);
</script>`;
const quiet = (isQuiet) => tab.evaluate(`(${quietScript})(${isQuiet})`);
const isPaused = (selector) => tab.run((selector) => document.querySelector(selector).paused, selector);
const pausesAgain = (selector) => tab.waitFor((selector) => document.querySelector(selector).paused, 1000, selector);

test("a quiet page's videos stay paused until it's shown again", async () => {
  await open(OTHER, VIDEO);
  await tab.evaluate("film.play()");
  assert.equal(await isPaused("#film"), false);
  // Asking twice changes nothing.
  await quiet(true);
  await quiet(true);
  assert.equal(await isPaused("#film"), true);
  await tab.evaluate("void film.play().catch(() => {})");
  assert.ok(await pausesAgain("#film"));
  await tab.evaluate(`{
    const trailer = addVideo(document.createElement("video"));
    trailer.id = "trailer";
    // Chrome only starts what can be seen.
    trailer.style = "position:fixed;top:0;left:0";
    trailer.autoplay = true;
    trailer.addEventListener("play", () => { window.hasTried = true; });
    document.body.append(trailer);
  }`);
  assert.ok(await tab.waitFor(() => window.hasTried, 5000));
  assert.ok(await pausesAgain("#trailer"));

  await quiet(false);
  assert.equal(await isPaused("#film"), true);
  await tab.evaluate("film.play()");
  await tab.evaluate("new Promise((resolve) => setTimeout(resolve, 100))");
  assert.equal(await isPaused("#film"), false);
});

test("the volume is restored on a page that's shown again", async () => {
  await open(OTHER, VIDEO);
  const audio = { level: 40, muted: false };
  assert.equal((await read(audio)).player.level, 40);
  await tab.evaluate("film.volume = 0.9");
  assert.equal((await read(audio)).player.level, 90);
  await quiet(true);
  await quiet(false);
  assert.equal((await read(audio)).player.level, 40);
});

test("a quiet page that loads another keeps that quiet too", async () => {
  const starting = VIDEO.replace("</script>", `film.addEventListener("play", () => { window.hasTried = true; }); film.play().catch(() => {});</script>`);
  await tab.command("Page.enable");
  await tab.command("Page.addScriptToEvaluateOnNewDocument", { source: `(${quietScript})(true)` });
  await open(OTHER, starting);
  assert.ok(await tab.waitFor(() => window.hasTried, 5000));
  assert.ok(await pausesAgain("#film"));

  await tab.command("Page.disable");
  await open(OTHER, starting);
  assert.ok(await tab.waitFor(() => window.hasTried, 5000));
  await tab.evaluate("new Promise((resolve) => setTimeout(resolve, 100))");
  assert.equal(await isPaused("#film"), false);
});

test("a busy page falls silent and plays again once it's free", async () => {
  await open(OTHER, VIDEO);
  await tab.evaluate("film.play()");
  const source = (isQuiet) => `(${quietScript})(${isQuiet})`;
  // Iris doesn't wait for the answers, so the page gets all of this while it's busy.
  const block = () => tab.evaluate("setTimeout(() => { const end = Date.now() + 800; while (Date.now() < end); }, 0)");
  const silence = () => [
    tab.command("Page.enable"),
    tab.command("Page.addScriptToEvaluateOnNewDocument", { source: source(true) }),
    tab.evaluate(source(true)),
  ];
  await block();
  await Promise.all(silence());
  assert.equal(await isPaused("#film"), true);
  await block();
  await Promise.all([...silence(), tab.command("Page.disable"), tab.evaluate(source(false))]);
  await tab.evaluate("film.play()");
  await tab.evaluate("new Promise((resolve) => setTimeout(resolve, 100))");
  assert.equal(await isPaused("#film"), false);
});

test("YouTube Music searches, lists sections and cards, and controls playback without a large video", async () => {
  await open(
    YOUTUBE_MUSIC,
    `
    <ytmusic-two-row-item-renderer>
      <a class="yt-simple-endpoint" href="/playlist?list=PL123" onclick="event.preventDefault(); window.clicked = 'album'">
        <div class="title">Kind of Blue</div>
      </a>
      <div class="subtitle"><a href="/channel/UC123">Miles Davis</a> · Album</div>
    </ytmusic-two-row-item-renderer>
    <ytmusic-responsive-list-item-renderer>
      <a class="yt-simple-endpoint" href="/watch?v=abcdefghijk" onclick="event.preventDefault(); window.clicked = 'song'">
        <div class="title">So What</div>
      </a>
      <div class="secondary-flex-columns"><a href="/channel/UC123">Miles Davis</a> · <a href="/browse/MPREb_123">Kind of Blue</a> · 9:22</div>
    </ytmusic-responsive-list-item-renderer>
    <ytmusic-player-bar>
      <div class="title">So What</div>
      <div class="byline">Miles Davis</div>
      <input id="progress-bar" type="range" min="0" max="562" value="120" aria-valuenow="120" aria-valuemax="562">
      <button id="play-pause-button" aria-label="Play" onclick="window.clicked = 'play'; this.setAttribute('aria-label', 'Pause')"></button>
      <button class="previous-button" onclick="window.clicked = 'previous'"></button>
      <button class="next-button" onclick="window.clicked = 'next'"></button>
    </ytmusic-player-bar>
    `,
  );

  assert.equal(await searchFor("miles davis"), "https://music.youtube.com/search?q=miles%20davis");

  const page = await read();
  assert.deepEqual(page.sections.map(({ title }) => title), ["Home", "Explore", "Library"]);
  assert.deepEqual(titles(page), ["Kind of Blue", "So What"]);
  assert.equal(page.rows[0].cards[0].detail, "Miles Davis · Album");
  assert.equal(page.rows[0].cards[1].image, "https://i.ytimg.com/vi/abcdefghijk/mqdefault.jpg");

  assert.equal(page.player.title, "So What");
  assert.equal(page.player.subtitle, "Miles Davis");
  assert.equal(page.player.position, 120);
  assert.equal(page.player.duration, 562);
  assert.equal(page.player.paused, true);
  assert.equal(page.player.seekable, true);
  assert.deepEqual(page.player.actions.map(({ id }) => id), ["previous", "next"]);

  await act("toggle");
  assert.equal(await clicked(), "play");
  assert.equal((await read()).player.paused, false);

  await act("seek", 200);
  assert.equal((await read()).player.position, 200);

  await act("select", "next");
  assert.equal(await clicked(), "next");

  await act("select", "previous");
  assert.equal(await clicked(), "previous");

  await act("select", "https://music.youtube.com/playlist?list=PL123");
  assert.equal(await clicked(), "album");
});
