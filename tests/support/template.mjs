// Fills in the pages in `templates` like Iris does, but only what those pages use.

import { readFile } from "node:fs/promises";

const root = new URL("../../", import.meta.url);

export async function renderTemplate(name, { tiles = [], ...values }) {
  const template = await readFile(new URL(`templates/${name}`, root), "utf8");
  const fill = (text, values) =>
    Object.entries(values).reduce((text, [name, value]) => text.replaceAll(`{{ ${name} }}`, () => value), text);
  const html = template
    .replace(/{% if let Some\((\w+)\) = \1 %}(.*?){% endif %}/gs, (_, name, text) => (values[name] ? text : ""))
    .replace(/{% for tile in tiles %}(.*?){% endfor %}/gs, (_, row) => tiles.map((name) => fill(row, { "tile.name": name, "tile.url": `https://www.${name.toLowerCase()}.com/` })).join(""));
  const filled = fill(html, values);
  const left = filled.match(/{[%{].*/);
  if (left) throw new Error(`the tests can't fill in ${left[0]} in templates/${name}`);
  return filled;
}

// Reads a file as Iris serves it, such as /tv/page.js.
export const readAsset = (path) => readFile(new URL(`static${path}`, root));

export const assetType = (path) => (path.endsWith(".css") ? "text/css" : "text/javascript");
