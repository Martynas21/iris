// Keeps a page that isn't on the TV silent, until it's shown again. It doesn't resume anything then.
(isQuiet) => {
  if (!isQuiet) {
    window.irisQuiet?.abort();
    window.irisQuiet = undefined;
    // The volume may have been changed in another app, so it's set again when the page is next read.
    window.irisAudio = undefined;
    return;
  }
  if (window.irisQuiet) return;
  window.irisQuiet = new AbortController();
  for (const media of document.querySelectorAll("video, audio")) media.pause();
  addEventListener("play", ({ target }) => target.pause(), { capture: true, signal: window.irisQuiet.signal });
}
