// What the sky looks like at a given hour, from 0 up to 24.

const SUNRISE = 6;
const SUNSET = 20;
// The sun stays in the sky this long before sunrise and after sunset.
const TWILIGHT = 0.6;
// The moon's crossing starts this long after sunset and ends as long before sunrise.
const MOON_DELAY = 0.9;
// The glow, rays and reflection are gone at the first height and below, and full at the second.
const HIDDEN_HEIGHT = -0.11;
const FULL_HEIGHT = 0.17;

// Colours are "#rrggbb" strings or [red, green, blue] arrays; stars is an opacity.
const day = {
  sky: ["#2474b8", "#5aa9d6", "#b4dbe2"],
  glow: "#fffbe6",
  far: [112, 170, 196],
  near: [20, 84, 66],
  water: ["#72b4c8", "#1a5f85"],
  rays: ["#fff6cf", "#ffffff", "#ffe39a"],
  cloud: [255, 255, 255],
  stars: 0,
};
const morning = {
  sky: ["#3f8fbd", "#8cc3d2", "#f6dfb4"],
  glow: "#fff2c4",
  far: [140, 186, 204],
  near: [22, 74, 66],
  water: ["#a9cfd0", "#256a80"],
  rays: ["#fff0b8", "#ffffff", "#ffd57e"],
  cloud: [255, 255, 255],
  stars: 0,
};
const dawn = {
  sky: ["#33487f", "#a77fa6", "#f7b795"],
  glow: "#ffdcae",
  far: [158, 128, 156],
  near: [26, 36, 62],
  water: ["#d19c9c", "#2c3a66"],
  rays: ["#ffcf94", "#fff0d8", "#ffb08a"],
  cloud: [255, 205, 200],
  stars: 0.15,
};
const sunset = {
  sky: ["#2b2a63", "#a04a7c", "#f39a5b"],
  glow: "#ffe0a0",
  far: [190, 98, 112],
  near: [34, 20, 52],
  water: ["#d98263", "#2b2354"],
  rays: ["#ffd27a", "#fff0c2", "#ff9d6b"],
  cloud: [255, 190, 170],
  stars: 0,
};
const dusk = {
  sky: ["#13163f", "#3f3470", "#a2607c"],
  glow: "#f3dfe0",
  far: [92, 66, 112],
  near: [14, 13, 38],
  water: ["#7a5478", "#171638"],
  rays: ["#c9a8d8", "#f1def0", "#a583c4"],
  cloud: [170, 130, 180],
  stars: 0.6,
};
const night = {
  sky: ["#070d22", "#14264d", "#31517c"],
  glow: "#e9eefc",
  far: [44, 70, 110],
  near: [5, 11, 26],
  water: ["#29456e", "#070f24"],
  rays: ["#9db8ec", "#dfe8ff", "#6f93d8"],
  cloud: [120, 150, 205],
  stars: 1,
};

// The hours at which each palette is fully reached.
const keyframes = [
  [0, night],
  [4.6, night],
  [6.3, dawn],
  [8.3, morning],
  [11, day],
  [15.5, day],
  [18.9, sunset],
  [20.4, dusk],
  [21.8, night],
  [24, night],
];

const channels = (color) =>
  typeof color === "string" ? [1, 3, 5].map((i) => parseInt(color.slice(i, i + 2), 16)) : color;

const hex = (values) => "#" + values.map((value) => value.toString(16).padStart(2, "0")).join("");

// Mixes two palette values of the same shape; amount 0 gives `from`, 1 gives `to`.
function blend(from, to, amount) {
  if (typeof from === "number") return from + (to - from) * amount;
  if (Array.isArray(from) && typeof from[0] !== "number") {
    return from.map((value, i) => blend(value, to[i], amount));
  }
  const target = channels(to);
  const mixed = channels(from).map((value, i) => Math.round(value + (target[i] - value) * amount));
  return typeof from === "string" ? hex(mixed) : mixed;
}

export function paletteAt(hour) {
  const next = Math.max(1, keyframes.findIndex(([at]) => at >= hour));
  const [start, from] = keyframes[next - 1];
  const [end, to] = keyframes[next];
  const amount = (hour - start) / (end - start);
  return Object.fromEntries(
    Object.keys(from).map((key) => [key, blend(from[key], to[key], amount)]),
  );
}

// Eases from 0 at `from` to 1 at `to`.
function smoothstep(from, to, value) {
  const k = Math.min(1, Math.max(0, (value - from) / (to - from)));
  return k * k * (3 - 2 * k);
}

// Hours since the moon started crossing, slightly negative from when the sun leaves until then.
function hoursSinceMoonrise(hour) {
  const early = MOON_DELAY - TWILIGHT;
  return ((hour - SUNSET - MOON_DELAY + early + 24) % 24) - early;
}

// The sun crosses from left to right by day; the moon does the same by night.
// The rays are shortest in the middle, where the light passes close to the clock.
// x is a fraction of the screen's width and y of its height. size and reach are fractions of the
// height of the largest 16:9 screen that fits.
export function lightAt(hour) {
  const isSun = hour > SUNRISE - TWILIGHT && hour < SUNSET + TWILIGHT;
  const progress = isSun
    ? (hour - SUNRISE) / (SUNSET - SUNRISE)
    : hoursSinceMoonrise(hour) / (24 - SUNSET + SUNRISE - 2 * MOON_DELAY);
  const height = Math.sin(Math.PI * progress);
  const aboveHorizon = Math.max(0, height);
  return {
    isSun,
    x: 0.12 + 0.76 * progress,
    // Below the horizon it sinks faster, so it's out of sight when the sun and moon swap.
    y: 0.6 - (height < 0 ? 1.4 : 0.4) * height,
    height,
    strength: smoothstep(HIDDEN_HEIGHT, FULL_HEIGHT, height),
    size: isSun ? 0.115 - 0.035 * aboveHorizon : 0.07,
    reach: isSun ? 0.44 - 0.23 * aboveHorizon : 0.27 - 0.06 * aboveHorizon,
  };
}

// The side of the screen the light isn't on.
export function textSide(hour) {
  return lightAt(hour).x < 0.5 ? "right" : "left";
}
