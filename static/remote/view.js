// Draws what the TV shows, changing only what's different so that nothing jumps under a finger.

export const find = (selector, parent = document) => parent.querySelector(selector);
export const make = (name, text = "") => Object.assign(document.createElement(name), { textContent: text });

const shown = new Map();
export function show(part, value, render) {
  const latest = JSON.stringify(value);
  if (shown.get(part) === latest) return;
  shown.set(part, latest);
  render(value);
}

export function choice({ id, title }) {
  const button = make("button", title);
  button.dataset.command = "select";
  button.dataset.card = id;
  return button;
}

export function showActions(parent, actions) {
  find(".actions", parent).replaceChildren(...actions.map((action) => {
    const button = choice(action);
    if (["play", "skip_ad"].includes(action.id)) button.className = "main";
    return button;
  }));
}

export function showMenus(parent, menus) {
  if (parent.contains(document.activeElement) && document.activeElement.matches("select")) document.activeElement.blur();
  find(".menus", parent).replaceChildren(...menus.map((menu) => {
    const select = make("select");
    if (!menu.options.some((option) => option.on)) {
      const prompt = new Option("Choose…", "", true, true);
      prompt.disabled = true;
      select.append(prompt);
    }
    select.append(...menu.options.map((option) => new Option(option.title, option.id, option.on, option.on)));
    const label = make("label");
    const value = make("b", select.selectedOptions[0].text);
    select.addEventListener("change", () => { value.textContent = select.selectedOptions[0].text; });
    label.append(make("span", menu.title), value, select);
    value.insertAdjacentHTML("afterend", '<svg viewBox="0 0 12 12" aria-hidden="true"><path d="M2 4l4 4 4-4"/></svg>');
    return label;
  }));
}

export function showImage(parent, source) {
  const image = find("img", parent);
  image.hidden = !source;
  if (source && image.src !== source) image.src = source;
}

const buttons = new Map();
function cardButton(card) {
  let button = buttons.get(card.id);
  if (!button) {
    button = choice({ id: card.id, title: "" });
    const image = make("img");
    image.alt = "";
    image.loading = "lazy";
    image.referrerPolicy = "no-referrer";
    button.append(image, make("span"), make("small"));
    buttons.set(card.id, button);
  }
  const [image, title, detail] = button.children;
  if (card.image && image.src !== card.image) image.src = card.image;
  title.textContent = card.title;
  detail.textContent = card.detail;
  return button;
}

const sections = new Map();
export function showRows(rows) {
  const elements = rows.map((row, index) => {
    const key = `${index}:${row.title}`;
    let section = sections.get(key);
    if (!section) {
      section = make("section");
      const cards = make("div");
      cards.className = "cards";
      section.append(make("h2", row.title), cards);
      sections.set(key, section);
    }
    const [title, cards] = section.children;
    title.hidden = !row.title;
    section.className = row.strip ? "strip" : "";
    const wanted = row.cards.map(cardButton);
    if (wanted.length !== cards.children.length || wanted.some((button, index) => button !== cards.children[index])) {
      const place = cards.scrollLeft;
      cards.replaceChildren(...wanted);
      cards.scrollLeft = place;
    }
    return section;
  });
  const list = find("#rows");
  if (elements.length !== list.children.length || elements.some((section, index) => section !== list.children[index])) {
    const places = elements.map((section) => section.lastElementChild.scrollLeft);
    list.replaceChildren(...elements);
    elements.forEach((section, index) => { section.lastElementChild.scrollLeft = places[index]; });
  }
}

// Draws the menus again even if the TV's haven't changed, since the phone's own have.
export function forgetMenus() {
  shown.delete("playerMenus");
  shown.delete("detailMenus");
}

// Forgets everything drawn, for a new page.
export function forgetAll() {
  buttons.clear();
  sections.clear();
  shown.clear();
}
