// The TVs that Iris can show its page on without a cable.

import { make } from "./view.js";

// Finding a TV takes a few seconds.
const PATIENCE = 6000;

const titles = {
  connecting: (tv) => `Connecting to ${tv}…`,
  on: (tv) => `Playing on ${tv}`,
  lost: (tv) => `Lost ${tv}`,
  failed: (tv) => `Couldn't connect to ${tv}`,
};
const hints = {
  connecting: "The TV may ask whether to allow this.",
  lost: "The video is paused.",
  failed: "Is the TV on? It may have asked whether to allow this.",
};
const NOT_FOUND = "No TVs found. Is the TV on, and on the same Wi-Fi as the computer? It also needs Google Cast.";

export const titleOf = (cast) => (cast ? titles[cast.state](cast.tv) : "Play on a TV");

function button(title, command, data) {
  const button = make("button", title);
  Object.assign(button.dataset, { command, ...data });
  return button;
}

// What the sheet shows, after looking for TVs for some time.
export function tvSection(cast, found, lookedFor) {
  const isMissing = cast?.state === "lost" || cast?.state === "failed";
  // The one that was chosen can be tried again, even if it isn't found right now.
  const others = found.filter((tv) => tv !== cast?.tv);
  const names = isMissing ? [cast.tv, ...others] : others;
  const hint = cast ? hints[cast.state] : names.length ? "" : lookedFor < PATIENCE ? "Looking for TVs…" : NOT_FOUND;
  const buttons = names.map((tv) => button(isMissing && tv === cast.tv ? `Try ${tv} again` : tv, "cast", { tv }));
  if (cast) buttons.unshift(button({ connecting: "Cancel", on: "Stop casting" }[cast.state] ?? "Forget it", "stop_casting"));
  const section = make("section", "", "tvs");
  section.append(make("h2", titleOf(cast)));
  if (hint) section.append(make("p", hint));
  if (buttons.length) {
    const pills = make("div", "", "pills");
    pills.append(...buttons);
    section.append(pills);
  }
  return section;
}
