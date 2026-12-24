// Opens the TV home page in a real browser and checks how it looks and moves.
// Usage: node tests/tv_home.mjs [folder for screenshots]

import { spawn } from "node:child_process";
import { once } from "node:events";
import { mkdir, mkdtemp, readFile, rm, writeFile } from "node:fs/promises";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { setTimeout as sleep } from "node:timers/promises";
import { lightAt } from "../static/tv/day.js";

const CHROME = "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome";
const TABS = 6;
const TIME_LIMIT = 120_000;
const WIDTH = 1920;
const HEIGHT = 1080;
const SCREEN = { width: WIDTH, height: HEIGHT };
// Windows narrower than a TV's 16:9, and the hours at which the light and the text are closest.
const NARROW_WINDOWS = [{ width: 1440, height: 1036 }, { width: 1440, height: 900 }];
const NARROW_HOURS = [1, 2, 8.5, 12 + 50 / 60, 13 + 10 / 60, 19];
// White text is 3:1 against this luminance.
const MAX_LUMINANCE = 0.3;
// Moments, in milliseconds of motion, at which the clouds are in different places.
const MOMENTS = [0, 47_000, 93_000, 140_000, 186_000, 233_000];
const THEMES = ["hills", "sea"];
const HOURS = [...Array(24).keys(), 7.5, 8.5, 9.5, 12 + 50 / 60, 13 + 10 / 60];
const longNames = (count) => Array.from({ length: count }, (_, i) => "ABCDEFGHIJ"[i] + "bcdefghijklmnopqrstuvwx");
// Three long names make the tallest list along the bottom of the hills. From four, they go under the date.
const APPS = {
  none: [],
  two: ["Netflix", "YouTube"],
  three: longNames(3),
  four: longNames(4),
  ten: longNames(10),
};
const PAIRING = {
  code: "482913",
  qr: '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 8 8"><path fill="#fff" d="M0 0h8v8H0z"/><path d="M1 1h2v2H1zM5 1h2v2H5zM1 5h2v2H1zM4 4h1v1H4zM6 6h1v1H6z"/></svg>',
};

const folder = process.argv[2];
const root = new URL("../", import.meta.url);
const failures = [];
const fail = (name, message) => failures.push(`${name}: ${message}`);
const clock = (hour) => {
  const minutes = Math.round(hour * 60);
  return [Math.floor(minutes / 60), minutes % 60].map((n) => String(n).padStart(2, "0")).join(":");
};

function fillTemplate(template, { theme, names, locale }) {
  const html = template
    .replaceAll("{{ theme }}", theme)
    .replace(/{% if let Some\(locale\) = locale %}(.*?){% endif %}/gs, (_, attribute) =>
      locale ? attribute.replaceAll("{{ locale }}", locale) : "",
    )
    .replace(/{% for tile in tiles %}(.*?){% endfor %}/gs, (_, row) =>
      names.map((name) => row.replaceAll("{{ tile.name }}", name)).join(""),
    );
  const left = html.match(/{[%{].*/);
  if (left) throw new Error(`this check can't fill in ${left[0]} in templates/tv.html`);
  return html;
}

async function startServer() {
  const template = await readFile(new URL("templates/tv.html", root), "utf8");
  const pairing = { current: PAIRING };
  const server = createServer(async (request, response) => {
    const { pathname, searchParams } = new URL(request.url, "http://localhost");
    const send = (type, body) => response.writeHead(200, { "content-type": type }).end(body);
    try {
      if (pathname === "/tv") {
        const [theme, apps, locale] = ["theme", "apps", "locale"].map((name) => searchParams.get(name));
        send("text/html; charset=utf-8", fillTemplate(template, { theme, names: APPS[apps], locale }));
      } else if (pathname === "/tv/pairing") {
        // Only the pairing check's own page sees the code go away.
        const own = request.headers.referer?.includes("pairing=changes");
        send("application/json", JSON.stringify(own ? pairing.current : PAIRING));
      } else if (pathname === "/away") {
        send("text/html", "<!doctype html><link rel=icon href=data:,><title>Away</title>");
      } else if (/^\/tv\/\w+\.js$/.test(pathname)) {
        send("text/javascript", await readFile(new URL(`static${pathname}`, root)));
      } else {
        response.writeHead(404).end();
      }
    } catch (error) {
      fail(request.url, error.message);
      response.writeHead(500).end();
    }
  });
  server.listen(0, "127.0.0.1");
  await once(server, "listening");
  return { server, pairing, address: `http://127.0.0.1:${server.address().port}` };
}

async function startChrome(profile) {
  const chrome = spawn(CHROME, [
    "--headless=new",
    "--remote-debugging-port=0",
    `--user-data-dir=${profile}`,
    "--no-first-run",
    "--no-default-browser-check",
    "--disable-background-timer-throttling",
    "--disable-backgrounding-occluded-windows",
    "--disable-renderer-backgrounding",
    "about:blank",
  ], { stdio: ["ignore", "ignore", "pipe"] });
  const address = await new Promise((resolve, reject) => {
    let output = "";
    chrome.on("error", reject);
    chrome.on("exit", (code) => reject(new Error(`Chrome stopped (${code}): ${output}`)));
    chrome.stderr.on("data", (data) => {
      output += data;
      const match = output.match(/DevTools listening on (\S+)/);
      if (match) resolve(match[1]);
    });
  });
  return { chrome, address };
}

async function connect(address) {
  const socket = new WebSocket(address);
  await once(socket, "open");
  const waiting = new Map();
  const listeners = new Map();
  let lastId = 0;
  const closed = new Error("the connection to Chrome is closed");
  socket.addEventListener("message", ({ data }) => {
    const { id, result, error, method, params, sessionId } = JSON.parse(data);
    if (!id) return listeners.get(sessionId)?.(method, params);
    const { resolve, reject } = waiting.get(id);
    waiting.delete(id);
    error ? reject(new Error(error.message)) : resolve(result);
  });
  socket.addEventListener("close", () => {
    for (const { reject } of waiting.values()) reject(closed);
  });
  const send = (method, params = {}, sessionId) =>
    new Promise((resolve, reject) => {
      if (socket.readyState !== WebSocket.OPEN) return reject(closed);
      waiting.set(++lastId, { resolve, reject });
      socket.send(JSON.stringify({ id: lastId, method, params, sessionId }));
    });
  return { send, listeners, close: () => socket.close() };
}

// These run inside the page.

// Reads a copy, so that the page's own canvas keeps drawing as it normally does.
function readPixels(canvas, x = 0, y = 0, width = canvas.width, height = canvas.height) {
  const copy = new OffscreenCanvas(width, height).getContext("2d", { willReadFrequently: true });
  copy.drawImage(canvas, -x, -y);
  return copy.getImageData(0, 0, width, height).data;
}

function replaceDate(start) {
  const RealDate = Date;
  globalThis.testTime = start;
  globalThis.Date = class extends RealDate {
    constructor(...values) {
      super(...(values.length ? values : [globalThis.testTime]));
    }
    static now() {
      return globalThis.testTime;
    }
  };
}

const textIsSettled = () =>
  document.body.dataset.side &&
  !document.querySelector(".pair").hidden &&
  [...document.querySelectorAll(".clock, .date, .apps, .pair")].every((box) => getComputedStyle(box).opacity === "1");

function measureBoxes() {
  return Object.fromEntries(
    [".clock", ".date", ".apps", ".pair"].map((name) => {
      const { left, top, right, bottom } = document.querySelector(name).getBoundingClientRect();
      return [name, { left, top, right, bottom }];
    }),
  );
}

// The text that should be on the page but can't be seen.
function findMissingText(names) {
  const missing = [];
  const isShown = (element) => {
    const { width, height } = element.getBoundingClientRect();
    const isVisible = element.checkVisibility({ opacityProperty: true, visibilityProperty: true });
    return isVisible && width > 0 && height > 0 && element.textContent.trim() !== "";
  };
  for (const selector of [".clock", ".date", ".pair", ...(names.length ? [".apps"] : [])]) {
    if (!isShown(document.querySelector(selector))) missing.push(`${selector} is empty or hidden`);
  }
  const list = document.querySelector(".apps").getBoundingClientRect();
  const items = [...document.querySelectorAll(".apps li")];
  for (const name of names) {
    const item = items.find((li) => li.textContent === name);
    if (!item || !isShown(item)) {
      missing.push(`${name} isn't shown`);
      continue;
    }
    const box = item.getBoundingClientRect();
    // Browsers round positions to fractions of a pixel.
    const isInside =
      box.left >= list.left - 0.5 && box.right <= list.right + 0.5 && box.top >= list.top - 0.5 && box.bottom <= list.bottom + 0.5;
    if (!isInside) missing.push(`${name} is cut off by the edge of .apps`);
  }
  return missing;
}

// The 95th percentile of the scene's luminance behind each box. The canvas holds no text.
async function luminanceBehindText(boxes, hour, moments) {
  const { drawScene } = await import("/tv/scene.js");
  const page = document.querySelector("canvas");
  const extra = page.cloneNode();
  extra.style.visibility = "hidden";
  document.body.append(extra);
  const linear = Array.from({ length: 256 }, (_, i) => {
    const v = i / 255;
    return v <= 0.04045 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4;
  });
  const highest = {};
  const measure = (canvas) => {
    const scale = canvas.width / innerWidth;
    for (const [name, { left, top, right, bottom }] of Object.entries(boxes)) {
      if (right <= left || bottom <= top) continue;
      const area = [left, top, right - left, bottom - top].map((v) => Math.round(v * scale));
      const data = readPixels(canvas, ...area);
      const values = [];
      for (let i = 0; i < data.length; i += 4 * 7) {
        values.push(0.2126 * linear[data[i]] + 0.7152 * linear[data[i + 1]] + 0.0722 * linear[data[i + 2]]);
      }
      values.sort((a, b) => a - b);
      highest[name] = Math.max(highest[name] ?? 0, values[Math.floor(values.length * 0.95)]);
    }
  };
  measure(page);
  for (const elapsed of moments) {
    drawScene(extra, { theme: document.body.dataset.theme, hour, elapsed, closing: 0 });
    measure(extra);
  }
  extra.remove();
  return highest;
}

// The share of pixels that visibly change over two seconds.
async function shareThatMoves() {
  const canvas = document.querySelector("canvas");
  const before = readPixels(canvas);
  await new Promise((resolve) => setTimeout(resolve, 2000));
  const after = readPixels(canvas);
  let changed = 0;
  for (let i = 0; i < before.length; i += 4) {
    if ([0, 1, 2].some((c) => Math.abs(before[i + c] - after[i + c]) > 2)) changed++;
  }
  return { changed: changed / (before.length / 4), identical: before.every((value, i) => value === after[i]) };
}

function isBlack() {
  const data = readPixels(document.querySelector("canvas"));
  return data.every((value, i) => i % 4 === 3 || value === 0);
}

async function openTab({ send, listeners }) {
  // A context of its own gives each tab its own process, so the locale can differ.
  const { browserContextId } = await send("Target.createBrowserContext");
  const { targetId } = await send("Target.createTarget", { url: "about:blank", browserContextId });
  const { sessionId } = await send("Target.attachToTarget", { targetId, flatten: true });
  const command = (method, params) => send(method, params, sessionId);
  let name = "tab";
  let dateScript;
  listeners.set(sessionId, (method, params) => {
    if (method === "Runtime.exceptionThrown") {
      fail(name, params.exceptionDetails.exception?.description ?? params.exceptionDetails.text);
    }
    if (method === "Runtime.consoleAPICalled" && ["error", "warning", "assert"].includes(params.type)) {
      fail(name, `console: ${params.args.map((arg) => arg.value ?? arg.description).join(" ")}`);
    }
    if (method === "Log.entryAdded" && ["error", "warning"].includes(params.entry.level)) {
      fail(name, `console: ${params.entry.text} ${params.entry.url ?? ""}`);
    }
  });
  await Promise.all(["Page", "Runtime", "Log"].map((domain) => command(`${domain}.enable`)));
  const resize = (size) => command("Emulation.setDeviceMetricsOverride", { ...size, deviceScaleFactor: 1, mobile: false });
  const run = async (fn, ...args) => {
    const { result, exceptionDetails } = await command("Runtime.evaluate", {
      expression: `(${fn})(...${JSON.stringify(args)})`,
      awaitPromise: true,
      returnByValue: true,
    });
    if (exceptionDetails) throw new Error(exceptionDetails.exception?.description ?? exceptionDetails.text);
    return result.value;
  };
  const waitFor = async (fn, limit, ...args) => {
    const end = performance.now() + limit;
    while (!(await run(fn, ...args))) {
      if (performance.now() > end) return false;
      await sleep(20);
    }
    return true;
  };
  return {
    run,
    waitFor,
    async load(url, { label, hour, locale = "en-GB", reducedMotion = false, size = SCREEN }) {
      name = label;
      await resize(size);
      // A Wednesday in September makes the longest date.
      const start = new Date(2026, 8, 30, 0, Math.round(hour * 60)).getTime();
      if (dateScript) await command("Page.removeScriptToEvaluateOnNewDocument", { identifier: dateScript });
      const source = `${readPixels}\n${isBlack}\n(${replaceDate})(${start})`;
      dateScript = (await command("Page.addScriptToEvaluateOnNewDocument", { source })).identifier;
      await command("Emulation.setLocaleOverride", {});
      await command("Emulation.setLocaleOverride", { locale });
      await command("Emulation.setEmulatedMedia", {
        features: [{ name: "prefers-reduced-motion", value: reducedMotion ? "reduce" : "" }],
      });
      await command("Page.navigate", { url });
      const ready = await waitFor(
        (href, settled) => location.href === href && document.readyState === "complete" && Boolean(eval(settled)()),
        8000,
        url,
        String(textIsSettled),
      );
      if (!ready) throw new Error("the page never showed its text");
    },
    async screenshot(path) {
      const { data } = await command("Page.captureScreenshot", { format: "png", optimizeForSpeed: true });
      await writeFile(path, Buffer.from(data, "base64"));
    },
  };
}

function checkBoxes(name, boxes, { width, height }) {
  const shown = Object.entries(boxes).filter(([, box]) => box.right > box.left && box.bottom > box.top);
  for (const [i, [selector, a]] of shown.entries()) {
    if (a.left < 0 || a.top < 0 || a.right > width || a.bottom > height) fail(name, `${selector} leaves the screen`);
    for (const [other, b] of shown.slice(i + 1)) {
      if (a.left < b.right && b.left < a.right && a.top < b.bottom && b.top < a.bottom) {
        fail(name, `${selector} overlaps ${other}`);
      }
    }
  }
}

function checkClearance(name, hour, box, { width, height } = SCREEN) {
  const light = lightAt(hour);
  const [x, y] = [light.x * width, light.y * height];
  const distance = Math.hypot(x - Math.min(box.right, Math.max(box.left, x)), y - Math.min(box.bottom, Math.max(box.top, y)));
  // In a narrower window the light is sized as on the largest 16:9 screen that fits in it.
  const spare = distance - light.reach * Math.min(height, (width * 9) / 16);
  if (spare < 0) fail(name, `the light reaches ${Math.ceil(-spare)}px into the clock`);
}

function checks(address, pairing) {
  const page = (theme, apps, extra = "") => `${address}/tv?theme=${theme}&apps=${apps}${extra}`;
  const list = [];
  const add = (name, check) => list.push({ name, check });

  add("pairing", async (tab) => {
    await tab.load(page("hills", "two", "&pairing=changes"), { label: "pairing", hour: 10 });
    await tab.run(() => {
      globalThis.sameLoad = true;
      globalThis.rewrites = 0;
      new MutationObserver(() => globalThis.rewrites++).observe(document.querySelector(".pair"), {
        childList: true, characterData: true, subtree: true,
      });
    });
    const shown = await tab.run(() => [document.querySelector("#code").textContent, Boolean(document.querySelector("#qr svg"))]);
    if (shown[0] !== PAIRING.code || !shown[1]) fail("pairing", "the code and QR aren't shown");
    await sleep(2300);
    if (await tab.run(() => globalThis.rewrites)) fail("pairing", "the code is rewritten although it hasn't changed");
    pairing.current = { ...PAIRING, code: "135790" };
    if (!(await tab.waitFor(() => document.querySelector("#code").textContent === "135790", 2500))) {
      fail("pairing", "a new code doesn't appear");
    }
    pairing.current = null;
    if (!(await tab.waitFor(() => getComputedStyle(document.querySelector(".pair")).display === "none", 2500))) {
      fail("pairing", "the code is still shown after pairing");
    }
    if (!(await tab.run(() => globalThis.sameLoad))) fail("pairing", "the page reloaded");
  });

  // The browser's own locale differs each time, to show which of the two is used.
  for (const [locale, browserLocale, expected] of [
    ["en-GB", "en-US", "15:00, Wednesday 30 September"],
    ["en-US", "en-GB", "3:00, Wednesday, September 30"],
    ["en-US-u-hc-h23", "en-GB", "15:00, Wednesday, September 30"],
    ["not_a_locale", "en-US", "3:00, Wednesday, September 30"],
    ["", "en-US", "3:00, Wednesday, September 30"],
  ]) {
    const name = `format for ${locale || "no locale"}`;
    add(name, async (tab) => {
      await tab.load(page("hills", "two", `&locale=${locale}`), { label: name, hour: 15, locale: browserLocale });
      const shown = await tab.run(() => [".clock", ".date"].map((box) => document.querySelector(box).textContent).join(", "));
      if (shown !== expected) fail(name, `shows "${shown}" rather than "${expected}"`);
    });
  }

  add("changing sides", async (tab) => {
    const label = "changing sides";
    await tab.load(page("hills", "two"), { label, hour: 12 + 59 / 60 });
    const state = () =>
      tab.run(() => ({ side: document.body.dataset.side, opacity: Number(getComputedStyle(document.querySelector(".clock")).opacity) }));
    if ((await state()).side !== "right") fail(label, "the text isn't on the right at 12:59");
    await tab.run(() => { globalThis.testTime += 60_000; });
    await sleep(300);
    const middle = await state();
    if (middle.side !== "right" || middle.opacity === 1) fail(label, "the text doesn't fade out before moving");
    await sleep(1100);
    const end = await state();
    if (end.side !== "left" || end.opacity !== 1) fail(label, "the text isn't back on the left after 13:00");
  });

  const addLayout = (theme, hour, apps, size = SCREEN) => {
    const window = size === SCREEN ? "" : `${size.width}x${size.height}`;
    const name = `${theme} ${clock(hour)}, ${apps} apps${window && ` at ${window}`}`;
    add(name, async (tab) => {
      await tab.load(page(theme, apps), { label: name, hour, size });
      const boxes = await tab.run(measureBoxes);
      for (const problem of await tab.run(findMissingText, APPS[apps])) fail(name, problem);
      checkBoxes(name, boxes, size);
      checkClearance(name, hour, boxes[".clock"], size);
      if (apps !== "none") {
        const luminance = await tab.run(luminanceBehindText, boxes, hour, MOMENTS);
        for (const [selector, value] of Object.entries(luminance)) {
          if (value > MAX_LUMINANCE) fail(name, `behind ${selector} is too bright (${value.toFixed(2)})`);
        }
      }
      if (folder && apps !== "none") {
        const suffix = [apps === "two" ? "" : apps, window].map((part) => part && `-${part}`).join("");
        await tab.screenshot(join(folder, `${theme}-${clock(hour).replace(":", "")}${suffix}.png`));
      }
    });
  };

  // Opening an app closes the iris.
  const loadClosing = (tab, label, theme = "hills", extra = {}) =>
    tab.load(page(theme, "two"), { label, hour: 10, ...extra });
  const close = () => window.closeIris();
  const sceneIsBack = (settled) => Boolean(eval(settled)()) && !eval("isBlack")();

  for (const theme of THEMES) {
    const name = `${theme} closing`;
    add(name, async (tab) => {
      await loadClosing(tab, name, theme);
      const took = await tab.run(async () => {
        const start = performance.now();
        await window.closeIris();
        return performance.now() - start;
      });
      if (took < 800 || took > 1500) fail(name, `closing takes ${Math.round(took)}ms`);
      if (!(await tab.run(isBlack))) fail(name, "the screen isn't black once closed");
      const visible = await tab.run(() =>
        [...document.querySelectorAll(".clock, .date, .apps, .pair")].filter((box) => getComputedStyle(box).opacity !== "0").length);
      if (visible) fail(name, "text is still shown once closed");
    });
  }

  add("closing twice", async (tab) => {
    await loadClosing(tab, "closing twice");
    if (!(await tab.run(() => window.closeIris() === window.closeIris()))) {
      fail("closing twice", "the second call starts again");
    }
  });

  add("closing, then back", async (tab) => {
    const label = "closing, then back";
    await loadClosing(tab, label);
    await tab.run(() => { globalThis.sameLoad = true; });
    await tab.run(close);
    await tab.run((url) => { location.href = url; }, `${address}/away`);
    if (!(await tab.waitFor(() => document.title === "Away" && document.readyState === "complete", 4000))) {
      fail(label, "the other page didn't load");
    }
    await tab.run(() => history.back());
    // Sooner than the page would reopen by itself.
    const isBack = await tab.waitFor(sceneIsBack, 3000, String(textIsSettled));
    if (!isBack) fail(label, "the scene and its text don't come back");
    if (!(await tab.run(() => globalThis.sameLoad))) fail(label, "the browser didn't restore the page, so this checks nothing");
  });

  add("closing, then staying", async (tab) => {
    const label = "closing, then staying";
    await loadClosing(tab, label);
    await tab.run(close);
    await sleep(3000);
    if (!(await tab.run(isBlack))) fail(label, "the screen reopens too soon");
    if (!(await tab.waitFor(sceneIsBack, 3000, String(textIsSettled)))) fail(label, "the scene isn't back after 6 seconds");
  });

  add("reopening while closing", async (tab) => {
    const label = "reopening while closing";
    await loadClosing(tab, label);
    await tab.run(() => {
      globalThis.sameLoad = true;
      globalThis.cutShortDone = false;
      window.closeIris().then(() => { globalThis.cutShortDone = true; });
    });
    await sleep(450);
    await tab.run(() => window.reopenIris());
    if (!(await tab.waitFor(sceneIsBack, 700, String(textIsSettled)))) fail(label, "the scene and its text don't come back");
    if (!(await tab.waitFor(() => globalThis.cutShortDone, 1000))) fail(label, "the closing that was cut short never finishes");
    if (await tab.run(isBlack)) fail(label, "the screen goes black again");
    if (!(await tab.run(() => globalThis.sameLoad))) fail(label, "the page reloaded");
  });

  add("reopening an open page", async (tab) => {
    const label = "reopening an open page";
    // Without motion, any change to the picture comes from reopening.
    await loadClosing(tab, label, "hills", { reducedMotion: true });
    const changed = await tab.run(async () => {
      const canvas = document.querySelector("canvas");
      const before = readPixels(canvas);
      const observer = new MutationObserver(() => {});
      observer.observe(document.body, { attributes: true, childList: true, characterData: true, subtree: true });
      // A later time, which drawing again would show.
      globalThis.testTime += 3_600_000;
      window.reopenIris();
      await new Promise((resolve) => setTimeout(resolve, 100));
      return observer.takeRecords().length > 0 || readPixels(canvas).some((value, i) => value !== before[i]);
    });
    if (changed) fail(label, "the page changes");
  });

  add("closing again after reopening", async (tab) => {
    const label = "closing again after reopening";
    await loadClosing(tab, label);
    const took = await tab.run(async () => {
      globalThis.firstClose = performance.now();
      window.closeIris();
      await new Promise((resolve) => setTimeout(resolve, 500));
      window.reopenIris();
      const start = performance.now();
      await window.closeIris();
      return performance.now() - start;
    });
    if (took < 800 || took > 1500) fail(label, `the second closing takes ${Math.round(took)}ms`);
    if (!(await tab.run(isBlack))) fail(label, "the screen isn't black once closed");
    // After the first closing would have reopened by itself, and before the second one does.
    await tab.run(() => new Promise((resolve) => setTimeout(resolve, globalThis.firstClose + 6150 - performance.now())));
    if (!(await tab.run(isBlack))) fail(label, "the first closing's timer reopens the second");
  });

  add("closing with reduced motion", async (tab) => {
    const label = "closing with reduced motion";
    await loadClosing(tab, label, "hills", { reducedMotion: true });
    const { took, changed } = await tab.run(async () => {
      const canvas = document.querySelector("canvas");
      const before = readPixels(canvas);
      const start = performance.now();
      await window.closeIris();
      const took = performance.now() - start;
      await new Promise((resolve) => setTimeout(resolve, 600));
      const hidden = [...document.querySelectorAll(".clock, .date, .apps, .pair")].some((box) => getComputedStyle(box).opacity !== "1");
      return { took, changed: hidden || readPixels(canvas).some((value, i) => value !== before[i]) };
    });
    if (took > 100) fail(label, `takes ${Math.round(took)}ms`);
    if (changed) fail(label, "the screen changes");
  });

  for (const theme of THEMES) {
    for (const [hour, reducedMotion] of [[10, false], [23, false], [10, true], [23, true]]) {
      const name = `${theme} ${clock(hour)} ${reducedMotion ? "reduced motion" : "motion"}`;
      add(name, async (tab) => {
        await tab.load(page(theme, "two"), { label: name, hour, reducedMotion });
        const { changed, identical } = await tab.run(shareThatMoves);
        if (reducedMotion && !identical) fail(name, "the picture moves");
        if (!reducedMotion && changed < 0.01) fail(name, `only ${(changed * 100).toFixed(2)}% of the picture moves`);
      });
    }
    // The light moves on between the hours checked below, and some digits are wider.
    const crossing = `${theme} clearance through the day`;
    add(crossing, async (tab) => {
      await tab.load(page(theme, "two"), { label: crossing, hour: 0, reducedMotion: true });
      const isClose = (minute) => Math.abs(lightAt(minute / 60).x - 0.5) < 0.03;
      for (let minute = 0; minute < 24 * 60; minute += isClose(minute) ? 1 : 10) {
        const box = await tab.run((ms) => {
          globalThis.testTime = ms;
          dispatchEvent(new Event("resize"));
          return document.querySelector(".clock").getBoundingClientRect().toJSON();
        }, new Date(2026, 8, 30, 0, minute).getTime());
        checkClearance(`${theme} ${clock(minute / 60)}`, minute / 60, box);
      }
    });
    for (const hour of HOURS) {
      for (const apps of Object.keys(APPS)) addLayout(theme, hour, apps);
    }
    for (const size of NARROW_WINDOWS) {
      for (const hour of NARROW_HOURS) {
        for (const apps of ["two", "ten"]) addLayout(theme, hour, apps, size);
      }
    }
  }
  return list;
}

async function runChecks(signal) {
  const started = performance.now();
  const profile = await mkdtemp(join(tmpdir(), "iris-tv-home-"));
  let site, browser, connection;
  try {
    if (folder) await mkdir(folder, { recursive: true });
    site = await startServer();
    browser = await startChrome(profile);
    connection = await connect(browser.address);
    signal.addEventListener("abort", () => connection.close());
    const waiting = checks(site.address, site.pairing);
    const total = waiting.length;
    await Promise.all(Array.from({ length: TABS }, async () => {
      const tab = await openTab(connection);
      for (let next; (next = waiting.shift()) && !signal.aborted; ) {
        await next.check(tab).catch((error) => fail(next.name, error.message));
      }
    }));
    console.log(`${total} checks in ${Math.round((performance.now() - started) / 1000)}s, ${failures.length} failures`);
  } finally {
    connection?.close();
    site?.server.closeAllConnections();
    site?.server.close();
    if (browser && browser.chrome.exitCode === null) {
      const stopped = once(browser.chrome, "exit");
      browser.chrome.kill();
      await stopped;
    }
    await rm(profile, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 });
  }
}

const stop = new AbortController();
const limit = setTimeout(() => {
  fail("all", `stopped after ${TIME_LIMIT / 1000} seconds`);
  stop.abort();
}, TIME_LIMIT);
process.on("SIGINT", () => stop.abort());
process.on("SIGTERM", () => stop.abort());

await runChecks(stop.signal).catch((error) => fail("all", error.message));
clearTimeout(limit);
for (const failure of failures) console.log(failure);
process.exitCode = failures.length || stop.signal.aborted ? 1 : 0;
