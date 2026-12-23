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

const neighbours = hours.map((hour, i) => [hour, hours[(i + 1) % hours.length]]);

test("the light stays on the screen, with a strength from 0 to 1", () => {
  for (const hour of hours) {
    const { x, strength } = lightAt(hour);
    assert.ok(x >= 0 && x <= 1, `x ${x} at ${hour}`);
    assert.ok(strength >= 0 && strength <= 1, `strength ${strength} at ${hour}`);
  }
});

test("the light fades rather than appearing or vanishing", () => {
  for (const [hour, next] of neighbours) {
    const [a, b] = [lightAt(hour), lightAt(next)];
    assert.ok(Math.abs(a.strength - b.strength) <= 0.05, `${hour}`);
    if (a.isSun !== b.isSun) assert.ok(a.strength < 0.05 && b.strength < 0.05, `swap at ${hour}`);
  }
});

test("the light is at full strength in the middle of the day and night", () => {
  assert.equal(lightAt(13).strength, 1);
  assert.equal(lightAt(1).strength, 1);
});

test("the sun and moon are out of sight when they swap", () => {
  for (const [hour, next] of neighbours) {
    const [a, b] = [lightAt(hour), lightAt(next)];
    if (a.isSun === b.isSun) continue;
    // The sea's horizon is at 0.62.
    for (const { y, size } of [a, b]) assert.ok(y - size >= 0.64, `top at ${y - size} around ${hour}`);
  }
});
