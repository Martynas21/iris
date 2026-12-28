import { drawOpening } from "./scene.js";
import { clamp, find, reducedMotion } from "./view.js";

// The iris closes from the finger, together with the TV's, and opens once the app has something to show.
export const iris = find("#iris");
const CLOSE_MS = 900;
// The TV shows an app that it has kept open at once.
const READY_CLOSE_MS = 250;
const OPEN_MS = 800;
let irisTimer;
export function closeIris(event, name, isReady) {
  const box = event.target.getBoundingClientRect();
  iris.from = { x: event.clientX || box.x + box.width / 2, y: event.clientY || box.y + box.height / 2 };
  find("p", iris).textContent = `Opening ${name}`;
  iris.className = "closing";
  iris.hidden = false;
  iris.app = name;
  iris.closeMs = isReady ? READY_CLOSE_MS : CLOSE_MS;
  iris.closedAt = performance.now() + (reducedMotion.matches ? 0 : iris.closeMs);
  clearTimeout(irisTimer);
}
export function openIris() {
  clearTimeout(irisTimer);
  irisTimer = setTimeout(() => {
    iris.className = "opening";
    iris.openedAt = performance.now();
    irisTimer = setTimeout(() => { iris.hidden = true; }, reducedMotion.matches ? 0 : OPEN_MS);
  }, Math.max(0, iris.closedAt - performance.now()));
}
export function drawIris(hour, elapsed) {
  const now = performance.now();
  const isOpening = iris.className === "opening";
  drawOpening(find("canvas", iris), {
    hour,
    elapsed,
    ...iris.from,
    closing: isOpening ? 1 : clamp(1 - (iris.closedAt - now) / iris.closeMs, 0, 1),
    opening: isOpening ? clamp((now - iris.openedAt) / OPEN_MS, 0.001, 1) : 0,
  });
}
find("button", iris).addEventListener("click", () => {
  iris.closedAt = 0;
  openIris();
});
