// Runs a headless Chrome and controls its tabs, for the tests that need a real browser.

import { spawn } from "node:child_process";
import { once } from "node:events";
import { mkdtemp, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { setTimeout as sleep } from "node:timers/promises";

const CHROME = process.env.CHROME ?? "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome";

function start(profile) {
  const chrome = spawn(CHROME, [
    "--headless=new",
    "--remote-debugging-port=0",
    `--user-data-dir=${profile}`,
    "--no-first-run",
    "--no-default-browser-check",
    "--disable-background-timer-throttling",
    "--disable-backgrounding-occluded-windows",
    "--disable-renderer-backgrounding",
    "about:blank",
  ], { stdio: ["ignore", "ignore", "pipe"] });
  const address = new Promise((resolve, reject) => {
    let output = "";
    chrome.on("error", reject);
    chrome.on("exit", (code) => reject(new Error(`Chrome stopped (${code}): ${output}`)));
    chrome.stderr.on("data", (data) => {
      output += data;
      const match = output.match(/DevTools listening on (\S+)/);
      if (match) resolve(match[1]);
    });
  });
  return { chrome, address };
}

async function connect(address) {
  const socket = new WebSocket(address);
  await once(socket, "open");
  const waiting = new Map();
  const listeners = new Map();
  const closed = new Error("the connection to Chrome is closed");
  let lastId = 0;
  socket.addEventListener("message", ({ data }) => {
    const { id, result, error, method, params, sessionId } = JSON.parse(data);
    if (!id) return listeners.get(sessionId)?.(method, params);
    const { resolve, reject } = waiting.get(id);
    waiting.delete(id);
    error ? reject(new Error(error.message)) : resolve(result);
  });
  socket.addEventListener("close", () => {
    for (const { reject } of waiting.values()) reject(closed);
  });
  const send = (method, params = {}, sessionId) =>
    new Promise((resolve, reject) => {
      if (socket.readyState !== WebSocket.OPEN) return reject(closed);
      waiting.set(++lastId, { resolve, reject });
      socket.send(JSON.stringify({ id: lastId, method, params, sessionId }));
    });
  return { send, listeners, disconnect: () => socket.close() };
}

async function openTab({ send, listeners }, onEvent) {
  // A context of its own gives each tab its own process, so that settings such as the locale can differ.
  const { browserContextId } = await send("Target.createBrowserContext");
  const { targetId } = await send("Target.createTarget", { url: "about:blank", browserContextId });
  const { sessionId } = await send("Target.attachToTarget", { targetId, flatten: true });
  if (onEvent) listeners.set(sessionId, onEvent);
  const command = (method, params) => send(method, params, sessionId);

  const evaluate = async (expression) => {
    const { result, exceptionDetails } = await command("Runtime.evaluate", { expression, awaitPromise: true, returnByValue: true });
    if (exceptionDetails) throw new Error(exceptionDetails.exception?.description ?? exceptionDetails.text);
    return result.value;
  };
  // Calls a function inside the page.
  const run = (fn, ...args) => evaluate(`(${fn})(...${JSON.stringify(args)})`);
  // Calls it until it returns something true, and returns whether that happened within the limit.
  const waitFor = async (fn, limit, ...args) => {
    const end = performance.now() + limit;
    while (!(await run(fn, ...args))) {
      if (performance.now() > end) return false;
      await sleep(20);
    }
    return true;
  };
  const resize = (size) => command("Emulation.setDeviceMetricsOverride", { deviceScaleFactor: 1, mobile: false, ...size });
  const close = () => send("Target.disposeBrowserContext", { browserContextId });
  return { command, evaluate, run, waitFor, resize, close };
}

export async function launchChrome() {
  const profile = await mkdtemp(join(tmpdir(), "iris-test-"));
  const { chrome, address } = start(profile);
  let connection;
  const close = async () => {
    connection?.disconnect();
    if (chrome.exitCode === null && chrome.pid) {
      const stopped = once(chrome, "exit");
      chrome.kill();
      await stopped;
    }
    // Chrome can start Google's updater, which holds on to this and would keep the tests from ending.
    chrome.stderr.destroy();
    await rm(profile, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 });
  };
  try {
    connection = await connect(await address);
  } catch (error) {
    await close();
    throw error;
  }
  return {
    // `onEvent` gets the method and parameters of each event in the tab, for the domains that are enabled.
    openTab: (onEvent) => openTab(connection, onEvent),
    disconnect: connection.disconnect,
    close,
  };
}
