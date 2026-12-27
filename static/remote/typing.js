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
// The text being typed: its field, the text here and the text there. Until the TV confirms the field,
// nothing is sent.
let entry = null;
// Sends one text after another, even if its panel is closed by then.
let sending = Promise.resolve();
// A redrawn field can be missing for a moment.
let misses = 0;
let settledAt = 0;
// Resolves once the TV has said what a tap led to.
let tap;

const canType = (field) => Boolean(field) && field.kind !== "password";
const hasArrived = ({ text, sentText }) => text === sentText;

function showOffer() {
  offer.hidden = Boolean(entry) || !focused;
  offer.disabled = !canType(focused);
  if (!focused) return;
  const name = focused.label ? `Type in ${focused.label}` : "Type on the TV";
  setText(offer, canType(focused) ? name : "Type this password on the computer");
}

function describe(field) {
  entry.field = field;
  setText(label, field.label || "Type on the TV");
  input.inputMode = field.kind === "frame" ? "text" : field.kind;
}

// Shows what's on the TV. The input leaves out line breaks, which mustn't count as a change.
function showText(text) {
  input.value = text;
  entry.text = entry.sentText = input.value;
}

function openPanel(field, isConfirmed) {
  entry = { isConfirmed, isEdited: false, resent: new Set() };
  misses = 0;
  describe(field);
  showText(field.text);
  panel.hidden = false;
  // iPhones show the keyboard only if this happens during the touch.
  input.focus({ preventScroll: true });
  input.select();
  showOffer();
}

export function closeTyping() {
  if (!entry) return;
  entry = null;
  input.blur();
  panel.hidden = true;
  showOffer();
}

// Sends the text as it is by then, until the TV has the latest.
async function sendLatest(entry) {
  while (entry.isConfirmed && !hasArrived(entry)) {
    const { text } = entry;
    const response = await send({ command: "type", field: entry.field.id, text });
    if (!response?.ok) {
      if (response) say(await response.text());
      return;
    }
    // The next look at the page finds the field again if it was only redrawn.
    if ((await response.json()).status === "no_field") entry.isConfirmed = false;
    else entry.sentText = text;
  }
}
function sendText() {
  const current = entry;
  // If it fails, the next look at the page shows that the connection is gone.
  sending = sending.then(() => sendLatest(current)).catch(() => {});
}

// A tap on the page comes after the text before it.
export const finishTyping = () => sending;
input.addEventListener("input", () => {
  if (!entry) return;
  entry.text = input.value;
  entry.isEdited = true;
  sendText();
});
panel.addEventListener("submit", async (event) => {
  event.preventDefault();
  await tap?.promise;
  if (!entry) return;
  const current = entry;
  sendText();
  await sending;
  focused = null;
  if (entry === current) closeTyping();
  if (!current.isConfirmed || !hasArrived(current)) return say(GONE);
  const response = await send({ command: "enter", field: current.field.id }).catch(() => undefined);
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
  if (entry?.field.id === over.id) input.focus({ preventScroll: true });
  else openPanel(over, false);
  tap ??= Promise.withResolvers();
}

// What the TV says the tap led to.
export function settleTyping(latest) {
  settledAt = performance.now();
  focused = over = latest ?? null;
  misses = 0;
  if (entry && !canType(focused)) closeTyping();
  else if (entry) {
    // What's in a frame isn't known, so what was typed there stays.
    const isKnown = focused.kind !== "frame" || !entry.isConfirmed;
    describe(focused);
    entry.isConfirmed = true;
    if (isKnown && !hasArrived(entry)) entry.sentText = focused.text;
    else if (isKnown) showText(focused.text);
    sendText();
  }
  showOffer();
  tap?.resolve();
  tap = undefined;
}

// Whether a field was only redrawn, and not left for another one.
const isRedrawn = (latest, field) => latest.label !== "" && latest.label === field.label && latest.kind === field.kind;

// What a look at the page that began at the given time found.
export function showField(latest, readAt) {
  if (tap || readAt < settledAt) return;
  focused = latest ?? null;
  if (entry) {
    const isSame = focused?.id === entry.field.id;
    if (canType(focused) && (isSame || isRedrawn(focused, entry.field))) {
      misses = 0;
      // It can have come back with an older text. A site that writes it in its own way isn't fought.
      if (!isSame && entry.isEdited && focused.text !== entry.text && !entry.resent.has(entry.text)) {
        entry.resent.add(entry.text);
        entry.sentText = focused.text;
      }
      describe(focused);
      entry.isConfirmed = true;
      sendText();
    } else if (focused || ++misses > 1) {
      if (!hasArrived(entry)) say(GONE);
      closeTyping();
    }
  }
  showOffer();
}
