// Drives the built UI in a real browser against a real saturnd. Only the Electrobun bridge is faked.
// `bun e2e` from the repo root builds saturnd and the UI and runs this; SATURN_E2E_BROWSER=chromium switches engine.
import { afterAll, beforeAll, describe, expect, it, setDefaultTimeout } from "bun:test";
import { execFileSync } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, statSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { chromium, webkit } from "playwright";
import type { Browser, Page } from "playwright";
import type { Subprocess } from "bun";
import { SaturnClient } from "@saturn/protocol/client";
import type { Session } from "@saturn/protocol";
import { readToken, requireBinaries, saturnd } from "../../../tests/saturnd.ts";

setDefaultTimeout(30_000);

const dist = resolve(import.meta.dirname, "../dist");
const fake = resolve(import.meta.dirname, "../../../tests/fake-claude.mjs");
const root = mkdtempSync(join(tmpdir(), "saturn-e2e-"));
const home = join(root, "home");
const repo = join(root, "demo");
const env = { ...process.env, SATURN_HOME: home, CLAUDE_CONFIG_DIR: join(root, "claude") };
// A second saturnd stands in for another machine in [machines].
const odinHome = join(root, "odin");
const odinRepo = join(root, "infra");
const odinEnv = { ...process.env, SATURN_HOME: odinHome, CLAUDE_CONFIG_DIR: join(root, "odin-claude") };

let daemon: Subprocess<"ignore", "pipe", "inherit">;
let odin: Subprocess<"ignore", "pipe", "inherit">;
let odinClient: SaturnClient;
let odinUrl = "";
let odinToken = "";
let port = 0;
let server: ReturnType<typeof Bun.serve>;
let browser: Browser;
let page: Page;
let client: SaturnClient;

async function startDaemon(at: number): Promise<number> {
  const [proc, p] = await spawnDaemon(at, env);
  daemon = proc;
  return p;
}

async function spawnDaemon(at: number, e: Record<string, string | undefined>): Promise<[Subprocess<"ignore", "pipe", "inherit">, number]> {
  const proc = Bun.spawn([saturnd, "--host", "127.0.0.1", "--port", String(at)], { env: e, stdout: "pipe", stderr: "inherit" });
  const reader = proc.stdout.getReader();
  const utf8 = new TextDecoder();
  let out = "";
  while (true) {
    const { value, done } = await reader.read();
    if (done) throw new Error(`saturnd exited before listening:\n${out}`);
    out += utf8.decode(value, { stream: true });
    const m = /listening on 127\.0\.0\.1:(\d+)/.exec(out);
    if (m) {
      reader.releaseLock();
      return [proc, Number(m[1])];
    }
  }
}

async function eventually<T>(what: string, f: () => Promise<T | null | undefined | false>, ms = 10_000): Promise<T> {
  const end = Date.now() + ms;
  for (;;) {
    const v = await f();
    if (v) return v;
    if (Date.now() > end) throw new Error(`timed out waiting for ${what}`);
    await Bun.sleep(100);
  }
}

const sessions = (): Promise<Session[]> => client.call("sessions.list", {});

async function scrollback(id: string, text: string): Promise<void> {
  await eventually(`"${text}" in ${id}`, async () => (await client.call("pty.attach", { id, cols: 120, rows: 32 })).scrollback.includes(text));
}

beforeAll(async () => {
  requireBinaries(saturnd);
  if (!existsSync(join(dist, "index.html"))) throw new Error("No built UI. Run `bun run --filter @saturn/desktop build:renderer` first.");
  mkdirSync(join(home, "config"), { recursive: true });
  writeFileSync(
    join(home, "config", "config.toml"),
    `[daemon]\nshell = "/bin/sh"\nname = "e2e"\n\n[agents.fake]\nrun = "${fake} --model {model} {prompt}"\nchat = "claude"\n\n[forge]\nclone_dir = "${join(root, "clones")}"\n\n[update]\nrepo = "${repo}"\nagents = false\n`,
  );
  mkdirSync(repo);
  writeFileSync(join(repo, "saturn.toml"), `[commands]\nhello = "echo hello-from-$((40+2))"\n`);
  const git = (...a: string[]) => execFileSync("git", a, { cwd: repo, stdio: "ignore" });
  git("init", "-q", "-b", "main");
  git("add", "-A");
  git("-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm", "init");
  execFileSync("git", ["clone", "-q", "--bare", repo, join(root, "shared.git")], { stdio: "ignore" });

  port = await startDaemon(0);
  const token = readToken(home);
  client = new SaturnClient(`ws://127.0.0.1:${port}`, token, false);
  await client.connect();

  mkdirSync(join(odinHome, "config"), { recursive: true });
  writeFileSync(join(odinHome, "config", "config.toml"), `[daemon]\nshell = "/bin/sh"\nname = "odin"\n\n[update]\nrepo = "${repo}"\nagents = false\n`);
  mkdirSync(odinRepo);
  execFileSync("git", ["init", "-q", "-b", "main"], { cwd: odinRepo, stdio: "ignore" });
  const [o, odinPort] = await spawnDaemon(0, odinEnv);
  odin = o;
  odinUrl = `ws://127.0.0.1:${odinPort}`;
  odinToken = readToken(odinHome);
  odinClient = new SaturnClient(odinUrl, odinToken, false);
  await odinClient.connect();

  server = Bun.serve({
    port: 0,
    hostname: "127.0.0.1",
    fetch: (req) => {
      const path = new URL(req.url).pathname;
      const file = Bun.file(join(dist, path === "/" ? "index.html" : path));
      return file.exists().then((ok) => (ok ? new Response(file) : new Response("not found", { status: 404 })));
    },
  });

  browser = await ({ webkit, chromium }[process.env.SATURN_E2E_BROWSER ?? "webkit"] ?? webkit).launch();
  const ctx = await browser.newContext({ viewport: { width: 1280, height: 800 } });
  // Stands in for src/host.ts: the same Host interface, answered from the test instead of Electrobun's main process.
  await ctx.addInitScript(
    ({ url, token, repo, machines }) => {
      const w = window as unknown as Record<string, unknown>;
      let clip = "";
      w.__opened = [];
      w.saturnHost = {
        platform: "linux",
        connection: async () => ({ url, token, local: true, error: null, machines }),
        pickFolder: async () => [repo],
        clipboardRead: async () => clip,
        clipboardWrite: async (t: string) => void (clip = t),
        openExternal: async (u: string) => void (w.__opened as string[]).push(u),
        capture: fakeCapture(w),
        browser: fakeBrowser(w),
      };
      // Stands in for the desktop's browser: requests are written down, and the test plays the page's events.
      function fakeBrowser(w: Record<string, unknown>) {
        const ops: unknown[] = [];
        const listeners = new Set<(e: unknown) => void>();
        w.__browser = ops;
        w.__browserEmit = (e: unknown) => listeners.forEach((f) => f(e));
        return {
          send: async (op: unknown) => void ops.push(op),
          on(f: (e: unknown) => void) {
            listeners.add(f);
            return () => listeners.delete(f);
          },
        };
      }
      // Stands in for Hyprland, grim and wf-recorder: a 1x1 PNG and a few bytes of video, with every call written down.
      function fakeCapture(w: Record<string, unknown>) {
        const log: unknown[][] = [];
        w.__capture = log;
        const png = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==";
        const files = new Map<string, string>();
        w.__captured = (file: string) => files.set(file, png);
        let n = 0;
        const made = (kind: "image" | "video", data: string) => {
          const file = `${kind === "image" ? "shot" : "rec"}-${++n}.${kind === "image" ? "png" : "mp4"}`;
          files.set(file, data);
          return { file, size: atob(data).length, kind };
        };
        const note =
          (name: string, f: (...a: never[]) => unknown = () => undefined) =>
          async (...a: never[]) => (log.push([name, ...a]), f(...a));
        return {
          check: note("check", () => ({ screenshot: true, record: true, missing: [] })),
          windows: note("windows", () => [{ id: "0xfeed", title: "Demo app", app: "demo", workspace: "1", width: 800, height: 600, saturn: false }]),
          overlay: note("overlay"),
          draw: note("draw"),
          command: note("command"),
          shoot: note("shoot", () => made("image", png)),
          record: note("record"),
          stop: note("stop", () => made("video", btoa("fake mp4 bytes"))),
          read: note("read", (file: string) => ({ data: files.get(file) ?? "", eof: true })),
          discard: note("discard", (file: string) => void files.delete(file)),
          on: () => () => {},
        };
      }
    },
    { url: `ws://127.0.0.1:${port}`, token, repo, machines: [{ name: "odin", url: odinUrl, token: odinToken, icon: "🛰️", error: null }] },
  );
  // A failing run leaves a Playwright trace (DOM snapshots, screenshots, console) at $SATURN_E2E_TRACE.
  if (process.env.SATURN_E2E_TRACE) await ctx.tracing.start({ screenshots: true, snapshots: true });
  page = await ctx.newPage();
  page.setDefaultTimeout(10_000);
  page.on("pageerror", (e) => console.error("page error:", e.message));
  await page.goto(`http://127.0.0.1:${server.port}/`);
}, 60_000);

afterAll(async () => {
  if (process.env.SATURN_E2E_TRACE) await page?.context().tracing.stop({ path: process.env.SATURN_E2E_TRACE });
  await browser?.close();
  client?.close();
  odinClient?.close();
  server?.stop(true);
  daemon?.kill("SIGTERM");
  odin?.kill("SIGTERM");
  await daemon?.exited;
  await odin?.exited;
  rmSync(root, { recursive: true, force: true });
});

describe("Saturn desktop", () => {
  it("connects to saturnd and adds a project from the folder picker", async () => {
    await page.locator(".machine-here .conn-open").waitFor();
    await page.getByRole("heading", { name: "Welcome to Saturn" }).waitFor();
    await page.getByRole("button", { name: "Choose folders" }).click();
    await page.locator(".project-name", { hasText: "demo" }).waitFor();
    expect((await client.call("projects.list", {})).map((p) => p.name)).toContain("demo");
  });

  it("opens a shell and sends keystrokes to it", async () => {
    await page.getByTitle("New shell in this project").click();
    await page.locator(".tab.on").waitFor();
    await page.locator(".term:not(.hidden) .xterm-helper-textarea").waitFor({ state: "attached" });
    const shell = await eventually("a shell session", async () => (await sessions()).find((s) => s.kind === "shell"));
    await eventually("terminal focus", () => page.evaluate(() => document.activeElement?.classList.contains("xterm-helper-textarea")));
    await page.keyboard.type("echo typed-$((6*7))\n");
    await scrollback(shell.id, "typed-42");
  });

  it("runs a project command from the palette", async () => {
    await page.keyboard.press("Control+Shift+P");
    const search = page.getByRole("dialog", { name: "Command palette" }).getByLabel("Search");
    await search.fill("hello");
    await page.getByRole("group", { name: "Commands" }).getByRole("option", { name: /hello/ }).waitFor();
    await search.press("Enter");
    const cmd = await eventually("the command session", async () => (await sessions()).find((s) => s.kind !== "shell" && s.title.includes("hello")));
    await scrollback(cmd.id, "hello-from-42");
    await eventually("two tabs", async () => (await page.locator(".tab").count()) === 2);
  });

  it("starts an agent chat from the composer and talks to it", async () => {
    await page
      .getByRole("button", { name: /^New session/ })
      .first()
      .click();
    const composer = page.getByRole("region", { name: "New session" });
    const picker = composer.getByRole("button", { name: "Agent and model" });
    await picker.click();
    await composer.getByRole("group", { name: "Agents" }).getByRole("menuitemradio", { name: "fake", exact: true }).click();
    await composer.getByRole("menuitemradio", { name: "fake default" }).click();
    const reasoning = composer.getByRole("group", { name: "Reasoning" });
    await reasoning.getByRole("menuitemradio", { name: "High", exact: true }).click();
    expect(await picker.innerText()).toContain("High");
    await picker.click();
    await composer.getByRole("radio", { name: "Chat" }).click();
    await composer.getByRole("textbox", { name: "Prompt" }).fill("first message");
    await composer.getByRole("button", { name: "Start session" }).click();
    await page.locator(".chat-assistant", { hasText: "echo: first message" }).waitFor();
    const session = await eventually("the agent received high effort", async () =>
      (await sessions()).find((s) => s.title === "first message" && s.effort === "high" && s.modelLabel === "Opus 5.5 · high effort"),
    );
    const chatPicker = page.getByRole("button", { name: "Model and reasoning" });
    await chatPicker.click();
    await page.getByRole("menuitemradio", { name: "Extra High", exact: true }).click();
    await eventually("the updated reasoning level", async () => (await sessions()).find((s) => s.id === session.id)?.effort === "xhigh");
    const input = page.locator(".chat:not(.hidden) .chat-input textarea");
    await input.fill("second message");
    await input.press("Enter");
    await page.locator(".chat-assistant", { hasText: "echo: second message" }).waitFor();
    await eventually("the agent resumed with the new effort", async () =>
      (await sessions()).find((s) => s.id === session.id && s.ref === session.ref && s.modelLabel === "Opus 5.5 · xhigh effort"),
    );
    expect(await page.locator(".chat:not(.hidden) .chat-user").allTextContents()).toEqual(["first message", "second message"]);
  });

  it("counts the chat's turns and tokens on the Usage page", async () => {
    await page.locator(".navlink", { hasText: "Usage" }).click();
    const row = page.locator(".spend-table tbody tr", { hasText: "fake" });
    await row.waitFor();
    expect((await row.locator("td").allTextContents()).slice(2)).toEqual(["2", "119", "2,400", "$0.020"]);
    await page.getByRole("radio", { name: "Compute" }).click();
    await page.locator(".group-title", { hasText: "e2e" }).waitFor();
    await page.getByRole("radio", { name: "Agents" }).click();
    await page.locator(".navlink", { hasText: "Workspace" }).click();
  });

  it("shows settings in panes", async () => {
    await page.getByRole("button", { name: "Settings" }).click();
    const nav = page.getByRole("navigation", { name: "Settings" });
    await page.getByRole("radio", { name: "Dark" }).waitFor();
    await nav.getByRole("button", { name: "Providers" }).click();
    await page.locator(".provider-name", { hasText: "fake" }).waitFor();
    await nav.getByRole("button", { name: "Environments" }).click();
    await page.locator(".machine-title", { hasText: "e2e" }).waitFor();
    await nav.getByRole("button", { name: "Phone" }).click();
    await page.getByRole("button", { name: "Show", exact: true }).click();
    await page.getByRole("img", { name: "Pairing QR code" }).waitFor();
    await page.locator(".notice.bad", { hasText: "only works on this machine" }).waitFor();
    await page.getByRole("button", { name: "Hide", exact: true }).click();
    await nav.getByRole("button", { name: "Keyboard" }).click();
    await page.getByRole("heading", { name: "Shortcuts", exact: true }).waitFor();
    await nav.getByRole("button", { name: "General" }).click();
    await page.locator(".navlink", { hasText: "Workspace" }).click();
  });

  it("sends an image in the chat and shows it in the conversation", async () => {
    const box = page.locator(".chat:not(.hidden) .chat-input");
    const big = await page.evaluate(() => {
      const c = document.createElement("canvas");
      [c.width, c.height] = [3000, 1500];
      const g = c.getContext("2d")!;
      g.fillStyle = "#e0a458";
      g.fillRect(0, 0, c.width, c.height);
      return c.toDataURL("image/png").split(",")[1];
    });
    await box.locator('input[type="file"]').setInputFiles([{ name: "shot.png", mimeType: "image/png", buffer: Buffer.from(big, "base64") }]);
    const pending = box.locator(".img-thumb img");
    await eventually("the preview", () => pending.evaluate((img: HTMLImageElement) => img.complete && img.naturalWidth > 0));
    await box.locator("textarea").fill("what is this");
    await box.locator("textarea").press("Enter");
    await page.locator(".chat-assistant", { hasText: /echo: what is this \[image\/png \d+b\]/ }).waitFor();
    expect(await box.locator(".img-thumb").count()).toBe(0);
    const shown = page.locator(".chat:not(.hidden) .chat-user button.img-thumb img");
    await eventually("the image to load", () => shown.evaluate((img: HTMLImageElement) => img.complete && img.naturalWidth > 0));
    // Scaled to 2000px on the long side before it was sent.
    expect(await shown.evaluate((img: HTMLImageElement) => [img.naturalWidth, img.naturalHeight])).toEqual([2000, 1000]);
    await shown.click();
    await page.getByRole("dialog", { name: "Image" }).waitFor();
    await page.keyboard.press("Escape");
    await page.getByRole("dialog", { name: "Image" }).waitFor({ state: "hidden" });
  });

  it("follows the Thread settings: send key and a queue while the agent works", async () => {
    await page.getByRole("button", { name: "Settings" }).click();
    await page.getByRole("navigation", { name: "Settings" }).getByRole("button", { name: "Thread" }).click();
    await page.getByRole("radio", { name: "Ctrl+Enter" }).click();
    await eventually("send_key in config.toml", async () => (await client.call("app.get", {})).send_key === "mod-enter");
    expect(readFileSync(join(home, "config", "config.toml"), "utf8")).toContain('send_key = "mod-enter"');
    await page.locator(".navlink", { hasText: "Workspace" }).click();

    const input = page.locator(".chat:not(.hidden) .chat-input textarea");
    await input.fill("line one");
    await input.press("Enter");
    expect(await input.inputValue()).toBe("line one\n");
    await input.press("Control+Enter");
    await page.locator(".chat-assistant", { hasText: "echo: line one" }).waitFor();

    await input.fill("use a tool");
    await input.press("Control+Enter");
    const approval = page.getByRole("alertdialog");
    await approval.waitFor();
    await input.fill("after the wait");
    await input.press("Control+Enter");
    await page.locator(".chat-queued", { hasText: "after the wait" }).waitFor();
    await approval.getByRole("button", { name: "Allow" }).click();
    await page.locator(".chat-assistant", { hasText: "echo: after the wait" }).waitFor();
    expect(await page.locator(".chat-queued").count()).toBe(0);

    await client.call("app.set", { patch: { send_key: null } });
    await eventually("Enter sends again", async () => (await page.locator(".chat:not(.hidden) .send").getAttribute("title"))?.endsWith("(Enter)"));
    expect(readFileSync(join(home, "config", "config.toml"), "utf8")).not.toContain("send_key");
  });

  it("asks the agent's questions in the chat, with a masked field for secrets", async () => {
    const input = page.locator(".chat:not(.hidden) .chat-input textarea");
    await input.fill("ask me a question");
    await input.press("Enter");
    const card = page.getByRole("dialog", { name: "Which color?" });
    await card.waitFor();
    const answer = card.getByRole("button", { name: "Answer" });
    expect(await answer.isDisabled()).toBe(true);
    await card.getByRole("radio", { name: /Blue/ }).click();
    const secret = card.getByLabel("Token (secret)");
    expect(await secret.getAttribute("type")).toBe("password");
    await secret.fill("ghp_s3cret");
    if (process.env.SATURN_SHOTS) await card.screenshot({ path: process.env.SATURN_SHOTS });
    await card.getByRole("button", { name: "Show" }).click();
    expect(await secret.getAttribute("type")).toBe("text");
    await secret.press("Enter");
    await page.locator(".chat-assistant", { hasText: '"Your GitHub token?"="••••••"' }).waitFor();
    await card.waitFor({ state: "detached" });
    expect(await page.locator(".chat:not(.hidden)").textContent()).not.toContain("ghp_s3cret");
  });

  it("counts the agents a chat delegated to, and shows each one at work", async () => {
    const parent = await eventually("the chat", async () => (await sessions()).find((s) => s.title === "first message"));
    const kids = [];
    for (const prompt of ["first job", "second job"]) kids.push(await client.call("tasks.start", { parent: parent.id, agent: "fake", prompt, title: prompt }));
    const bar = page.locator(".chat:not(.hidden) .agents");
    const head = bar.getByRole("button", { name: /^Agents/ });
    await head.filter({ hasText: "Agents 2/2 finished" }).waitFor();
    await head.click();
    const row = bar.locator(".agents-row", { hasText: "second job" });
    await row.getByRole("button", { name: "Watch" }).click();
    await row.locator(".agents-peek .chat-assistant", { hasText: "echo: second job" }).waitFor();
    await bar.getByRole("button", { name: "Hide cards" }).click();
    await eventually("cards hidden", async () => (await client.call("app.get", {})).agent_cards === "hidden");
    await bar.getByRole("button", { name: "Show cards" }).click();
    await eventually("cards shown", async () => (await client.call("app.get", {})).agent_cards === undefined);
    await row.getByRole("button", { name: "Open" }).click();
    await page.locator(".chat:not(.hidden) .chat-user", { hasText: "second job" }).waitFor();
    for (const k of kids) await client.call("sessions.archive", { id: k.id, archived: true });
    await page.locator(".tab-title", { hasText: "first message" }).click();
    await page.locator(".chat:not(.hidden) .chat-user", { hasText: "first message" }).waitFor();
    await bar.waitFor({ state: "detached" });
  });

  it("shows in the sidebar when an agent waits on you and when it is done, also sorted by status", async () => {
    const project = (await client.call("projects.list", {})).find((p) => p.repos[0]?.path === repo)!;
    const s = await client.call("compose.start", { projectId: project.id, agent: "fake", model: "m", prompt: "use a tool", view: "chat" });
    const row = page.locator(".srow", { hasText: "use a tool" });
    await row.locator(".phase", { hasText: "Needs approval" }).waitFor();
    expect(await row.getAttribute("class")).toContain("ph-approval");

    await page.getByRole("button", { name: "Sort sessions by status" }).click();
    const needs = page.locator(".project", { has: page.locator(".project-name", { hasText: "Needs you" }) });
    await needs.locator(".srow", { hasText: "use a tool" }).waitFor();
    if (process.env.SATURN_SIDEBAR_SHOT) await page.locator(".sidebar").screenshot({ path: process.env.SATURN_SIDEBAR_SHOT });

    const approval = (await client.call("chat.statuses", {})).find((x) => x.sessionId === s.id)!.approvals[0];
    await client.call("chat.approve", { id: s.id, approval: approval.id, decision: "allow" });
    await needs.locator(".srow.ph-done", { hasText: "use a tool" }).waitFor();

    await row.locator("button.session").click();
    const idle = page.locator(".project", { has: page.locator(".project-name", { hasText: "Idle" }) });
    await idle.locator(".srow.ph-idle", { hasText: "use a tool" }).waitFor();
    await page.getByRole("button", { name: "Sort sessions by status" }).click();
    await page.locator(".project-name", { hasText: "Needs you" }).waitFor({ state: "detached" });
    await client.call("sessions.archive", { id: s.id, archived: true });
    await row.waitFor({ state: "detached" });
  });

  it("keeps tabs and the conversation across a reload", async () => {
    const before = await page.locator(".tab-title").allTextContents();
    await page.reload();
    await page.locator(".machine-here .conn-open").waitFor();
    await eventually("restored tabs", async () => (await page.locator(".tab-title").allTextContents()).join("|") === before.join("|"));
    await page.locator(".chat-assistant", { hasText: "echo: second message" }).waitFor();
    const shown = page.locator(".chat:not(.hidden) .chat-user button.img-thumb img");
    await eventually("the image after the reload", () => shown.evaluate((img: HTMLImageElement) => img.complete && img.naturalWidth === 2000));
  });

  it("takes screenshots and recordings for a session, and drops them when the session is settled", async () => {
    const calls = () => page.evaluate(() => (window as unknown as { __capture: unknown[][] }).__capture.map((c) => c[0]));
    const chat = await eventually("the chat", async () => (await sessions()).find((s) => s.view === "chat" && !s.archived));
    const bar = page.getByRole("toolbar", { name: "Snapshots" });
    await page.getByRole("button", { name: "Snapshots", exact: true }).click();
    await bar.waitFor();
    await bar.getByLabel("Window to capture").selectOption("0xfeed");
    await bar.getByRole("button", { name: "Draw on the window" }).click();
    await eventually("drawing on", async () => (await bar.getByRole("button", { name: "Draw on the window" }).getAttribute("aria-pressed")) === "true");

    await bar.getByRole("button", { name: "Screenshot" }).click();
    const box = page.locator(".chat:not(.hidden) .chat-input");
    await eventually("the screenshot in the message", async () => (await box.locator(".img-thumb img").count()) === 1);
    const shots = await client.call("snapshots.list", { session: chat.id });
    expect(shots.map((s) => [s.name, s.kind])).toEqual([["shot-1.png", "image"]]);
    expect(shots[0]!.path).toBe(join(home, "state", "tmp", chat.id, "snapshots", "shot-1.png"));
    await box.getByRole("button", { name: "Remove shot-1.png" }).click();

    await bar.getByRole("button", { name: "Record" }).click();
    await bar.getByRole("button", { name: /^Stop/ }).click();
    await eventually("the recording's path in the message", async () => (await box.locator("textarea").inputValue()).endsWith("rec-2.mp4"));
    await box.locator("textarea").fill("");
    expect((await client.call("snapshots.list", { session: chat.id })).map((s) => s.kind)).toEqual(["image", "video"]);
    await eventually("two snapshots in the bar", async () => (await bar.locator(".snap-chip").count()) === 2);
    expect(await calls()).toEqual(expect.arrayContaining(["overlay", "draw", "shoot", "read", "discard", "record", "stop"]));

    // A terminal gets the path typed in, and settling the session deletes its tmp folder.
    const had = new Set((await sessions()).map((s) => s.id));
    await page.getByTitle("New shell in this project").click();
    const shell = await eventually("a new shell", async () => (await sessions()).find((s) => !had.has(s.id)));
    await eventually("the shell is active", async () => !(await bar.isVisible()));
    await page.getByRole("button", { name: "Snapshots", exact: true }).click();
    await bar.getByLabel("Window to capture").selectOption("0xfeed");
    await bar.getByRole("button", { name: "Screenshot" }).click();
    await scrollback(shell.id, `tmp/${shell.id}/snapshots/shot-3.png`);
    expect(existsSync(join(home, "state", "tmp", shell.id))).toBe(true);
    await client.call("sessions.settle", { id: shell.id });
    expect(existsSync(join(home, "state", "tmp", shell.id))).toBe(false);
    await bar.waitFor({ state: "hidden" });
    expect(existsSync(join(home, "state", "tmp", chat.id, "snapshots", "rec-2.mp4"))).toBe(true);
  });

  it("draws on the capture overlay only in draw mode, and hides the frame for a capture", async () => {
    const o = await browser.newPage({ viewport: { width: 400, height: 300 } });
    await o.addInitScript(() => {
      const w = window as unknown as { told: string[]; ipc: { postMessage(m: string): void } };
      w.told = [];
      w.ipc = { postMessage: (m) => w.told.push(JSON.parse(m).event) };
    });
    await o.goto(`http://127.0.0.1:${server.port}/overlay.html`);
    const red = () =>
      o.evaluate(() => {
        const c = document.querySelector("canvas")!;
        const d = c.getContext("2d")!.getImageData(0, 0, c.width, c.height).data;
        let n = 0;
        for (let i = 0; i < d.length; i += 4) if (d[i]! > 200 && d[i + 3]! > 200) n++;
        return n;
      });
    const drag = async () => {
      await o.mouse.move(50, 150);
      await o.mouse.down();
      await o.mouse.move(200, 150, { steps: 5 });
      await o.mouse.move(350, 160, { steps: 5 });
      await o.mouse.up();
    };
    await drag();
    expect(await red()).toBe(0);
    await o.evaluate(() => window.__overlay!({ draw: true, tool: "pen", color: "#ff0000", width: 8 }));
    expect(await o.locator(".frame").isVisible()).toBe(true);
    await drag();
    const drawn = await red();
    expect(drawn).toBeGreaterThan(500);
    await o.evaluate(() => window.__overlay!({ bare: true }));
    expect(await o.locator(".frame").isVisible()).toBe(false);
    expect(await o.locator(".hint").isVisible()).toBe(false);
    expect(await red()).toBe(drawn);
    await o.keyboard.press("Control+z");
    expect(await red()).toBe(0);
    await o.keyboard.press("Escape");
    expect(await o.evaluate(() => (window as unknown as { told: string[] }).told)).toEqual(["ready", "escape"]);
    await o.close();
  });

  it("browses beside a session, and hands a picked element to its chat with a picture", async () => {
    type Op = { op: string; url?: string; bounds?: number[]; on?: boolean };
    const ops = () => page.evaluate(() => (window as unknown as { __browser: Op[] }).__browser);
    const emit = (e: unknown) => page.evaluate((e) => (window as unknown as { __browserEmit(e: unknown): void }).__browserEmit(e), e);
    const chat = await eventually("the chat", async () => (await sessions()).find((s) => s.view === "chat" && !s.archived));
    await page.getByRole("tab").filter({ hasText: chat.title }).locator(".tab-main").click();
    await page.getByRole("button", { name: "Browser", exact: true }).click();
    const pane = page.getByRole("region", { name: "Browser" });
    await pane.getByText("Type an address or search above.").waitFor();
    expect(await ops()).toEqual([]);

    const address = pane.getByLabel("Address");
    await address.fill("localhost:5173");
    await address.press("Enter");
    const shown = await eventually("the page shown", async () => (await ops()).find((o) => o.op === "show"));
    expect(shown.url).toBe("http://localhost:5173");
    const [x, , w, h] = shown.bounds!;
    const spot = (await pane.locator(".browser-spot").boundingBox())!;
    expect([x, w, h]).toEqual([spot.x, spot.width, spot.height]);
    await emit({ event: "state", url: "http://localhost:5173/", title: "Demo", loading: false, progress: 1, back: true, forward: false });
    await eventually("the address", async () => (await address.inputValue()) === "http://localhost:5173/");
    expect(await pane.getByRole("button", { name: "Back" }).isEnabled()).toBe(true);

    // A menu floats over the workspace, so the native page steps aside while it is open.
    await pane.getByRole("button", { name: "Browser actions" }).click();
    await eventually("hidden for the menu", async () => (await ops()).at(-1)?.op === "hide");
    await page.keyboard.press("Escape");
    await eventually("back after the menu", async () => (await ops()).at(-1)?.op === "show");

    // The hint that appears resizes the pane, so a bounds op can follow the pick.
    const before = (await ops()).length;
    await pane.getByRole("button", { name: "Pick an element" }).click();
    await eventually("picking on", async () => (await ops()).slice(before).some((o) => o.op === "pick" && o.on === true));
    await pane.getByText(/^Click an element/).waitFor();
    await page.evaluate(() => (window as unknown as { __captured(f: string): void }).__captured("pick-1.png"));
    const pick = {
      url: "http://localhost:5173/",
      title: "Demo",
      selector: "#buy > button",
      tag: "button",
      text: "Buy",
      html: "<button>Buy</button>",
      rect: [10, 10, 80, 30],
      size: [800, 600],
    };
    await emit({ event: "pick", pick, file: { file: "pick-1.png", size: 70, kind: "image" } });
    const box = page.locator(".chat:not(.hidden) .chat-input");
    await eventually("the element's picture in the message", async () => (await box.locator(".img-thumb img").count()) === 1);
    const draft = await box.locator("textarea").inputValue();
    expect(draft).toContain("`#buy > button` on Demo (http://localhost:5173/)");
    expect(draft).toContain("<button>Buy</button>");
    expect((await client.call("snapshots.list", { session: chat.id })).map((s) => s.name)).toContain("pick-1.png");
    expect(await pane.getByText(/^Click an element/).count()).toBe(0);
    await box.getByRole("button", { name: "Remove pick-1.png" }).click();
    await box.locator("textarea").fill("");

    // Shortcuts pressed inside the page come back as events.
    await emit({ event: "key", key: "toggle" });
    await pane.waitFor({ state: "hidden" });
    expect((await ops()).at(-1)?.op).toBe("close");
  });

  it("clones a git repo from the Add project dialog", async () => {
    await page.getByRole("button", { name: "Add project" }).click();
    const dialog = page.getByRole("dialog", { name: "Add a project" });
    await dialog.getByPlaceholder(/paste a URL/).fill(`file://${join(root, "shared.git")}`);
    await dialog.getByRole("button", { name: /^Clone file:/ }).waitFor();
    await dialog.getByPlaceholder(/paste a URL/).press("Enter");
    await dialog.waitFor({ state: "hidden" });
    await page.locator(".project-name", { hasText: "shared" }).waitFor();
    const p = (await client.call("projects.list", {})).find((x) => x.name === "shared");
    expect(p?.repos[0].path).toBe(join(root, "clones", "shared"));
    expect(existsSync(join(root, "clones", "shared", "saturn.toml"))).toBe(true);
  });

  it("tracks a task on the board and sends a subtask to an agent", async () => {
    await page.locator(".navlink", { hasText: "Board" }).click();
    await page.getByRole("heading", { name: "Board" }).waitFor();
    await page.getByRole("button", { name: "New task" }).click();
    const form = page.getByRole("dialog", { name: "New task" });
    await form.getByLabel("Project").selectOption({ label: "demo" });
    await form.getByLabel("Title").fill("Set up API keys");
    await form.getByLabel(/Subtasks/).fill("Make a sandbox account\nWrite the client");
    await form.getByRole("button", { name: "Create" }).click();

    const detail = page.getByRole("dialog", { name: "Set up API keys" });
    await detail.getByText("Make a sandbox account").waitFor();
    const [task] = await client.call("board.list", {});
    expect(task.ref).toBe("demo/set-up-api-keys");
    expect(task.path.endsWith("/tasks/set-up-api-keys.md")).toBe(true);

    await detail.getByRole("checkbox", { name: "Done: Make a sandbox account" }).check();
    await eventually("the first subtask done", async () => (await client.call("board.get", { ref: task.ref })).subtasks[0].done);

    const second = detail.locator(".board-sub", { hasText: "Write the client" });
    await second.getByRole("button", { name: "Send to agent" }).click();
    await second.getByRole("button", { name: "Start" }).click();
    const sent = await eventually("the subtask linked to a session", async () => {
      const t = await client.call("board.get", { ref: task.ref });
      return t.subtasks[1].sessionId ? t : null;
    });
    expect(sent.status).toBe("doing");
    await second.getByRole("button", { name: "Open" }).waitFor();

    await client.call("board.review", { session: sent.subtasks[1].sessionId!, note: "client written" });
    await second.getByText("fake: client written").waitFor();
    await eventually("the task in review", async () => (await client.call("board.get", { ref: task.ref })).status === "review");
    await second.getByRole("button", { name: "Approve" }).click();
    await eventually("the subtask approved", async () => (await client.call("board.get", { ref: task.ref })).subtasks[1].done);

    await page.keyboard.press("Escape");
    await detail.waitFor({ state: "hidden" });
    const card = page.getByRole("button", { name: "Task: Set up API keys" });
    await page.getByRole("region", { name: "Review" }).getByRole("button", { name: "Task: Set up API keys" }).waitFor();
    const dataTransfer = await page.evaluateHandle(() => new DataTransfer());
    await card.dispatchEvent("dragstart", { dataTransfer });
    await page.getByRole("region", { name: "Done" }).dispatchEvent("dragover", { dataTransfer });
    await page.getByRole("region", { name: "Done" }).dispatchEvent("drop", { dataTransfer });
    await page.getByRole("region", { name: "Done" }).getByRole("button", { name: "Task: Set up API keys" }).waitFor();
    expect((await client.call("board.get", { ref: task.ref })).status).toBe("done");
  });

  it("shows and drives sessions on another machine", async () => {
    await odinClient.call("projects.add", { paths: [odinRepo] });
    await page.locator(".project-on", { hasText: "odin" }).waitFor();
    await page.getByRole("button", { name: "New shell in infra" }).click();
    const shell = await eventually("a shell on odin", async () => (await odinClient.call("sessions.list", {})).find((s) => s.kind === "shell"));
    expect((await sessions()).some((s) => s.id === shell.id)).toBe(false);
    await page.locator(".srow.on .srow-ic", { hasText: "🛰️" }).waitFor();
    await page.locator(".term:not(.hidden) .xterm-helper-textarea").waitFor({ state: "attached" });
    await eventually("terminal focus", () => page.evaluate(() => document.activeElement?.classList.contains("xterm-helper-textarea")));
    await page.keyboard.type("echo remote-$((20+1))\n");
    await eventually("output on odin", async () =>
      (await odinClient.call("pty.attach", { id: shell.id, cols: 120, rows: 32 })).scrollback.includes("remote-21"),
    );

    await page.locator(".sidebar-foot .machine").click();
    const sheet = page.getByRole("dialog", { name: "Machines" });
    await sheet.getByRole("button", { name: "Change icon for odin" }).click();
    await sheet.getByRole("button", { name: "🦀" }).click();
    await sheet.getByRole("button", { name: "Done" }).click();
    await page.locator(".srow.on .srow-ic", { hasText: "🦀" }).waitFor();
  });

  it("shows Saturn's updates for every machine from the sidebar", async () => {
    await page.getByRole("button", { name: "Updates", exact: true }).click();
    const sheet = page.getByRole("dialog", { name: "Updates" });
    await sheet.getByRole("region", { name: "odin" }).waitFor();
    const here = sheet.getByRole("region", { name: "e2e" });
    await here.getByRole("combobox", { name: "Channel" }).selectOption("main");
    await here.getByText("runs from a checkout").waitFor();
    expect(readFileSync(join(home, "config", "config.toml"), "utf8")).toContain('channel = "main"');
    await sheet.getByRole("button", { name: "Done" }).click();
    await sheet.waitFor({ state: "detached" });
  });

  it("shows the same repo on two machines as one project", async () => {
    const clone = (dir: string) => {
      mkdirSync(dir);
      execFileSync("git", ["init", "-q", "-b", "main"], { cwd: dir, stdio: "ignore" });
      execFileSync("git", ["remote", "add", "origin", dir.endsWith("here") ? "git@github.com:x/twin.git" : "https://github.com/x/twin"], { cwd: dir });
    };
    const here = join(root, "twin-here");
    const there = join(root, "twin-there");
    clone(here);
    clone(there);
    const mine = await client.call("projects.add", { paths: [here], name: "twin" });
    const theirs = await odinClient.call("projects.add", { paths: [there], name: "twin on odin" });
    const again = await client.call("projects.add", { paths: [here], name: "twin again" });
    const head = page.locator(".project-head", { hasText: "twin" });
    await head.locator(".project-on[title='On e2e and odin']").waitFor();
    expect(await head.count()).toBe(1);

    const local = await client.call("sessions.create", { projectId: mine.id, kind: "shell" });
    const remote = await odinClient.call("sessions.create", { projectId: theirs.id, kind: "shell" });
    const project = page.locator(".project", { has: head });
    await eventually("both shells under one project", async () => (await project.locator(".srow").count()) === 2);

    await head.click({ button: "right" });
    await page.getByRole("menuitem", { name: "New shell on odin" }).waitFor();
    await page.getByRole("menuitem", { name: /^Remove from e2e \(.*twin-here, 2\)…$/ }).waitFor();
    await page.keyboard.press("Escape");
    await client.call("projects.remove", { id: again.id });

    await page
      .getByRole("button", { name: /^New session/ })
      .first()
      .click();
    const composer = page.getByRole("region", { name: "New session" });
    await composer.getByRole("combobox", { name: "Project" }).selectOption({ label: "twin" });
    const env = composer.getByRole("button", { name: "Environment" });
    expect(await composer.getByRole("button", { name: "Workspace" }).innerText()).toContain("New worktree");
    const machines = composer.getByRole("menu", { name: "Environment" }).getByRole("menuitemradio");
    for (const [i, name] of ["odin", "e2e"].entries()) {
      await env.click();
      expect(await machines.allInnerTexts()).toEqual([expect.stringContaining("e2e"), expect.stringContaining("odin")]);
      await machines.nth(1 - i).click();
      expect(await env.innerText()).toContain(name);
    }
    await composer.getByRole("button", { name: "Close" }).click();
    await client.call("projects.remove", { id: again.id });

    for (const [c, s, p] of [
      [client, local, mine],
      [odinClient, remote, theirs],
    ] as const) {
      await c.call("sessions.kill", { id: s.id });
      await c.call("projects.remove", { id: p.id });
    }
    await head.waitFor({ state: "detached" });
  });

  it("adds a machine in Environments and syncs settings to it", async () => {
    await page.getByRole("button", { name: "Settings" }).click();
    await page.getByRole("navigation", { name: "Settings" }).getByRole("button", { name: "Environments" }).click();
    const form = page.getByRole("form", { name: "Add a machine" });
    await form.getByLabel("Machine name").fill("loki");
    await form.getByLabel("Address").fill(odinUrl);
    await form.getByLabel("Token").fill(odinToken);
    await form.getByRole("button", { name: "Add machine" }).click();
    await page.getByText(/^Added loki, but loki cannot see this machine: saturnd here only listens on/).waitFor();
    expect(await odinClient.call("machines.list", {})).toEqual([]);
    const row = page.locator(".machine-row", { hasText: "loki" });
    await row.getByText("Connected").waitFor();
    await row.getByText(/Saturn \d/).waitFor();
    const file = join(home, "config", "machines", "loki.token");
    expect(statSync(file).mode & 0o777).toBe(0o600);
    expect(readFileSync(join(home, "config", "config.toml"), "utf8")).toContain("[machines.loki]");

    await client.call("app.set", { patch: { chat_width: "wide", sync_to: ["nobody"] } });
    await page.getByRole("switch", { name: "Sync to loki" }).click();
    await page.getByRole("button", { name: "Sync now" }).click();
    await page.getByText(/^Copied settings/).waitFor();
    const there = await odinClient.call("app.get", {});
    expect(there.chat_width).toBe("wide");
    expect(there.sync_to).toBeUndefined();
    await page.getByRole("button", { name: "Sync now" }).click();
    await page.getByText(/^Already the same/).waitFor();

    await page.getByRole("switch", { name: "Keep in sync" }).click();
    await client.call("app.set", { patch: { reasoning: "hidden" } });
    await eventually("the change on odin", async () => (await odinClient.call("app.get", {})).reasoning === "hidden");

    await row.getByRole("button", { name: "Remove loki" }).click();
    await page.getByRole("alertdialog").getByRole("button", { name: "Remove" }).click();
    await row.waitFor({ state: "detached" });
    expect(readFileSync(join(home, "config", "config.toml"), "utf8")).not.toContain("loki");
    expect(existsSync(file)).toBe(false);
    await client.call("app.set", { patch: { chat_width: null, reasoning: null, sync_to: null, sync_auto: null } });
    await odinClient.call("app.set", { patch: { chat_width: null, reasoning: null } });
    await page.locator(".navlink", { hasText: "Workspace" }).click();
  });

  it("edits wiki pages, AGENTS.md and skills", async () => {
    const wiki = join(root, "wiki");
    await client.call("wiki.setup", { path: wiki });
    await page.locator(".navlink", { hasText: "Wiki" }).click();
    const nav = page.getByRole("navigation", { name: "Wiki" });
    await nav.getByRole("button", { name: "index" }).waitFor();

    await nav.getByRole("button", { name: "New page" }).click();
    await nav.getByRole("textbox", { name: "New page" }).fill("notes/plan");
    await nav.getByRole("textbox", { name: "New page" }).press("Enter");
    const text = page.getByRole("textbox", { name: "Text of notes/plan.md" });
    await text.fill("# Plan\n\nShip **it**.\n");
    await text.press("Control+s");
    await eventually("the page on disk", async () => readFileSync(join(wiki, "notes/plan.md"), "utf8").includes("Ship **it**."));
    await page.getByRole("radio", { name: "Preview" }).click();
    await page.locator(".wiki-preview strong", { hasText: "it" }).waitFor();
    await page.getByRole("radio", { name: "Write" }).click();

    writeFileSync(join(wiki, "notes/plan.md"), "edited by an agent\n");
    await text.fill("mine");
    await page.getByRole("button", { name: "Save", exact: true }).click();
    await page.locator(".toast", { hasText: "changed on disk" }).waitFor();
    expect(readFileSync(join(wiki, "notes/plan.md"), "utf8")).toBe("edited by an agent\n");

    await page.getByRole("radio", { name: "Agents" }).click();
    await page.getByRole("button", { name: "Discard" }).click();
    const agents = page.getByRole("textbox", { name: "Text of AGENTS.md" });
    await agents.fill("Use bun, never npm.\n");
    await page.getByRole("button", { name: "Save", exact: true }).click();
    await nav.getByRole("button", { name: "New skill" }).click();
    await nav.getByRole("textbox", { name: "New skill" }).fill("release");
    await nav.getByRole("textbox", { name: "New skill" }).press("Enter");
    const skill = page.getByRole("textbox", { name: "Text of skills/release/SKILL.md" });
    await skill.fill("---\nname: release\ndescription: How we cut a release\n---\n\nTag, then push.\n");
    await page.getByRole("button", { name: "Save", exact: true }).click();
    await nav.locator(".wiki-item-sub", { hasText: "How we cut a release" }).waitFor();
    expect(await client.call("wiki.guide", {})).toEqual({
      agents: "Use bun, never npm.\n",
      skills: [{ name: "release", description: "How we cut a release", path: "skills/release/SKILL.md" }],
    });
    expect((await client.call("wiki.skill", { name: "release" })).text).toContain("Tag, then push.");
  });

  it("runs a plugin that changes the layout, and switches themes", async () => {
    const dir = join(home, "config", "plugins", "e2e-layout");
    mkdirSync(dir, { recursive: true });
    writeFileSync(join(dir, "plugin.toml"), `name = "E2E layout"\ndescription = "Moves things around"\n`);
    writeFileSync(
      join(dir, "main.js"),
      `export default function activate(saturn) {
  saturn.layout({ sidebar: "right", tabs: "top" });
  saturn.css(".navlink-label { letter-spacing: 1px; }");
  saturn.slot("statusbar", (el) => { el.textContent = "Projects: " + saturn.state.projects.length; });
  saturn.view({ id: "hello", title: "Hello", icon: "sparkle", mount: (el) => { el.innerHTML = "<h1>Plugin page</h1>"; } });
  saturn.command({ id: "hi", title: "Plugin says hi", run: () => saturn.toast("hi from " + saturn.id) });
}
`,
    );
    await page.getByRole("button", { name: "Settings", exact: true }).click();
    await page.getByRole("navigation", { name: "Settings" }).getByRole("button", { name: "Plugins" }).click();
    await page.getByRole("button", { name: "Reload plugins" }).click();
    await page.getByRole("switch", { name: "Turn on E2E layout" }).click();
    await page.getByRole("alertdialog").getByRole("button", { name: "Turn on" }).click();
    await page.locator('.slot[data-slot="statusbar"]', { hasText: "Projects:" }).waitFor();
    expect(await page.locator(".app").getAttribute("data-sidebar")).toBe("right");
    expect(await page.locator(".app").getAttribute("data-tabs")).toBe("top");

    await page.locator(".navlink", { hasText: "Hello" }).click();
    await page.getByRole("heading", { name: "Plugin page" }).waitFor();
    await page.keyboard.press("Control+Shift+P");
    const search = page.getByRole("dialog", { name: "Command palette" }).getByLabel("Search");
    await search.fill("Plugin says hi");
    await search.press("Enter");
    await page.locator(".toast", { hasText: "hi from e2e-layout" }).waitFor();

    const win = () => page.evaluate(() => getComputedStyle(document.documentElement).getPropertyValue("--win").trim());
    await page.getByRole("button", { name: "Settings", exact: true }).click();
    await page.getByRole("radio", { name: /^Nord/ }).click();
    await eventually("the Nord colours", async () => ["#2e3440", "#eceff4"].includes(await win()));
    await page.getByRole("radio", { name: /^Saturn/ }).click();
    await eventually("Saturn's colours", async () => !["#2e3440", "#eceff4"].includes(await win()));

    await page.getByRole("switch", { name: "Turn on E2E layout" }).click();
    await eventually("the plugin gone", async () => (await page.locator(".app").getAttribute("data-sidebar")) === "left");
    expect(await page.locator('.slot[data-slot="statusbar"]').count()).toBe(0);
    expect(await page.locator(".navlink", { hasText: "Hello" }).count()).toBe(0);
    expect(readFileSync(join(home, "config", "config.toml"), "utf8")).toContain("enabled = []");
  });

  it("reconnects when saturnd restarts", async () => {
    client.close();
    daemon.kill("SIGTERM");
    await daemon.exited;
    await page.getByText("Lost connection to saturnd. Retrying…").waitFor();
    await startDaemon(port);
    await page.locator(".machine-here .conn-open").waitFor({ timeout: 20_000 });
    await page.getByText("Lost connection to saturnd").waitFor({ state: "hidden" });
  });
});
