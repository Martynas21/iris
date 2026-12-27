// The touchpad: one finger moves the pointer and taps, two scroll.

import { send } from "./api.js";
import { finishTyping, noteOver, settleTyping, startTyping } from "./typing.js";
import { find, learn, make } from "./view.js";

const pad = find("#touchpad");
const moves = { x: 0, y: 0, scroll: 0 };
// Each tap keeps the movement that came before it, so that the pointer gets there first.
const taps = [];
const touches = new Map();
let dragged = false;
let fingers = 0;
let usedAt = -Infinity;
export const lastUsed = () => usedAt;

function showFinger({ clientX, clientY }) {
  const box = pad.getBoundingClientRect();
  pad.style.setProperty("--x", `${clientX - box.left}px`);
  pad.style.setProperty("--y", `${clientY - box.top}px`);
}
pad.addEventListener("pointerdown", (event) => {
  pad.setPointerCapture(event.pointerId);
  usedAt = performance.now();
  if (!touches.size) { dragged = false; fingers = 0; }
  touches.set(event.pointerId, { x: event.clientX, y: event.clientY });
  fingers = Math.max(fingers, touches.size);
  pad.classList.add("held");
  showFinger(event);
});
pad.addEventListener("pointermove", (event) => {
  const last = touches.get(event.pointerId);
  if (!last) return;
  showFinger(event);
  const x = event.clientX - last.x;
  const y = event.clientY - last.y;
  if (!dragged && Math.hypot(x, y) < 6) return;
  dragged = true;
  touches.set(event.pointerId, { x: event.clientX, y: event.clientY });
  if (fingers > 1) moves.scroll -= y / touches.size / innerHeight;
  else {
    moves.x += x / pad.clientWidth;
    moves.y += y / pad.clientWidth;
  }
});
const lift = (event) => {
  touches.delete(event.pointerId);
  if (touches.size) return;
  pad.classList.remove("held");
  if (event.type !== "pointerup") return;
  learn(dragged ? (fingers > 1 ? "scroll" : "drag") : "tap");
  if (dragged || fingers !== 1) return;
  startTyping();
  const ring = make("i");
  ring.addEventListener("animationend", () => ring.remove());
  pad.append(ring);
  navigator.vibrate?.(8);
  taps.push({ x: moves.x, y: moves.y });
  moves.x = moves.y = 0;
};
pad.addEventListener("pointerup", lift);
pad.addEventListener("pointercancel", lift);
// Or a touch would take the keyboard away.
pad.addEventListener("mousedown", (event) => event.preventDefault());

// What the TV says a command led to. If it says nothing, the next look at the page finds out why.
async function outcomeOf(command) {
  try {
    const response = await send(command);
    return response?.ok ? await response.json() : {};
  } catch {
    return {};
  }
}
// `onMenus` gets the options of a dropdown that was tapped.
export async function movePointer(onMenus) {
  const tap = taps.shift();
  const { x, y } = tap ?? moves;
  if (!tap) moves.x = moves.y = 0;
  if (x || y) noteOver((await outcomeOf({ command: "point", x, y })).field);
  if (tap) {
    await finishTyping();
    const { field, menus } = await outcomeOf({ command: "tap" });
    settleTyping(field);
    if (menus) onMenus(menus);
  }
  if (moves.scroll) {
    const by = moves.scroll;
    moves.scroll = 0;
    await send({ command: "scroll", by });
  }
}
