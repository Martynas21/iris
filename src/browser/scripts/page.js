// Carries out one action on the page, and returns what it found or what Iris should do next.
({ action, argument }, sites, openScreen) => {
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
  const largestVideo = () =>
    [...document.querySelectorAll("video")]
      .filter((video) => video.offsetWidth > innerWidth / 3)
      .sort((a, b) => b.offsetWidth * b.offsetHeight - a.offsetWidth * a.offsetHeight)[0];
  const openPlayer = () => {
    const video = largestVideo();
    if (!video) return undefined;
    const own = attempt(() => site?.player?.(video));
    return {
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
      ...own,
      video,
      // The site's own player can appear after its video, and then has a volume of its own.
      isComplete: Boolean(own),
    };
  };
  const isWatching = () => Boolean(largestVideo()) && (site?.watching?.() ?? true);

  const setAudio = (player, { level, muted }) => {
    player.setAudio(level, muted);
    window.irisAudio = { video: player.video, isComplete: player.isComplete };
  };
  const hadAudio = ({ video, isComplete }) => window.irisAudio?.video === video && window.irisAudio.isComplete === isComplete;

  const screen = () => openScreen(attempt(() => site?.known()) ?? [], isWatching());
  // Lists whatever is on the screen when the site's script finds nothing, or a popup is in the way.
  const fallback = (page) => {
    const isKnown = site && (isWatching() || page.details || page.rows?.length);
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
  const clickOn = (element) => {
    const { x, y, width, height } = element.getBoundingClientRect();
    return { click: { x: x + width / 2, y: y + height / 2 } };
  };
  const clamp = (value, max) => Math.min(Math.max(value, 0), max);

  const actions = {
    read() {
      const watching = isWatching();
      attempt(() => site?.arrange?.(largestVideo()));
      const player = watching ? openPlayer() : null;
      if (argument && player && !hadAudio(player)) {
        setAudio(player, argument);
        Object.assign(player, argument);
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
        player: player && { ...player, video: undefined },
      };
    },
    async toggle() {
      const player = openPlayer();
      if (!player) return { done: "no_video" };
      if (player.paused) await player.play();
      else player.pause();
      return { done: player.paused ? "playing" : "paused" };
    },
    seek() {
      const player = openPlayer();
      if (!player?.seekable) return { done: "no_video" };
      player.seek(clamp(argument, player.duration));
      return { done: "done" };
    },
    skip() {
      const player = openPlayer();
      if (!player?.seekable) return { done: "no_video" };
      player.seek(clamp(player.position + argument, player.duration));
      return { done: "done" };
    },
    get_audio() {
      const player = openPlayer();
      return player ? { level: player.level, muted: player.muted } : null;
    },
    set_audio() {
      const player = openPlayer();
      if (player) setAudio(player, argument);
    },
    search: () => (site ? { navigate: site.search(argument) } : { done: "no_card" }),
    select() {
      const current = screen();
      if (current.owns(argument)) return current.find(argument) ?? { done: "no_card" };
      const section = site?.sections.find((section) => section.id === argument);
      if (section) return { navigate: section.url };
      const target = site?.find(argument, clickOn);
      if (!target) return { done: "no_card" };
      if (typeof target === "function") return target() ?? { done: "done" };
      target.click();
      return { done: "opened" };
    },
    scroll_to() {
      const target = site?.find(argument, clickOn);
      if (target instanceof Element && !isWatching()) {
        target.scrollIntoView({ block: "center", behavior: "smooth" });
      }
      return { done: "done" };
    },
    point() {
      const at = pointer();
      at.x = clamp(at.x + argument.x * innerWidth, innerWidth - 1);
      at.y = clamp(at.y + argument.y * innerWidth, innerHeight - 1);
      return { move_to: pointer() };
    },
    tap: () => ({ click: pointer() }),
    wheel: () => ({ wheel: { ...pointer(), by: argument * innerHeight } }),
  };
  return actions[action]();
}
