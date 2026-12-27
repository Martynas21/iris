// Finds what can be typed into, for a phone to do the typing.
(() => {
  // Which keyboard the phone shows for each type of input. The other types can't be typed into.
  const KINDS = { text: "text", search: "search", tel: "tel", url: "url", email: "email", number: "decimal", password: "password" };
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

  const kindOf = (element) => {
    if (element.isContentEditable) return "text";
    if (!element.matches("input, textarea") || element.matches(":disabled, :read-only")) return undefined;
    const kind = element.matches("textarea") ? "text" : KINDS[element.type];
    const isKnown = kind && kind !== "password" && Object.values(KINDS).concat("numeric").includes(element.inputMode);
    return isKnown ? element.inputMode : kind;
  };

  // An ID means the same element for as long as the page is there, and nothing on any other page.
  const known = (window.irisFields ??= { ids: new WeakMap(), elements: new Map() });
  const idOf = (element) => {
    if (!known.ids.has(element)) {
      const id = `${performance.timeOrigin}:${known.elements.size + 1}`;
      known.ids.set(element, id);
      known.elements.set(id, new WeakRef(element));
    }
    return known.ids.get(element);
  };

  const labelOf = (element) => {
    const root = element.getRootNode();
    const named = (element.getAttribute("aria-labelledby") ?? "").split(/\s+/).filter(Boolean).map((id) => root.getElementById?.(id));
    const texts = [
      element.ariaLabel,
      named.map((other) => other?.innerText ?? "").join(" "),
      [...(element.labels ?? [])].map((label) => label.innerText).join(" "),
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

  return {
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
      return true;
    },
  };
})()
