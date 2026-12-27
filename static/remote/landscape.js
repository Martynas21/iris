// The landscape behind everything: where its hills and its sun go on each page.

import { drawIris, iris } from "./opening.js";
import { colorsAt, drawScene, hourInVideo } from "./scene.js";
import { body, clamp, find, isKnown, reducedMotion, root } from "./view.js";

const canvas = find("#scene");
// Tells what the TV shows, and how far the video is.
let look;
const home = find("#home");
home.style.setProperty("--count", Math.max(1, home.children.length));
let path;
let spot;
let area;
let sun = 34;
let height = 0;
let crests;
let openness = 0.6;
let progress = 0;
let size = 1;
let flare = 0;
export function layOut() {
  const { page, player, outside } = look();
  const top = (element) => element.getBoundingClientRect().top + scrollY;
  path = spot = undefined;
  if (outside) {
    const first = find("#lost").offsetTop;
    crests = [{ y: first - 90, rise: 26 }, { y: first - 54, rise: 18 }, { y: first - 22, rise: 10 }];
    sun = clamp(first * 0.09, 12, 34);
    area = { top: Math.max(sun * 1.5, first * 0.3), bottom: first - 60 };
    height = innerHeight;
  } else if (!page || page.home) {
    const names = [...home.children];
    const first = names.length ? top(names[0]) : innerHeight * 0.7;
    const rise = Math.min(16, (names[0]?.offsetHeight ?? 60) * 0.16);
    sun = clamp(first * 0.087, 14, 34);
    crests = [{ y: first - 76, rise: 26 }, { y: first - 36, rise: 20 }, ...names.map((name) => ({ y: top(name) + rise * 0.5, rise }))];
    area = { top: Math.max(sun * 3.4 + 8, first * 0.24), bottom: Math.max(sun * 1.5, first - 84) };
    height = Math.max(innerHeight, home.offsetHeight);
  } else if (player) {
    const box = find("#sky").getBoundingClientRect();
    const [width, horizon, above] = [box.width, box.bottom + scrollY, box.top + scrollY];
    const isAsked = body.classList.contains("asked");
    if (player.seekable && !isAsked) path = { left: 42, right: width - 42, top: horizon - Math.min(width * 0.33, box.height - 34), horizon: horizon + 10 };
    // A live video or an ad has no position, so the light just stands in the sky.
    spot = { x: width / 2, y: isAsked ? horizon - 4 : above + box.height * 0.45 };
    crests = [{ y: horizon, rise: 6 }, { y: horizon + 10, rise: 4 }, { y: horizon + 49, rise: 4 }];
    height = find("#player").offsetHeight;
    body.style.setProperty("--controls", `${top(find("#controls"))}px`);
  } else {
    const names = find("#apps").offsetTop;
    height = find("#where").offsetHeight + 24;
    crests = [{ y: names + 2, rise: 7 }, { y: names + 52, rise: 6 }, { y: height - 24, rise: 5, isUnlit: true }];
    area = { top: names * 0.5, bottom: names };
    sun = 12;
  }
  canvas.style.height = `${height}px`;
  draw();
}

let elapsed = 0;
let coloured;
function draw() {
  const { page, player, outside, position, isScrubbing } = look();
  const isStill = reducedMotion.matches;
  const now = new Date();
  const actual = now.getHours() + now.getMinutes() / 60;
  const target = player?.duration ? position / player.duration : 0;
  progress = isStill || isScrubbing ? target : progress + (target - progress) * 0.18;
  const wanted = player ? Number(!player.paused) : 0.8;
  openness = isStill ? wanted : openness + (wanted - openness) * 0.12;
  flare *= 0.9;
  const wantedSize = isScrubbing ? 1.5 : 1 + 0.6 * flare;
  size = isStill ? wantedSize : size + (wantedSize - size) * 0.25;
  const hour = outside ?? (player?.seekable ? hourInVideo(progress) : actual);
  if (coloured === undefined || Math.abs(hour - coloured) > 0.02) {
    const colors = colorsAt(hour, body.dataset.theme);
    for (const name of ["ground", "raised", "glow"]) root.style.setProperty(`--${name}`, colors[name]);
    root.style.setProperty("--level-color", colors.level);
    find('meta[name="theme-color"]').content = colors.top;
    coloured = hour;
  }
  if (!iris.hidden) drawIris(actual, elapsed);
  if (!canvas.offsetHeight) return;
  const isBig = Boolean(outside) || !page || page.home;
  drawScene(canvas, {
    theme: body.dataset.theme,
    hour,
    elapsed: isStill ? 0 : elapsed,
    crests,
    path,
    spot,
    area,
    // Until someone has dragged the sun, it shows that it can move.
    progress: clamp(progress + (path && !isStill && !isScrubbing && !isKnown("sun") ? 0.035 * nudge(elapsed) : 0), 0, 1),
    radius: isBig || !player ? sun : 13 * size,
    open: openness,
    strength: player && !player.seekable && !outside ? 0.75 : 1,
    reach: player && !outside ? 1.25 : 1.9,
    farLuminance: isBig || player ? 0.115 : 0.06,
    isBehind: Boolean(player) && !outside && body.classList.contains("asked"),
    depth: isBig ? 90 : player ? 14 : 0,
  });
}
// There and back within the first second of every seven.
function nudge(elapsed) {
  const at = (elapsed % 7000) / 1100;
  return at < 1 ? Math.sin(at * Math.PI) ** 2 : 0;
}
let lastFrame = 0;
function animate(now) {
  requestAnimationFrame(animate);
  const { outside, touchpad, isScrubbing } = look();
  if (reducedMotion.matches ? iris.hidden : !isScrubbing && iris.hidden && now - lastFrame < 32) return;
  elapsed += Math.min(100, now - lastFrame);
  lastFrame = now;
  if (!iris.hidden || (scrollY < height && !(touchpad && !outside))) draw();
}

export function startLandscape(lookAtTv) {
  look = lookAtTv;
  layOut();
  requestAnimationFrame(animate);
  new ResizeObserver(layOut).observe(body);
  addEventListener("resize", layOut);
}

// How far the sun travels during a video, in pixels. Nothing if there's no video to move through.
export const pathWidth = () => path && path.right - path.left;

// Shows that the sun can be picked up.
export const flash = () => { flare = 1; };
