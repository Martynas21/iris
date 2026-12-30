// Uses the phone's remote control in a real browser, against a made-up Iris.
// Usage: node --test tests/remote.test.mjs

import assert from "node:assert/strict";
import { once } from "node:events";
import { createServer } from "node:http";
import { after, afterEach, before, beforeEach, test } from "node:test";
import { launchChrome } from "./support/chrome.mjs";
import { assetType, readAsset, renderTemplate } from "./support/template.mjs";

const HOME = { home: true, url: "http://127.0.0.1:7777/tv", fullscreen: false, searchable: false, pad: false, sections: [], rows: [], field: null, details: null, player: null };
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
  const html = await renderTemplate("rc.html", { tiles: ["Netflix", "YouTube"], theme: "hills" });
  server = createServer(async (request, response) => {
    const current = iris;
    const reply = ({ status, body }, type = "application/json") => response.writeHead(status, { "content-type": type }).end(body);
    if (request.url === "/rc") {
      current.loads++;
      reply({ status: 200, body: html }, "text/html");
    } else if (request.url === "/api/page") {
      const answer = await current.page();
      current.reads++;
      reply(answer);
    } else if (request.url === "/api/tvs") {
      reply(json(current.tvs));
    } else if (request.url === "/api/command") {
      const command = JSON.parse((await request.toArray()).join(""));
      current.commands.push(command);
      reply(await current.command(command));
    } else if (/^\/(remote|tv)\//.test(request.url)) {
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
  iris = { shown: HOME, tvs: [], loads: 0, reads: 0, commands: [], page: () => json(iris.shown), command: () => json({ status: "done" }) };
});

// An open remote would keep asking for the page during the next test.
afterEach(async () => {
  await tab?.close();
  tab = undefined;
});

// Opens the remote in a tab like a phone's, while the TV shows a page.
async function open(page, prepare) {
  iris.shown = page;
  // Or an earlier tab's would count as this one's.
  iris.reads = 0;
  prepare?.();
  tab = await chrome.openTab();
  await tab.resize({ width: 390, height: 844, mobile: true });
  await tab.command("Emulation.setTouchEmulationEnabled", { enabled: true, maxTouchPoints: 2 });
  await tab.command("Page.navigate", { url: address });
  if (!prepare) await until(() => iris.reads);
  // The home page looks the same before the TV has answered.
  if (!page.home) await see(() => document.querySelector("#bar").checkVisibility());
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
  assert.deepEqual(await names("#home button"), ["Netflix", "YouTube"]);
  for (const selector of ["#where", "#player", "#details", "#bar"]) assert.equal(await isShown(selector), false, selector);
});

test("an app opens through the iris, which waits until there's something to show", async () => {
  await open(HOME);
  iris.command = () => json({ status: "opened" });
  await press("#home button");
  assert.deepEqual(await sent(), [{ command: "open", tile: "Netflix" }]);
  assert.equal(await text("#iris p"), "Opening Netflix");
  // The TV still shows its home page, and then an app that hasn't listed anything.
  await pause(1500);
  iris.shown = { ...BROWSE, rows: [] };
  await pause(1500);
  assert.equal(await tab.run(() => document.querySelector("#iris").className), "closing");
  iris.shown = BROWSE;
  await see(() => document.querySelector("#iris").hidden);
  assert.equal(await isShown("#rows"), true);
});

test("an app can be opened before the TV has said anything", async () => {
  let release;
  await open(HOME, () => {
    iris.page = () => {
      iris.page = () => json(iris.shown);
      return new Promise((resolve) => { release = () => resolve(json(HOME)); });
    };
  });
  await until(() => release);
  await press("#home button");
  await sent();
  release();
  await pause(1500);
  assert.equal(await tab.run(() => document.querySelector("#iris").className), "closing");
  iris.shown = BROWSE;
  await see(() => document.querySelector("#iris").hidden);
  assert.equal(await isShown("#rows"), true);
});

test("an app that's ready opens with a shorter animation", async () => {
  const closing = () => tab.run(() => document.querySelector("#iris").closeMs);
  await open({ ...WATCH, ready: ["Netflix"] });
  // The phone's own copy of the home page knows it too, before the TV gets there.
  await press("[data-command=home]");
  await see(() => document.querySelector("#home").checkVisibility());
  await press("#home [data-tile=Netflix]");
  assert.equal(await closing(), 250);
  await press("#home [data-tile=YouTube]");
  assert.equal(await closing(), 900);
});

test("home shows at once, and stays while the TV gets there", async () => {
  await open(WATCH);
  let release;
  iris.command = () => new Promise((resolve) => { release = () => resolve(json({ status: "opened" })); });
  await press("#bar [data-command=home]");
  assert.equal(await isShown("#home"), true);
  await until(() => release);
  await pause(1500);
  assert.equal(await isShown("#home"), true);
  iris.shown = HOME;
  release();
  await pause(1200);
  assert.equal(await isShown("#home"), true);
  assert.equal(await isShown("#player"), false);
});

test("the TV goes full screen from the home page and the player, and the button shows it", async () => {
  const isOn = () => tab.run(() => document.querySelector("#full").ariaPressed === "true");
  for (const page of [HOME, WATCH]) {
    iris.commands = [];
    await open(page);
    let release;
    iris.command = () => new Promise((resolve) => {
      release = () => {
        iris.shown = { ...page, fullscreen: true };
        resolve(json({ status: "fullscreen" }));
      };
    });
    assert.equal(await isOn(), false);
    await press("#full");
    // The TV still says otherwise while it's changing.
    await until(() => release);
    await pause(1500);
    assert.equal(await isOn(), true);
    release();
    await pause(300);
    assert.equal(await isOn(), true);
    assert.deepEqual(await sent(), [{ command: "fullscreen" }]);
    // Someone left it on the computer.
    iris.shown = page;
    await see(() => document.querySelector("#full").ariaPressed === "false");
    iris.command = () => json({ status: "refused" });
    await press("#full");
    await see(hasText, "#status", "The TV's browser wouldn't go full screen");
    await see(() => document.querySelector("#full").ariaPressed === "false");
    await tab.close();
    tab = undefined;
    iris.command = () => json({ status: "done" });
  }
});

test("a site can be browsed and searched", async () => {
  await open(BROWSE);
  await see(() => document.querySelectorAll(".cards button").length === 48);
  assert.deepEqual(await names("#rows h2"), ["Popular", "New"]);
  assert.equal(await isShown("#home"), false);
  await press("#sections button");
  await press(".cards button:nth-child(2)");
  await press("#find");
  await tab.run(() => {
    document.querySelector("#search input").value = " a film ";
    document.querySelector("#search form").requestSubmit();
  });
  await sent(3);
  assert.deepEqual((await sent()).map(({ card, query }) => card ?? query).sort(), ["Film:1", "a film", "section:series"]);
});

test("details show what can be done with a film", async () => {
  await open(DETAILS);
  assert.equal(await text("#details h1"), "A film");
  assert.equal(await text("#details p"), "Things happen.");
  assert.equal(await isShown("#where"), false);
  await press("#details .actions button");
  assert.deepEqual(await sent(), [{ command: "select", card: "play" }]);
});

test("the player shows what's playing", async () => {
  await open(WATCH);
  assert.equal(await text("#player h1"), "A film");
  // The time goes on between the TV's answers.
  assert.match(await text("#now"), /^1:0[5-7]$/);
  assert.match(await text("#end"), /^Ends /);
  assert.equal(await tab.run(() => document.querySelector("#play").ariaLabel), "Pause");
  // Buttons with a place of their own aren't repeated in the list.
  assert.deepEqual(await names("#prompts button"), ["Skip ad"]);
  assert.equal(await isShown("#next"), true);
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
  assert.equal(await tab.run(() => document.querySelector("#sky").ariaDisabled), "true");
  assert.equal(await text("#now"), "");
  assert.equal(await isShown(".skip.back"), false);
});

test("the volume is announced", async () => {
  await open(WATCH);
  await press("[data-command=volume_up]");
  await see(hasText, "#spoken", "Volume 60%");
});

const touch = (type, ...points) =>
  tab.command("Input.dispatchTouchEvent", { type, touchPoints: points.map(([x, y], id) => ({ x, y, id })) });
const middle = (selector) =>
  tab.run((selector) => {
    const { x, y, width, height } = document.querySelector(selector).getBoundingClientRect();
    return [x + width / 2, y + height / 2];
  }, selector);

test("dragging the volume sets it, and the TV's answers don't move it", async () => {
  await open(WATCH);
  const [x, y] = await middle("#level");
  await touch("touchStart", [x, y]);
  for (const by of [20, 50, 80]) await touch("touchMove", [x + by, y]);
  await touch("touchEnd");
  const level = await tab.run(() => Number(document.querySelector("#level").ariaValueNow));
  assert.ok(level > 60 && level < 90, `${level}`);
  await until(() => iris.commands.at(-1)?.level === level);
  assert.ok(iris.commands.every(({ command }) => command === "set_volume"));
});

test("dragging the sun seeks once it's let go", async () => {
  await open(WATCH);
  const [x, y] = await middle("#sky");
  await touch("touchStart", [x, y]);
  for (const by of [20, 40, 60]) await touch("touchMove", [x + by, y]);
  await see(() => /^\+\d+:\d\d$/.test(document.querySelector("#moment span").textContent));
  // Browsers hold back the last movement until the next frame.
  await pause(100);
  const shown = await text("#moment b");
  assert.deepEqual(iris.commands, []);
  await touch("touchEnd");
  const [{ command, seconds }] = await sent();
  assert.equal(command, "seek");
  const [minutes, rest] = shown.split(":").map(Number);
  assert.equal(Math.round(seconds), minutes * 60 + rest);
});

test("the sun moves again after it's put back where it was", async () => {
  await open(WATCH);
  const [x, y] = await middle("#sky");
  await touch("touchStart", [x, y]);
  for (const by of [20, 60, 30, 2]) await touch("touchMove", [x + by, y]);
  await see(hasText, "#moment span", "Let go to stay here");
  await touch("touchEnd");
  iris.shown = { ...WATCH, player: { ...PLAYER, position: 700, paused: true } };
  await see(hasText, "#now", "11:40");
  assert.deepEqual(iris.commands, []);
});

test("a new drag isn't disturbed by the seek before it", async () => {
  await open(WATCH);
  let release;
  iris.command = () => new Promise((resolve) => { release = () => resolve(json({ status: "done" })); });
  const [x, y] = await middle("#sky");
  await touch("touchStart", [x, y]);
  for (const by of [20, 40]) await touch("touchMove", [x + by, y]);
  await touch("touchEnd");
  await until(() => release);
  await touch("touchStart", [x, y]);
  for (const by of [20, 40, 60]) await touch("touchMove", [x + by, y]);
  await see(() => /^\+/.test(document.querySelector("#moment span").textContent));
  // Browsers hold back the last movement until the next frame.
  await pause(100);
  const shown = await text("#moment b");
  release();
  await pause(1500);
  assert.equal(await text("#moment b"), shown);
  assert.equal(iris.commands.length, 1);
});

const isOn = (title) =>
  [...document.querySelectorAll("#sheet .pills button")].find(({ textContent }) => textContent === title)?.ariaPressed === "true";

test("a menu goes back to what the TV uses if a choice fails", async () => {
  await open(WATCH);
  iris.command = () => json({ status: "no_card" });
  await press("#menus");
  await press("#sheet [data-card='captions:en']");
  assert.deepEqual(await sent(), [{ command: "select", card: "captions:en" }]);
  await see(hasText, "#status", "That's no longer on the TV");
  await see(() => !document.querySelector("#sheet").open);
  await press("#menus");
  await see(isOn, "Off");
});

test("a menu shows a choice before the TV applies it, then closes", async () => {
  await open(WATCH);
  await press("#menus");
  await see(isOn, "Off");
  await press("#sheet [data-card='captions:en']");
  assert.equal(await tab.run(isOn, "English"), true);
  assert.equal(await tab.run(isOn, "Off"), false);
  await see(() => !document.querySelector("#sheet").open);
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

test("one failed read changes nothing, but a TV that stays away is mentioned", async () => {
  await open(BROWSE);
  let failures = 0;
  iris.page = () => {
    failures++;
    return { status: 502, body: "navigating" };
  };
  await until(() => failures);
  await pause(200);
  assert.equal(await isShown("#lost"), false);
  await see(() => document.querySelector("#lost").checkVisibility());
  iris.page = () => json(iris.shown);
  await see(() => !document.querySelector("#lost").checkVisibility());
  assert.equal(await isShown("#rows"), true);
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
  assert.equal(await isShown("#lost"), false);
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

test("a drag that starts on a picture doesn't pick the picture up", async () => {
  const image = "data:image/svg+xml,<svg xmlns='http://www.w3.org/2000/svg' width='160' height='90'/>";
  const pictured = BROWSE.rows.map((row) => ({ ...row, cards: row.cards.map((card) => ({ ...card, image })) }));
  const drag = async (selector) => {
    await see((selector) => document.querySelector(selector)?.naturalWidth, selector);
    const { x, y } = await tab.run((selector) => {
      window.pickedUp = 0;
      addEventListener("dragstart", (event) => { window.pickedUp++; event.preventDefault(); });
      const box = document.querySelector(selector).getBoundingClientRect();
      return { x: box.x + box.width / 2, y: box.y + box.height / 2 };
    }, selector);
    const mouse = (type, by, buttons) =>
      tab.command("Input.dispatchMouseEvent", { type, x: x + by, y: y + by, button: "left", buttons, clickCount: 1 });
    await mouse("mousePressed", 0, 1);
    for (const by of [5, 15, 30]) await mouse("mouseMoved", by, 1);
    await mouse("mouseReleased", 30, 0);
    assert.equal(await tab.run(() => window.pickedUp), 0, selector);
  };
  await open({ ...BROWSE, rows: pictured });
  await drag("#rows img");
  await tab.close();
  await open({ ...DETAILS, details: { ...DETAILS.details, image } });
  await drag("#details img");
});

test("scrolling down over a row of films moves the page, not the row", async () => {
  const image = "data:image/svg+xml,<svg xmlns='http://www.w3.org/2000/svg' width='160' height='90'/>";
  const films = cards(12).map((card) => ({ ...card, id: `title:${card.id}`, image }));
  await open({ ...BROWSE, rows: [{ title: "New", strip: true, cards: films }, BROWSE.rows[0]] });
  await see(() => document.querySelector(".strip .cards img")?.naturalWidth);
  const { x, y } = await tab.run(() => {
    const row = document.querySelector(".strip .cards");
    window.rowMoves = 0;
    row.addEventListener("scroll", () => { window.rowMoves++; });
    const box = row.getBoundingClientRect();
    return { x: box.x + 100, y: box.y + box.height / 2 };
  });
  await tab.command("Input.dispatchMouseEvent", { type: "mouseWheel", x, y, deltaX: 0, deltaY: 150 });
  await see(() => scrollY > 50 || window.rowMoves);
  assert.equal(await tab.run(() => window.rowMoves), 0);
});

test("the TV follows the phone's scrolling", async () => {
  await open(BROWSE);
  await see(() => document.querySelectorAll(".cards button").length === 48);
  await tab.command("Input.dispatchMouseEvent", { type: "mouseWheel", x: 100, y: 300, deltaX: 0, deltaY: 600 });
  await see(() => scrollY > 300);
  await pause(600);
  // The first card of the line in the middle, and how far the middle is on the way to the next line.
  const middle = await tab.run(() => {
    const cards = [...document.querySelectorAll(".cards button")].map((card) => ({ id: card.dataset.card, top: card.getBoundingClientRect().top }));
    const current = cards.findLast(({ top }) => top <= innerHeight / 2);
    const next = cards.find(({ top }) => top > innerHeight / 2);
    const first = cards.find(({ top }) => top === current.top);
    return { card: first.id, next: next.id, progress: (innerHeight / 2 - current.top) / (next.top - current.top) };
  });
  const { command, progress, ...place } = iris.commands.at(-1);
  assert.equal(command, "scroll_to");
  assert.notEqual(place.card, "Film:0");
  assert.deepEqual(place, { card: middle.card, next: middle.next });
  assert.ok(Math.abs(progress - middle.progress) < 0.01, `${progress}, ${middle.progress}`);
});

test("the TV gets to both ends of the page with the phone", async () => {
  await open(BROWSE);
  await see(() => document.querySelectorAll(".cards button").length === 48);
  await tab.run(() => { addEventListener("scrollend", () => { window.hasStopped = true; }, { once: true }); });
  const key = async (key, code) => {
    for (const type of ["keyDown", "keyUp"]) await tab.command("Input.dispatchKeyEvent", { type, key, code: key, windowsVirtualKeyCode: code });
  };
  await key("End", 35);
  await until(() => iris.commands.at(-1)?.card === "New film:0" && iris.commands.at(-1).progress === 1);
  // Chrome ignores a key that's pressed just as the scrolling from the last one ends.
  await see(() => window.hasStopped);
  await key("Home", 36);
  await until(() => iris.commands.at(-1).card === "Film:0" && iris.commands.at(-1).progress === 0);
});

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

const PRICE = { id: "1:1", label: "Max price", text: "12000", kind: "decimal" };
const TYPING = { ...BROWSE, field: PRICE };
const isTyping = () => tab.run(() => document.activeElement === document.querySelector("#typing input"));
const typedText = () => tab.run(() => document.querySelector("#typing input").value);
const write = (text) => tab.command("Input.insertText", { text });
const only = (name) => iris.commands.filter(({ command }) => command === name);

// Moves the pointer over the field, and taps it.
async function tapField(tapped = async () => json({ status: "done", field: PRICE })) {
  iris.command = ({ command }) => {
    if (command === "point") return json({ status: "done", field: PRICE });
    if (command !== "tap") return json({ status: "done" });
    iris.shown = TYPING;
    return tapped();
  };
  await openTouchpad();
  await touch("touchStart", [100, 200]);
  await touch("touchMove", [160, 200]);
  await touch("touchEnd");
  await until(() => only("point").length);
  await pause(100);
  await touch("touchStart", [160, 200]);
  await touch("touchEnd");
}

test("tapping a field opens the keyboard within the touch, and keeps what's typed at once", async () => {
  let answer;
  await tapField(() => new Promise((resolve) => { answer = resolve; }));
  assert.equal(await isTyping(), true);
  assert.equal(await typedText(), "12000");
  assert.equal(await text("#typing label"), "Max price");
  await write("15");
  await write("000");
  await pause(200);
  assert.deepEqual(only("type"), []);
  answer(json({ status: "done", field: PRICE }));
  await until(() => only("type").length);
  assert.deepEqual(only("type"), [{ command: "type", field: "1:1", text: "15000" }]);
  // The browser's own answer to the touch mustn't take the keyboard away.
  await pause(400);
  assert.equal(await isTyping(), true);
});

test("typing sends the whole text, and only the latest", async () => {
  await tapField();
  const { command } = iris;
  let answer;
  iris.command = (sent) => (sent.command === "type" ? new Promise((resolve) => { answer = () => resolve(json({ status: "done" })); }) : command(sent));
  await pause(200);
  await write("1");
  await until(() => answer);
  for (const letter of "500") await write(letter);
  await pause(200);
  assert.equal(only("type").length, 1);
  answer();
  await until(() => only("type").length === 2);
  assert.equal(only("type")[1].text, "1500");
});

test("Go sends the text before Enter, and closes the panel", async () => {
  await tapField();
  await pause(200);
  await write("9000");
  await tab.command("Input.dispatchKeyEvent", { type: "keyDown", key: "Enter", code: "Enter", windowsVirtualKeyCode: 13, text: "\r" });
  await until(() => only("enter").length);
  const last = iris.commands.filter(({ command }) => /type|enter/.test(command)).slice(-2);
  assert.deepEqual(last, [{ command: "type", field: "1:1", text: "9000" }, { command: "enter", field: "1:1" }]);
  assert.equal(await isShown("#typing"), false);
});

test("a tap that turns out not to be on a field closes the panel", async () => {
  let answer;
  await tapField(() => new Promise((resolve) => { answer = resolve; }));
  await until(() => answer);
  await write("lost");
  iris.shown = BROWSE;
  answer(json({ status: "done" }));
  await see(() => !document.querySelector("#typing").checkVisibility());
  await pause(200);
  assert.deepEqual(only("type"), []);
});

test("a field that the page chose itself is offered", async () => {
  await openTouchpad();
  assert.equal(await isShown("#type-here"), false);
  iris.shown = { ...BROWSE, field: { id: "frame", label: "", text: "", kind: "frame" } };
  await see(hasText, "#type-here", "Type on the TV");
  iris.shown = TYPING;
  await see(hasText, "#type-here", "Type in Max price");
  assert.equal(await isTyping(), false);
  await press("#type-here");
  assert.equal(await isTyping(), true);
  assert.equal(await tab.run(() => document.querySelector("#typing input").inputMode), "decimal");
  assert.equal(await isShown("#type-here"), false);
  await write("7000");
  await until(() => only("type").length);
  await press("#typing [type=button]");
  assert.equal(await isShown("#typing"), false);
  await press("#pad");
  assert.equal(await isShown("#type-here"), false);
});

test("a password is left to the computer", async () => {
  await openTouchpad();
  iris.shown = { ...BROWSE, field: { id: "1:2", label: "Password", text: "", kind: "password" } };
  await see(hasText, "#type-here", "Type this password on the computer");
  await press("#type-here");
  assert.equal(await isShown("#typing"), false);
});

test("the panel survives a new address and a redrawn field", async () => {
  await tapField();
  await pause(200);
  iris.shown = { ...TYPING, url: `${BROWSE.url}?price=1`, field: { ...PRICE, id: "1:9", text: "1" } };
  const { reads } = iris;
  await until(() => iris.reads > reads + 1);
  assert.equal(await isTyping(), true);
  assert.equal(await typedText(), "12000");
  await write("8000");
  await until(() => only("type").length);
  assert.deepEqual(only("type"), [{ command: "type", field: "1:9", text: "8000" }]);
});

test("text that came too late for a redrawn field is sent to the new one", async () => {
  await tapField();
  await pause(200);
  const { command } = iris;
  iris.command = (sent) => (sent.command === "type" && sent.field === "1:1" ? json({ status: "no_field" }) : command(sent));
  iris.shown = { ...TYPING, field: { ...PRICE, id: "1:9" } };
  await write("8000");
  await until(() => only("type").some(({ field, text }) => field === "1:9" && text === "8000"));
  assert.equal(await isTyping(), true);
});

test("the panel closes when its field is gone", async () => {
  await tapField();
  await pause(200);
  iris.shown = BROWSE;
  await see(() => !document.querySelector("#typing").checkVisibility());
  assert.equal(await isShown("#type-here"), false);
});

test("Go waits for the TV to answer the tap", async () => {
  let answer;
  await tapField(() => new Promise((resolve) => { answer = resolve; }));
  await write("9000");
  await tab.command("Input.dispatchKeyEvent", { type: "keyDown", key: "Enter", code: "Enter", windowsVirtualKeyCode: 13, text: "\r" });
  await pause(200);
  await until(() => answer);
  answer(json({ status: "done", field: PRICE }));
  await until(() => only("enter").length);
  assert.deepEqual(only("type"), [{ command: "type", field: "1:1", text: "9000" }]);
});

const YEARS = Array.from({ length: 80 }, (_, i) => ({ id: `option:1:2:${i}:${1946 + i}`, title: `Year ${1946 + i}`, on: i === 60 }));
async function tapDropdown() {
  iris.command = ({ command }) => json({ status: "done", ...(command === "tap" && { menus: [{ title: "Year", options: YEARS }] }) });
  await openTouchpad();
  await touch("touchStart", [100, 200]);
  await touch("touchEnd");
  await see(() => document.querySelector("#sheet").open);
}

test("a dropdown opens as a sheet with the current choice in view, and choosing closes it", async () => {
  await tapDropdown();
  const isInView = await tab.run(() => {
    const box = document.querySelector('#sheet [aria-pressed="true"]').getBoundingClientRect();
    const sheet = document.querySelector("#sheet").getBoundingClientRect();
    return box.top >= sheet.top && box.bottom <= sheet.bottom;
  });
  assert.equal(isInView, true);
  iris.commands = [];
  await press(`#sheet [data-card="${YEARS[62].id}"]`);
  await until(() => iris.commands.length);
  assert.deepEqual(iris.commands[0], { command: "select", card: YEARS[62].id });
  await see(() => !document.querySelector("#sheet").open);
});

test("a dropdown's sheet stays when the page is read again, even with a new address", async () => {
  await tapDropdown();
  iris.shown = { ...BROWSE, url: `${BROWSE.url}?make=1` };
  const { reads } = iris;
  await until(() => iris.reads > reads + 1);
  assert.equal(await tab.run(() => document.querySelector("#sheet").open), true);
  iris.shown = HOME;
  await see(() => !document.querySelector("#sheet").open);
});

const ANY = { ...HOME, home: false, url: "https://cars.example/", searchable: true, pad: true, rows: [{ title: "On the TV", strip: false, cards: cards(3) }] };
const padIsShown = () => document.querySelector("#touchpad").checkVisibility();
async function showOnTv(page) {
  iris.shown = page;
  const { reads } = iris;
  await until(() => iris.reads > reads + 1);
  await pause(50);
}

test("an unknown site starts on the touchpad, which closes for one that's known", async () => {
  await open(ANY);
  assert.equal(await tab.run(padIsShown), true);
  await showOnTv(BROWSE);
  assert.equal(await tab.run(padIsShown), false);
  // One that was opened by hand stays.
  await press("#pad");
  await showOnTv({ ...BROWSE, url: `${BROWSE.url}/2` });
  assert.equal(await tab.run(padIsShown), true);
});

test("an unknown site with a video shows the player", async () => {
  await open({ ...ANY, player: PLAYER });
  assert.equal(await tab.run(padIsShown), false);
  assert.equal(await isShown("#player"), true);
});

test("a closed touchpad stays closed until going home", async () => {
  await open(ANY);
  await press("#pad");
  await showOnTv({ ...ANY, url: "https://cars.example/2" });
  assert.equal(await tab.run(padIsShown), false);
  assert.equal(await isShown("#rows"), true);
  await showOnTv(HOME);
  await showOnTv(ANY);
  assert.equal(await tab.run(padIsShown), true);
});

test("the search says what it searches", async () => {
  const placeholder = () => tab.run(() => document.querySelector("#search input").placeholder);
  await open(ANY);
  assert.equal(await placeholder(), "Search Google or enter an address");
  await showOnTv({ ...ANY, url: "https://www.netflix.com/browse", pad: false });
  assert.equal(await placeholder(), "Search Netflix");
  await showOnTv({ ...ANY, url: "https://www.netflix.com/other" });
  assert.equal(await placeholder(), "Search Google or enter an address");
});

test("the TV can go full screen from the touchpad, without a tap on the page", async () => {
  await open(ANY);
  const { x, y } = await tab.run(() => {
    const box = document.querySelector("#full").getBoundingClientRect();
    return { x: box.x + box.width / 2, y: box.y + box.height / 2 };
  });
  await touch("touchStart", [x, y]);
  await touch("touchEnd");
  await until(() => only("fullscreen").length);
  await pause(200);
  assert.deepEqual(only("tap"), []);
});

// A TV whose field really holds what's typed into it.
function holdField(field, delay = 0) {
  const { command } = iris;
  iris.shown = { ...BROWSE, field };
  iris.command = async (sent) => {
    if (sent.command === "type") {
      await pause(delay);
      if (sent.field !== iris.shown.field?.id) return json({ status: "no_field" });
      iris.shown = { ...iris.shown, field: { ...iris.shown.field, text: sent.text } };
    }
    if (sent.command === "tap") return json({ status: "done", field: iris.shown.field });
    return command(sent);
  };
}
const nextReads = async () => {
  const { reads } = iris;
  await until(() => iris.reads > reads + 1);
  await pause(100);
};

test("another tap on the field keeps the text that's on its way", async () => {
  await tapField();
  await pause(200);
  holdField(PRICE, 300);
  await write("15000");
  await touch("touchStart", [160, 200]);
  await touch("touchEnd");
  await until(() => only("tap").length === 2);
  await nextReads();
  assert.deepEqual([...new Set(only("type").map(({ text }) => text))], ["15000"]);
  assert.equal(iris.shown.field.text, "15000");
  assert.equal(await typedText(), "15000");
});

test("text is sent again to a field that was redrawn with an older one", async () => {
  await tapField();
  await pause(200);
  holdField(PRICE);
  await write("15000");
  await until(() => iris.shown.field.text === "15000");
  iris.shown = { ...TYPING, field: { ...PRICE, id: "1:9", text: "1" } };
  await until(() => iris.shown.field.text === "15000");
  assert.equal(only("type").at(-1).field, "1:9");
  // A site that writes it another way each time isn't fought.
  iris.shown = { ...TYPING, field: { ...PRICE, id: "1:10", text: "15 000" } };
  await nextReads();
  assert.equal(only("type").length, 2);
});

test("tapping a field with several lines doesn't change it", async () => {
  const message = { ...PRICE, text: "Hello,\nis it still for sale?", kind: "text" };
  await tapField(async () => json({ status: "done", field: message }));
  iris.shown = { ...BROWSE, field: message };
  await nextReads();
  assert.deepEqual(only("type"), []);
});

test("text doesn't move on to another field without a name", async () => {
  const unnamed = { ...PRICE, label: "" };
  await tapField(async () => json({ status: "done", field: unnamed }));
  holdField(unnamed);
  await write("1");
  await until(() => only("type").length);
  iris.shown = { ...BROWSE, field: { id: "frame", label: "", text: "", kind: "frame" } };
  await see(() => !document.querySelector("#typing").checkVisibility());
  assert.ok(only("type").every(({ field }) => field === "1:1"));
});

test("closing the panel still sends the last letters", async () => {
  await tapField();
  await pause(200);
  holdField(PRICE, 200);
  await write("Go");
  await until(() => only("type").length);
  await write("lf");
  await press("#typing [type=button]");
  await until(() => iris.shown.field.text === "Golf");
});

test("an unknown site's video that shows up late still gets the player, unless the touchpad is in use", async () => {
  await open(ANY);
  await showOnTv({ ...ANY, player: PLAYER });
  assert.equal(await tab.run(padIsShown), false);
  await showOnTv({ ...ANY, url: "https://cars.example/2" });
  assert.equal(await tab.run(padIsShown), true);
  await touch("touchStart", [100, 300]);
  await touch("touchEnd");
  await showOnTv({ ...ANY, url: "https://cars.example/2", player: PLAYER });
  assert.equal(await tab.run(padIsShown), true);
});

const OLED = '77" OLED';
const sheetText = (text) => document.querySelector("#sheet").open && document.querySelector("#sheet").textContent.includes(text);

test("a TV on the network is chosen, connected to and let go", async () => {
  await open(WATCH);
  await press("#cast");
  await see(sheetText, "Looking for TVs");
  // They're found one after another.
  iris.tvs = ["Bedroom", OLED];
  await see(sheetText, OLED);
  iris.command = () => {
    iris.shown = { ...WATCH, cast: { tv: OLED, state: "connecting" } };
    return json({ status: "done" });
  };
  await press("#sheet [data-tv^='77']");
  await see(sheetText, `Connecting to ${OLED}`);
  assert.deepEqual(iris.commands, [{ command: "cast", tv: OLED }]);
  assert.ok(await tab.run(() => document.querySelector("#cast").ariaPressed === "false"));
  iris.shown = { ...WATCH, cast: { tv: OLED, state: "on" } };
  await see(sheetText, `Playing on ${OLED}`);
  await see(() => document.querySelector("#cast").ariaPressed === "true");
  // Another TV can be chosen without stopping first, but not the same one again.
  assert.deepEqual(await names("#sheet [data-tv]"), ["Bedroom"]);

  iris.commands = [];
  iris.command = () => {
    iris.shown = WATCH;
    return json({ status: "done" });
  };
  await press("#sheet [data-command='stop_casting']");
  await see(sheetText, "Play on a TV");
  assert.deepEqual(iris.commands, [{ command: "stop_casting" }]);
});

test("a TV that can't be found or was lost comes with what to do", async () => {
  await open(HOME);
  await press("#cast");
  await see(sheetText, "same Wi-Fi");
  for (const [state, message] of [["lost", `Lost ${OLED}`], ["failed", `Couldn't connect to ${OLED}`]]) {
    iris.shown = { ...HOME, cast: { tv: OLED, state } };
    await see(sheetText, message);
    iris.commands = [];
    await press("#sheet [data-tv]");
    await until(() => iris.commands.length);
    assert.deepEqual(iris.commands, [{ command: "cast", tv: OLED }]);
  }
});

test("a lost TV is noticed without opening anything", async () => {
  await open({ ...WATCH, cast: { tv: OLED, state: "on" } });
  iris.shown = { ...WATCH, cast: { tv: OLED, state: "lost" } };
  await see(hasText, "#status", `Lost ${OLED}`);
});
