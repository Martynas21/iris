// Also searches for every site that can't search itself.
{
  host: "www.google.com",
  pad: true,

  search(text) {
    const isWhole = /^https?:\/\/\S+$/i.test(text);
    const isAddress = isWhole || /^(?:[\p{L}\d-]+\.)+\p{L}{2,}(?::\d+)?(?:[/?#]\S*)?$/iu.test(text);
    const url = isAddress && URL.parse(isWhole ? text : `https://${text}`);
    if (url) return url.href;
    return `https://www.google.com/search?q=${encodeURIComponent(text)}`;
  },

  get sections() {
    const text = new URLSearchParams(location.search).get("q");
    if (!text) return [];
    const url = `https://www.google.com/search?q=${encodeURIComponent(text)}`;
    return [
      { id: "section:all", title: "All", url },
      { id: "section:images", title: "Images", url: `${url}&udm=2` },
      { id: "section:videos", title: "Videos", url: `${url}&udm=7` },
      { id: "section:news", title: "News", url: `${url}&tbm=nws` },
    ];
  },

  // The results are left to the touchpad, or to the list of what's on the screen.
  known: () => [],
  read: () => ({}),
  find: () => undefined,
}
