// The player: what's playing, and the slider to move through it.

import { find, show, showActions, showImage, showMenus } from "./view.js";

const LEAVE_FULL_SCREEN = "M9 4v5H4M15 4v5h5M9 20v-5H4M15 20v-5h5";
const FILL_SCREEN = "M4 9V4h5M20 9V4h-5M4 15v5h5M20 15v5h-5";

const scrub = find("#position");
// The drag or seek that keeps the slider where it is, whatever the TV says.
let hold;
const time = (seconds) => {
  const whole = Math.max(0, Math.round(seconds));
  const parts = [Math.floor(whole / 60) % 60, whole % 60].map((part) => String(part).padStart(2, "0"));
  const hours = Math.floor(whole / 3600);
  return hours ? `${hours}:${parts.join(":")}` : `${Number(parts[0])}:${parts[1]}`;
};

function showTimes() {
  const [now, end] = find("#times").children;
  now.textContent = time(scrub.value);
  scrub.style.setProperty("--played", `${(scrub.value / scrub.max) * 100 || 0}%`);
  end.textContent = time(scrub.max);
  scrub.setAttribute("aria-valuetext", time(scrub.value));
}

scrub.addEventListener("input", () => {
  hold = {};
  showTimes();
});

// If the slider ends up where it was, this is all that happens.
for (const name of ["pointerup", "pointercancel"]) scrub.addEventListener(name, () => { hold = undefined; });

// Calls `seek` with a time in seconds once the slider is let go.
export function onSeek(seek) {
  scrub.addEventListener("change", async () => {
    // Until the video has moved, its old position would pull the slider back.
    const own = {};
    hold = own;
    await seek(Number(scrub.value));
    if (hold === own) hold = undefined;
  });
}

export function showPlayer(player) {
  const box = find("#player");
  find("h1", box).textContent = player.title;
  showImage(box, player.image);
  const known = new Map(player.actions.map((action) => [action.id, action]));
  const subtitle = find("#subtitle");
  subtitle.textContent = player.subtitle;
  const linked = known.has("channel") && player.subtitle !== "Ad";
  subtitle.disabled = !linked;
  if (linked) Object.assign(subtitle.dataset, { command: "select", card: "channel" });
  else { delete subtitle.dataset.command; delete subtitle.dataset.card; }
  find("#scrub").hidden = !player.seekable;
  find("#play").toggleAttribute("data-paused", player.paused);
  find("#play").ariaLabel = player.paused ? "Play" : "Pause";
  find("#mute").setAttribute("aria-pressed", player.muted);
  find("#fill").ariaLabel = known.get("fill")?.title ?? "";
  find("#fill path").setAttribute("d", known.get("fill")?.title === "Show the page" ? LEAVE_FULL_SCREEN : FILL_SCREEN);
  if (!hold) {
    scrub.max = Math.round(player.duration);
    scrub.value = Math.round(player.position);
    showTimes();
  }
  show("playerActions", player.actions.filter(({ id }) => !["next", "channel", "fill"].includes(id)), (actions) => showActions(box, actions));
  show("playerMenus", player.menus, (menus) => showMenus(box, menus));
}
