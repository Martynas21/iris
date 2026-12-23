(action, id, sites) => {
  const site = sites.find((site) => site.host === location.hostname);
  if (action === "read") {
    return { url: location.href, searchable: Boolean(site), cards: [], details: null, ...site?.read() };
  }

  if (action === "search") return site?.search(id);

  const element = site?.find(id);
  if (!element) return "no_card";
  if (action === "select") {
    element.click();
    return "opened";
  }
  const watching = [...document.querySelectorAll("video")].some(
    (video) => !video.paused && video.offsetWidth > innerWidth / 3,
  );
  if (!watching) element.scrollIntoView({ block: "center", behavior: "smooth" });
  return "done";
}
