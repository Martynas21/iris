(action, text, sites, openScreen) => {
  // How long a page gets to show something that its site's script knows.
  const PATIENCE = 2000;
  // Sites change, and what still works shouldn't break along with what doesn't.
  const attempt = (task) => {
    try {
      return task();
    } catch (error) {
      console.warn("Iris:", error);
    }
  };
  const site = sites.find((site) => site.host === location.hostname);
  const video = [...document.querySelectorAll("video")]
    .filter((video) => video.offsetWidth > innerWidth / 3)
    .sort((a, b) => b.offsetWidth * b.offsetHeight - a.offsetWidth * a.offsetHeight)[0];
  const player = video && {
    title: document.title,
    subtitle: "",
    image: "",
    position: video.currentTime,
    duration: Number.isFinite(video.duration) ? video.duration : 0,
    paused: video.paused,
    seekable: Number.isFinite(video.duration),
    level: Math.round(video.volume * 100),
    muted: video.muted,
    actions: [],
    menus: [],
    play: () => video.play(),
    pause: () => video.pause(),
    seek: (seconds) => { video.currentTime = seconds; },
    setAudio: (level, muted) => {
      video.volume = level / 100;
      video.muted = muted;
    },
    ...attempt(() => site?.player?.(video)),
  };
  const watching = Boolean(player) && (site?.watching?.() ?? true);

  const screen = () => openScreen(attempt(() => site?.known()) ?? [], watching);
  // Lists whatever is on the screen when the site's script finds nothing, or a popup is in the way.
  const fallback = (page) => {
    const isKnown = site && (watching || page.details || page.rows?.length);
    const current = screen();
    if (isKnown && !current.isBlocked()) {
      window.irisStuck = undefined;
      return {};
    }
    if (window.irisStuck?.url !== location.href) window.irisStuck = { url: location.href, since: Date.now() };
    if (Date.now() - window.irisStuck.since < PATIENCE) return {};
    const cards = current.cards();
    return cards.length ? { details: null, rows: [{ title: "On the TV", strip: false, cards }] } : {};
  };

  const pointer = () => {
    window.irisPointer ??= { x: innerWidth / 2, y: innerHeight / 2 };
    let dot = document.querySelector("#iris-pointer");
    if (!dot) {
      dot = document.createElement("div");
      dot.id = "iris-pointer";
      dot.style.cssText =
        "position:fixed;z-index:2147483647;width:24px;height:24px;margin:-12px;border:3px solid #101217;border-radius:50%;background:#f3f1ec;pointer-events:none;transition:opacity .3s";
      document.documentElement.append(dot);
    }
    dot.style.left = `${window.irisPointer.x}px`;
    dot.style.top = `${window.irisPointer.y}px`;
    dot.style.opacity = 1;
    clearTimeout(window.irisPointerTimer);
    window.irisPointerTimer = setTimeout(() => { dot.style.opacity = 0; }, 4000);
    return window.irisPointer;
  };
  const clamp = (value, max) => Math.min(Math.max(value, 0), max);

  const actions = {
    read() {
      const remembered = JSON.parse(text);
      if (remembered && watching && !window.irisAudio) {
        player.setAudio(remembered.level, remembered.muted);
        window.irisAudio = true;
      }
      const page = attempt(() => site?.read()) ?? {};
      return {
        url: location.href,
        searchable: Boolean(site),
        sections: site?.sections.map(({ id, title }) => ({ id, title })) ?? [],
        rows: [],
        details: null,
        ...page,
        ...attempt(() => fallback(page)),
        player: watching ? player : null,
      };
    },
    async toggle() {
      if (!player) return { done: "no_video" };
      if (player.paused) await player.play();
      else player.pause();
      return { done: player.paused ? "playing" : "paused" };
    },
    seek() {
      if (!player?.seekable) return { done: "no_video" };
      player.seek(clamp(Number(text), player.duration));
      return { done: "done" };
    },
    skip() {
      if (!player?.seekable) return { done: "no_video" };
      player.seek(clamp(player.position + Number(text), player.duration));
      return { done: "done" };
    },
    audio: () => (player ? { level: player.level, muted: player.muted } : null),
    set_audio() {
      const { level, muted } = JSON.parse(text);
      player?.setAudio(level, muted);
      window.irisAudio = true;
    },
    search: () => (site ? { navigate: site.search(text) } : { done: "no_card" }),
    select() {
      if (text.startsWith("screen:")) return screen().find(text) ?? { done: "no_card" };
      const section = site?.sections.find((section) => section.id === text);
      if (section) return { navigate: section.url };
      const target = site?.find(text);
      if (!target) return { done: "no_card" };
      if (typeof target === "function") return target() ?? { done: "done" };
      target.click();
      return { done: "opened" };
    },
    scroll() {
      const target = site?.find(text);
      if (target instanceof Element && !watching) {
        target.scrollIntoView({ block: "center", behavior: "smooth" });
      }
      return { done: "done" };
    },
    point() {
      const { x, y } = JSON.parse(text);
      const at = pointer();
      at.x = clamp(at.x + x * innerWidth, innerWidth - 1);
      at.y = clamp(at.y + y * innerWidth, innerHeight - 1);
      pointer();
      return { mouse: { ...at, action: "move", by: 0 } };
    },
    tap: () => ({ mouse: { ...pointer(), action: "click", by: 0 } }),
    wheel: () => ({ mouse: { ...pointer(), action: "scroll", by: Number(text) * innerHeight } }),
  };
  return actions[action]();
}
