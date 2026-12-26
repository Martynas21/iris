{
  host: "www.netflix.com",

  search: (text) => `https://www.netflix.com/search?q=${encodeURIComponent(text)}`,

  sections: [
    { id: "section:home", title: "Home", url: "https://www.netflix.com/browse" },
    { id: "section:series", title: "Series", url: "https://www.netflix.com/browse/genre/83" },
    { id: "section:films", title: "Films", url: "https://www.netflix.com/browse/genre/34399" },
    { id: "section:list", title: "My List", url: "https://www.netflix.com/browse/my-list" },
    { id: "section:profiles", title: "Profiles", url: "https://www.netflix.com/ProfilesGate" },
  ],

  watching: () => location.pathname.startsWith("/watch"),

  modal: () => document.querySelector('[data-uia*="DETAIL_MODAL"]'),

  number: (link) => link.href.match(/(?:[?&]jbv=|\/title\/|\/watch\/)(\d+)/)?.[1],

  rows() {
    const rows = new Map();
    for (const link of document.querySelectorAll("a[href]")) {
      const number = this.number(link);
      if (!number || !link.querySelector("img")) continue;
      const section = link.closest('[data-uia^="carousel-row-section"]');
      const index = section?.dataset.uia.split("-").at(-1) ?? "";
      if (!rows.has(index)) rows.set(index, { section, links: new Map() });
      const { links } = rows.get(index);
      const id = `title:${index}:${number}`;
      if (!links.has(id)) links.set(id, link);
    }
    return rows;
  },

  // Netflix has two versions of its "Who's watching?" page.
  profiles() {
    const profiles = document.querySelectorAll('.profile-link, [data-uia^="profile-selector+tile"]');
    return new Map([...profiles].map((profile, index) => [`profile:${index}`, profile]));
  },

  episodes() {
    const episodes = this.modal()?.querySelectorAll(".episode-item") ?? [];
    return new Map([...episodes].map((episode, index) => [`episode:${index}:${episode.ariaLabel}`, episode]));
  },

  similar() {
    const items = this.modal()?.querySelectorAll('[data-uia="titleCard--container"]:not(.episode-item)') ?? [];
    const suggestions = [...items].filter((item) => !item.closest('[data-uia^="trailersAndMore"]'));
    return new Map(suggestions.map((item, index) => [`similar:${index}`, item]));
  },

  seasons() {
    const items = this.modal()?.querySelectorAll('[data-uia="dropdown-menu-item"]') ?? [];
    return new Map([...items].map((item, index) => [`season:${index}`, item]));
  },

  modalButtons() {
    const modal = this.modal();
    const list = modal?.querySelector('[data-uia="add-to-my-list"], [data-uia="remove-from-my-list"]');
    const label = (element) => element.ariaLabel || element.innerText.trim();
    const season = modal?.querySelector('[data-uia="episode-selector"] [data-uia="dropdown-toggle"]');
    const buttons = [
      ["play", modal?.querySelector('[data-uia="play-button"]'), label],
      ["list", list, () => (list.dataset.uia === "add-to-my-list" ? "Add to My List" : "Remove from My List")],
      ["season", season, () => season.innerText.trim()],
      ["close", modal?.querySelector('[data-uia="previewModal-closebtn"]'), () => "Close"],
    ];
    return new Map(buttons.filter(([, element]) => element).map(([id, element, title]) => [id, { element, title: title(element) }]));
  },

  read() {
    if (this.watching()) return {};
    const card = ([id, element], detail) => ({
      id,
      title: element.ariaLabel || element.querySelector("img")?.alt || element.innerText.trim(),
      detail: detail ?? "",
      image: element.querySelector("img")?.currentSrc ?? "",
    });

    const profiles = [...this.profiles()].map((profile) => card(profile));
    if (profiles.length && /^\/(browse|ProfilesGate)/.test(location.pathname) && !this.rows().size) {
      // Nothing else opens until someone picks a profile.
      return { searchable: false, sections: [], rows: [{ title: "Who's watching?", strip: false, cards: profiles }] };
    }

    const modal = this.modal();
    if (modal) {
      const number = new URLSearchParams(location.search).get("jbv");
      const link = [...document.querySelectorAll("a[href]")].find(
        (link) => this.number(link) === number && link.querySelector("img") && !modal.contains(link),
      );
      const { title, image } = link ? card(["", link]) : { title: "", image: "" };
      const episodes = [...this.episodes()].map((episode) =>
        card(episode, episode[1].querySelector(".duration")?.innerText.trim()),
      );
      const similar = [...this.similar()].map((item) => card(item)).filter((item) => item.title);
      window.irisPoster = { title, image };
      const seasons = [...this.seasons()].map(([id, item]) => ({ id, title: item.innerText.trim(), on: false }));
      return {
        details: {
          title,
          image,
          synopsis: modal.querySelector('[data-uia="preview-modal-synopsis"]')?.innerText.trim() ?? "",
          actions: [...this.modalButtons()].map(([id, { title }]) => ({ id, title })),
          menus: seasons.length ? [{ title: "Season", options: seasons }] : [],
        },
        rows: [
          { title: "Episodes", strip: false, cards: episodes },
          { title: "More like this", strip: false, cards: similar },
        ].filter((row) => row.cards.length),
      };
    }

    window.irisPoster = undefined;
    return {
      rows: [...this.rows().values()].map(({ section, links }) => ({
        title: section?.querySelector("h2")?.innerText.trim() ?? "",
        strip: Boolean(section),
        cards: [...links].map((link) => card(link)),
      })),
    };
  },

  known() {
    if (this.modal()) return [...this.modalButtons().values()].map(({ element }) => element);
    return [...this.rows().values()].flatMap(({ links }) => [...links.values()]);
  },

  playerButtons() {
    const labels = [
      [/^player-skip-intro/, "Skip intro"],
      [/^player-skip-recap/, "Skip recap"],
      [/^player-skip/, "Skip"],
      [/^next-episode-seamless|^control-next/, "Next episode"],
      [/^watch-credits/, "Watch credits"],
      [/^interrupt-autoplay-continue/, "Continue watching"],
    ];
    const buttons = new Map();
    for (const button of document.querySelectorAll("button[data-uia]")) {
      const title = labels.find(([name]) => name.test(button.dataset.uia))?.[1];
      if (title && !buttons.has(title)) buttons.set(title, button);
    }
    return buttons;
  },

  controls() {
    const players = window.netflix?.appContext?.state?.playerApp?.getAPI?.()?.videoPlayer;
    const session = players?.getAllPlayerSessionIds().find((id) => id.startsWith("watch"));
    return session && players.getVideoPlayerBySessionId(session);
  },

  player() {
    const player = this.watching() && this.controls();
    if (!player) return { seekable: false };
    const metadata = document.querySelector('[data-uia="video-title"]')?.innerText.split("\n").filter(Boolean) ?? [];
    if (metadata.length) window.irisTitle = { path: location.pathname, metadata };
    const [title, ...rest] = window.irisTitle?.path === location.pathname ? window.irisTitle.metadata : [window.irisPoster?.title || "Netflix"];
    const menu = (kind, title, tracks, current) => ({
      title,
      options: (tracks ?? []).map((track) => ({
        id: `${kind}:${track.trackId}`,
        title: track.displayName,
        on: track.trackId === current?.trackId,
      })),
    });
    return {
      title,
      subtitle: rest.join(" "),
      image: window.irisPoster?.image ?? "",
      position: player.getCurrentTime() / 1000,
      duration: player.getDuration() / 1000,
      seekable: player.getDuration() > 0,
      actions: [...this.playerButtons().keys()].map((title) => ({ id: `player:${title}`, title })),
      menus: [
        menu("subtitles", "Subtitles", player.getTimedTextTrackList(), player.getTimedTextTrack()),
        menu("audio", "Audio", player.getAudioTrackList(), player.getAudioTrack()),
      ].filter((menu) => menu.options.length > 1),
      play: () => player.play(),
      pause: () => player.pause(),
      seek: (seconds) => player.seek(Math.round(seconds * 1000)),
    };
  },

  find(id) {
    const [kind] = id.split(":", 1);
    const value = id.slice(kind.length + 1);
    if (kind === "player") return this.playerButtons().get(value);
    if (kind === "subtitles" || kind === "audio") {
      const player = this.controls();
      const tracks = kind === "audio" ? player?.getAudioTrackList() : player?.getTimedTextTrackList();
      const track = tracks?.find((track) => track.trackId === value);
      if (!track) return undefined;
      return () => void (kind === "audio" ? player.setAudioTrack(track) : player.setTimedTextTrack(track));
    }
    if (kind === "title") return [...this.rows().values()].map(({ links }) => links.get(id)).find(Boolean);
    return this.modalButtons().get(id)?.element ?? this.episodes().get(id) ?? this.similar().get(id) ?? this.seasons().get(id) ?? this.profiles().get(id);
  },
}
