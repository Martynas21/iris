{
  host: "www.youtube.com",

  search: (text) => `https://www.youtube.com/results?search_query=${encodeURIComponent(text)}`,

  sections: [
    { id: "section:home", title: "Home", url: "https://www.youtube.com/" },
    { id: "section:subscriptions", title: "Subscriptions", url: "https://www.youtube.com/feed/subscriptions" },
    { id: "section:later", title: "Watch later", url: "https://www.youtube.com/playlist?list=WL" },
    { id: "section:playlists", title: "Playlists", url: "https://www.youtube.com/feed/playlists" },
    { id: "section:history", title: "History", url: "https://www.youtube.com/feed/history" },
  ],

  watching: () => /^\/(watch|shorts\/|live\/)/.test(location.pathname),

  links() {
    const links = new Map();
    const selector = ["/watch?v=", "/shorts/", "/playlist?list=", "/@"].map((path) => `a[href^="${path}"]`).join();
    for (const link of document.querySelectorAll(selector)) {
      const { width, height } = link.getBoundingClientRect();
      if (width >= 120 && height >= 60 && !links.has(link.href)) links.set(link.href, link);
    }
    return links;
  },

  known() {
    return [...this.links().values()];
  },

  read() {
    const links = this.links();
    const elements = new Set(links.values());
    const describe = ([href, link]) => {
      let title = "";
      let box = link;
      for (let next = link; next && next !== document.body; next = next.parentElement) {
        if ([...next.querySelectorAll("a[href]")].some((other) => other !== link && elements.has(other))) break;
        box = next;
        title ||= next.querySelector("h1, h2, h3, h4, #channel-title")?.innerText.trim() ?? "";
      }
      const lines = box.innerText.split("\n").map((line) => line.trim()).filter(Boolean);
      const length = link.innerText.match(/\d+:\d\d(?::\d\d)?/)?.[0];
      const below = title && lines[lines.indexOf(title.split("\n")[0]) + 1];
      const video = href.match(/(?:v=|shorts\/)([\w-]{11})/)?.[1];
      return {
        id: href,
        title: title || link.ariaLabel || lines[0] || "",
        detail: [below, length].filter((part) => part && part !== title).join(" · "),
        image: video ? `https://i.ytimg.com/vi/${video}/mqdefault.jpg` : (link.querySelector("img")?.currentSrc ?? ""),
      };
    };
    const cards = [...links].map(describe).filter((card) => card.title);
    const isShort = (card) => card.id.includes("/shorts/");
    return {
      rows: [
        { title: this.watching() ? "Up next" : "", strip: false, cards: cards.filter((card) => !isShort(card)) },
        { title: "Shorts", strip: true, cards: cards.filter(isShort) },
      ].filter((row) => row.cards.length),
    };
  },

  // Fills the screen with the video, and stops once it's no longer the page's subject.
  arrange(video) {
    const player = document.querySelector("#movie_player");
    const on = location.pathname === "/watch" && !window.irisWindowed && Boolean(player?.getVideoData) && player.contains(video);
    const wasOn = document.documentElement.classList.contains("iris-fill");
    if (wasOn === on) return;
    if (!document.querySelector("#iris-fill")) {
      const style = document.createElement("style");
      style.id = "iris-fill";
      style.textContent = `
        html.iris-fill { overflow: hidden; }
        html.iris-fill ytd-app { background: #000 !important; }
        html.iris-fill :is(#masthead-container, #secondary, #below, #guide, ytd-mini-guide-renderer) { opacity: 0 !important; pointer-events: none !important; }
        html.iris-fill #movie_player { position: fixed !important; inset: 0 !important; width: 100vw !important; height: 100vh !important; z-index: 2147483000 !important; background: #000; }
        html.iris-fill #movie_player video { left: 0 !important; top: 0 !important; width: 100vw !important; height: 100vh !important; object-fit: contain; }
      `;
      document.head.append(style);
    }
    document.documentElement.classList.toggle("iris-fill", on);
    dispatchEvent(new Event("resize"));
  },

  player(video) {
    const player = document.querySelector("#movie_player");
    if (!player?.getVideoData || !player.contains(video)) return undefined;
    const { title, author, isLive, video_id: id } = player.getVideoData();
    const ad = player.classList.contains("ad-showing");
    const captions = player.getOption("captions", "tracklist", { includeAsr: true }) ?? [];
    const caption = player.isSubtitlesOn() ? player.getOption("captions", "track")?.vss_id : undefined;
    const rate = player.getPlaybackRate();
    const actions = [
      ad && this.adButton() && { id: "skip_ad", title: "Skip ad" },
      { id: "next", title: "Next video" },
      this.channel() && { id: "channel", title: "Go to channel" },
      { id: "fill", title: window.irisWindowed ? "Fill the screen" : "Show the page" },
    ];
    return {
      title: title || document.title,
      subtitle: ad ? "Ad" : author,
      image: id ? `https://i.ytimg.com/vi/${id}/hqdefault.jpg` : "",
      seekable: !ad && !isLive && player.getDuration() > 0,
      level: Math.round(player.getVolume()),
      muted: player.isMuted(),
      actions: actions.filter(Boolean),
      menus: [
        {
          title: "Subtitles",
          options: [
            { id: "captions:", title: "Off", on: !caption },
            ...captions.map((track) => ({ id: `captions:${track.vss_id}`, title: track.displayName, on: track.vss_id === caption })),
          ],
        },
        {
          title: "Speed",
          options: player.getAvailablePlaybackRates().map((speed) => ({ id: `speed:${speed}`, title: `${speed}×`, on: speed === rate })),
        },
      ].filter((menu) => menu.options.length > 1),
      play: () => player.playVideo(),
      pause: () => player.pauseVideo(),
      seek: (seconds) => player.seekTo(seconds, true),
      setAudio: (level, muted) => {
        player.setVolume(level);
        if (muted) player.mute();
        else player.unMute();
      },
    };
  },

  adButton: () =>
    [...document.querySelectorAll(".ytp-skip-ad-button, .ytp-ad-skip-button-modern, .ytp-ad-skip-button")].find(
      (button) => button.offsetWidth,
    ),

  channel: () => document.querySelector("ytd-video-owner-renderer a[href]")?.href,

  find(id, clickOn) {
    const player = document.querySelector("#movie_player");
    const [kind, value] = [id.slice(0, id.indexOf(":")), id.slice(id.indexOf(":") + 1)];
    if (id === "skip_ad") {
      // Only a real click of the mouse skips an ad.
      const button = this.adButton();
      return button && (() => clickOn(button));
    }
    if (id === "next") return () => player.nextVideo();
    if (id === "channel") return () => ({ navigate: this.channel() });
    if (id === "fill") return () => { window.irisWindowed = !window.irisWindowed; };
    if (kind === "speed") return () => player.setPlaybackRate(Number(value));
    if (kind === "captions") {
      return () => {
        if (!value) {
          if (player.isSubtitlesOn()) player.toggleSubtitles();
          return;
        }
        if (!player.isSubtitlesOn()) player.toggleSubtitlesOn();
        const tracks = player.getOption("captions", "tracklist", { includeAsr: true }) ?? [];
        player.setOption("captions", "track", tracks.find((track) => track.vss_id === value) ?? {});
      };
    }
    return this.links().get(id);
  },
}
