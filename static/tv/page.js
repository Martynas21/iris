// Keeps the TV home page up to date: the scene, the clock and the pairing code.

import { textSide } from "./day.js";
import { drawScene } from "./scene.js";

// Every second frame of a 60 Hz screen, and every frame of a 25 Hz one.
const FRAME_MS = 32;
const MINUTE_MS = 60_000;
// Matches the opacity transition in tv.html.
const FADE_MS = 500;
const PAIRING_MS = 2000;
const CLOSE_MS = 900;
// A closed screen opens again if the page is still shown this long after.
const REOPEN_MS = 5000;

const { body } = document;
const [canvas, clock, date, pair, prompt, code, qr] = [
  "canvas", ".clock", ".date", ".pair", "#prompt", "#code", "#qr",
].map((selector) => document.querySelector(selector));
const reducedMotion = matchMedia("(prefers-reduced-motion: reduce)").matches;

// The computer's regional format, or the browser's own if that's missing or not accepted.
function regionalFormat(options) {
  try {
    return new Intl.DateTimeFormat(body.dataset.locale, options);
  } catch {
    return new Intl.DateTimeFormat(undefined, options);
  }
}

const timeFormat = regionalFormat({ timeStyle: "short" });
const dateFormat = regionalFormat({ weekday: "long", day: "numeric", month: "long" });

// The regional format without AM or PM: the sky shows which half of the day it is.
function clockText(now) {
  const parts = timeFormat.formatToParts(now);
  const at = (type) => parts.findIndex((part) => part.type === type);
  return parts.slice(at("hour"), at("minute") + 1).map((part) => part.value).join("");
}

function setText(element, text) {
  if (element.textContent !== text) element.textContent = text;
}

let side;
// The text keeps to the side the light isn't on.
function moveText(hour) {
  const next = textSide(hour);
  if (next === side) return;
  const isFirst = side === undefined;
  side = next;
  if (isFirst || reducedMotion) {
    body.dataset.side = side;
    return;
  }
  body.classList.add("swapping");
  setTimeout(() => {
    body.dataset.side = side;
    body.classList.remove("swapping");
  }, FADE_MS);
}

// Set from the start of closing until the page opens again.
let closing;

// From 0 (open) to 1 (black), eased at both ends.
function closingAmount() {
  if (!closing) return 0;
  const k = Math.min(1, Math.max(0, (performance.now() - closing.start) / CLOSE_MS));
  return k * k * (3 - 2 * k);
}

function draw(elapsed) {
  const now = new Date();
  const hour = now.getHours() + now.getMinutes() / 60 + now.getSeconds() / 3600;
  setText(clock, clockText(now));
  setText(date, dateFormat.format(now));
  moveText(hour);
  drawScene(canvas, { theme: body.dataset.theme, hour, elapsed, closing: closingAmount() });
}

let lastFrame = -Infinity;
function animate(time) {
  requestAnimationFrame(animate);
  if (time - lastFrame < FRAME_MS) return;
  lastFrame = time;
  draw(time);
}

function drawEachMinute() {
  draw(0);
  setTimeout(drawEachMinute, MINUTE_MS - (Date.now() % MINUTE_MS));
}

// Opens a closing or closed screen at once. Iris calls this to return to a home page that's still shown.
function reopen() {
  if (!closing) return;
  clearTimeout(closing.reopening);
  closing = undefined;
  body.classList.remove("closing");
  draw(performance.now());
}

window.reopenIris = reopen;

// Iris calls this before it opens an app. It resolves once the screen is black.
window.closeIris = () => {
  if (reducedMotion) return Promise.resolve();
  if (closing) return closing.done;
  body.classList.add("closing");
  closing = {
    start: performance.now(),
    // A timer, because a covered window may stop drawing frames.
    done: new Promise((resolve) => {
      setTimeout(() => {
        draw(performance.now());
        resolve();
      }, CLOSE_MS);
    }),
    reopening: setTimeout(reopen, CLOSE_MS + REOPEN_MS),
  };
  return closing.done;
};

// Back can restore the page just as it was left, which is black.
addEventListener("pageshow", ({ persisted }) => {
  if (persisted) reopen();
});

let shown = {};
async function updatePairing() {
  try {
    const response = await fetch("/tv/pairing");
    if (!response.ok) return;
    const visible = await response.json();
    if (visible.code === shown.code && visible.qr === shown.qr) return;
    prompt.textContent = visible.qr ? "Scan to pair, or enter code" : "Pairing code";
    // The gap between the halves is only visual: phones accept just the digits.
    code.replaceChildren(
      ...[visible.code.slice(0, 3), visible.code.slice(3)].map((digits) => {
        const half = document.createElement("span");
        half.textContent = digits;
        return half;
      }),
    );
    qr.hidden = !visible.qr;
    qr.innerHTML = visible.qr ?? "";
    pair.hidden = false;
    shown = visible;
  } catch {
    // Iris may be restarting: keep what's shown and ask again.
  }
}

if (reducedMotion) {
  drawEachMinute();
  addEventListener("resize", () => draw(0));
} else {
  requestAnimationFrame(animate);
}
updatePairing();
setInterval(updatePairing, PAIRING_MS);
