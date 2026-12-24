{
  host: "www.netflix.com",

  search: (text) => `https://www.netflix.com/search?q=${encodeURIComponent(text)}`,

  modal: () => document.querySelector('[data-uia*="DETAIL_MODAL"]'),

  titles() {
    const titles = new Map();
    for (const link of document.querySelectorAll("a[href]")) {
      const number = link.href.match(/(?:[?&]jbv=|\/title\/|\/watch\/)(\d+)/)?.[1];
      const id = `title:${number}`;
      if (number && link.querySelector("img") && !titles.has(id)) titles.set(id, link);
    }
    return titles;
  },

  episodes() {
    const episodes = this.modal()?.querySelectorAll(".episode-item") ?? [];
    return new Map([...episodes].map((episode, index) => [`episode:${index}:${episode.ariaLabel}`, episode]));
  },

  read() {
    if (location.pathname.startsWith("/watch")) return {};
    const card = ([id, element]) => ({
      id,
      title: element.ariaLabel || element.querySelector("img")?.alt || element.innerText.trim(),
      image: element.querySelector("img")?.currentSrc ?? "",
    });
    const modal = this.modal();
    if (!modal) return { cards: [...this.titles()].map(card) };

    const id = `title:${new URLSearchParams(location.search).get("jbv")}`;
    const link = this.titles().get(id);
    const play = modal.querySelector('[data-uia="play-button"]');
    return {
      details: {
        ...(link ? card([id, link]) : { id, title: "", image: "" }),
        synopsis: modal.querySelector('[data-uia="preview-modal-synopsis"]')?.innerText.trim() ?? "",
        play: play && (play.ariaLabel || play.innerText.trim()),
        episodes: [...this.episodes()].map(card),
      },
    };
  },

  find(id) {
    if (id === "play") return this.modal()?.querySelector('[data-uia="play-button"]');
    if (id === "close") return this.modal()?.querySelector('[data-uia="previewModal-closebtn"]');
    return this.titles().get(id) ?? this.episodes().get(id);
  },
}
