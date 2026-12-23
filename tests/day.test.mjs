import assert from "node:assert/strict";
import { test } from "node:test";
import { lightAt, paletteAt, textSide } from "../static/tv/day.js";

const hours = Array.from({ length: 24 * 60 }, (_, minute) => minute / 60);

test("the sun and the moon each cross from left to right", () => {
  for (const [from, to, isSun] of [[6, 20, true], [21, 29, false]]) {
    let last = -Infinity;
    for (let hour = from; hour <= to; hour += 0.25) {
      const light = lightAt(hour % 24);
      assert.equal(light.isSun, isSun);
      assert.ok(light.x > last);
      last = light.x;
    }
  }
  assert.ok(Math.abs(lightAt(13).x - 0.5) < 0.01);
});

test("the text is on the side the light isn't on", () => {
  assert.equal(textSide(8), "right");
  assert.equal(textSide(18), "left");
  assert.equal(textSide(22.5), "right");
  assert.equal(textSide(3), "left");
});

test("the colours never jump, even at midnight", () => {
  const rgb = (hex) => [1, 3, 5].map((i) => parseInt(hex.slice(i, i + 2), 16));
  for (const [i, hour] of hours.entries()) {
    const [a, b] = [paletteAt(hour), paletteAt(hours[(i + 1) % hours.length])];
    a.sky.forEach((color, n) => rgb(color).forEach((v, c) => assert.ok(Math.abs(v - rgb(b.sky[n])[c]) <= 4, `${hour}`)));
  }
});
