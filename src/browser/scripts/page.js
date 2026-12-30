// Carries out one action on the page, and returns what it found or what Iris should do next.
({ action, argument }, sites, openScreen, fields) => {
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
  const google = sites.find((site) => site.host === "www.google.com");
  const largestVideo = () =>
    [...document.querySelectorAll("video")]
      .filter((video) => video.offsetWidth > innerWidth / 3)
      .sort((a, b) => b.offsetWidth * b.offsetHeight - a.offsetWidth * a.offsetHeight)[0];
  const openPlayer = () => {
    const video = largestVideo();
    const own = attempt(() => site?.player?.(video));
    if (!video && !own) return undefined;
    return {
      title: document.title,
      subtitle: "",
      image: "",
      position: video?.currentTime ?? 0,
      duration: video && Number.isFinite(video.duration) ? video.duration : 0,
      paused: video?.paused ?? true,
      seekable: Boolean(video && Number.isFinite(video.duration)),
      level: video ? Math.round(video.volume * 100) : 100,
      muted: video?.muted ?? false,
      actions: [],
      menus: [],
      play: () => video?.play(),
      pause: () => video?.pause(),
      seek: (seconds) => { if (video) video.currentTime = seconds; },
      setAudio: (level, muted) => {
        if (!video) return;
        video.volume = level / 100;
        video.muted = muted;
      },
      ...own,
      video,
      // The site's own player can appear after its video, and then has a volume of its own.
      isComplete: Boolean(own),
    };
  };
  const isWatching = () => Boolean(openPlayer()) && (site?.watching?.() ?? true);

  const setAudio = (player, { level, muted }) => {
    player.setAudio(level, muted);
    window.irisAudio = { video: player.video, isComplete: player.isComplete };
  };
  const hadAudio = ({ video, isComplete }) => window.irisAudio?.video === video && window.irisAudio.isComplete === isComplete;

  // Sends the page's sound to the TV, whatever the computer's own output is. Runs on every read, because
  // videos come and go, and so does the TV.
  const playOnTv = async () => {
    if (window.irisRouting || !navigator.mediaDevices) return;
    window.irisRouting = true;
    try {
      const devices = await navigator.mediaDevices.enumerateDevices();
      const tv = devices.find(({ kind, deviceId, label }) => kind === "audiooutput" && deviceId !== "default" && label.endsWith("(HDMI)"));
      // An empty ID is the computer's own output.
      const id = tv?.deviceId ?? "";
      const elsewhere = [...document.querySelectorAll("video, audio")].filter((media) => media.sinkId !== id);
      await Promise.all(elsewhere.map((media) => media.setSinkId(id)));
    } catch (error) {
      console.warn("Iris:", error);
    } finally {
      window.irisRouting = false;
    }
  };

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

  // Remembers that this page has filled the screen, until it's left or another tab covers it.
  const noteFullscreen = () => {
    if (window.irisFullscreen) return;
    window.irisFullscreen = true;
    const noted = new AbortController();
    const forget = () => {
      window.irisFullscreen = false;
      noted.abort();
    };
    addEventListener("pagehide", forget, { signal: noted.signal });
    document.addEventListener("visibilitychange", () => { if (document.visibilityState === "hidden") forget(); }, { signal: noted.signal });
  };

  const pointer = () => {
    window.irisPointer ??= { x: innerWidth / 2, y: innerHeight / 2 };
    let dot = document.querySelector("#iris-pointer");
    if (!dot) {
      dot = document.createElement("div");
      dot.id = "iris-pointer";
      dot.style.cssText =
        "position:fixed;z-index:2147483647;width:24px;height:24px;margin:-12px;border:3px solid #101217;border-radius:50%;background:#f3f1ec;pointer-events:none;transition:opacity .3s";
    }
    // Only what's inside the element that fills the screen can be seen. A video shows nothing inside it.
    const filling = document.fullscreenElement;
    const parent = filling && !(filling instanceof HTMLVideoElement) ? filling : document.documentElement;
    if (dot.parentElement !== parent) parent.append(dot);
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

  // Where a card's share of its row begins and ends, as heights on the screen. The cards of a row share
  // its height, so going through them one by one moves down the page evenly.
  const shareOf = (card, cards) => {
    const middleOf = (element) => {
      const { top, height } = element.getBoundingClientRect();
      return top + height / 2;
    };
    const height = card.getBoundingClientRect().height;
    const middle = middleOf(card);
    const isBeside = (other) => other && Math.abs(middleOf(other) - middle) < height / 2;
    const index = cards.indexOf(card);
    let first = index;
    let last = index;
    if (index >= 0) {
      while (isBeside(cards[first - 1])) first--;
      while (isBeside(cards[last + 1])) last++;
    }
    const above = index >= 0 && cards[first - 1] ? middle - middleOf(cards[first - 1]) : 0;
    const below = index >= 0 && cards[last + 1] ? middleOf(cards[last + 1]) - middle : 0;
    // Rows meet halfway. The first and the last row have a neighbour on one side only.
    const up = above > 0 ? above : below > 0 ? below : height;
    const down = below > 0 ? below : above > 0 ? above : height;
    const top = middle - up / 2;
    const share = (up + down) / 2 / (last - first + 1);
    return { start: top + (index - first) * share, end: top + (index - first + 1) * share };
  };

  // Moves part of the way on every frame. A new target only changes where that leads.
  const glideTo = (area, target) => {
    const PACE = 120;
    const top = clamp(target, area.scrollHeight - area.clientHeight);
    if (window.irisGlide?.area === area) {
      window.irisGlide.top = top;
      return;
    }
    const glide = { area, top, at: area.scrollTop };
    window.irisGlide = glide;
    let last = performance.now();
    const step = (now) => {
      if (window.irisGlide !== glide) return;
      // A page that was stuck carries on from there, instead of jumping.
      const passed = clamp(now - last, 50);
      last = now;
      glide.at += (glide.top - glide.at) * (1 - Math.exp(-passed / PACE));
      const isThere = Math.abs(glide.top - glide.at) < 0.5;
      if (isThere) {
        glide.at = glide.top;
        window.irisGlide = undefined;
      }
      area.scrollTo({ top: glide.at, behavior: "instant" });
      if (!isThere) requestAnimationFrame(step);
    };
    requestAnimationFrame(step);
  };

  const actions = {
    read() {
      const watching = isWatching();
      const fullscreen = Boolean(document.fullscreenElement);
      if (fullscreen) noteFullscreen();
      void playOnTv();
      attempt(() => site?.arrange?.(largestVideo()));
      const player = watching ? openPlayer() : null;
      if (argument && player && !hadAudio(player)) {
        setAudio(player, argument);
        Object.assign(player, argument);
      }
      const page = attempt(() => site?.read()) ?? {};
      return {
        url: location.href,
        fullscreen,
        searchable: true,
        pad: site?.pad ?? !site,
        sections: site?.sections.map(({ id, title }) => ({ id, title })) ?? [],
        rows: [],
        details: null,
        ...page,
        ...attempt(() => fallback(page)),
        field: attempt(() => fields.focused()) ?? null,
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
    pause() {
      const player = openPlayer();
      if (!player) return { done: "no_video" };
      if (!player.paused) player.pause();
      return { done: "paused" };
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
    search: () => ({ navigate: (site ?? google).search(argument) }),
    select() {
      if (argument.startsWith("option:")) return { done: fields.choose(argument) ? "done" : "no_card" };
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
      const [card, next] = [argument.card, argument.next].map((id) => id && site?.find(id, clickOn));
      if (!(card instanceof Element) || isWatching()) return { done: "done" };
      const cards = site.known();
      const { start, end } = shareOf(card, cards);
      const to = next instanceof Element ? shareOf(next, cards).start : end;
      const area = screen().areaAround(card);
      if (!area) return { done: "done" };
      const isPage = area === document.scrollingElement;
      const middle = isPage ? innerHeight / 2 : area.getBoundingClientRect().top + area.clientTop + area.clientHeight / 2;
      glideTo(area, area.scrollTop + start + (to - start) * argument.progress - middle);
      return { done: "done" };
    },
    point() {
      const at = pointer();
      at.x = clamp(at.x + argument.x * innerWidth, innerWidth - 1);
      at.y = clamp(at.y + argument.y * innerWidth, innerHeight - 1);
      return { move_to: { ...pointer(), field: attempt(() => fields.at(at)) ?? null } };
    },
    tap() {
      const choices = attempt(() => fields.choicesAt(pointer()));
      if (choices) return { choose: choices };
      window.irisRefusal = new Promise((resolve) => {
        const options = { once: true, signal: AbortSignal.timeout(1000) };
        document.addEventListener("fullscreenerror", ({ target }) => resolve(target), options);
      });
      return { click: pointer() };
    },
    get_field: () => fields.focused(),
    type: () => (fields.focus(argument.field) ? { insert: argument.text } : { done: "no_field" }),
    enter: () => (fields.focus(argument) ? { press_enter: null } : { done: "no_field" }),
    async fullscreen() {
      let element = document.documentElement;
      if (argument === "retry") {
        // The browser refuses within a few milliseconds.
        element = await Promise.race([window.irisRefusal, new Promise((resolve) => setTimeout(resolve, 100))]);
        if (!element) return { done: "done" };
        if (!(element instanceof Element)) element = document.documentElement;
      }
      if (argument === "leave") {
        if (document.fullscreenElement) await document.exitFullscreen();
        window.irisFullscreen = false;
        return { done: "windowed" };
      }
      if (document.fullscreenElement) {
        if (argument !== "toggle") return { done: "fullscreen" };
        await document.exitFullscreen();
        return { done: "windowed" };
      }
      if (argument === "restore" && window.irisFullscreen) return { done: "windowed" };
      try {
        await element.requestFullscreen();
      } catch {
        return { done: "refused" };
      }
      noteFullscreen();
      return { done: "fullscreen" };
    },
    wheel() {
      window.irisGlide = undefined;
      return { wheel: { ...pointer(), by: argument * innerHeight } };
    },
  };
  return actions[action]();
}
