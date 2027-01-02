#!/usr/bin/env bun
/**
 * Fast headless Chromium smoke test for the built desktop UI.
 * Catches module TDZ crashes, blank/black screen renders, and broken core views before install.
 */
import { execFileSync } from "node:child_process";
import { existsSync, readdirSync } from "node:fs";
import { join, resolve } from "node:path";
import { chromium } from "playwright";

const dist = resolve(import.meta.dirname, "../dist");
if (!existsSync(join(dist, "index.html"))) {
  console.error("Missing packages/desktop/dist/index.html — run build:renderer first.");
  process.exit(1);
}

function findBrowserExecutable(): string | undefined {
  if (process.env.SATURN_E2E_EXECUTABLE && existsSync(process.env.SATURN_E2E_EXECUTABLE)) {
    return process.env.SATURN_E2E_EXECUTABLE;
  }
  for (const bin of ["google-chrome", "chromium", "chromium-browser"]) {
    try {
      const hit = execFileSync("which", [bin], { encoding: "utf8", stdio: ["ignore", "pipe", "ignore"] }).trim();
      if (hit && existsSync(hit)) return hit;
    } catch {}
  }
  try {
    const entries = readdirSync("/nix/store")
      .filter((n) => /chromium-\d/.test(n) && !n.includes("sandbox") && !n.includes("unwrapped"))
      .sort()
      .reverse();
    for (const dir of entries) {
      const candidate = join("/nix/store", dir, "bin", "chromium");
      if (existsSync(candidate)) return candidate;
    }
  } catch {}
  return undefined;
}

const server = Bun.serve({
  port: 0,
  hostname: "127.0.0.1",
  fetch: async (req) => {
    const pathname = new URL(req.url).pathname;
    if (pathname === "/favicon.ico") return new Response(null, { status: 204 });
    const file = Bun.file(join(dist, pathname === "/" ? "index.html" : pathname));
    return (await file.exists()) ? new Response(file) : new Response("not found", { status: 404 });
  },
});

const executablePath = findBrowserExecutable();
const pageErrors: string[] = [];
const consoleErrors: string[] = [];

const browser = await chromium.launch({
  headless: true,
  ...(executablePath ? { executablePath } : {}),
  args: ["--no-sandbox", "--disable-gpu"],
});

try {
  const ctx = await browser.newContext({ viewport: { width: 1280, height: 800 } });
  const page = await ctx.newPage();
  page.on("pageerror", (err) => pageErrors.push(err.stack || err.message || String(err)));
  page.on("console", (msg) => {
    if (msg.type() === "error") {
      const text = msg.text();
      // Expected when saturnd isn't running during isolated UI smoke check
      if (/WebSocket|ERR_CONNECTION_REFUSED|saturnd/i.test(text)) return;
      consoleErrors.push(text);
    }
  });

  await page.goto(`http://127.0.0.1:${server.port}/`, { waitUntil: "domcontentloaded", timeout: 15_000 });
  await page.waitForSelector(".app .sidebar", { timeout: 10_000 });
  await page.waitForSelector(".app .main", { timeout: 10_000 });

  const layout = await page.evaluate(() => {
    const root = document.getElementById("root");
    const app = document.querySelector(".app");
    const side = document.querySelector(".sidebar");
    const main = document.querySelector(".main");
    return {
      rootChildren: root?.childElementCount ?? 0,
      theme: document.documentElement.dataset.theme,
      preset: document.documentElement.dataset.themePreset,
      frame: document.documentElement.dataset.pageFrame,
      appRect: app?.getBoundingClientRect().toJSON(),
      sideWidth: side?.getBoundingClientRect().width ?? 0,
      mainWidth: main?.getBoundingClientRect().width ?? 0,
    };
  });

  if (layout.rootChildren === 0 || layout.sideWidth < 100 || layout.mainWidth < 200) {
    throw new Error(`UI failed to render visibly: ${JSON.stringify(layout)}`);
  }

  // Exercise Settings -> Appearance, Voice, General and Usage -> Limits
  await page.click('button[aria-label="Settings"]');
  await page.waitForSelector(".appearance-modes", { timeout: 5_000 });
  // Verify the exact text that leaves the dialog without touching GitHub or the real clipboard.
  await page.evaluate(() => {
    Object.defineProperty(navigator, "clipboard", { configurable: true, value: {
      writeText: async (body: string) => { document.body.dataset.report = body; },
    } });
    window.open = (url) => { document.body.dataset.issueUrl = String(url); return window; };
  });
  await page.click('.settings-tab:has-text("Report a bug")');
  const report = page.locator("dialog.bug-report");
  await report.locator("textarea").first().fill("Stuck here");
  await report.locator("textarea").last().fill("Edited diagnostics");
  await report.getByText("Copy & open GitHub").click();
  await page.waitForFunction(() => document.body.dataset.issueUrl !== undefined, undefined, {timeout: 3000});
  const sent = await page.evaluate(() => ({ ...document.body.dataset }));
  if (sent.report !== "Stuck here\n\nEdited diagnostics" || sent.issueUrl !== "https://github.com/solidt-io/Saturn/issues/new")
    throw new Error("Report contents or destination changed");
  await page.keyboard.press("Escape");
  await report.waitFor({state: "detached", timeout: 3000});
  await page.click('button:has-text("Light")');
  await page.click('button:has-text("Dark")');
  await page.click('button:has-text("Inset · Left rail")');
  await page.waitForSelector(".nav-rail", { timeout: 5_000 });
  await page.click('button[aria-label="Close settings"]');
  await page.waitForSelector(".settings-split", { state: "detached", timeout: 5_000 });
  await page.click('.nav-rail button[aria-label="Settings"]');
  await page.click('button:has-text("Inset · Bottom links")');
  await page.click('.settings-tab:has-text("Voice")');
  await page.waitForSelector(".voice-table", { timeout: 5_000 });
  await page.click('.settings-tab:has-text("General")');
  await page.click('button[aria-label="Usage"]');
  await page.click('button:has-text("Limits")');

  // A theme must never put the dialog into the main column's flex layout.
  await page.evaluate(() => { document.documentElement.dataset.themePreset = "saturn-planet"; });
  await page.click(".sidebar .new-thread", { timeout: 5000 });
  const originalSize = page.viewportSize()!;
  for (const size of [originalSize, { width: 1260, height: 1390 }]) {
    await page.setViewportSize(size);
    const bounds = await page.locator(".new-session").evaluate(sheet => {
      const backdrop = sheet.closest(".overlay")!;
      const rect = sheet.getBoundingClientRect();
      return {
        preset: document.documentElement.dataset.themePreset,
        position: getComputedStyle(backdrop).position,
        top: rect.top, bottom: rect.bottom, height: innerHeight,
      };
    }, undefined, { timeout: 5000 });
    if (bounds.preset !== "saturn-planet" || bounds.position !== "fixed" ||
        bounds.top < 0 || bounds.bottom > bounds.height) {
      throw new Error("New thread layout failed: " + JSON.stringify(bounds));
    }
  }
  await page.setViewportSize(originalSize);

  // Exercise the same transparent canvas that the desktop places over the recording.
  await page.goto(`http://127.0.0.1:${server.port}/overlay.html`);
  await page.evaluate(() => window.__overlay!({ draw: true, recording: true, bare: true }));
  const stroke = async (x: number, y: number, endX: number, endY: number) => {
    await page.mouse.move(x, y);
    await page.mouse.down();
    await page.mouse.move(endX, endY, { steps: 4 });
    await page.mouse.up();
  };
  const alpha = (x: number, y: number) => page.evaluate(([x, y]) =>
    document.querySelector("canvas")!.getContext("2d")!.getImageData(x!, y!, 1, 1).data[3]!, [x, y]);
  await stroke(100, 150, 400, 150);
  if (await alpha(200, 150) !== 255) throw new Error("Missing pen stroke");
  await page.keyboard.press("h");
  await stroke(100, 250, 400, 250);
  const marker = await alpha(200, 255);
  if (!marker || marker === 255) throw new Error("Expected translucent highlighter");
  await page.keyboard.press("e");
  await stroke(200, 120, 200, 280);
  if (await alpha(200, 150) || await alpha(200, 250) || !await alpha(300, 150)) throw new Error("Eraser failed");
  await page.keyboard.press("Control+z");
  if (await alpha(200, 150) !== 255) throw new Error("Undo eraser failed");
  await page.mouse.move(640, 790);
  await page.locator("#stop").waitFor({ state: "visible", timeout: 2000 });
  await page.locator("#clear").click();
  if (await alpha(200, 150) || await alpha(300, 250)) throw new Error("Clear all failed");

  if (pageErrors.length > 0) {
    throw new Error(`Uncaught page errors during boot smoke test:\n${pageErrors.join("\n---\n")}`);
  }
  if (consoleErrors.length > 0) {
    throw new Error(`Console errors during boot smoke test:\n${consoleErrors.join("\n")}`);
  }

  console.log(
    `Smoke boot OK (${layout.preset} / ${layout.theme} / ${layout.frame}, sidebar ${Math.round(layout.sideWidth)}px, main ${Math.round(layout.mainWidth)}px)`,
  );
} finally {
  await browser.close();
  server.stop(true);
}
