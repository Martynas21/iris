// Talks to Iris.

// Resolves to nothing if this phone has to pair again, which reloading the page leads to.
async function request(path, options) {
  const response = await fetch(path, options);
  if (response.status !== 401) return response;
  location.reload();
  return undefined;
}

// Browsers make a request that they might cache wait for an earlier one, which can be slow.
export const readPage = () => request("/api/page", { cache: "no-store" });

export const send = (command) =>
  request("/api/command", {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify(command),
  });
