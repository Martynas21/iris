// Finds what can be typed into, for a phone to do the typing.
(() => {
  // Which keyboard the phone shows for each type of input. The other types can't be typed into.
  const KINDS = { text: "text", search: "search", tel: "tel", url: "url", email: "email", number: "decimal" };
  const FRAME = "frame";

  // These also look inside web components.
  const parentOf = (element) => element.parentElement ?? element.getRootNode().host;
  const active = () => {
    let element = document.activeElement;
    while (element?.shadowRoot?.activeElement) element = element.shadowRoot.activeElement;
    return element;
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

  // A site can show a password as ordinary text.
  const isPassword = (element) => {
    if (element.type === "password") known.passwords.add(element);
    return known.passwords.has(element) || /\b(current|new)-password\b/.test(element.autocomplete);
  };
  const kindOf = (element) => {
    if (element.isContentEditable) return "text";
    if (!element.matches("input, textarea") || element.matches(":disabled, :read-only")) return undefined;
    if (isPassword(element)) return "password";
    const kind = element.matches("textarea") ? "text" : KINDS[element.type];
    const isKnown = kind && Object.values(KINDS).concat("numeric").includes(element.inputMode);
    return isKnown ? element.inputMode : kind;
  };

  // An ID means the same element for as long as the page is there, and nothing on any other page.
  const known = (window.irisFields ??= { ids: new WeakMap(), elements: new Map(), passwords: new WeakSet() });
  const idOf = (element) => {
    if (!known.ids.has(element)) {
      const id = `${performance.timeOrigin}:${known.elements.size + 1}`;
      known.ids.set(element, id);
      known.elements.set(id, new WeakRef(element));
    }
    return known.ids.get(element);
  };

  // What's inside a field around which there's a label isn't part of its name.
  const textOf = (label) => {
    const copy = label.cloneNode(true);
    for (const field of copy.querySelectorAll("select, textarea, script, style")) field.remove();
    return copy.textContent;
  };
  const labelOf = (element) => {
    const root = element.getRootNode();
    const named = (element.getAttribute("aria-labelledby") ?? "").split(/\s+/).filter(Boolean).map((id) => root.getElementById?.(id));
    const texts = [
      element.ariaLabel,
      named.map((other) => other?.innerText ?? "").join(" "),
      [...(element.labels ?? [])].map(textOf).join(" "),
      element.placeholder,
      element.title,
      element.getAttribute("name"),
    ];
    return (texts.map((text) => text?.replace(/\s+/g, " ").trim()).find(Boolean) ?? "").slice(0, 100);
  };

  const describe = (element) => {
    const kind = kindOf(element);
    // A password never leaves the page.
    const text = kind === "password" ? "" : (element.value ?? element.innerText);
    return { id: idOf(element), label: labelOf(element), text, kind };
  };

  // A dropdown's own list is drawn by the system, where neither the mouse nor the page can reach it.
  const isDropdown = (element) => element?.matches("select:enabled:not([multiple])") && element.size <= 1;
  const optionsOf = (select) =>
    [...select.options].map((option, index) => ({
      option,
      index,
      title: option.label.trim() || "–",
      // If the options change, the ID no longer matches, so nothing else gets chosen instead.
      id: `option:${idOf(select)}:${index}:${option.label}`,
    }));

  return {
    // The options of the dropdown at a point, with a menu for each group of them.
    choicesAt(point) {
      const select = elementAt(point);
      if (!isDropdown(select)) return undefined;
      const name = labelOf(select) || "Choose";
      const menus = new Map();
      for (const { option, title, id } of optionsOf(select)) {
        const group = option.closest("optgroup");
        if (option.matches(":disabled") || option.hidden || group?.hidden) continue;
        if (!menus.has(group)) menus.set(group, { title: group?.label ? `${name} · ${group.label}` : name, options: [] });
        menus.get(group).options.push({ id, title, on: option.selected });
      }
      return menus.size ? [...menus.values()] : undefined;
    },

    // Returns whether the option is still there.
    choose(id) {
      const selects = [...known.elements.values()].map((element) => element.deref()).filter((element) => element?.isConnected && isDropdown(element));
      for (const select of selects) {
        const found = optionsOf(select).find((other) => other.id === id);
        if (!found || found.option.matches(":disabled")) continue;
        if (select.selectedIndex !== found.index) {
          select.selectedIndex = found.index;
          for (const type of ["input", "change"]) select.dispatchEvent(new Event(type, { bubbles: true, composed: type === "input" }));
        }
        return true;
      }
      return false;
    },

    focused() {
      const element = active();
      // What's inside another site's frame can't be seen from here, but the keyboard gets there.
      if (element?.matches("iframe")) return { id: FRAME, label: "", text: "", kind: FRAME };
      return element && kindOf(element) ? describe(element) : null;
    },

    at(point) {
      for (let element = elementAt(point); element; element = parentOf(element)) {
        const field = element.matches("label") ? element.control : element;
        if (field && kindOf(field)) return describe(field);
      }
      return null;
    },

    // Focuses the field, and returns whether it can still be typed into.
    focus(id) {
      if (id === FRAME) return Boolean(active()?.matches("iframe"));
      const element = known.elements.get(id)?.deref();
      const kind = element?.isConnected && kindOf(element);
      if (!kind || kind === "password") return false;
      if (active() !== element) element.focus();
      return active() === element;
    },
  };
})()
