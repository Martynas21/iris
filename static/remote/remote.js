// The phone's remote control: shows what's on the TV, and sends what's pressed.

import { readPage, send } from "./api.js";
import { onSeek, showPlayer } from "./player.js";
import { onTap, sendAfterMoves, sendMoves } from "./touchpad.js";
import { choice, find, forgetAll, forgetMenus, show, showActions, showImage, showMenus, showRows } from "./view.js";

const status = find("#status");
let quiet;
function say(text, stay = 1500) {
  clearTimeout(quiet);
  if (text) status.textContent = text;
  status.classList.toggle("on", Boolean(text));
  quiet = setTimeout(() => status.classList.remove("on"), stay);
}
const labels = {
  opened: "Opened",
  playing: "Playing",
  paused: "Paused",
  no_video: "No video on this page",
  no_card: "That's no longer on the TV",
  muted: "Muted",
  done: "",
};
const describe = (status) => labels[status] ?? `Volume ${status.volume}%`;

async function run(command, sendCommand = send) {
  try {
    const response = await sendCommand(command);
    if (!response) return;
    if (response.ok) {
      const { status } = await response.json();
      if (status === "no_card") forgetMenus();
      say(describe(status));
    } else {
      forgetMenus();
      say(await response.text(), 5000);
    }
    await refresh();
  } catch {
    forgetMenus();
    say("Iris isn't running", 5000);
  }
}

document.addEventListener("click", (event) => {
  const { command, seconds, tile, card } = event.target.closest("button")?.dataset ?? {};
  if (command) run({ command, tile, card, seconds: seconds && Number(seconds) });
});
document.addEventListener("change", (event) => {
  if (event.target.matches(".menus select")) run({ command: "select", card: event.target.value });
});

const query = find("#search input");
find("#search").addEventListener("submit", (event) => {
  event.preventDefault();
  if (!query.value.trim()) return;
  query.blur();
  run({ command: "search", query: query.value.trim() });
});

onSeek((seconds) => run({ command: "seek", seconds }));
onTap(() => run({ command: "tap" }, sendAfterMoves));

// A page can fail to answer while it loads, so the tiles only return once it keeps failing.
const MAX_FAILURES = 3;
const PLACE_MS = 5000;
// How far each page was scrolled.
const places = new Map();
// Where to scroll to once there are enough rows, and when to give up on that.
let place;
let placeUntil = 0;
let page = "";
let reads = 0;
let failures = 0;
let scrolledByHand = false;
let sentCard = "";
let touchpad = false;

async function refresh() {
  if (document.hidden) return;
  const read = ++reads;
  const response = await readPage();
  if (!response) return;
  const latest = response.ok && (await response.json());
  // Answers can overtake each other.
  if (read !== reads) return;
  if (!latest) {
    failures++;
    if (!page || failures >= MAX_FAILURES) find("#tiles").hidden = false;
    return;
  }
  failures = 0;
  const { home, url, searchable, sections: links, rows, details, player } = latest;
  const moved = url !== page;
  if (moved) {
    places.set(page, place ?? scrollY);
    if (home) {
      places.clear();
      query.value = "";
      touchpad = false;
    }
    page = url;
    place = places.get(url) ?? 0;
    placeUntil = performance.now() + PLACE_MS;
    scrolledByHand = false;
    sentCard = "";
    forgetAll();
  }

  find("#tiles").hidden = !home;
  find("#touchpad").hidden = !touchpad;
  find("#pad").setAttribute("aria-pressed", touchpad);
  find("#search").hidden = touchpad || !searchable || Boolean(details);
  find("#sections").hidden = touchpad || !links.length || Boolean(details || player);
  find("#player").hidden = touchpad || !player;
  find("#details").hidden = touchpad || !details;
  find("#rows").hidden = touchpad;
  const has = { app: !home, player: Boolean(player), seek: Boolean(player?.seekable) };
  for (const button of document.querySelectorAll("[data-needs]")) button.hidden = !has[button.dataset.needs];

  for (const id of ["next", "fill"]) find(`#${id}`).hidden = !player?.actions.some((action) => action.id === id);

  show("sections", links, (links) => find("#sections").replaceChildren(...links.map(choice)));
  show("rows", rows, showRows);
  if (player) showPlayer(player);
  if (details) {
    const box = find("#details");
    showImage(box, details.image);
    find("h1", box).textContent = details.title;
    find("p", box).textContent = details.synopsis;
    show("detailActions", details.actions, (actions) => showActions(box, actions));
    show("detailMenus", details.menus, (menus) => showMenus(box, menus));
  }
  if (place !== undefined) {
    scrollTo(0, place);
    if (Math.abs(scrollY - place) < 2 || performance.now() > placeUntil) place = undefined;
  }
}

async function follow() {
  const cards = [...document.querySelectorAll("section:not(.strip) .cards > button, .strip .cards > button:first-child")];
  if (touchpad || !scrolledByHand || !find("#details").hidden || !cards.length) return;
  const atEnd = innerHeight + scrollY >= document.documentElement.scrollHeight - 50;
  const middle = innerHeight / 2;
  const card = atEnd ? cards.at(-1) : cards.find((card) => card.getBoundingClientRect().bottom >= middle);
  if (!card || card.dataset.card === sentCard) return;
  sentCard = card.dataset.card;
  await send({ command: "scroll_to", card: sentCard });
}

find("#pad").addEventListener("click", () => {
  touchpad = !touchpad;
  place = undefined;
  scrollTo(0, 0);
  refresh().catch(() => {});
});

async function repeat(task, delay) {
  try { await task(); } catch {}
  setTimeout(repeat, delay, task, delay);
}
// Whoever uses the page decides where it's scrolled from then on.
for (const name of ["keydown", "pointerdown", "wheel"]) {
  addEventListener(name, () => { place = undefined; }, { passive: true });
}
for (const name of ["touchmove", "wheel"]) {
  addEventListener(name, () => { scrolledByHand = true; }, { passive: true });
}
repeat(refresh, 1000);
repeat(follow, 250);
repeat(sendMoves, 30);
