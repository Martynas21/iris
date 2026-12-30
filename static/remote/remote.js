// The phone's remote control: shows what's on the TV, and sends what's pressed.

import { readPage, readTvs, send } from "./api.js";
import { forgetCards, showRows } from "./cards.js";
import { flash, layOut, pathWidth, startLandscape } from "./landscape.js";
import { closeIris, iris, openIris } from "./opening.js";
import { lastUsed, movePointer } from "./touchpad.js";
import { titleOf, tvSection } from "./tvs.js";
import { closeTyping, showField } from "./typing.js";
import { body, choice, clamp, draggable, find, learn, make, root, say, setText, show, showHints, shown, time } from "./view.js";

// What's on the TV. A command changes the player at once, and the TV's answer corrects it.
const HOME = { home: true, url: "", fullscreen: false, searchable: false, pad: false, sections: [], rows: [], field: null, details: null, player: null };
let page = null;
let player = null;
// This page starts out showing the home page, before the TV has said anything.
let place = "home";
let touchpad = false;
// Whether it opened by itself, and whether someone has closed it since the home page.
let isPadAutomatic = false;
let isPadUnwanted = false;
let padOpenedAt = 0;

// Commands
const problems = {
  no_video: "Nothing is playing on the TV",
  no_card: "That's no longer on the TV",
  refused: "The TV's browser wouldn't go full screen",
};
// The TV's answers count only if nothing was sent while they were on their way.
let pending = 0;
let changes = 0;
// Reads can overtake each other. One that began before a command that leaves the page is out of date.
let reads = 0;
let oldestRead = 0;
const LEAVES = new Set(["home", "back", "open", "select", "search"]);
async function run(command) {
  pending++;
  changes++;
  let isDone = false;
  try {
    const response = await send(command);
    if (!response) return;
    if (response.ok) {
      const result = (await response.json()).status;
      const isJump = /skip|seek/.test(command.command);
      const problem = isJump && result === "no_video" ? "This part can't be skipped" : problems[result];
      isDone = !problem;
      if (problem) say(problem);
    } else say(await response.text());
  } catch {
    // The next look at the page shows that the connection is gone.
  } finally {
    pending--;
    changes++;
    if (LEAVES.has(command.command)) {
      oldestRead = reads + 1;
      if (waiting) waiting.doneAt = Date.now();
    }
    if (command.command === "home") homeUntil = Date.now() + 2500;
  }
  if (!isDone) {
    // What was expected didn't happen.
    shown.clear();
    stopWaiting();
  }
  if (!pending) await refresh().catch(() => {});
}

// The TV reports the position once a second, and for a moment after a jump it can still report the old one.
let readAt = 0;
let jumpedAt = -Infinity;
const positionNow = () => {
  const passed = player.paused || !player.seekable ? 0 : ((performance.now() - readAt) / 1000) * speed();
  return Math.min(player.position + passed, player.duration);
};
function movePosition(seconds, isJump) {
  player.position = clamp(seconds, 0, player.duration);
  readAt = performance.now();
  if (isJump) jumpedAt = readAt;
}
function acceptPlayer(latest) {
  const isStale = player && latest?.seekable && performance.now() - jumpedAt < 2500 && Math.abs(latest.position - positionNow()) > 3;
  const position = isStale ? positionNow() : latest?.position;
  player = latest;
  if (player?.seekable) movePosition(position);
}

const expected = {
  play_pause() {
    movePosition(positionNow());
    player.paused = !player.paused;
  },
  skip: ({ seconds }) => movePosition(positionNow() + seconds, true),
  seek: ({ seconds }) => movePosition(seconds, true),
  mute: () => { player.muted = !player.muted; },
  volume_up: () => setLevel(player.level + 10),
  volume_down: () => { player.level = Math.max(0, player.level - 10); showLevel(); },
};
function press(command) {
  navigator.vibrate?.(8);
  if (command.command === "fullscreen") showFullscreen(full.ariaPressed !== "true");
  // Skips that follow each other quickly add up here, because the TV may not have moved yet.
  const isFollowing = command.command === "skip" && player?.seekable && performance.now() - jumpedAt < 2500;
  if (isFollowing) command = { command: "seek", seconds: clamp(positionNow() + command.seconds, 0, player.duration) };
  if (player && expected[command.command]) {
    expected[command.command](command);
    showPlayer();
    if (/play|mute|volume/.test(command.command)) {
      const said = command.command === "play_pause" ? (player.paused ? "Paused" : "Playing") : player.muted ? "Muted" : `Volume ${player.level}%`;
      setText(find("#spoken"), said);
    }
  }
  return run(command);
}

// From a choice until the TV shows it.
const PATIENCE = 10_000;
let waiting;
const contentOf = ({ rows, details, player }) => JSON.stringify([rows.map((row) => row.cards.map(({ id }) => id)), details?.title, Boolean(player)]);
function waitFor(button) {
  stopWaiting();
  const timer = setTimeout(() => {
    if (iris.className === "closing") say(`${iris.app} is taking a while. Check the TV.`);
    stopWaiting();
  }, PATIENCE);
  waiting = { timer, from: place, content: contentOf(page ?? HOME) };
  button?.classList.add("chosen");
  if (button?.closest(".cards")) find("#rows").classList.add("going");
}
// Whether the TV is still on its way: a new address often comes before anything to show there.
function isInBetween(latest, newPlace) {
  if (!waiting || latest.home || latest.player || latest.pad) return false;
  const now = Date.now();
  const isSame = contentOf(latest) === waiting.content;
  if (newPlace === waiting.from) return false;
  const isEmpty = !latest.rows.length && !latest.details;
  if (!isEmpty && !isSame) return false;
  waiting.since ??= now;
  return now - waiting.since < (isEmpty ? 6000 : 2500);
}
function hasArrived(latest, hasMoved) {
  if (hasMoved || contentOf(latest) !== waiting.content) return true;
  // Some choices change nothing that can be seen here.
  return iris.className !== "closing" && Date.now() - waiting.doneAt > 2500;
}
function stopWaiting() {
  clearTimeout(waiting?.timer);
  waiting = undefined;
  asked = "";
  find("#rows").classList.remove("going");
  for (const button of document.querySelectorAll(".chosen")) button.classList.remove("chosen");
  const search = find("#search");
  if (search.classList.contains("busy")) {
    search.classList.remove("busy");
    search.close();
  }
  if (iris.className === "closing") openIris();
}

document.addEventListener("click", (event) => {
  const button = event.target.closest("button");
  if (!button || button.disabled) return;
  const { command, seconds, tile, card, tv } = button.dataset;
  if ("close" in button.dataset) button.closest("dialog").close();
  if (!command) return;
  if (command === "open") {
    if (button.ariaCurrent && !page?.details) return scrollTo({ top: 0, behavior: "smooth" });
    waitFor();
    closeIris(event, tile, page?.ready?.includes(tile));
  } else if (command === "home") goHome();
  else if (command === "back") waitFor(button);
  else if (button.closest(".across")) {
    waitFor();
    asked = card;
    markSection(card);
    if (button.closest("dialog")) button.closest("dialog").close();
  } else if (button.closest(".cards") || card === "play") waitFor(button);
  // These act once. A second press would answer the next question, or skip another video.
  if (button.matches("#next, #prompts button, #ask button")) {
    if (button.ariaDisabled === "true") return;
    button.ariaDisabled = true;
    setTimeout(() => { button.ariaDisabled = null; }, 3000);
  }
  press({ command, tile, card, tv, seconds: seconds && Number(seconds) });
});

// The phone has its own copy of the home page, so it needn't wait for the TV's.
let homeUntil = 0;
function goHome() {
  homeUntil = Infinity;
  stopWaiting();
  showPage({ ...HOME, ready: page?.ready, cast: page?.cast, fullscreen: full.ariaPressed === "true" }, true);
}

// Dialogs
for (const dialog of document.querySelectorAll("dialog")) {
  dialog.addEventListener("click", (event) => {
    const { left, right, top, bottom } = dialog.getBoundingClientRect();
    const isInside = event.clientX >= left && event.clientX <= right && event.clientY >= top && event.clientY <= bottom;
    if (event.target === dialog && !isInside) dialog.close();
  });
}
find("#search").addEventListener("touchmove", (event) => {
  if (!event.target.closest(".across") && event.cancelable) event.preventDefault();
}, { passive: false });
const query = find("#search input");
find("#find").addEventListener("click", () => {
  closeTyping();
  find("#search").showModal();
  query.focus();
  query.select();
});
find("#search form").addEventListener("submit", (event) => {
  event.preventDefault();
  const text = query.value.trim();
  if (!text || find("#search").classList.contains("busy")) return;
  query.blur();
  waitFor();
  find("#search").classList.add("busy");
  run({ command: "search", query: text });
});

const sheet = find("#sheet");
// What the sheet shows: the player's menus, the seasons of a title, a dropdown on the page, or TVs.
let openMenus = "";
let closing;
let hasPicked = false;
function openSheet(kind) {
  openMenus = kind;
  hasPicked = false;
  shown.delete("sheet");
  sheet.style.translate = "";
  if (!sheet.open) sheet.showModal();
}
sheet.addEventListener("close", () => {
  // Netflix's own list of seasons is still open on the TV.
  if (openMenus === "seasons" && seasons.length && !hasPicked && page?.details) run({ command: "select", card: "season" });
  openMenus = "";
  clearTimeout(closing);
});
// Long enough to see the choice, and to make a second one.
sheet.addEventListener("click", ({ target }) => {
  const button = target.closest(".pills button");
  // Connecting to a TV takes a while, and shows there how it's going.
  if (!button || openMenus === "tvs") return;
  hasPicked = true;
  const others = openMenus === "dropdown" ? sheet.querySelectorAll(".pills button") : button.parentElement.children;
  for (const other of others) if (other.ariaPressed) other.ariaPressed = other === button;
  clearTimeout(closing);
  closing = setTimeout(() => sheet.close(), 450);
});
let pulledFrom;
sheet.addEventListener("touchstart", ({ touches }) => { pulledFrom = sheet.scrollTop <= 0 ? touches[0].clientY : undefined; }, { passive: true });
sheet.addEventListener("touchmove", (event) => {
  const by = event.touches[0].clientY - pulledFrom;
  if (!(by > 0) || sheet.scrollTop > 0) return;
  if (event.cancelable) event.preventDefault();
  sheet.classList.add("pulled");
  sheet.style.translate = `0 ${by}px`;
}, { passive: false });
sheet.addEventListener("touchend", ({ changedTouches }) => {
  if (!sheet.classList.contains("pulled")) return;
  sheet.classList.remove("pulled");
  sheet.style.translate = "";
  if (changedTouches[0].clientY - pulledFrom > 80) sheet.close();
});

function group(title, options) {
  const section = make("section");
  const isShort = options.length > 4 && options.every((option) => option.title.length < 6);
  const pills = make("div", "", isShort ? "pills short" : "pills");
  pills.role = "group";
  pills.ariaLabel = title;
  pills.append(...options.map((option) => {
    const button = choice(option);
    if ("on" in option) button.ariaPressed = option.on;
    return button;
  }));
  section.append(make("h2", title), pills);
  return section;
}
function showSheet(menus, picture) {
  const groups = menus.map(({ title, options }) => group(title, options));
  if (picture) {
    const title = picture.title === "Show the page" ? "Show the comments and page" : picture.title;
    groups.push(group("On the TV", [{ id: picture.id, title }]));
  }
  if (!groups.length) return sheet.close();
  const focused = sheet.contains(document.activeElement) ? document.activeElement.dataset.card : undefined;
  find("div", sheet).replaceChildren(...groups);
  if (focused) [...sheet.querySelectorAll("[data-card]")].find((button) => button.dataset.card === focused)?.focus();
}
function showDropdown(menus) {
  if (!touchpad) return;
  openSheet("dropdown");
  showSheet(menus);
  find('[aria-pressed="true"]', sheet)?.scrollIntoView({ block: "center" });
}
find("#menus").addEventListener("click", () => {
  openSheet("player");
  showPlayer();
});

// Other TVs
const castButton = find("#cast");
let tvs = [];
let lookingSince = 0;
let castState;
function showCast() {
  const cast = page?.cast;
  castButton.ariaPressed = cast?.state === "on";
  castButton.classList.toggle("connecting", cast?.state === "connecting");
  // It may well happen while nobody is looking at this.
  const isNewlyMissing = castState !== undefined && castState !== cast?.state && /lost|failed/.test(cast?.state);
  if (isNewlyMissing && openMenus !== "tvs") say(titleOf(cast));
  castState = cast?.state ?? "";
  if (openMenus !== "tvs") return;
  const lookedFor = performance.now() - lookingSince;
  const section = tvSection(cast, tvs, lookedFor);
  show("sheet", section.outerHTML, () => find("div", sheet).replaceChildren(section));
}
castButton.addEventListener("click", () => {
  tvs = [];
  lookingSince = performance.now();
  openSheet("tvs");
  showCast();
  lookForTvs().catch(() => {});
});
async function lookForTvs() {
  if (openMenus !== "tvs" || document.hidden) return;
  const response = await readTvs();
  if (response?.ok) tvs = await response.json();
  showCast();
}

// The sky
const sky = find("#sky");
let scrubbed = null;
let scrubbedFrom = 0;
let scrubbedTo = 0;
draggable(sky, {
  start() {
    if (!player?.seekable) return false;
    scrubbedFrom = scrubbedTo = scrubbed = positionNow();
    body.classList.add("scrubbing");
    navigator.vibrate?.(8);
  },
  // Further from where it was picked up, the sun moves more slowly.
  move(by, fromStart, away) {
    const width = pathWidth();
    if (scrubbed === null || !player || !width) return;
    const precision = away > 140 ? 0.15 : away > 70 ? 0.4 : 1;
    const wasBack = scrubbed === scrubbedFrom;
    const isBack = precision === 1 && Math.abs(fromStart) < 12;
    scrubbedTo = clamp(scrubbedTo + (by / width) * precision * player.duration, 0, player.duration);
    scrubbed = isBack ? scrubbedFrom : scrubbedTo;
    if (isBack && !wasBack) navigator.vibrate?.(8);
    showPosition();
  },
  end(isDone) {
    const seconds = scrubbed;
    scrubbed = null;
    body.classList.remove("scrubbing");
    if (!player || seconds === null) return;
    if (isDone && seconds !== scrubbedFrom) {
      learn("sun");
      press({ command: "seek", seconds });
    } else showPosition();
  },
  // Only shows what can be picked up. Moving the video by accident would disturb everyone watching.
  tap: flash,
});
sky.addEventListener("keydown", (event) => {
  const seconds = { ArrowLeft: -10, ArrowRight: 10, ArrowDown: -10, ArrowUp: 10, PageDown: -60, PageUp: 60 }[event.key];
  if (!seconds || !player?.seekable) return;
  event.preventDefault();
  press({ command: "skip", seconds });
});

// Volume
const level = find("#level");
const volume = level.parentElement;
let wantedLevel = null;
let exactLevel = 0;
let levelTimer;
function setLevel(value) {
  player.level = Math.round(clamp(value, 0, 100));
  player.muted = false;
  showLevel();
}
function showLevel() {
  body.classList.add("changing-level");
  clearTimeout(levelTimer);
  levelTimer = setTimeout(() => body.classList.remove("changing-level"), 1200);
}
// While one level is on its way, only the newest of the later ones is kept.
async function sendLevel() {
  const isSending = wantedLevel !== null;
  wantedLevel = player.level;
  if (isSending) return;
  let sent;
  pending++;
  try {
    while (sent !== wantedLevel) {
      sent = wantedLevel;
      await send({ command: "set_volume", level: sent });
    }
  } catch {
    // The next look at the page shows that the connection is gone.
  }
  pending--;
  changes++;
  wantedLevel = null;
  await refresh().catch(() => {});
}
draggable(volume, {
  start() {
    if (!player) return false;
    exactLevel = player.level;
  },
  move(by) {
    if (!player) return;
    exactLevel = clamp(exactLevel + (by / volume.clientWidth) * 100, 0, 100);
    setLevel(exactLevel);
    showPlayer();
    sendLevel();
  },
});
level.addEventListener("keydown", (event) => {
  const command = { ArrowLeft: "volume_down", ArrowDown: "volume_down", ArrowRight: "volume_up", ArrowUp: "volume_up" }[event.key];
  if (!command) return;
  event.preventDefault();
  press({ command });
});

// The page
// Which address each section has is learnt from where it leads.
const learned = new Map();
let asked = "";
function markSection(id) {
  for (const button of document.querySelectorAll(".across [data-card]")) button.ariaCurrent = button.dataset.card === id ? "page" : null;
}
function showSections(links) {
  for (const list of [find("#sections"), find("#search nav")]) list.replaceChildren(...links.map(choice));
}

const clock = new Intl.DateTimeFormat(undefined, { timeStyle: "short" });
const speed = () => parseFloat(player.menus.find(({ title }) => title === "Speed")?.options.find(({ on }) => on)?.title) || 1;

function showPosition() {
  const { seekable, duration } = player;
  const position = scrubbed ?? positionNow();
  const isScrubbing = scrubbed !== null;
  setText(find("#now"), seekable ? time(position) : "");
  const ends = Date.now() + ((duration - position) / speed()) * 1000;
  setText(find("#end"), !seekable ? "" : isScrubbing ? time(duration) : `Ends ${clock.format(ends)}`);
  if (isScrubbing) {
    const change = Math.round(scrubbed - scrubbedFrom);
    setText(find("#moment b"), time(position));
    setText(find("#moment span"), change ? `${change < 0 ? "−" : "+"}${time(Math.abs(change))}` : "Let go to stay here");
  }
  if (seekable) sky.removeAttribute("aria-disabled");
  else sky.ariaDisabled = true;
  sky.ariaValueMax = Math.round(duration);
  sky.ariaValueNow = Math.round(position);
  sky.ariaValueText = seekable ? `${time(position)} of ${time(duration)}` : "Not available";
}
function showPlayer() {
  const actions = new Map(player.actions.map((action) => [action.id, action]));
  const isAd = player.subtitle === "Ad";
  setText(find("#what h1"), player.title);
  const subtitle = find("#subtitle");
  setText(subtitle, player.subtitle);
  subtitle.disabled = isAd || !actions.has("channel");
  if (subtitle.disabled) { delete subtitle.dataset.command; delete subtitle.dataset.card; }
  else Object.assign(subtitle.dataset, { command: "select", card: "channel" });
  body.classList.toggle("paused", player.paused);
  body.classList.toggle("muted", player.muted);
  for (const id of ["#play", "#mini"]) find(id).ariaLabel = player.paused ? "Play" : "Pause";
  find("#mute").ariaPressed = player.muted;
  volume.style.setProperty("--level", player.level);
  setText(find("#mute span"), String(player.level));
  level.ariaValueNow = player.level;
  level.ariaValueText = player.muted ? "Muted" : `${player.level}%`;
  for (const button of document.querySelectorAll(".skip")) button.hidden = !player.seekable;

  // Netflix offers the next episode both as a control and, over the credits, as a question.
  const isAsking = [...actions.values()].some(({ title }) => title === "Watch credits");
  const next = actions.get("next") ?? (isAsking ? undefined : actions.get("player:Next episode"));
  find("#next").hidden = !next;
  if (next) {
    find("#next").dataset.card = next.id;
    find("#next").ariaLabel = next.title;
  }
  const prompts = player.actions.filter(({ id }) => !["channel", "fill", next?.id].includes(id)).slice(0, 2);
  show("prompts", prompts, (prompts) => find("#prompts").replaceChildren(...prompts.map(choice)));
  const picture = actions.get("fill");
  find("#menus").hidden = !player.menus.length && !picture;
  if (openMenus === "player") show("sheet", [player.menus, picture], ([menus, picture]) => showSheet(menus, picture));
  showPosition();
}

// While the TV is changing, its answers can still be the old ones.
const full = find("#full");
const showFullscreen = (isOn) => { full.ariaPressed = isOn; };

let seasons = [];
let wantsSeasons = false;
function showDetails({ title, image, synopsis, actions, menus }) {
  const box = find("#details");
  const picture = find("img", box);
  picture.hidden = !image;
  if (image && picture.getAttribute("src") !== image) picture.src = image;
  setText(find("h1", box), title);
  find("h1", box).hidden = !title;
  setText(find("p", box), synopsis);
  find("p", box).hidden = !synopsis;
  find("#close").hidden = !actions.some(({ id }) => id === "close");
  show("actions", actions.filter(({ id }) => !["close", "season"].includes(id)), (actions) => {
    find(".actions", box).replaceChildren(...actions.map((action) => {
      const button = choice(action);
      if (action.id === "play") button.className = "main";
      return button;
    }));
  });
  const season = actions.find(({ id }) => id === "season");
  find("#season").hidden = !season;
  setText(find("#season span"), season?.title ?? "");
  seasons = menus;
  if (wantsSeasons && menus.length) openSheet("seasons");
  if (menus.length) {
    wantsSeasons = false;
    find("#season").classList.remove("chosen");
  }
  if (openMenus === "seasons") show("sheet", menus, (menus) => showSheet(menus));
}
// The seasons are only known once Netflix has opened its own list of them.
find("#season").addEventListener("click", () => {
  if (seasons.length) {
    openSheet("seasons");
    showSheet(seasons);
    return;
  }
  if (wantsSeasons) return;
  wantsSeasons = true;
  find("#season").classList.add("chosen");
  setTimeout(() => {
    wantsSeasons = false;
    find("#season").classList.remove("chosen");
  }, 4000);
  press({ command: "select", card: "season" });
});

const hostOf = (url) => { try { return new URL(url).hostname.replace(/^www\./, ""); } catch { return ""; } };
const places = new Map();
let returnTo = null;
let scrolledByHand = false;
let sentPlace = "";
let arrivedAt = 0;

function showPage(latest, isCurrent) {
  const { home, url, searchable, pad, sections: links, rows, details } = latest;
  const newPlace = home ? "home" : url + (details ? "#details" : "");
  const hasMoved = newPlace !== place;
  if (isInBetween(latest, newPlace)) return;
  if (hasMoved) {
    if (page) places.set(place, touchpad ? padScroll : scrollY);
    if (home) {
      places.clear();
      query.value = "";
    }
    if (home || !page || (isPadAutomatic && !pad)) touchpad = isPadAutomatic = false;
    if (home) isPadUnwanted = false;
    else if (pad && !touchpad && !isPadUnwanted && !latest.player) {
      touchpad = isPadAutomatic = true;
    }
    padOpenedAt = performance.now();
    if (asked && !home) learned.set(url, asked);
    asked = "";
    place = newPlace;
    arrivedAt = waiting?.since ?? Date.now();
    scrolledByHand = false;
    sentPlace = "";
    wantsSeasons = false;
    padScroll = 0;
    forgetCards();
    shown.clear();
    // A page can change its address while something is chosen on it.
    if (sheet.open && openMenus !== "tvs" && (home || openMenus !== "dropdown")) sheet.close();
    if (home && find("#search").open) find("#search").close();
    find("#next").ariaDisabled = null;
    returnTo = places.get(place) || null;
  }
  // A video often appears after its page. Once the touchpad is in use, it stays.
  if (isPadAutomatic && latest.player && lastUsed() < padOpenedAt) touchpad = isPadAutomatic = false;
  if (hasMoved) jumpedAt = -Infinity;
  if (hasMoved || !player || !latest.player) acceptPlayer(latest.player);
  else if (isCurrent && !volume.classList.contains("held") && wantedLevel === null) acceptPlayer(latest.player);
  // The video that was being moved is gone.
  if (scrubbed !== null && (hasMoved || !player?.seekable)) {
    scrubbed = null;
    body.classList.remove("scrubbing");
  }
  page = latest;
  if (isCurrent) showFullscreen(latest.fullscreen);
  showCast();
  if (openMenus === "player" && !player) sheet.close();

  const isEmpty = !home && !rows.length && !player && !details;
  // An app has a few seconds to list something.
  const isSlow = isEmpty && Date.now() - arrivedAt > (url.includes("/watch") ? PATIENCE : 4000);
  if (waiting && isCurrent !== null && hasArrived(latest, hasMoved)) stopWaiting();

  const isAsked = Boolean(player) && Boolean(rows[0]?.cards[0]?.id.startsWith("screen:"));
  const states = { home, pad: touchpad, playing: Boolean(player), detail: Boolean(details) && !player, asked: isAsked };
  for (const [name, isOn] of Object.entries(states)) body.classList.toggle(name, isOn);
  find("#home").hidden = !home;
  find("#bar").hidden = home;
  find("#where").hidden = home || touchpad || Boolean(details || player);
  find("#sections").hidden = !links.length;
  find("#touchpad").hidden = !touchpad;
  if (!touchpad) closeTyping();
  find("#pad").ariaPressed = touchpad;
  setText(find("#pad span"), touchpad ? "Close pad" : "Touchpad");
  find("#find").disabled = !searchable;
  find("#player").hidden = !player;
  find("#details").hidden = touchpad || !details || Boolean(player);
  find("#rows").hidden = home || touchpad || isAsked;
  find("#rows").classList.toggle("in-season", rows[0]?.title === "Episodes" && Boolean(details?.actions.some(({ id }) => id === "season")));
  find("#empty").hidden = !isSlow || touchpad;
  find("#mini").hidden = !player;

  const host = hostOf(url);
  const app = home ? undefined : [...document.querySelectorAll("#apps button")].find((button) => hostOf(button.dataset.url) === host);
  for (const button of document.querySelectorAll("#apps button")) button.ariaCurrent = button === app ? "page" : null;
  if (hasMoved) app?.scrollIntoView({ block: "nearest", inline: "center" });
  query.placeholder = pad ? "Search Google or enter an address" : app ? `Search ${app.textContent}` : "Search";
  setText(find("#search p"), pad ? "Loading…" : `Searching ${app?.textContent ?? ""}…`);
  find("#search nav").hidden = !links.length || (!player && !details);
  show("sections", links, (links) => {
    showSections(links);
    markSection(asked || learned.get(url));
  });
  show("rows", home || isAsked ? [] : rows, showRows);
  show("ask", isAsked ? rows[0] : null, (row) => {
    find("#ask h2").textContent = row?.title ?? "";
    find("#ask div").replaceChildren(...(row?.cards ?? []).map(choice));
  });
  if (player) showPlayer();
  if (details) showDetails(details);
  if (hasMoved) scrollTo(0, 0);
  // The page may still be too short for this.
  if (scrolledByHand) returnTo = null;
  if (returnTo !== null && !touchpad) {
    scrollTo(0, returnTo);
    if (root.scrollHeight - innerHeight >= returnTo || Date.now() - arrivedAt > 5000) returnTo = null;
  }
  layOut();
}

let failures = 0;
// The hour outside while there's no TV to control.
let outside;
const lost = {
  network: ["Can't reach Iris", "Is the computer awake, and is this phone on the same Wi-Fi? Reconnecting…", 2],
  503: ["The TV is starting", "This takes a few seconds.", 6.4],
  502: ["The TV isn't answering", "Go to its home screen to bring it back. If that doesn't help, restart Iris on the computer.", 2],
};
function fail(reason) {
  failures++;
  if (failures < 2 && reason !== 503) return;
  if (reason !== "network" && reason !== 503) reason = 502;
  const [title, text, hour] = lost[reason];
  setText(find("#lost h1"), title);
  setText(find("#lost p"), text);
  find("#lost button").hidden = reason !== 502;
  find("#lost").hidden = false;
  if (!outside && page) {
    returnTo = touchpad ? padScroll : scrollY;
    scrolledByHand = false;
  }
  outside = hour;
  body.classList.add("lost");
  closeTyping();
  for (const dialog of document.querySelectorAll("dialog[open]")) dialog.close();
  stopWaiting();
  layOut();
}

async function refresh() {
  if (document.hidden) return;
  const before = changes;
  const wasQuiet = !pending;
  const read = ++reads;
  const readAt = performance.now();
  let response;
  let latest;
  try {
    response = await readPage();
    if (!response) return;
    if (!response.ok) return fail(response.status);
    latest = await response.json();
  } catch {
    return fail("network");
  }
  failures = 0;
  if (outside) {
    outside = undefined;
    find("#lost").hidden = true;
    body.classList.remove("lost");
  }
  if (read < oldestRead) return;
  oldestRead = read;
  if (latest.home) homeUntil = 0;
  else if (Date.now() < homeUntil) return;
  showField(latest.field, readAt);
  showPage(latest, wasQuiet && !pending && before === changes);
}

let padScroll = 0;
function togglePad() {
  if (!touchpad) padScroll = scrollY;
  touchpad = !touchpad;
  isPadAutomatic = false;
  isPadUnwanted = !touchpad;
  showPage(page, null);
  scrollTo(0, touchpad ? 0 : padScroll);
}
find("#pad").addEventListener("click", togglePad);
find("#empty button").addEventListener("click", togglePad);
new IntersectionObserver(([{ isIntersecting }]) => body.classList.toggle("past", !isIntersecting && scrollY > 0)).observe(find("#play"));

// The TV scrolls along with the phone.
async function follow() {
  const cards = [...document.querySelectorAll("#rows section:not(.strip) .cards > button, #rows .strip .cards > button:first-child")];
  if (touchpad || !scrolledByHand || player || page?.details || find("dialog[open]") || !cards.length || find("#rows").hidden) return;
  // The TV shows what's in the middle of the phone. Towards either end of the page, that place moves to
  // the edge of the screen, so that the TV gets to the end too.
  const half = innerHeight / 2;
  const left = root.scrollHeight - innerHeight - scrollY;
  const line = clamp(scrollY, 0, half) + half - clamp(left, 0, half);
  // One card for each line of them.
  const starts = [];
  for (const card of cards) {
    const { top, bottom } = card.getBoundingClientRect();
    if (!starts.length || top >= starts.at(-1).bottom) starts.push({ id: card.dataset.card, top, bottom });
  }
  const index = Math.max(0, starts.findLastIndex(({ top }) => top <= line));
  const [current, next] = [starts[index], starts[index + 1]];
  const progress = clamp((line - current.top) / ((next?.top ?? current.bottom) - current.top), 0, 1);
  const command = { command: "scroll_to", card: current.id, next: next?.id, progress: Math.round(progress * 1000) / 1000 };
  const wanted = JSON.stringify(command);
  if (wanted === sentPlace) return;
  sentPlace = wanted;
  await send(command);
}

async function repeat(task, delay) {
  try { await task(); } catch {}
  setTimeout(repeat, delay, task, delay);
}
for (const name of ["touchmove", "wheel", "keydown"]) {
  addEventListener(name, ({ target }) => {
    if (!target.closest?.("#sky, #volume, #touchpad, #typing, dialog")) scrolledByHand = true;
  }, { passive: true });
}
// Without this, Safari doesn't show presses.
document.addEventListener("touchstart", () => {}, { passive: true });
document.addEventListener("visibilitychange", () => refresh().catch(() => {}));
addEventListener("online", () => refresh().catch(() => {}));
showHints();
startLandscape(() => ({
  page,
  player,
  outside,
  touchpad,
  isScrubbing: scrubbed !== null,
  position: player ? (scrubbed ?? positionNow()) : 0,
}));
repeat(refresh, 1000);
repeat(lookForTvs, 1000);
repeat(async () => { if (player?.seekable && !document.hidden) showPosition(); }, 250);
repeat(follow, 50);
repeat(() => movePointer(showDropdown), 30);
