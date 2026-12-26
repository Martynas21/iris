// Uses the phone's remote control in a real browser, against a made-up Iris.
// Usage: node --test tests/remote.test.mjs

import assert from "node:assert/strict";
import { once } from "node:events";
import { createServer } from "node:http";
import { after, afterEach, before, beforeEach, test } from "node:test";
import { launchChrome } from "./support/chrome.mjs";
import { assetType, readAsset, renderTemplate } from "./support/template.mjs";

const HOME = { home: true, url: "http://127.0.0.1:7777/tv", searchable: false, sections: [], rows: [], details: null, player: null };
const cards = (count, name = "Film") =>
  Array.from({ length: count }, (_, i) => ({ id: `${name}:${i}`, title: `${name} ${i}`, detail: "2024", image: "" }));
const BROWSE = {
  ...HOME,
  home: false,
  url: "https://films.example/browse",
  searchable: true,
  sections: [{ id: "section:series", title: "Series" }],
  rows: [{ title: "Popular", strip: false, cards: cards(40) }, { title: "New", strip: true, cards: cards(8, "New film") }],
};
const PLAYER = {
  title: "A film",
  subtitle: "Its maker",
  image: "",
  position: 65,
  duration: 3725,
  paused: false,
  seekable: true,
  level: 50,
  muted: false,
  actions: [{ id: "skip_ad", title: "Skip ad" }, { id: "next", title: "Next video" }, { id: "channel", title: "Go to channel" }],
  menus: [{ title: "Subtitles", options: [{ id: "captions:", title: "Off", on: true }, { id: "captions:en", title: "English", on: false }] }],
};
const WATCH = { ...HOME, home: false, url: "https://films.example/watch", player: PLAYER };
const DETAILS = {
  ...BROWSE,
  url: "https://films.example/browse?film=1",
  details: { title: "A film", image: "", synopsis: "Things happen.", actions: [{ id: "play", title: "Play" }], menus: [] },
};

let chrome;
let server;
let tab;
let address;
// What the made-up Iris does. Each test starts with a fresh one.
let iris;

const pause = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
// Waits for something to happen in the made-up Iris.
async function until(isTrue) {
  const end = performance.now() + 10_000;
  while (!isTrue()) {
    assert.ok(performance.now() < end, `never happened: ${isTrue}`);
    await pause(20);
  }
}

const json = (value, status = 200) => ({ status, body: JSON.stringify(value) });

before(async () => {
  const html = await renderTemplate("rc.html", { tiles: ["Netflix", "YouTube"] });
  server = createServer(async (request, response) => {
    const current = iris;
    const reply = ({ status, body }, type = "application/json") => response.writeHead(status, { "content-type": type }).end(body);
    if (request.url === "/rc") {
      current.loads++;
      reply({ status: 200, body: html }, "text/html");
    } else if (request.url === "/api/page") {
      reply(await current.page());
    } else if (request.url === "/api/command") {
      const command = JSON.parse((await request.toArray()).join(""));
      current.commands.push(command);
      reply(await current.command(command));
    } else if (request.url.startsWith("/remote/")) {
      reply({ status: 200, body: await readAsset(request.url) }, assetType(request.url));
    } else {
      reply({ status: 404 });
    }
  });
  server.listen(0, "127.0.0.1");
  await once(server, "listening");
  address = `http://127.0.0.1:${server.address().port}/rc`;
  chrome = await launchChrome();
});

after(async () => {
  await chrome?.close();
  server?.closeAllConnections();
  server?.close();
});

beforeEach(() => {
  iris = { shown: HOME, loads: 0, commands: [], page: () => json(iris.shown), command: () => json({ status: "done" }) };
});

// An open remote would keep asking for the page during the next test.
afterEach(async () => {
  await tab?.close();
  tab = undefined;
});

// Opens the remote in a tab like a phone's, while the TV shows a page.
async function open(page) {
  iris.shown = page;
  tab = await chrome.openTab();
  await tab.resize({ width: 390, height: 844, mobile: true });
  await tab.command("Emulation.setTouchEmulationEnabled", { enabled: true, maxTouchPoints: 2 });
  await tab.command("Page.navigate", { url: address });
  await see(() => document.querySelector(":is(#tiles, #search, #player, #details):not([hidden])"));
}

async function see(fn, ...args) {
  assert.ok(await tab.waitFor(fn, 10_000, ...args), `never happened: ${fn} ${JSON.stringify(args)}`);
}

const press = (selector) => tab.run((selector) => document.querySelector(selector).click(), selector);
const isShown = (selector) => tab.run((selector) => document.querySelector(selector).checkVisibility(), selector);
const text = (selector) => tab.run((selector) => document.querySelector(selector).textContent, selector);
const names = (selector) => tab.run((selector) => [...document.querySelectorAll(selector)].map((element) => element.textContent), selector);

const hasText = (selector, text) => document.querySelector(selector)?.textContent === text;

// Commands from scrolling are sent in between others.
async function sent(count = 1) {
  const wanted = () => iris.commands.filter(({ command }) => command !== "scroll_to");
  await until(() => wanted().length >= count);
  return wanted();
}

test("the home page offers the tiles", async () => {
  await open(HOME);
  assert.deepEqual(await names("#tiles button"), ["Netflix", "YouTube"]);
  for (const selector of ["#search", "#player", "#details", ".transport", ".places"]) assert.equal(await isShown(selector), false, selector);
  iris.command = () => json({ status: "opened" });
  await press("#tiles button");
  assert.deepEqual(await sent(), [{ command: "open", tile: "Netflix" }]);
  await see(hasText, "#status", "Opened");
});

test("a site can be browsed and searched", async () => {
  await open(BROWSE);
  await see(() => document.querySelectorAll(".cards button").length === 48);
  assert.deepEqual(await names("#rows h2"), ["Popular", "New"]);
  assert.equal(await isShown("#tiles"), false);
  await press("#sections button");
  await press(".cards button:nth-child(2)");
  await tab.run(() => {
    document.querySelector("#search input").value = " a film ";
    document.querySelector("#search").requestSubmit();
  });
  await sent(3);
  assert.deepEqual((await sent()).map(({ card, query }) => card ?? query).sort(), ["Film:1", "a film", "section:series"]);
});

test("details show what can be done with a film", async () => {
  await open(DETAILS);
  assert.equal(await text("#details h1"), "A film");
  assert.equal(await text("#details p"), "Things happen.");
  assert.equal(await isShown("#search"), false);
  await press("#details .actions button");
  assert.deepEqual(await sent(), [{ command: "select", card: "play" }]);
});

test("the player shows what's playing", async () => {
  await open(WATCH);
  assert.equal(await text("#player h1"), "A film");
  assert.deepEqual(await names("#times span"), ["1:05", "1:02:05"]);
  assert.equal(await tab.run(() => document.querySelector("#play").ariaLabel), "Pause");
  // Buttons with a place of their own aren't repeated in the list.
  assert.deepEqual(await names("#player .actions button"), ["Skip ad"]);
  assert.equal(await isShown("#next"), true);
  assert.equal(await isShown("#fill"), false);
  for (const [selector, expected] of [
    ["#play", { command: "play_pause" }],
    [".skip.back", { command: "skip", seconds: -10 }],
    ["#next", { command: "select", card: "next" }],
    ["#subtitle", { command: "select", card: "channel" }],
  ]) {
    iris.commands = [];
    await press(selector);
    assert.deepEqual(await sent(), [expected]);
  }
});

test("an ad doesn't link to the channel", async () => {
  await open({ ...WATCH, player: { ...PLAYER, subtitle: "Ad", seekable: false } });
  assert.equal(await tab.run(() => document.querySelector("#subtitle").disabled), true);
  assert.equal(await isShown("#scrub"), false);
  assert.equal(await isShown(".skip.back"), false);
});

test("the volume is announced", async () => {
  await open(WATCH);
  iris.command = () => json({ status: { volume: 60 } });
  await press("[data-command=volume_up]");
  await see(hasText, "#status", "Volume 60%");
});

test("moving the slider seeks once it's let go", async () => {
  await open(WATCH);
  const move = (type, value) => tab.run((type, value) => {
    const slider = document.querySelector("#position");
    slider.value = value;
    slider.dispatchEvent(new Event(type, { bubbles: true }));
  }, type, value);
  await move("input", 600);
  assert.equal(await text("#times span"), "10:00");
  assert.deepEqual(iris.commands, []);
  await move("change", 600);
  assert.deepEqual(await sent(), [{ command: "seek", seconds: 600 }]);
});

test("the slider moves again after it's put back where it was", async () => {
  await open(WATCH);
  await tab.run(() => {
    const slider = document.querySelector("#position");
    slider.dispatchEvent(new Event("input", { bubbles: true }));
    // Browsers don't report a change here, because there is none.
    slider.dispatchEvent(new PointerEvent("pointerup", { bubbles: true }));
  });
  iris.shown = { ...WATCH, player: { ...PLAYER, position: 70 } };
  await see(hasText, "#times span", "1:10");
});

test("a new drag isn't disturbed by the seek before it", async () => {
  await open(WATCH);
  let release;
  iris.command = () => new Promise((resolve) => { release = () => resolve(json({ status: "done" })); });
  const move = (type, value) => tab.run((type, value) => {
    const slider = document.querySelector("#position");
    slider.value = value;
    slider.dispatchEvent(new Event(type, { bubbles: true }));
  }, type, value);
  await move("change", 600);
  await until(() => release);
  await move("input", 1200);
  release();
  await pause(1500);
  assert.equal(await text("#times span"), "20:00");
});

test("a menu goes back to what the TV uses if a choice fails", async () => {
  await open(WATCH);
  iris.command = () => json({ status: "no_card" });
  await tab.run(() => {
    const menu = document.querySelector(".menus select");
    menu.value = "captions:en";
    menu.dispatchEvent(new Event("change", { bubbles: true }));
  });
  assert.deepEqual(await sent(), [{ command: "select", card: "captions:en" }]);
  await see(hasText, ".menus b", "Off");
  await see(() => document.querySelector(".menus select").value === "captions:");
});

test("a menu keeps a choice that the TV is slow to apply", async () => {
  await open(WATCH);
  await tab.run(() => {
    globalThis.seen = [];
    const menus = document.querySelector("#player .menus");
    new MutationObserver(() => globalThis.seen.push(menus.querySelector("b").textContent)).observe(menus, { childList: true, subtree: true });
    const menu = menus.querySelector("select");
    menu.value = "captions:en";
    menu.dispatchEvent(new Event("change", { bubbles: true }));
  });
  await sent();
  await pause(1500);
  assert.deepEqual([...new Set(await tab.run(() => globalThis.seen))], ["English"]);
});

test("an answer that arrives late doesn't undo a newer one", async () => {
  await open(WATCH);
  let release;
  iris.page = () => {
    // Only the next read is slow, and still says that the video plays.
    iris.page = () => json(iris.shown);
    return new Promise((resolve) => { release = () => resolve(json(WATCH)); });
  };
  await until(() => release);
  iris.shown = { ...WATCH, player: { ...PLAYER, paused: true } };
  await tab.run(() => {
    globalThis.labels = [];
    const play = document.querySelector("#play");
    new MutationObserver(() => globalThis.labels.push(play.ariaLabel)).observe(play, { attributes: true });
  });
  await press("#play");
  await see(() => document.querySelector("#play").ariaLabel === "Play");
  release();
  await pause(300);
  assert.deepEqual([...new Set(await tab.run(() => globalThis.labels))], ["Play"]);
});

test("one failed read doesn't bring back the tiles, but a TV that stays away does", async () => {
  await open(BROWSE);
  let failures = 0;
  iris.page = () => {
    failures++;
    return { status: 502, body: "navigating" };
  };
  await until(() => failures);
  await pause(200);
  assert.equal(await isShown("#tiles"), false);
  assert.ok(await tab.waitFor(() => !document.querySelector("#tiles").hidden, 5000));
});

test("going back to a page returns to the same place, even if its rows load late", async () => {
  await open(BROWSE);
  await see(() => document.querySelectorAll(".cards button").length === 48);
  await tab.run(() => scrollTo(0, 800));
  iris.shown = WATCH;
  await see(() => document.querySelector("#player").checkVisibility());
  iris.shown = { ...BROWSE, rows: [] };
  await see(() => !document.querySelector("#player").checkVisibility());
  iris.shown = BROWSE;
  await see(() => Math.abs(scrollY - 800) < 2);
});

test("failed reads only count while they follow each other", async () => {
  await open(BROWSE);
  let reads = 0;
  iris.page = () => (reads++ % 2 ? json(iris.shown) : { status: 502, body: "navigating" });
  await until(() => reads >= 7);
  assert.equal(await isShown("#tiles"), false);
});

test("a page that became shorter doesn't hold on to whoever scrolls it", async () => {
  await open(BROWSE);
  await see(() => document.querySelectorAll(".cards button").length === 48);
  await tab.run(() => scrollTo(0, 3000));
  iris.shown = WATCH;
  await see(() => document.querySelector("#player").checkVisibility());
  iris.shown = { ...BROWSE, rows: [{ title: "Popular", strip: false, cards: cards(16) }] };
  await see(() => scrollY > 200);
  await tab.command("Input.dispatchKeyEvent", { type: "keyDown", key: "Home", code: "Home", windowsVirtualKeyCode: 36 });
  await see(() => scrollY === 0);
  await pause(1500);
  assert.equal(await tab.run(() => scrollY), 0);
});

test("the TV follows the phone's scrolling", async () => {
  await open(BROWSE);
  await see(() => document.querySelectorAll(".cards button").length === 48);
  await tab.command("Input.dispatchMouseEvent", { type: "mouseWheel", x: 100, y: 300, deltaX: 0, deltaY: 600 });
  await see(() => scrollY > 300);
  const atMiddle = () => tab.run(() =>
    [...document.querySelectorAll(".cards button")].find((card) => card.getBoundingClientRect().bottom >= innerHeight / 2).dataset.card);
  await pause(600);
  const card = await atMiddle();
  assert.notEqual(card, "Film:0");
  assert.deepEqual(iris.commands.at(-1), { command: "scroll_to", card });
});

const touch = (type, ...points) =>
  tab.command("Input.dispatchTouchEvent", { type, touchPoints: points.map(([x, y], id) => ({ x, y, id })) });

async function openTouchpad() {
  await open(BROWSE);
  await press("#pad");
  await see(() => document.querySelector("#touchpad").checkVisibility());
}

test("the touchpad taps, and moves the pointer", async () => {
  await openTouchpad();
  assert.equal(await isShown("#rows"), false);
  await touch("touchStart", [100, 200]);
  await touch("touchEnd");
  assert.deepEqual(await sent(), [{ command: "tap" }]);

  iris.commands = [];
  await touch("touchStart", [100, 200]);
  await touch("touchMove", [160, 200]);
  await touch("touchEnd");
  const [{ command, x, y }] = await sent();
  assert.equal(command, "point");
  assert.ok(x > 0.1 && x < 0.2, `${x}`);
  assert.equal(y, 0);
});

test("two fingers scroll, and don't tap", async () => {
  await openTouchpad();
  await touch("touchStart", [100, 300], [200, 300]);
  await touch("touchMove", [100, 200], [200, 200]);
  await touch("touchEnd");
  await sent();
  await pause(200);
  const commands = await sent();
  assert.ok(commands.length > 0 && commands.every(({ command, by }) => command === "scroll" && by > 0), JSON.stringify(commands));
});

test("a tap waits for the moves before it", async () => {
  await openTouchpad();
  let isMoving = false;
  let overtook = false;
  iris.command = async ({ command }) => {
    if (command === "tap") overtook ||= isMoving;
    if (command === "point") {
      isMoving = true;
      await pause(300);
      isMoving = false;
    }
    return json({ status: "done" });
  };
  await touch("touchStart", [100, 200]);
  await touch("touchMove", [160, 200]);
  await touch("touchEnd");
  await sent();
  await touch("touchStart", [160, 200]);
  await touch("touchEnd");
  const commands = await sent(2);
  assert.equal(commands.at(-1).command, "tap");
  assert.equal(overtook, false);
});

test("moves wait for the tap before them", async () => {
  await openTouchpad();
  let release;
  iris.command = ({ command }) =>
    command === "tap" ? new Promise((resolve) => { release = () => resolve(json({ status: "done" })); }) : json({ status: "done" });
  await touch("touchStart", [100, 200]);
  await touch("touchEnd");
  await until(() => release);
  await touch("touchStart", [100, 200]);
  await touch("touchMove", [160, 200]);
  await touch("touchEnd");
  await pause(300);
  assert.deepEqual(await sent(), [{ command: "tap" }]);
  release();
  assert.equal((await sent(2))[1].command, "point");
});

test("problems are explained", async () => {
  await open(WATCH);
  iris.command = () => ({ status: 502, body: "could not reach the TV browser; restart Iris" });
  await press("#play");
  await see(hasText, "#status", "could not reach the TV browser; restart Iris");
});

test("a phone that's no longer paired loads the page again, to pair", async () => {
  await open(WATCH);
  const { loads } = iris;
  iris.page = () => {
    iris.page = () => json(iris.shown);
    return { status: 401 };
  };
  await until(() => iris.loads > loads);
  assert.equal(iris.loads, loads + 1);
});
