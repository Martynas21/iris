// Draws the phone's part of the TV's landscape: the same sun or moon, drawn as an iris, over the same
// hills or sea. On a video the sun is the position: it rises at the start and sets at the end.

import { lightAt, paletteAt } from "/tv/day.js";

const TAU = Math.PI * 2;
const MAX_SCALE = 3;
const OPENING_PUPIL = 48;
// The phone is often used in a dark room, and white text is 4.5:1 against 0.18, so nothing but the
// light itself gets brighter than this.
const SKY_LUMINANCE = [0.09, 0.13, 0.17];
const GROUND_LUMINANCE = 0.011;
// A video starts just after sunrise and ends as the sun sets.
const FIRST_HOUR = 6.2;
const LAST_HOUR = 20.1;

const clamp = (value, low = 0, high = 1) => Math.min(high, Math.max(low, value));
const smoothstep = (from, to, value) => {
  const k = clamp((value - from) / (to - from));
  return k * k * (3 - 2 * k);
};
const mix = (from, to, amount) => from.map((value, i) => value + (to[i] - value) * amount);
const channels = (hex) => [1, 3, 5].map((i) => parseInt(hex.slice(i, i + 2), 16));
const css = (color, opacity = 1) => `rgb(${color.map(Math.round).join(" ")} / ${opacity})`;

function luminance(color) {
  const [r, g, b] = color.map((value) => (value / 255) ** 2.2);
  return 0.2126 * r + 0.7152 * g + 0.0722 * b;
}

// The same colour, darkened to at most this luminance. Pale colours would turn grey, so what they lose
// in light they gain in saturation.
function dim(color, limit, boost = 1.1) {
  const factor = Math.min(1, (limit / luminance(color)) ** (1 / 2.2));
  const dark = color.map((value) => value * factor);
  const grey = (dark[0] + dark[1] + dark[2]) / 3;
  return dark.map((value) => clamp(grey + (value - grey) * (1 + boost * (1 - factor)), 0, 255));
}

function generate(seed, count, make) {
  const next = () => {
    seed = (seed + 0x6d2b79f5) | 0;
    let t = Math.imul(seed ^ (seed >>> 15), 1 | seed);
    t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
  return Array.from({ length: count }, (_, i) => make(next, i));
}

const fibres = generate(11, 420, (next, i) => ({
  turn: i / 420 + (next() - 0.5) * 0.01,
  bend: (next() - 0.5) * 0.2,
  end: 0.45 + next() * 0.55,
  light: next(),
  wave: next() * TAU,
}));
const stars = generate(8, 90, (next) => ({ x: next(), y: next(), size: 0.4 + next() * 0.8, light: 0.2 + next() * 0.7 }));
const ripples = generate(21, 90, (next) => ({ x: next(), y: next(), size: next(), wave: next() * TAU }));
const clouds = generate(41, 6, (next, i) => ({
  // Spread out, so that there's always one in sight.
  x: (i + next() * 0.7) / 6,
  y: 0.12 + next() * 0.5,
  size: 0.7 + next() * 0.7,
  speed: 0.7 + next() * 0.6,
  puffs: Array.from({ length: 5 }, () => ({ x: next() - 0.5, y: next() - 0.5, size: 0.5 + next() * 0.5 })),
}));
const ridges = Array.from({ length: 12 }, (_, i) =>
  generate(52 + i, 5, (next, n) => ({
    frequency: (n + 1) * (0.55 + next() * 0.6),
    offset: next() * TAU,
    amplitude: 1 / (n + 1) ** 1.5,
  })),
);

export const hourInVideo = (progress) => FIRST_HOUR + clamp(progress) * (LAST_HOUR - FIRST_HOUR);

// The nearest land or water takes some of its colour from the sky above it.
const nearest = ({ sky, near, water }, theme) =>
  theme === "sea" ? channels(water[1]) : mix(near, channels(sky[0]), 0.4);

// The colours for the page around the scene.
export function colorsAt(hour, theme) {
  const palette = paletteAt(hour);
  const { sky, glow } = palette;
  const near = nearest(palette, theme);
  return {
    ground: css(dim(near, GROUND_LUMINANCE, 0)),
    raised: css(dim(mix(near, channels(sky[1]), 0.3), 0.036, 0)),
    glow,
    level: css(dim(channels(sky[1]), 0.11)),
    top: css(dim(channels(sky[0]), SKY_LUMINANCE[0])),
  };
}

// Where the sun is on its path, from 0 to 1. The path is an arc of a circle that starts and ends on the horizon.
export function pointOnPath({ left, right, top, horizon }, progress) {
  const half = (right - left) / 2;
  const rise = horizon - top;
  const radius = (half ** 2 + rise ** 2) / (2 * rise);
  const x = (progress * 2 - 1) * half;
  return { x: left + half + x, y: top + radius - Math.sqrt(radius ** 2 - x ** 2) };
}

function drawSky({ c, width, palette, horizon }) {
  const gradient = c.createLinearGradient(0, 0, 0, horizon);
  const [top, middle, low] = palette.sky.map(channels);
  // Pale yellow under blue turns khaki when it's dark, so unless the horizon is glowing it keeps more of the blue.
  const cool = 0.75 * (1 - smoothstep(50, 150, low[0] - low[2]));
  // A smooth curve through the three colours. Straight steps between them would show a crease in the middle.
  const between = (values, at) => {
    const bend = 2 * values[1] - (values[0] + values[2]) / 2;
    return values[0] * (1 - at) ** 2 + 2 * bend * at * (1 - at) + values[2] * at ** 2;
  };
  const colors = [top, middle, mix(low, middle, cool)].map((color, i) => dim(color, SKY_LUMINANCE[i]));
  for (let i = 0; i <= 10; i++) gradient.addColorStop(i / 10, css([0, 1, 2].map((n) => clamp(between(colors.map((color) => color[n]), i / 10), 0, 255))));
  c.fillStyle = gradient;
  c.fillRect(0, 0, width, horizon + 60);
}

function drawStars({ c, width, palette, horizon, elapsed }) {
  if (!palette.stars) return;
  c.fillStyle = "#fff";
  for (const [i, { x, y, size, light }] of stars.entries()) {
    const twinkle = 0.7 + 0.3 * Math.sin(elapsed / (700 + (i % 7) * 190) + i * 2.4);
    c.globalAlpha = light * palette.stars * 0.8 * twinkle;
    c.beginPath();
    c.arc(x * width, y * horizon, size, 0, TAU);
    c.fill();
  }
  c.globalAlpha = 1;
}

// An ellipse that fades out towards its edge.
function drawSoft(c, x, y, radiusX, radiusY, color, opacity) {
  c.save();
  c.translate(x, y);
  c.scale(radiusX, radiusY);
  const gradient = c.createRadialGradient(0, 0, 0, 0, 0, 1);
  gradient.addColorStop(0, css(color, opacity));
  gradient.addColorStop(0.5, css(color, opacity * 0.45));
  gradient.addColorStop(1, css(color, 0));
  c.fillStyle = gradient;
  c.fillRect(-1, -1, 2, 2);
  c.restore();
}

// Clouds drift across, and are never brighter than the sky may be, because there's text on them.
function drawClouds({ c, width, palette, horizon, elapsed }) {
  // The sky's own colour, only paler. A dimmed white would look like smoke.
  const sky = channels(palette.sky[1]);
  const color = dim(mix(dim(sky, SKY_LUMINANCE[1]), mix(palette.cloud, sky, 0.6), 0.36), SKY_LUMINANCE[2], 0.45);
  const across = Math.max(width, 320);
  const high = Math.min(horizon, across) * 0.075;
  for (const { x, y, size, speed, puffs } of clouds) {
    // Wide enough for the largest cloud to be out of sight when it starts again.
    const centre = (((x + (elapsed * speed) / 150_000) % 1) * 1.9 - 0.45) * width;
    for (const puff of puffs) {
      const [wide, tall] = [size * puff.size * across * 0.24, size * puff.size * high];
      drawSoft(c, centre + puff.x * size * across * 0.32, y * horizon + puff.y * high * 0.9, wide, tall, color, 0.6 - 0.25 * palette.stars);
    }
  }
}

// One every now and then, at night.
function drawShootingStar({ c, width, horizon, elapsed }) {
  const [every, wait, duration] = [11_000, 3500, 800];
  const progress = ((elapsed % every) - wait) / duration;
  if (progress < 0 || progress > 1) return;
  const count = Math.floor(elapsed / every);
  const x = width * (0.5 + ((count * 0.37) % 0.45) - progress * 0.3);
  const y = horizon * (0.12 + ((count * 0.23) % 0.3) + progress * 0.2);
  const [tailX, tailY] = [x + width * 0.13, y - horizon * 0.087];
  const gradient = c.createLinearGradient(x, y, tailX, tailY);
  gradient.addColorStop(0, css([255, 255, 255], Math.sin(progress * Math.PI) * 0.9));
  gradient.addColorStop(1, css([255, 255, 255], 0));
  c.strokeStyle = gradient;
  c.lineCap = "round";
  c.lineWidth = 1.5;
  c.beginPath();
  c.moveTo(x, y);
  c.lineTo(tailX, tailY);
  c.stroke();
}

// A small flock by day. It crosses in half a minute, and is out of sight for as long.
function drawBirds({ c, width, palette, horizon, path, elapsed }) {
  const across = ((elapsed + 12_000) % 60_000) / 30_000;
  const opacity = 1 - palette.stars * 2;
  if (across > 1 || opacity <= 0) return;
  // On a phone on its side, the controls are next to the path.
  const end = path ? path.right + path.left : width;
  c.save();
  c.beginPath();
  c.rect(0, 0, end, horizon);
  c.clip();
  c.globalAlpha = opacity * 0.8;
  c.strokeStyle = css(dim(palette.near, GROUND_LUMINANCE));
  c.lineCap = c.lineJoin = "round";
  c.lineWidth = 1.5;
  for (let i = 0; i < 7; i++) {
    const row = Math.ceil(i / 2);
    const side = i % 2 ? 1 : -1;
    const x = -20 + across * (end + 90) - row * 11 - (i % 3) * 2;
    const y = horizon * (0.62 - across * 0.22) + side * row * 5 + 2.5 * Math.sin(elapsed / 1300 + i);
    const flap = Math.sin(elapsed / 150 + i * 0.9) * 2.8;
    c.beginPath();
    c.moveTo(x - 5, y - flap);
    c.quadraticCurveTo(x - 2, y - flap * 0.7 - 1, x, y);
    c.quadraticCurveTo(x + 2, y - flap * 0.7 - 1, x + 5, y - flap);
    c.stroke();
  }
  c.restore();
}

function drawPath({ c, path, progress, glow }) {
  const line = (from, to) => {
    c.beginPath();
    for (let i = 0; i <= 60; i++) {
      const { x, y } = pointOnPath(path, from + ((to - from) * i) / 60);
      c.lineTo(x, y);
    }
    c.stroke();
  };
  c.lineCap = "round";
  c.lineWidth = 2;
  c.strokeStyle = css([255, 255, 255], 0.28);
  line(progress, 1);
  c.lineWidth = 3;
  c.strokeStyle = css(glow);
  line(0, progress);
}

function drawGlow({ c, width, height, glow }, { x, y, radius, strength }) {
  const reach = radius * 9;
  const gradient = c.createRadialGradient(x, y, 0, x, y, reach);
  for (let i = 0; i <= 8; i++) gradient.addColorStop(i / 8, css(glow, 0.34 * strength * (1 - i / 8) ** 2));
  c.fillStyle = gradient;
  c.fillRect(0, 0, width, height);
}

// open goes from 0, a small still light, to 1, the iris at its widest.
function drawIris({ c, glow, palette, elapsed }, { x, y, radius, open, strength, reach, isHollow }) {
  const [main, bright, deep] = palette.rays.map(channels);
  const span = radius * (0.4 + reach * open);
  c.lineCap = "round";
  for (const [i, fibre] of fibres.entries()) {
    const angle = fibre.turn * TAU + (i % 2 ? elapsed : -elapsed) / 60_000;
    const sway = fibre.bend + 0.03 * Math.sin(elapsed / 2600 + fibre.wave);
    // As on the TV, every other fibre is short and strong, and the rest are long and fine.
    const isInner = i % 2 === 0;
    const end = radius + span * (isInner ? 0.16 + 0.3 * fibre.light : fibre.end);
    const at = (turn, distance) => [x + Math.cos(turn) * distance, y + Math.sin(turn) * distance];
    c.globalAlpha = strength * (isInner ? 0.65 : 0.14 + 0.34 * fibre.light);
    c.strokeStyle = css(isInner ? (i % 4 ? main : deep) : i % 3 ? main : bright);
    c.lineWidth = Math.max(0.5, Math.min(radius, 60) * 0.036 * (0.5 + fibre.light));
    c.beginPath();
    c.moveTo(...at(angle, Math.max(radius * 0.9, radius - 3)));
    c.quadraticCurveTo(...at(angle + sway, (radius + end) / 2), ...at(angle + sway * 0.4, end));
    c.stroke();
  }
  c.globalAlpha = Math.min(1, strength * 1.5);
  if (isHollow) {
    c.globalAlpha = 1;
    return;
  }
  c.fillStyle = css(glow);
  c.beginPath();
  c.arc(x, y, radius, 0, TAU);
  c.fill();
  c.globalAlpha = 1;
}

const heightOf = (ridge, position) =>
  ridge.reduce((sum, wave) => sum + wave.amplitude * Math.sin(position * wave.frequency + wave.offset), 0);

// Each layer starts at one of `crests` and covers everything below. The last one is the page's own colour.
function drawLayers(view) {
  const { c, width, height, theme, palette, crests, elapsed, light, glow, farLuminance } = view;
  const isSea = theme === "sea";
  const far = isSea ? channels(palette.water[0]) : palette.far;
  const near = nearest(palette, theme);
  const ground = dim(near, GROUND_LUMINANCE, 0);
  crests.forEach(({ y, rise, isUnlit }, i) => {
    const closeness = i / (crests.length - 1);
    const color = closeness === 1 ? ground : dim(mix(far, near, closeness * 0.85), farLuminance * (GROUND_LUMINANCE / farLuminance) ** closeness, 0.4);
    const wave = isSea ? Math.min(rise, 2.5) : rise;
    const drift = isSea ? elapsed / (2600 + i * 500) : 0;
    const crest = new Path2D();
    for (let x = 0; x <= width + 4; x += 4) {
      const position = (x / width) * TAU * (isSea ? 2.4 : 0.55);
      crest.lineTo(x, y - wave * heightOf(ridges[i % ridges.length], position + drift));
    }
    const hill = new Path2D(crest);
    hill.lineTo(width + 4, height);
    hill.lineTo(0, height);
    hill.closePath();
    const next = crests[i + 1];
    if (next && !isSea) {
      // Mist gathers where a hill meets the one in front of it.
      const mist = c.createLinearGradient(0, y - rise, 0, next.y + next.rise);
      mist.addColorStop(0, css(color));
      mist.addColorStop(0.3, css(color));
      mist.addColorStop(1, css(dim(mix(color, far, 0.55), luminance(color) + 0.03, 0)));
      c.fillStyle = mist;
    } else c.fillStyle = css(color);
    c.fill(hill);

    // More of it drifts along the slopes. The next hill covers its lower half.
    if (next && !isSea && next.rise >= 14 && i < 3) {
      const fog = dim(mix(color, far, 0.7), luminance(color) + 0.045, 0);
      for (let n = 0; n < 2; n++) {
        const along = (elapsed * (i % 2 ? 1 : -1)) / (70_000 + i * 16_000);
        const position = (((n / 2 + i * 0.23 + along) % 1) + 1) % 1;
        drawSoft(c, (position * 2 - 0.5) * width, next.y - next.rise * 0.4, width * 0.42, 22, fog, 0.75);
      }
    }

    // The light falls on the land under it, less on every nearer hill.
    const lit = light.strength * (0.35 + 0.65 * light.open) * 0.62 ** i;
    const wide = 70 + light.radius * 4 + i * 26;
    const wash = c.createRadialGradient(light.x, y, 0, light.x, y, wide);
    wash.addColorStop(0, css(glow, 0.26 * lit));
    wash.addColorStop(0.4, css(glow, 0.1 * lit));
    wash.addColorStop(1, css(glow, 0));
    c.save();
    if (isUnlit) c.globalAlpha = 0;
    c.clip(hill);
    c.fillStyle = wash;
    c.transform(1, 0, 0, 0.42, 0, y * 0.58);
    c.fillRect(light.x - wide, y - wide, wide * 2, wide * 2);
    c.restore();
    const edge = c.createLinearGradient(light.x - wide, 0, light.x + wide, 0);
    for (let n = 0; n <= 8; n++) edge.addColorStop(n / 8, css(glow, 0.75 * lit * Math.sin((n / 8) * Math.PI) ** 3));
    c.strokeStyle = edge;
    c.lineWidth = 1.25;
    c.stroke(crest);
  });
}

function drawReflection({ c, width, glow, elapsed, horizon, light, depth }) {
  c.strokeStyle = css(glow);
  c.lineCap = "round";
  for (const { x, y, size, wave } of ripples) {
    const down = y ** 1.4;
    const spread = light.radius * (0.6 + down * 2.4);
    const centre = light.x + (x - 0.5) * 2 * spread + Math.sin(elapsed / 2400 + wave) * 4;
    const length = 3 + down * 16 * size;
    c.globalAlpha = 0.5 * light.strength * (1 - down * 0.75) * (0.6 + 0.4 * Math.sin(elapsed / 1400 + wave * 2));
    c.lineWidth = 0.8 + down * 1.2;
    c.beginPath();
    c.moveTo(clamp(centre - length, 0, width), horizon + 3 + down * depth);
    c.lineTo(clamp(centre + length, 0, width), horizon + 3 + down * depth);
    c.stroke();
  }
  c.globalAlpha = 1;
}

function prepare(canvas) {
  const [width, height] = [canvas.clientWidth, canvas.clientHeight];
  const scale = Math.min(devicePixelRatio || 1, MAX_SCALE);
  const [pixelWidth, pixelHeight] = [Math.round(width * scale), Math.round(height * scale)];
  if (canvas.width !== pixelWidth || canvas.height !== pixelHeight) Object.assign(canvas, { width: pixelWidth, height: pixelHeight });
  const c = canvas.getContext("2d");
  c.setTransform(scale, 0, 0, scale, 0, 0);
  return { c, width, height };
}

// The change from the home page to an app. The pupil grows from the finger until everything is black, waits
// with the iris around it, and then widens as a window onto the app. closing and opening go from 0 to 1.
export function drawOpening(canvas, { hour, elapsed, x, y, closing, opening }) {
  const { c, width, height } = prepare(canvas);
  if (!width) return;
  c.clearRect(0, 0, width, height);
  const palette = paletteAt(hour);
  const centre = { x: width / 2, y: height * 0.42 };
  const pupil = OPENING_PUPIL * (1 + 0.04 * Math.sin(elapsed / 700));
  const farthest = Math.hypot(width, height);
  const drawAround = (at, radius, span, strength) =>
    drawIris({ c, palette, elapsed }, { ...at, radius, open: 1, reach: span / radius - 0.4, strength, isHollow: true });
  const fillDisc = (at, radius) => {
    c.beginPath();
    c.arc(at.x, at.y, radius, 0, TAU);
    c.fill();
  };
  c.fillStyle = "#000";
  if (!opening) {
    const radius = Math.max(1, farthest * closing ** 2);
    if (closing < 1) {
      fillDisc({ x, y }, radius);
      drawAround({ x, y }, radius, Math.min(120, 24 + radius * 0.7), 1);
    } else c.fillRect(0, 0, width, height);
    const settled = smoothstep(0.55, 1, closing);
    if (settled) drawAround(centre, pupil, 52 * settled, settled);
    return;
  }
  const radius = pupil + farthest * 0.62 * opening ** 2;
  c.fillRect(0, 0, width, height);
  c.globalCompositeOperation = "destination-out";
  fillDisc(centre, radius);
  c.globalCompositeOperation = "source-over";
  drawAround(centre, radius, 52 + 160 * opening, 1 - smoothstep(0.5, 1, opening));
}

// With `path`, the light is at `progress` on it, and with `spot` it's there. Otherwise it's where the TV's own
// sky has it, in `area`, but never quite out of sight. `depth` is how far down the sea's
// reflection goes. When the light is behind the hills, only its glow shows.
export function drawScene(canvas, { theme, hour, elapsed, crests, path, spot, area, progress, radius, open, strength = 1, reach = 1.9, isBehind = false, farLuminance = 0.115, depth = 0 }) {
  const { c, width, height } = prepare(canvas);
  if (!width || !height) return;
  const palette = paletteAt(hour);
  const horizon = crests[0].y;
  const view = { c, width, height, theme, elapsed, crests, path, progress, horizon, palette, farLuminance, depth, glow: channels(palette.glow) };
  let light;
  // It breathes slowly, like the TV's.
  radius *= 1 + 0.03 * Math.sin(elapsed / 1900);
  if (path || spot) light = { ...(path ? pointOnPath(path, progress) : spot), radius, open, strength, reach };
  else {
    const real = lightAt(hour);
    light = {
      x: width * real.x,
      y: area.top + (area.bottom - area.top) * (1 - Math.max(0, real.height)),
      radius: radius * (real.isSun ? 1 : 0.8),
      open,
      strength: strength * Math.max(0.6, real.strength),
      reach,
    };
  }
  view.light = light;
  c.globalCompositeOperation = "source-over";
  drawSky(view);
  drawStars(view);
  drawClouds(view);
  if (palette.stars > 0.5) drawShootingStar(view);
  else drawBirds(view);
  if (path) drawPath(view);
  drawGlow(view, light);
  if (!isBehind) drawIris(view, light);
  drawLayers(view);
  if (theme === "sea" && depth) drawReflection(view);
}
