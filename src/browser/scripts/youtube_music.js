{
  host: "music.youtube.com",

  search: (text) => `https://music.youtube.com/search?q=${encodeURIComponent(text)}`,

  sections: [
    { id: "section:home", title: "Home", url: "https://music.youtube.com/" },
    { id: "section:explore", title: "Explore", url: "https://music.youtube.com/explore" },
    { id: "section:library", title: "Library", url: "https://music.youtube.com/library" },
  ],

  links() {
    const links = new Map();
    const selector = ["watch?v=", "playlist?list=", "browse/", "channel/"]
      .map((path) => `a[href*="${path}"]`)
      .join();
    for (const link of document.querySelectorAll(selector)) {
      // The artist and the album below a title have links of their own, which aren't separate cards.
      if (link.closest("ytmusic-player-bar, .subtitle, .secondary-flex-columns")) continue;
      const { width, height } = link.getBoundingClientRect();
      if (width > 0 && height > 0 && !links.has(link.href)) links.set(link.href, link);
    }
    return links;
  },

  known() {
    return [...this.links().values()];
  },

  read() {
    const links = this.links();
    const describe = ([href, link]) => {
      const box = link.closest("ytmusic-two-row-item-renderer, ytmusic-responsive-list-item-renderer") ?? link;
      const title =
        box.querySelector(".title, yt-formatted-string.title")?.innerText.trim() ||
        link.innerText.trim() ||
        link.ariaLabel ||
        "";
      const subtitle = box.querySelector(".subtitle, .secondary-flex-columns")?.innerText.replace(/\s+/g, " ").trim() ?? "";
      const video = href.match(/[?&]v=([\w-]{11})/)?.[1];
      const img = box.querySelector("img");
      return {
        id: href,
        title,
        detail: subtitle !== title ? subtitle : "",
        image: img?.currentSrc || img?.src || (video ? `https://i.ytimg.com/vi/${video}/mqdefault.jpg` : ""),
      };
    };
    const cards = [...links].map(describe).filter((card) => card.title);
    return {
      rows: cards.length ? [{ title: "", strip: false, cards }] : [],
    };
  },

  player() {
    const bar = document.querySelector("ytmusic-player-bar");
    const title = bar?.querySelector(".title")?.innerText.trim();
    if (!title) return undefined;
    const video = document.querySelector("video");
    const slider = bar.querySelector("#progress-bar");
    const number = (value) => {
      const parsed = Number(value);
      return Number.isFinite(parsed) ? parsed : 0;
    };
    const position = video ? video.currentTime : number(slider?.getAttribute("aria-valuenow") ?? slider?.value);
    const duration =
      video && Number.isFinite(video.duration) && video.duration > 0
        ? video.duration
        : number(slider?.getAttribute("aria-valuemax") ?? slider?.max);
    const playButton = bar.querySelector("#play-pause-button");
    const label = `${playButton?.getAttribute("aria-label") ?? ""} ${playButton?.title ?? ""}`.toLowerCase();
    const paused = video ? video.paused : label.includes("play");
    const img = bar.querySelector("img.image, img");
    const actions = [
      bar.querySelector(".previous-button") && { id: "previous", title: "Previous" },
      bar.querySelector(".next-button") && { id: "next", title: "Next" },
    ];
    return {
      title,
      subtitle: bar.querySelector(".byline")?.innerText.replace(/\s+/g, " ").trim() ?? "",
      image: img?.currentSrc || img?.src || "",
      position,
      duration,
      paused,
      seekable: duration > 0,
      level: 100,
      muted: false,
      actions: actions.filter(Boolean),
      menus: [],
      play: () => {
        if (video) return video.play();
        if (paused) playButton?.click();
      },
      pause: () => {
        if (video) return video.pause();
        if (!paused) playButton?.click();
      },
      seek: (seconds) => {
        if (video) {
          video.currentTime = seconds;
          return;
        }
        if (!slider) return;
        slider.value = seconds;
        slider.setAttribute("aria-valuenow", String(seconds));
        slider.dispatchEvent(new Event("change", { bubbles: true }));
      },
      setAudio: () => {},
    };
  },

  find(id) {
    if (id === "previous") return () => document.querySelector("ytmusic-player-bar .previous-button")?.click();
    if (id === "next") return () => document.querySelector("ytmusic-player-bar .next-button")?.click();
    return this.links().get(id);
  },
}
