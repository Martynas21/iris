// Lists what can be clicked on the screen, for pages that the sites' own scripts don't know.
// `known` holds the elements that a site's script has found.
(known, watching) => {
  const CLICKABLE =
    'a[href], button, summary, label, input:is([type="submit"], [type="button"]), :is([role="button"], [role="link"], [role="menuitem"], [role="option"], [role="tab"], [role="checkbox"], [role="radio"], [role="switch"])';
  const DIALOG = 'dialog[open], [role="dialog"], [role="alertdialog"], [aria-modal="true"]';
  const LIMIT = 60;
  const PREFIX = "screen:";

  // These also look inside web components.
  const parentOf = (element) => element.parentElement ?? element.getRootNode().host;
  const isInside = (element, outer) => {
    for (let next = element; next; next = parentOf(next)) if (next === outer) return true;
    return false;
  };
  const elementAt = ({ x, y }) => {
    let element = document.elementFromPoint(x, y);
    while (element?.shadowRoot) {
      const inner = element.shadowRoot.elementFromPoint(x, y);
      if (!inner || inner === element) break;
      element = inner;
    }
    return element;
  };
  const allElements = (root) =>
    [...root.querySelectorAll("*")].flatMap((element) =>
      element.shadowRoot ? [element, ...allElements(element.shadowRoot)] : [element],
    );

  const middle = { x: innerWidth / 2, y: innerHeight / 2 };
  // The middle of the part that's on the screen.
  const middleOf = (box) => {
    const [left, right] = [Math.max(box.left, 0), Math.min(box.right, innerWidth)];
    const [top, bottom] = [Math.max(box.top, 0), Math.min(box.bottom, innerHeight)];
    return right - left >= 8 && bottom - top >= 8 ? { x: (left + right) / 2, y: (top + bottom) / 2 } : undefined;
  };

  // Whether something that isn't part of a single card is in front of this one.
  const isCovered = (element) => {
    const front = elementAt(middleOf(element.getBoundingClientRect()));
    if (!front || isInside(front, element) || isInside(element, front)) return false;
    let shared = front;
    while (shared && !isInside(element, shared)) shared = parentOf(shared);
    return known.every((other) => isInside(other, shared));
  };

  // A player's own buttons are always in front of the video, so there only a dialog counts.
  const dialog = () => {
    for (let next = elementAt(middle); next; next = parentOf(next)) {
      if (next.matches(DIALOG)) return next.querySelector("video") ? undefined : next;
    }
  };
  const popup = watching ? dialog() : undefined;

  const isBlocked = () => {
    if (watching) return Boolean(popup);
    const visible = known.filter((element) => middleOf(element.getBoundingClientRect()));
    return known.length > 1 && visible.length > 0 && visible.every(isCovered);
  };

  const isClickable = (element) => {
    if (element.matches(':disabled, [aria-disabled="true"]')) return false;
    if (element.matches("label")) return /^(checkbox|radio)$/.test(element.control?.type);
    if (element.matches(CLICKABLE)) return true;
    const parent = parentOf(element);
    return getComputedStyle(element).cursor === "pointer" && (!parent || getComputedStyle(parent).cursor !== "pointer");
  };

  const pointOn = (element, clickable) => {
    const nearest = (next) => {
      while (next && !clickable.has(next)) next = parentOf(next);
      return next;
    };
    // The middle of a link that wraps onto a second line can be outside it.
    return [element.getBoundingClientRect(), element.getClientRects()[0]]
      .map((box) => box && middleOf(box))
      .find((point) => point && nearest(elementAt(point)) === element);
  };

  const describe = (element) => {
    const image = element.querySelector("img");
    const lines = (element.innerText ?? "").split("\n").map((line) => line.trim()).filter(Boolean);
    const input = element.matches("input") ? element.value : "";
    const words = lines.find((line) => /[\p{L}\p{N}]/u.test(line));
    const title = words || element.ariaLabel?.trim() || lines[0] || input || image?.alt || element.title || element.querySelector("svg title")?.textContent.trim() || "";
    return {
      title: title.slice(0, 100),
      detail: lines.filter((line) => line !== title).join(" · ").slice(0, 100),
      image: image?.offsetWidth >= 40 && /^https?:/.test(image.currentSrc) ? image.currentSrc : "",
    };
  };

  const buttons = () => {
    const elements = allElements(popup ?? document);
    const clickable = new Set(elements.filter((element) => middleOf(element.getBoundingClientRect()) && isClickable(element)));
    const seen = new Set();
    const found = [];
    for (const element of clickable) {
      const point = pointOn(element, clickable);
      const card = point && describe(element);
      if (!card?.title) continue;
      // A picture and its caption are often separate links to the same page.
      const key = element.href ? `${element.href} ${card.title}` : element;
      if (seen.has(key)) continue;
      seen.add(key);
      found.push({ ...card, element, point });
      if (found.length === LIMIT) break;
    }
    return found.map(({ element, point, ...card }) => {
      const same = found.filter((other) => other.title === card.title);
      // If the screen changes, the ID no longer matches, so nothing else gets pressed instead.
      const id = `${PREFIX}${same.findIndex((other) => other.element === element) + 1}/${same.length}:${card.title}`;
      const opensTab = element.matches('a[target="_blank"]') && /^https?:/.test(element.href);
      return { card: { id, ...card }, reaction: opensTab ? { navigate: element.href } : { click: point } };
    });
  };

  // The nearest area around an element that scrolls up and down.
  const areaAround = (element) => {
    const canScroll = (element) =>
      element === document.scrollingElement
        ? element.scrollHeight > innerHeight + 1 && [element, document.body].every((outer) => getComputedStyle(outer).overflowY !== "hidden")
        : element.scrollHeight > element.clientHeight + 1 && /auto|scroll/.test(getComputedStyle(element).overflowY);
    while (element && !canScroll(element)) element = parentOf(element);
    return element;
  };
  const scrolls = () => {
    const area = areaAround(elementAt(middle));
    if (!area) return [];
    const height = area === document.scrollingElement ? innerHeight : area.clientHeight;
    const scroll = (title, by) => ({
      card: { id: `${PREFIX}${title}`, title, detail: "", image: "" },
      reaction: { wheel: { ...middle, by } },
    });
    return [
      area.scrollTop + height < area.scrollHeight - 1 && scroll("Scroll down", height * 0.8),
      area.scrollTop > 1 && scroll("Scroll up", height * -0.8),
    ].filter(Boolean);
  };

  const items = () => [...buttons(), ...scrolls()];
  return {
    isBlocked,
    areaAround,
    owns: (id) => id.startsWith(PREFIX),
    cards: () => items().map(({ card }) => card),
    find: (id) => items().find(({ card }) => card.id === id)?.reaction,
  };
}
