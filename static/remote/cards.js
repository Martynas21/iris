// The rows of films, videos and other choices. What stays on the TV keeps its button, and so its place
// and picture.

import { choice, find, make, setText } from "./view.js";

const cardButtons = new Map();
const kindOf = ({ id }) => {
  if (/^(title|similar):/.test(id)) return "posters";
  if (id.startsWith("profile:")) return "faces";
  if (id.startsWith("screen:")) return "choices";
  return id.includes("/shorts/") ? "tall" : "";
};
function cardButton(card, kind) {
  let button = cardButtons.get(card.id);
  if (!button) {
    button = choice({ id: card.id, title: "" });
    button.className = { posters: "poster-card", "": "line", choices: "line" }[kind] ?? "";
    const frame = make("span", "", "frame");
    const words = make("span", "", "words");
    words.append(make("span", "", "name"), make("small"));
    frame.append(make("time"));
    button.append(frame, words);
    cardButtons.set(card.id, button);
  }
  const [frame, words] = button.children;
  if (card.image && button.dataset.broken !== card.image) {
    let image = find("img", frame);
    if (!image) {
      image = make("img");
      Object.assign(image, { alt: "", loading: "lazy", referrerPolicy: "no-referrer" });
      image.addEventListener("error", () => {
        button.dataset.broken = image.getAttribute("src");
        image.remove();
        button.classList.add("bare");
      });
      frame.prepend(image);
    }
    if (image.getAttribute("src") !== card.image) image.src = card.image;
  }
  frame.hidden = kind === "choices" && !card.image;
  button.classList.toggle("bare", !find("img", frame));
  const [, detail, length] = card.detail.match(/^(.*?)(?:(?:^| · )(\d+:\d\d(?::\d\d)?))?$/s) ?? [, card.detail];
  setText(find("time", frame), length ?? "");
  setText(words.children[0], card.title);
  setText(words.children[1], detail);
  return button;
}
function fill(list, wanted) {
  if (wanted.length === list.children.length && wanted.every((button, index) => button === list.children[index])) return;
  const place = list.scrollLeft;
  const focused = list.contains(document.activeElement) ? document.activeElement : null;
  list.replaceChildren(...wanted);
  list.scrollLeft = place;
  if (focused?.isConnected) focused.focus({ preventScroll: true });
}
const sections = new Map();
export function showRows(rows) {
  const elements = rows.map((row, index) => {
    const kind = kindOf(row.cards[0] ?? { id: "" });
    const key = `${index}:${row.title}:${kind}`;
    let section = sections.get(key);
    if (!section) {
      section = make("section");
      section.append(make("h2", row.title), make("div", "", "cards"));
      sections.set(key, section);
    }
    const [title, cards] = section.children;
    title.hidden = !row.title;
    section.className = `${row.strip ? "strip" : ""} ${kind}`.trim();
    fill(cards, row.cards.map((card) => cardButton(card, kind)));
    return section;
  });
  const list = find("#rows");
  if (elements.length === list.children.length && elements.every((section, index) => section === list.children[index])) return;
  const places = elements.map((section) => section.lastElementChild.scrollLeft);
  list.replaceChildren(...elements);
  elements.forEach((section, index) => { section.lastElementChild.scrollLeft = places[index]; });
}

// Another page's cards may have the same names.
export function forgetCards() {
  cardButtons.clear();
  sections.clear();
}
