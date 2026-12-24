// Draws the landscape behind the TV home page.

import { lightAt, paletteAt, textSide } from "./day.js";

const TAU = Math.PI * 2;
const MAX_SCALE = 1.5;
// Colours behind the text are darkened to at most this luminance. White text is 3:1 against 0.3, and
// clouds and the light's glow come on top.
const SHADED_LUMINANCE = 0.21;
// Ridges are a little darker, so they stand out against the shaded sky.
const SHADED_RIDGE_LUMINANCE = 0.17;
// The shading is even across this much of the width, then fades towards the other side.
const SHADED_WIDTH = 0.42;
// Before and after the text changes sides, the shading takes this long to follow, in minutes.
const SHADE_MINUTES = 40;

// The same numbers every time, so the landscape never changes shape.
function random(seed) {
  return () => {
    seed = (seed + 0x6d2b79f5) | 0;
    let t = Math.imul(seed ^ (seed >>> 15), 1 | seed);
    t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}

function generate(seed, count, make) {
  const next = random(seed);
  return Array.from({ length: count }, (_, i) => make(next, i));
}

const stars = generate(8, 170, (next) => ({
  x: next(),
  y: next() * 0.6,
  radius: 0.0007 + next() * 0.0013,
  opacity: 0.2 + next() * 0.7,
}));
const clouds = generate(41, 9, (next) => ({
  x: next(),
  y: 0.1 + next() * 0.36,
  size: 0.6 + next() * 0.9,
  speed: 0.6 + next() * 0.8,
  puffs: Array.from({ length: 7 }, () => ({ x: next() - 0.5, y: next() - 0.5, size: 0.4 + next() * 0.6 })),
}));
// Each ridge line is a sum of waves.
const ridges = Array.from({ length: 7 }, (_, i) =>
  generate(30 + i, 7, (next, n) => ({
    frequency: (n + 1) * (0.7 + next() * 0.8),
    offset: next() * TAU,
    amplitude: 1 / (n + 1) ** 1.25,
  })),
);
const fibres = generate(11, 1500, (next, i) => ({
  turn: i / 1500 + (next() - 0.5) * 0.003,
  bend: (next() - 0.5) * 0.11,
  end: 0.5 + next() * 0.48,
  hue: next(),
  light: next(),
  width: 0.5 + next() * 1.8,
  wave: next() * TAU,
}));
const ripples = generate(21, 420, (next) => ({ x: next(), y: next(), size: next(), wave: next() * TAU }));

const clamp = (value, low = 0, high = 1) => Math.min(high, Math.max(low, value));
const mix = (from, to, amount) => from.map((value, i) => Math.round(value + (to[i] - value) * amount));
const rgb = (color, opacity = 1) => `rgba(${color.join()},${opacity})`;
const channels = (hex) => [1, 3, 5].map((i) => parseInt(hex.slice(i, i + 2), 16));

function ridgeHeight(ridge, position) {
  return ridge.reduce((sum, wave) => sum + wave.amplitude * Math.sin(position * wave.frequency + wave.offset), 0);
}

function luminance(color) {
  const [r, g, b] = color.map((value) => (value / 255) ** 2.2);
  return 0.2126 * r + 0.7152 * g + 0.0722 * b;
}

// Eases from 1 at `from` to 0 at `to`.
function easeOut(from, to, value) {
  const k = 1 - clamp((value - from) / (to - from));
  return k * k * (3 - 2 * k);
}

// 1 while the text is on this side, fading to 0 within SHADE_MINUTES before and after.
function sideShade(side, hour) {
  for (let minutes = 0; minutes < SHADE_MINUTES; minutes++) {
    const isNear = [minutes, -minutes].some((shift) => textSide((hour + shift / 60 + 24) % 24) === side);
    if (isNear) return 1 - minutes / SHADE_MINUTES;
  }
  return 0;
}

// How much of the shading applies at x, a fraction of the width: 0 for none, 1 for all of it.
function shadeAt({ leftShade, rightShade }, x) {
  return Math.max(leftShade * easeOut(SHADED_WIDTH, 1, x), rightShade * easeOut(SHADED_WIDTH, 1, 1 - x));
}

// Multiplies red, green and blue so that a pale colour is dark enough for white text.
// Slightly blue, like shadows outdoors. amount goes from 0 to 1.
function shading(color, amount = 1, limit = SHADED_LUMINANCE) {
  const depth = 1 - clamp((limit / luminance(color)) ** (1 / 2.2));
  return [1.15, 1, 0.8].map((tint) => 1 - depth * tint * amount);
}

// Applies shadeAt across the width as a gradient of colours.
function acrossWidth(view, colorAt) {
  const gradient = view.c.createLinearGradient(0, 0, view.width, 0);
  for (let i = 0; i <= 20; i++) gradient.addColorStop(i / 20, colorAt(shadeAt(view, i / 20)));
  return gradient;
}

// Fills the whole canvas with colours from top to bottom, darker on the text's side.
// The light and its reflection are drawn on top, so they stay bright.
function drawBackdrop(view, stops) {
  const { c, width, height } = view;
  const fill = (style, operation) => {
    c.globalCompositeOperation = operation;
    c.fillStyle = style;
    c.fillRect(0, 0, width, height);
  };
  const fromTop = (colorOf) => {
    const gradient = c.createLinearGradient(0, 0, 0, height);
    for (const stop of stops) gradient.addColorStop(stop.position, rgb(colorOf(stop)));
    return gradient;
  };
  const darken = (color) => shading(color).map((factor, i) => Math.round(color[i] * factor));
  // The dark version goes first and is thinned out towards the light, then the pale one goes behind it.
  fill(fromTop(({ color, shaded = color }) => darken(shaded)), "copy");
  fill(acrossWidth(view, (amount) => rgb([0, 0, 0], amount)), "destination-in");
  fill(fromTop(({ color }) => color), "destination-over");
  c.globalCompositeOperation = "source-over";
}

function drawDisc({ c }, x, y, radius) {
  c.beginPath();
  c.arc(x, y, radius, 0, TAU);
  c.fill();
}

// An ellipse that fades out towards its edge.
function drawSoft({ c }, x, y, radiusX, radiusY, color, opacity) {
  c.save();
  c.translate(x, y);
  c.scale(radiusX, radiusY);
  const gradient = c.createRadialGradient(0, 0, 0, 0, 0, 1);
  gradient.addColorStop(0, rgb(color, opacity));
  gradient.addColorStop(1, rgb(color, 0));
  c.fillStyle = gradient;
  c.fillRect(-1, -1, 2, 2);
  c.restore();
}

// The stops for a sky that ends at this height. Its shaded horizon takes on some of the colour
// above it, because pale yellows and pinks turn grey when they're darkened.
function skyStops({ sky }, bottom) {
  const [top, middle, horizon] = sky.map(channels);
  return [
    { position: 0, color: top },
    { position: bottom / 2, color: middle },
    { position: bottom, color: horizon, shaded: mix(horizon, middle, 0.85) },
  ];
}

function drawStars(view) {
  const { c, width, height, palette } = view;
  if (!palette.stars) return;
  for (const { x, y, radius, opacity } of stars) {
    c.fillStyle = rgb([255, 255, 255], opacity * palette.stars);
    drawDisc(view, x * width, y * height, radius * height);
  }
}

// The light's own colour near it, turning into the colour of the pale sky further out.
function drawGlow({ c, width, height, palette, light, lightX, lightY }, radius, opacity) {
  const [inner, outer] = [channels(palette.glow), channels(palette.sky[2])];
  const gradient = c.createRadialGradient(lightX, lightY, 0, lightX, lightY, radius);
  for (let i = 0; i <= 10; i++) {
    const distance = i / 10;
    const strength = opacity * light.strength * (1 - distance) ** 2;
    gradient.addColorStop(distance, rgb(mix(inner, outer, Math.min(1, distance * 1.6)), strength));
  }
  c.fillStyle = gradient;
  c.fillRect(0, 0, width, height);
}

function drawLight(view, radius) {
  view.c.fillStyle = view.palette.glow;
  drawDisc(view, view.lightX, view.lightY, radius);
}

function drawClouds(view) {
  const { width, height, palette, elapsed } = view;
  for (const { x, y, size, speed, puffs } of clouds) {
    // Wide enough for the largest cloud to be out of sight when it starts again.
    const centre = (((x + (elapsed * speed) / 260_000) % 1) * 1.8 - 0.4) * width;
    const opacity = (0.2 - 0.1 * palette.stars) * (1 - 0.75 * shadeAt(view, clamp(centre / width)));
    for (const puff of puffs) {
      drawSoft(
        view,
        centre + puff.x * size * height * 0.42,
        (y + puff.y * 0.035) * height,
        size * puff.size * height * 0.24,
        size * puff.size * height * 0.034,
        palette.cloud,
        opacity,
      );
    }
  }
}

function drawBirds(view) {
  const { c, width, height, palette, hour, elapsed } = view;
  const across = (elapsed / 60_000 + 0.12) % 0.72;
  const isTextLeft = textSide(hour) === "left";
  // They keep to the light's side of the screen, so they fade away while that changes at 13:00.
  const opacity = clamp((isTextLeft ? across : 0.4 - across) * 14) * (1 - palette.stars * 2) * clamp(Math.abs(hour - 13) * 30);
  if (opacity <= 0) return;
  const lead = isTextLeft ? 0.46 + across : across - 0.15;
  c.globalAlpha = opacity;
  c.strokeStyle = rgb(mix(palette.far, palette.near, 0.8));
  c.lineCap = "round";
  c.lineJoin = "round";
  c.lineWidth = height * 0.0028;
  for (let i = 0; i < 9; i++) {
    const row = Math.ceil(i / 2);
    const wingSide = i % 2 ? 1 : -1;
    const x = (lead - row * 0.017 - (i % 3) * 0.002) * width;
    const y = height * (0.42 + wingSide * row * 0.013 - lead * 0.12 + 0.006 * Math.sin(elapsed / 1300 + i));
    const flap = Math.sin(elapsed / 150 + i * 0.9) * height * 0.006;
    const wing = height * 0.011;
    const elbow = y - flap * 0.7 - height * 0.002;
    c.beginPath();
    c.moveTo(x - wing, y - flap);
    c.quadraticCurveTo(x - wing * 0.4, elbow, x, y);
    c.quadraticCurveTo(x + wing * 0.4, elbow, x + wing, y - flap);
    c.stroke();
  }
  c.globalAlpha = 1;
}

function drawShootingStar({ c, width, height, elapsed }) {
  const [every, wait, duration] = [14_000, 4000, 900];
  const progress = ((elapsed % every) - wait) / duration;
  if (progress < 0 || progress > 1) return;
  const count = Math.floor(elapsed / every);
  const x = width * (0.42 + ((count * 0.17) % 0.4) - progress * 0.16);
  const y = height * (0.08 + ((count * 0.07) % 0.12) + progress * 0.13);
  const [tailX, tailY] = [x + width * 0.07, y - height * 0.057];
  const gradient = c.createLinearGradient(x, y, tailX, tailY);
  gradient.addColorStop(0, rgb([255, 255, 255], Math.sin(progress * Math.PI)));
  gradient.addColorStop(1, rgb([255, 255, 255], 0));
  c.strokeStyle = gradient;
  c.lineWidth = height * 0.003;
  c.beginPath();
  c.moveTo(x, y);
  c.lineTo(tailX, tailY);
  c.stroke();
}

function drawSkyLife(view) {
  if (view.palette.stars > 0.5) drawShootingStar(view);
  else drawBirds(view);
}

function drawRays(view, pupil) {
  const { c, fitHeight, palette, light, lightX, lightY, elapsed } = view;
  const span = fitHeight * light.reach - pupil;
  const at = (angle, distance) => [
    lightX + Math.cos(angle) * (pupil + span * distance),
    lightY + Math.sin(angle) * (pupil + span * distance),
  ];
  c.lineCap = "round";
  for (const [i, fibre] of fibres.entries()) {
    const angle = fibre.turn * TAU + (i % 2 ? elapsed : -elapsed) / 90_000;
    const sway = fibre.bend * 1.3 + 0.012 * Math.sin(elapsed / 3000 + fibre.wave);
    const isInner = i % 2 === 0;
    const end = isInner ? 0.2 + fibre.light * 0.3 + 0.05 * Math.sin(angle * 9) : fibre.end;
    const [main, bright, deep] = palette.rays;
    c.globalAlpha = light.strength * (isInner ? 0.6 : 0.16 + 0.3 * fibre.light * (1 - fibre.end * 0.6));
    if (isInner) c.strokeStyle = fibre.hue > 0.5 ? main : deep;
    else c.strokeStyle = fibre.hue > 0.6 ? bright : main;
    c.lineWidth = (fibre.width * fitHeight) / 850;
    c.beginPath();
    c.moveTo(...at(angle, 0));
    c.quadraticCurveTo(...at(angle + sway, end * 0.6), ...at(angle + sway * 0.3, end));
    c.stroke();
  }
  c.globalAlpha = 1;
}

function drawRidges(view) {
  const { c, width, height, palette, elapsed } = view;
  const { far, near } = palette;
  const mist = far.map((value) => Math.min(255, value + 45));
  for (const [i, ridge] of ridges.entries()) {
    const closeness = i / (ridges.length - 1);
    const top = height * (0.57 + closeness * 0.33);
    const rise = height * (0.085 - closeness * 0.035);
    const color = mix(far, near, closeness ** 0.8);
    const gradient = c.createLinearGradient(0, top - rise, 0, top + height * 0.16);
    gradient.addColorStop(0, rgb(color));
    gradient.addColorStop(1, rgb(mix(far, near, closeness ** 0.8 * (0.78 + 0.22 * closeness))));
    c.fillStyle = gradient;
    const hill = new Path2D();
    hill.moveTo(0, height);
    for (let x = 0; x <= width + 6; x += 6) {
      hill.lineTo(x, top - rise * ridgeHeight(ridge, (x / width) * TAU * 0.6));
    }
    hill.lineTo(width + 6, height);
    hill.closePath();
    c.fill(hill);
    c.globalCompositeOperation = "multiply";
    c.fillStyle = acrossWidth(view, (amount) => rgb(shading(color, amount, SHADED_RIDGE_LUMINANCE).map((factor) => Math.round(255 * factor))));
    c.fill(hill);
    c.globalCompositeOperation = "source-over";
    if (closeness >= 0.75) continue;
    const drift = (elapsed * (i % 2 ? 1 : -1)) / (170_000 - i * 14_000);
    for (let n = 0; n < 3; n++) {
      const position = (((n / 3 + i * 0.23 + drift) % 1) + 1) % 1;
      const opacity = 0.34 * (1 - closeness * 0.7);
      drawSoft(view, (position * 1.8 - 0.4) * width, top + height * 0.035, height * 0.62, height * 0.055, mist, opacity);
    }
  }
}

// Hills under a sun or moon drawn as an iris.
function drawHills(view) {
  const { fitHeight, palette, light, elapsed } = view;
  const pupil = fitHeight * light.size * (1 + 0.03 * Math.sin(elapsed / 2800));
  drawBackdrop(view, skyStops(palette, 0.75));
  drawStars(view);
  drawGlow(view, fitHeight * light.reach * 2, light.isSun ? 0.8 : 0.3);
  drawRays(view, pupil);
  drawLight(view, pupil);
  drawClouds(view);
  drawSkyLife(view);
  drawRidges(view);
}

function drawRipples(view, horizon) {
  const { c, width, height, palette, light, lightX, elapsed } = view;
  c.lineCap = "round";
  c.strokeStyle = palette.glow;
  for (const { x, y, size, wave } of ripples) {
    const depth = y ** 1.7;
    const isReflection = size > 0.42;
    const drift = Math.sin(elapsed / 2600 + wave) * width * 0.006 * (0.3 + depth);
    const spread = height * (0.07 + depth * 0.17) * (0.4 + size * 0.6);
    const centre = drift + (isReflection ? lightX + (x - 0.5) * 2 * spread : x * width);
    const length = height * (0.012 + depth * 0.1) * (0.6 + size) * (0.8 + 0.2 * Math.sin(elapsed / 1900 + wave));
    const lineY = horizon + height * (0.004 + depth * 0.38);
    c.globalAlpha = (isReflection ? 0.75 * light.strength : 0.16) * (0.65 + 0.35 * Math.sin(elapsed / 1500 + wave * 2));
    c.lineWidth = height * (0.0012 + depth * 0.005);
    c.beginPath();
    c.moveTo(centre - length, lineY);
    c.lineTo(centre + length, lineY);
    c.stroke();
  }
  c.globalAlpha = 1;
}

const headlands = [
  { left: -0.1, right: 0.44, peak: 0.085, closeness: 0.25, ridge: ridges[2] },
  { left: -0.1, right: 0.27, peak: 0.15, closeness: 0.62, ridge: ridges[4] },
];

function drawHeadlands({ c, width, height, palette }, horizon) {
  for (const { left, right, peak, closeness, ridge } of headlands) {
    c.fillStyle = rgb(mix(palette.far, palette.near, closeness));
    c.beginPath();
    c.moveTo(left * width, horizon + 1);
    for (let i = 0; i <= 100; i++) {
      const u = i / 100;
      const slope = Math.sin(Math.PI * Math.min(1, 0.3 + u * 0.7));
      c.lineTo((left + (right - left) * u) * width, horizon - height * peak * slope * (1 + ridgeHeight(ridge, u * 5) * 0.13));
    }
    c.lineTo(right * width, horizon + 1);
    c.fill();
  }
}

// Open water that reflects the sun or moon.
function drawSea(view) {
  const { c, width, height, fitHeight, palette, light } = view;
  const horizon = 0.62;
  const [surface, deep] = palette.water.map(channels);
  drawBackdrop(view, [
    ...skyStops(palette, horizon),
    // Shaded water is darker than the shaded sky, so the horizon stays visible.
    { position: horizon, color: surface, shaded: mix(surface, deep, 0.4) },
    { position: 0.9, color: deep },
  ]);
  drawStars(view);
  c.save();
  // The light sets behind the water.
  c.beginPath();
  c.rect(0, 0, width, horizon * height);
  c.clip();
  drawGlow(view, fitHeight * light.reach * 2, light.isSun ? 0.85 : 0.35);
  drawLight(view, fitHeight * light.size * 0.75);
  c.restore();
  drawClouds(view);
  drawSkyLife(view);
  drawRipples(view, horizon * height);
  drawHeadlands(view, horizon * height);
}

// The pupil widens from the light until everything is black.
function drawClosing(view, closing) {
  const { c, width, height, lightX, lightY } = view;
  if (closing <= 0) return;
  const farthest = Math.hypot(Math.max(lightX, width - lightX), Math.max(lightY, height - lightY));
  c.fillStyle = "#000";
  drawDisc(view, lightX, lightY, farthest * 1.08 * closing);
}

const scenes = { hills: drawHills, sea: drawSea };

// elapsed is in milliseconds and drives all motion. closing goes from 0 (open) to 1 (black).
export function drawScene(canvas, { theme, hour, elapsed, closing }) {
  const [width, height] = [canvas.clientWidth, canvas.clientHeight];
  const scale = Math.min(devicePixelRatio || 1, MAX_SCALE);
  const [pixelWidth, pixelHeight] = [Math.round(width * scale), Math.round(height * scale)];
  if (canvas.width !== pixelWidth || canvas.height !== pixelHeight) {
    canvas.width = pixelWidth;
    canvas.height = pixelHeight;
  }
  const c = canvas.getContext("2d");
  c.setTransform(scale, 0, 0, scale, 0, 0);
  const light = lightAt(hour);
  const view = {
    c, width, height, hour, elapsed, light,
    // The height of the largest 16:9 screen that fits. It sizes the light, as --u in tv.html does the text.
    fitHeight: Math.min(height, (width * 9) / 16),
    palette: paletteAt(hour),
    lightX: light.x * width,
    lightY: light.y * height,
    leftShade: sideShade("left", hour),
    rightShade: sideShade("right", hour),
  };
  scenes[theme](view);
  drawClosing(view, closing);
}
