// Runs the script that reads the TV's pages against made-up pages in a real browser.
// Usage: node --test tests/page.test.mjs

import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { after, before, test } from "node:test";
import { launchChrome } from "./support/chrome.mjs";

const NETFLIX = "https://www.netflix.com/browse";
const OTHER = "https://app.example/";
const FALLBACK = "On the TV";

const source = (name) => readFile(new URL(`../src/browser/scripts/${name}`, import.meta.url), "utf8");
const [script, youtube, netflix, screen] = await Promise.all(["page.js", "youtube.js", "netflix.js", "screen.js"].map(source));
const PAGE = `(request) => (${script})(request, [${youtube},${netflix}],${screen})`;

let chrome;
let tab;
let html = "";

const act = (action, argument) => tab.evaluate(`(${PAGE})(${JSON.stringify({ action, argument })})`);
const read = (audio = null) => act("read", audio);
const titles = (page) => page.rows.flatMap((row) => row.cards.map((card) => card.title));
const clicked = () => tab.evaluate("window.clicked");

async function open(url, body) {
  html = `<!doctype html><style>body { margin: 0 } button, a { display: inline-block; min-width: 80px; min-height: 30px }</style>${body}`;
  await tab.command("Page.navigate", { url: "about:blank" });
  await tab.command("Page.navigate", { url });
  const isLoaded = await tab.waitFor((url) => location.href === url && document.readyState === "complete", 5000, url);
  assert.ok(isLoaded, `${url} didn't load`);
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
