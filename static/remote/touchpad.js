// Turns fingers on the touchpad into moves of the TV's pointer.

import { send } from "./api.js";
import { find } from "./view.js";

const pad = find("#touchpad");
const moves = { x: 0, y: 0, scroll: 0 };
const touches = new Map();
let dragged = false;
let fingers = 0;
let tap = () => {};

export function onTap(callback) {
  tap = callback;
}
pad.addEventListener("pointerdown", (event) => {
  pad.setPointerCapture(event.pointerId);
  if (!touches.size) { dragged = false; fingers = 0; }
  touches.set(event.pointerId, { x: event.clientX, y: event.clientY });
  fingers = Math.max(fingers, touches.size);
});
pad.addEventListener("pointermove", (event) => {
  const last = touches.get(event.pointerId);
  if (!last) return;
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
  if (event.type === "pointerup" && !touches.size && !dragged && fingers === 1) tap();
};
pad.addEventListener("pointerup", lift);
pad.addEventListener("pointercancel", lift);

async function sendLatest() {
  if (moves.x || moves.y) {
    const { x, y } = moves;
    moves.x = moves.y = 0;
    await send({ command: "point", x, y });
  }
  if (moves.scroll) {
    const by = moves.scroll;
    moves.scroll = 0;
    await send({ command: "scroll", by });
  }
}

// The pointer's commands go one at a time, or the TV could mix them up.
let sending = Promise.resolve();

// Sends what the fingers did since the last time, as one move.
export function sendMoves() {
  sending = sending.catch(() => {}).then(sendLatest);
  return sending;
}

// Sends a command once the pointer is where the fingers left it.
export function sendAfterMoves(command) {
  sending = sendMoves().catch(() => {}).then(() => send(command));
  return sending;
}
