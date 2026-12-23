(action, id, sites) => {
  const site = sites.find((site) => site.host === location.hostname);
  if (action === "read") {
    return { url: location.href, cards: [], details: null, ...site?.read() };
  }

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
