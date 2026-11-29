// Measures frame-to-frame time in the loupe (roadmap KPI S3: 95% of flips within
// 50 ms) without opening a window.
//
//   npm run measure:flips [-- --flips 150 --width 1920 --height 1080]
//
// It serves the interface from Vite with the `.demo/` sample (build that with
// `export_demo`), opens it in headless Edge or Chrome, presses real keys through
// the DevTools protocol and reads the flip log the app keeps itself (the one the
// inspector shows). Two runs: one flip every 250 ms, as when looking at each
// frame, and one every 33 ms, as when holding the arrow key down.
//
// What this does not cover: making previews. The demo's previews already exist,
// as they do in the desktop app once a shoot's cache has been filled. Edge is the
// engine behind the desktop window (WebView2), but headless it may draw without
// the graphics card; the renderer is printed with the result.

import { spawn } from "node:child_process";
import { existsSync, mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { createServer } from "vite";
import { parseFlipLog, summarize, TARGET_MS } from "../src/lib/timing.ts";

const root = resolve(fileURLToPath(import.meta.url), "../..");
const FLIPS_KEY = "framescout-flip-timings";
const RUNS = [
  { name: "one flip every 250 ms", pace: 250, gate: true },
  { name: "arrow key held (33 ms)", pace: 33, gate: false }
];

function option(name, fallback) {
  const index = process.argv.indexOf(`--${name}`);
  const value = index < 0 ? fallback : Number(process.argv[index + 1]);
  if (!Number.isInteger(value) || value <= 0) throw new Error(`--${name} needs a whole number`);
  return value;
}

function findBrowser() {
  const candidates = [
    process.env.FRAMESCOUT_BROWSER,
    "C:/Program Files (x86)/Microsoft/Edge/Application/msedge.exe",
    "C:/Program Files/Microsoft/Edge/Application/msedge.exe",
    "C:/Program Files/Google/Chrome/Application/chrome.exe"
  ];
  const found = candidates.find((path) => path && existsSync(path));
  if (!found) throw new Error("No Edge or Chrome found. Set FRAMESCOUT_BROWSER to a Chromium browser.");
  return found;
}

const sleep = (ms) => new Promise((done) => setTimeout(done, ms));

async function until(what, check, timeout = 20_000) {
  const deadline = Date.now() + timeout;
  for (;;) {
    const value = await check();
    if (value) return value;
    if (Date.now() > deadline) throw new Error(`timed out waiting for ${what}`);
    await sleep(50);
  }
}

/** A DevTools protocol connection: `send(method, params, sessionId)`. */
async function connect(url) {
  const socket = new WebSocket(url);
  await new Promise((opened, failed) => {
    socket.addEventListener("open", opened, { once: true });
    socket.addEventListener("error", () => failed(new Error("could not reach the browser")), { once: true });
  });
  const waiting = new Map();
  let lastId = 0;
  socket.addEventListener("message", (event) => {
    const message = JSON.parse(event.data);
    const reply = waiting.get(message.id);
    if (!reply) return;
    waiting.delete(message.id);
    if (message.error) reply.failed(new Error(message.error.message));
    else reply.done(message.result);
  });
  return {
    send(method, params = {}, sessionId) {
      const id = (lastId += 1);
      socket.send(JSON.stringify({ id, method, params, sessionId }));
      return new Promise((done, failed) => waiting.set(id, { done, failed }));
    },
    close: () => socket.close()
  };
}

async function measure() {
  const flips = option("flips", 150);
  const width = option("width", 1920);
  const height = option("height", 1080);
  if (!existsSync(join(root, ".demo/manifest.json"))) {
    throw new Error(
      "No .demo/manifest.json. Build the sample first:\n" +
        "  cargo run --release -p framescout-core --example export_demo -- .demo 160 <folder> <folder>"
    );
  }
  const manifest = JSON.parse(readFileSync(join(root, ".demo/manifest.json"), "utf8"));
  const shoots = manifest.shoots.filter((shoot) => manifest.photos[shoot.id].length > flips);
  if (shoots.length === 0) throw new Error(`No demo shoot has more than ${flips} photos; lower --flips.`);

  const server = await createServer({
    root,
    logLevel: "error",
    server: { host: "127.0.0.1", port: 0, strictPort: false }
  });
  await server.listen();
  const origin = `http://127.0.0.1:${server.httpServer.address().port}/`;

  const profile = mkdtempSync(join(tmpdir(), "framescout-flips-"));
  const browser = spawn(
    findBrowser(),
    [
      "--headless=new",
      "--remote-debugging-port=0",
      `--user-data-dir=${profile}`,
      `--window-size=${width},${height}`,
      "--no-first-run",
      "--no-default-browser-check",
      "--disable-extensions",
      "about:blank"
    ],
    { stdio: "ignore" }
  );

  let devtools;
  try {
    const portFile = join(profile, "DevToolsActivePort");
    const [port, path] = await until("the browser", () => {
      const lines = existsSync(portFile) ? readFileSync(portFile, "utf8").trim().split("\n") : [];
      return lines.length >= 2 && lines;
    });
    devtools = await connect(`ws://127.0.0.1:${port.trim()}${path.trim()}`);
    const { product } = await devtools.send("Browser.getVersion");

    const results = [];
    for (const [index, run] of RUNS.entries()) {
      // A new page and a different shoot (where there is one) for each run, so
      // no run finds its images already loaded.
      const shoot = shoots[index % shoots.length];
      const { targetId } = await devtools.send("Target.createTarget", { url: "about:blank" });
      const { sessionId } = await devtools.send("Target.attachToTarget", { targetId, flatten: true });
      const page = (method, params) => devtools.send(method, params, sessionId);
      const evaluate = async (expression) => {
        const reply = await page("Runtime.evaluate", { expression, returnByValue: true, awaitPromise: true });
        if (reply.exceptionDetails) throw new Error(reply.exceptionDetails.exception?.description ?? "page script failed");
        return reply.result.value;
      };
      const press = async (key, code, keyCode, text) => {
        const event = { key, code, windowsVirtualKeyCode: keyCode, nativeVirtualKeyCode: keyCode };
        await page("Input.dispatchKeyEvent", { ...event, type: text ? "keyDown" : "rawKeyDown", text });
        await page("Input.dispatchKeyEvent", { ...event, type: "keyUp" });
      };

      await page("Emulation.setDeviceMetricsOverride", { width, height, deviceScaleFactor: 1, mobile: false });
      await page("Emulation.setFocusEmulationEnabled", { enabled: true });
      await page("Page.enable");
      // The profile's storage outlives a page, so empty the log before the app reads it.
      await page("Page.addScriptToEvaluateOnNewDocument", {
        source: `localStorage.removeItem(${JSON.stringify(FLIPS_KEY)});`
      });
      await page("Page.navigate", { url: origin });
      await page("Page.bringToFront");

      await until("the library", () => evaluate(`document.querySelectorAll(".shoot-card").length > 0`));
      const opened = await evaluate(
        `(() => {
          const card = [...document.querySelectorAll(".shoot-card")].find((item) => item.title === ${JSON.stringify(shoot.root)});
          card?.click();
          return Boolean(card);
        })()`
      );
      if (!opened) throw new Error(`demo shoot ${shoot.name} is not in the library`);
      await until("the contact sheet", () => evaluate(`Boolean(document.querySelector(".view-grid"))`));
      await press("e", "KeyE", 69, "e");
      await until("the loupe", () =>
        evaluate(`(() => {
          const image = document.querySelector(".loupe-image:not(.is-standin)");
          return Boolean(image && image.complete && image.naturalWidth > 0);
        })()`)
      );
      await sleep(1000);

      for (let flip = 0; flip < flips; flip += 1) {
        const started = performance.now();
        await press("ArrowRight", "ArrowRight", 39);
        await sleep(Math.max(0, run.pace - (performance.now() - started)));
      }
      await sleep(1500);

      const summary = summarize(parseFlipLog(await evaluate(`localStorage.getItem(${JSON.stringify(FLIPS_KEY)})`)));
      const frame = await evaluate(`document.querySelector(".vf-frame")?.textContent ?? ""`);
      const renderer = await evaluate(
        `(() => {
          const gl = document.createElement("canvas").getContext("webgl");
          const info = gl?.getExtension("WEBGL_debug_renderer_info");
          return info ? gl.getParameter(info.UNMASKED_RENDERER_WEBGL) : "unknown";
        })()`
      );
      const preview = manifest.photos[shoot.id][0];
      results.push({ run, summary, frame, renderer, shoot: shoot.name, source: `${preview.width} × ${preview.height}` });
      await devtools.send("Target.closeTarget", { targetId });
    }

    console.log(`\nFrame-to-frame time in the loupe, ${flips} flips per run, ${width} × ${height}`);
    console.log(`${product}, renderer: ${results[0].renderer}`);
    console.log(`Sample: demo previews made from ${results[0].source} camera JPEGs\n`);
    let failed = false;
    for (const { run, summary, frame, shoot } of results) {
      if (!summary || summary.shown === 0) {
        console.log(`${run.name}: nothing was measured (ended on frame ${frame || "?"})`);
        failed = true;
        continue;
      }
      const within = Math.floor(summary.withinTarget * 1000) / 10;
      console.log(`${run.name}  [${shoot}, ended on frame ${frame}]`);
      console.log(
        `  shown ${summary.shown}   median ${summary.median} ms   95% within ${summary.p95} ms   slowest ${summary.slowest} ms`
      );
      console.log(
        `  ${within}% within ${TARGET_MS} ms   stand-in first: ${summary.standins}   overtaken by the next key: ${summary.overtaken}`
      );
      if (run.gate) {
        // Every flip must have ended at its preview: none skipped, none left unfinished.
        const met = summary.p95 <= TARGET_MS && summary.shown === flips && summary.overtaken === 0;
        console.log(`  S3 (95% within ${TARGET_MS} ms): ${met ? "met" : "NOT met"}`);
        failed ||= !met;
      }
    }
    return failed ? 1 : 0;
  } finally {
    await devtools?.send("Browser.close").catch(() => undefined);
    devtools?.close();
    browser.kill();
    await server.close();
    await sleep(300);
    try {
      rmSync(profile, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 });
    } catch {
      // The browser may still hold its profile for a moment; it is in the temp folder.
    }
  }
}

measure().then(
  (code) => process.exit(code),
  (error) => {
    console.error(error.message);
    process.exit(2);
  }
);
