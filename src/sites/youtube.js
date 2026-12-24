{
  host: "www.youtube.com",

  search: (text) => `https://www.youtube.com/results?search_query=${encodeURIComponent(text)}`,

  links() {
    const links = new Map();
    for (const link of document.querySelectorAll('a[href^="/watch?v="], a[href^="/shorts/"]')) {
      const { width, height } = link.getBoundingClientRect();
      if (width >= 120 && height >= 60 && !links.has(link.href)) links.set(link.href, link);
    }
    return links;
  },

  read() {
    const links = this.links();
    const elements = new Set(links.values());
    const title = (link) => {
      for (let box = link; box && box !== document.body; box = box.parentElement) {
        if ([...box.querySelectorAll("a[href]")].some((other) => other !== link && elements.has(other))) break;
        const heading = box.querySelector("h1, h2, h3, h4")?.innerText.trim();
        if (heading) return heading;
      }
      return link.ariaLabel || link.innerText.trim();
    };
    const image = (href) => {
      const video = href.match(/(?:v=|shorts\/)([\w-]{11})/)?.[1];
      return video ? `https://i.ytimg.com/vi/${video}/mqdefault.jpg` : "";
    };
    const cards = [...links]
      .map(([href, link]) => ({ id: href, title: title(link), image: image(href) }))
      .filter((card) => card.title);
    return { cards };
  },

  find(id) {
    return this.links().get(id);
  },
}
