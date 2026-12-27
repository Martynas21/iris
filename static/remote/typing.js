// Typing into the page on the TV, with the phone's keyboard.

import { send } from "./api.js";
import { find, say, setText } from "./view.js";

const panel = find("#typing");
const label = find("label", panel);
const input = find("input", panel);
const offer = find("#type-here");
const GONE = "That field is no longer on the TV";

// The field that the pointer was last seen over, and the one that's focused on the TV.
let over = null;
let focused = null;
// The field that's being typed into. Until the TV confirms it, nothing is sent.
let field = null;
let isConfirmed = false;
let sentText = "";
let sending;
// A redrawn field can be missing for a moment.
let misses = 0;
let settledAt = 0;
// Resolves once the TV has said what a tap led to.
let tap;

const isTyping = () => !panel.hidden;
const canType = (field) => Boolean(field) && field.kind !== "password";

function showOffer() {
  offer.hidden = isTyping() || !focused;
  offer.disabled = !canType(focused);
  if (!focused) return;
  const name = focused.label ? `Type in ${focused.label}` : "Type on the TV";
  setText(offer, canType(focused) ? name : "Type this password on the computer");
}

function describe(latest) {
  field = latest;
  setText(label, field.label || "Type on the TV");
  input.inputMode = field.kind === "frame" ? "text" : field.kind;
}

function openPanel(latest, confirmed) {
  describe(latest);
  isConfirmed = confirmed;
  misses = 0;
  input.value = sentText = field.text;
  panel.hidden = false;
  // iPhones show the keyboard only if this happens during the touch.
  input.focus({ preventScroll: true });
  input.select();
  showOffer();
}

export function closeTyping() {
  if (!isTyping()) return;
  input.blur();
  panel.hidden = true;
  field = null;
  showOffer();
}

// Sends the text as it is by then, until the TV has the latest.
async function sendLatest() {
  while (field && isConfirmed && input.value !== sentText) {
    const text = input.value;
    const response = await send({ command: "type", field: field.id, text });
    if (!response?.ok) {
      if (response) say(await response.text());
      return;
    }
    // The next look at the page finds the field again if it was only redrawn.
    if ((await response.json()).status === "no_field") isConfirmed = false;
    else sentText = text;
  }
}
function sendText() {
  // If it fails, the next look at the page shows that the connection is gone.
  sending ??= Promise.resolve().then(sendLatest).catch(() => {}).finally(() => { sending = undefined; });
  return sending;
}

// A tap on the page comes after the text before it.
export const finishTyping = () => sending;
input.addEventListener("input", sendText);
panel.addEventListener("submit", async (event) => {
  event.preventDefault();
  await tap?.promise;
  await sending;
  await sendText();
  if (!field) return;
  const { id } = field;
  const hasArrived = isConfirmed && input.value === sentText;
  focused = null;
  closeTyping();
  if (!hasArrived) return say(GONE);
  const response = await send({ command: "enter", field: id }).catch(() => undefined);
  if (response?.ok && (await response.json()).status === "no_field") say(GONE);
});
find("button", panel).addEventListener("click", closeTyping);
offer.addEventListener("click", () => { if (canType(focused)) openPanel(focused, true); });

export function noteOver(latest) {
  over = latest ?? null;
}

// To be called while the finger that tapped is being lifted.
export function startTyping() {
  if (!canType(over)) return;
  openPanel(over, false);
  tap ??= Promise.withResolvers();
}

// What the TV says the tap led to.
export function settleTyping(latest) {
  settledAt = performance.now();
  focused = over = latest ?? null;
  misses = 0;
  if (isTyping()) {
    if (!canType(focused)) closeTyping();
    else {
      const isUntouched = input.value === sentText;
      describe(focused);
      isConfirmed = true;
      if (isUntouched && input.value !== field.text) {
        input.value = field.text;
        input.select();
      }
      sentText = field.text;
      sendText();
    }
  }
  showOffer();
  tap?.resolve();
  tap = undefined;
}

// What a look at the page that began at the given time found.
export function showField(latest, readAt) {
  if (tap || readAt < settledAt) return;
  focused = latest ?? null;
  if (isTyping()) {
    const isSame = focused && (focused.id === field.id || focused.label === field.label) && canType(focused);
    if (isSame) {
      misses = 0;
      describe(focused);
      isConfirmed = true;
      sendText();
    } else if (focused || ++misses > 1) {
      if (input.value !== sentText) say(GONE);
      closeTyping();
    }
  }
  showOffer();
}
