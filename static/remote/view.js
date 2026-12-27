// What the other scripts share to change the page.

export const { body } = document;
export const root = document.documentElement;
export const find = (selector, parent = document) => parent.querySelector(selector);
export const make = (name, text = "", className = "") => Object.assign(document.createElement(name), { textContent: text, className });
export const setText = (element, text) => { if (element.textContent !== text) element.textContent = text; };
export const clamp = (value, low, high) => Math.min(high, Math.max(low, value));
export const reducedMotion = matchMedia("(prefers-reduced-motion: reduce)");
// Hints go away once someone has done what they say.
const known = new Set((localStorage.irisKnown ?? "").split(" "));
export const isKnown = (hint) => known.has(hint);
export function learn(hint) {
  if (isKnown(hint)) return;
  localStorage.irisKnown = [...known.add(hint)].join(" ");
  showHints();
}

export function showHints() {
  find("#hint").hidden = isKnown("sun");
  for (const line of document.querySelectorAll("#touchpad p span")) line.hidden = isKnown(line.dataset.hint);
}

const status = find("#status");
let quiet;
export function say(text) {
  clearTimeout(quiet);
  if (text) status.textContent = text;
  status.classList.toggle("on", Boolean(text));
  quiet = setTimeout(() => status.classList.remove("on"), 4000);
}

// Dragging works anywhere in these and starts from the current value, so a stray touch changes nothing.
export function draggable(element, { start, move, end, tap }) {
  let held;
  let hasDragged = false;
  // A short drag can still count as a tap on the button it started on.
  element.addEventListener("click", (event) => {
    if (hasDragged) event.stopPropagation();
  }, true);
  element.addEventListener("pointerdown", (event) => {
    hasDragged = false;
    if (held || !event.isPrimary || event.button) return;
    held = { id: event.pointerId, x: event.clientX, y: event.clientY, moved: false };
  });
  element.addEventListener("pointermove", (event) => {
    if (event.pointerId !== held?.id) return;
    if (event.pointerType === "mouse" && !event.buttons) return lift(event);
    if (!held.moved) {
      if (Math.abs(event.clientX - held.x) < 6) return;
      if (start() === false) { held = undefined; return; }
      held.moved = hasDragged = true;
      held.last = held.x;
      element.setPointerCapture(event.pointerId);
      element.classList.add("held");
    }
    const by = event.clientX - held.last;
    held.last = event.clientX;
    move(by, event.clientX - held.x, Math.abs(event.clientY - held.y));
  });
  const lift = (event) => {
    if (event.pointerId !== held?.id) return;
    const { moved } = held;
    held = undefined;
    element.classList.remove("held");
    if (moved) end?.(event.type === "pointerup");
    else if (event.type === "pointerup") tap?.();
  };
  element.addEventListener("pointerup", lift);
  element.addEventListener("pointercancel", lift);
  addEventListener("blur", () => { if (held) lift({ pointerId: held.id, type: "pointercancel" }); });
}

// Draws a part of the page only when what it shows has changed.
export const shown = new Map();
export function show(part, value, render) {
  const latest = JSON.stringify(value);
  if (shown.get(part) === latest) return;
  shown.set(part, latest);
  render(value);
}

export function choice({ id, title }) {
  const button = make("button", title);
  button.dataset.command = "select";
  button.dataset.card = id;
  return button;
}

export const time = (seconds) => {
  const whole = Math.max(0, Math.round(seconds));
  const parts = [Math.floor(whole / 60) % 60, whole % 60].map((part) => String(part).padStart(2, "0"));
  const hours = Math.floor(whole / 3600);
  return hours ? `${hours}:${parts.join(":")}` : `${Number(parts[0])}:${parts[1]}`;
};
