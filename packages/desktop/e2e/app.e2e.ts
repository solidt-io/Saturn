// Drives the built UI in a real browser against a real saturnd. Only the Electrobun bridge is faked.
// `bun e2e` from the repo root builds saturnd and the UI and runs this; SATURN_E2E_BROWSER=chromium switches engine.
import { afterAll, beforeAll, describe, expect, it, setDefaultTimeout } from "bun:test";
import { randomBytes } from "node:crypto";
import { Database } from "bun:sqlite";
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
const env = {
  ...process.env,
  SATURN_WHISPER_MODEL: "test-model",
  PATH: root + ":" + process.env.PATH,
  SATURN_HOME: home,
  CLAUDE_CONFIG_DIR: join(root, "claude"),
};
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
  writeFileSync(join(root, "whisper-cli"), '#!/bin/sh\ntest "$1" = "--no-timestamps" && test -s "$7" && { test "$5" = "da" && echo dansk && exit 0; true; } && echo "denne knap"\n', { mode: 0o755 });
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
  writeFileSync(join(odinHome, "config", "config.toml"), `[daemon]\nshell = "/bin/sh"\nname = "odin"\n\n[agents.fake]\nrun = "${fake} --model {model} {prompt}"\nchat = "claude"\n\n[update]\nrepo = "${repo}"\nagents = false\n`);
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
        voice: { start: async () => 1, stop: async () => btoa("\0".repeat(32000)) },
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
        w.__captured = (file: string, data = png) => files.set(file, data);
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
          globalControls: note("globalControls", (enabled: boolean) => enabled ? "Stop F9 · Draw F8" : null),
          windows: note("windows", () => [{ id: "0xfeed", title: "Demo app", app: "demo", workspace: "1", width: 800, height: 600, saturn: false }, { id: "screen:DP-2", title: "Entire screen · DP-2", app: "Display", workspace: "1", width: 1440, height: 2560, saturn: false }]),
          overlay: note("overlay"),
          draw: note("draw"),
          command: note("command"),
          shoot: note("shoot", () => made("image", png)),
          record: note("record"),
          stop: note("stop", () => made("video", btoa("fake mp4 bytes"))),
          read: note("read", (file: string) => {
            if (w.__failCapture) {
              w.__failCapture = false;
              throw new Error("Interrupted transfer");
            }
            return { data: files.get(file) ?? "", eof: true };
          }),
          discard: note("discard", (file: string) => void files.delete(file)),
          on: (listen: (e: {event: string}) => void) => {
            w.__captureEvent = listen;
            return () => delete w.__captureEvent;
          },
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
    await page.locator(".launch-actions").getByText("Open terminal").waitFor();
    expect(await page.locator("html").getAttribute("data-theme")).toBe("dark");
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
    await page.locator(".project-name", { hasText: "demo" }).click();
    await page.locator(".recent-session").first().click();
    await page.locator(".tab.on").waitFor();
    expect(await page.locator(".tab").count()).toBe(1);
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

  it("opens a session file, edits with Vim and keeps the buffer when hidden", async () => {
    writeFileSync(join(repo, "example.txt"), "before");
    await page.keyboard.press("Control+Alt+e");
    const editor = page.getByRole("region", { name: "Session editor" });
    await editor.getByLabel("File path").fill("example.txt");
    await editor.getByRole("button", { name: "Open" }).click();
    await editor.locator(".cm-content").waitFor();
    await editor.getByRole("button", { name: "Vim off" }).click();
    await page.keyboard.type("A!");
    await page.keyboard.press("Escape");
    writeFileSync(join(repo,"other.txt"),"second");
    await editor.getByLabel("File path").fill("other.txt");
    await editor.getByRole("button",{name:"Open",exact:true}).click();
    await editor.getByRole("button",{name:"other.txt",exact:true}).waitFor();
    await editor.getByText("● example.txt",{exact:true}).click();
    expect(await page.locator(".navlink", {hasText:"Workspace"}).count()).toBe(0);
    await page.getByRole("button", {name:"Search threads",exact:true}).click();
    const search = page.getByLabel("Search thread history");
    await search.fill("hello");
    const result = page.locator(".hits button[data-result]").first();
    await result.waitFor();
    await page.locator(".session-filters").getByText("Archived").click();
    await page.getByText("Nothing matches", { exact: true }).waitFor();
    await page.locator(".session-filters").getByText("All", { exact: true }).click();
    await result.waitFor();
    await search.press("ArrowDown");
    expect(await result.evaluate((button) => document.activeElement === button)).toBe(true);
    await result.press("ArrowUp");
    expect(await search.evaluate((input) => document.activeElement === input)).toBe(true);
    await search.press("Enter");
    await editor.getByRole("button",{name:"● example.txt",exact:true}).waitFor();
    await page.keyboard.press("Control+Shift+s");
    await page.getByLabel("Search thread history").waitFor();
    await page.keyboard.press("Escape");
    await editor.waitFor();
    await page.keyboard.press("Control+Alt+e");
    await editor.waitFor({ state: "hidden" });
    await page.getByRole("button", { name: "Editor", exact: true }).click();
    await editor.getByRole("button", { name: "Save" }).click();
    await eventually("saved edit", async () => readFileSync(join(repo, "example.txt"), "utf8") === "before!");
    await page.getByRole("button", { name: "Editor", exact: true }).click();
  });

  it("compares CPU and available RAM over time in Environments", async () => {
    for (const dir of [home, odinHome]) {
      const db = new Database(join(dir, "state", "saturn.db"), {readwrite:true});
      try {
        db.run("pragma busy_timeout = 5000");
        const insert = db.prepare("insert into samples(at,cpu,mem_used,mem_total) values (?,?,?,?)");
        const now = Date.now();
        db.transaction(() => {
          for (let i = 1; i <= 1440; i++) {
            const busy = dir === home ? Math.sin(i / 48) ** 4 : 0.3 * Math.sin(i / 92) ** 2;
            insert.run(now - i * 60000, 13 + 54 * busy + 12 * Math.sin(i / 11), Math.round((6 + busy * 5 + Math.cos(i / 27)) * 1024 ** 3), 16 * 1024 ** 3);
          }
        })();
      } finally { db.close(); }
    }
    await page.getByRole("button", { name: "Settings" }).click();
    await page.getByRole("navigation", {name:"Settings"}).getByRole("button", {name:"Environments"}).click();
    const history = page.getByRole("region", {name:"Resource history"});
    await history.getByRole("img", {name:"CPU · e2e"}).waitFor();
    await history.getByRole("img", {name:"Available RAM (GiB) · e2e"}).waitFor();
    await history.getByRole("img", {name:"CPU · odin"}).waitFor();
    await history.getByRole("radio", {name:"1 hour"}).click();
    await history.getByRole("img", {name:"CPU · e2e"}).press("ArrowLeft");
    await history.locator(".chart-tip").waitFor();
    await page.getByRole("navigation", {name:"Settings"}).getByRole("button", {name:"General"}).click();
    await page.locator(".tab.on .tab-main").click();
  });

  it("hosts issues from Settings and edits a labeled ticket on the board", async () => {
    await page.getByRole("button", { name: "Settings" }).click();
    await page.getByRole("navigation", { name: "Settings" }).getByRole("button", { name: "Environments" }).click();
    await page.getByRole("region", {name:"Resource history"}).getByRole("img", {name:"CPU · odin"}).waitFor();
    await page.getByLabel("Host on this machine").click();
    await page.getByLabel("Organization", { exact: true }).waitFor();
    await page.getByRole("navigation", { name: "Settings" }).getByRole("button", { name: "General" }).click();
    await page.locator(".navlink", { hasText: "Tasks" }).click();
    await page.getByRole("button", { name: "Shared tasks" }).click();
    await page.getByRole("button", { name: "New issue" }).click();
    const modal = page.getByRole("dialog", { name: "Hub issue" });
    await modal.getByLabel("Title").fill("Ship the editor");
    await modal.getByLabel("Labels, separated by commas").fill("UI, desktop");
    await modal.getByLabel("Status").selectOption("review");
    await modal.getByLabel("Priority", {exact:true}).selectOption("high");
    await modal.getByRole("button", { name: "Save" }).click();
    const ticket=page.getByRole("region", { name: "Review" }).getByText("Ship the editor");
    await ticket.waitFor();
    await page.getByText("Show list",{exact:true}).click();
    const card=page.locator(".issue-list [data-issue='1']");
    await card.focus();
    await page.keyboard.press("Shift+ArrowLeft");
    await page.getByRole("region",{name:"In progress"}).getByText("Ship the editor").waitFor();
    await page.locator('.issue-list [data-issue="1"]:focus').waitFor();
    await page.keyboard.press("Shift+ArrowRight");
    await ticket.waitFor();
    await page.getByText("Show board",{exact:true}).click();
    await page.getByLabel("Filter by priority").selectOption("low");
    await ticket.waitFor({state:"hidden"});
    await page.getByText("Clear filters",{exact:true}).click();
    await ticket.click();
    await modal.getByText("Activity (3)",{exact:true}).click();
    await modal.getByText("Changed status (In progress → Review)",{exact:false}).waitFor();
    await modal.getByText("Activity (3)",{exact:true}).click();
    await modal.getByLabel("Comment",{exact:true}).fill("Check the key bindings");
    await modal.getByText("Post comment",{exact:true}).click();
    await modal.getByText("Check the key bindings",{exact:true}).waitFor();
    await modal.getByText("Add sub-issue",{exact:true}).click();
    await modal.getByLabel("Title").fill("Test Vim");
    await modal.getByRole("button",{name:"Save",exact:true}).click();
    await page.getByText("0/1 sub-issues done",{exact:true}).waitFor();
    await page.keyboard.press("/");
    await page.keyboard.type("Test Vim");
    await ticket.waitFor({state:"hidden"});
    await page.getByText("Clear filters",{exact:true}).click();
    await ticket.click();
    await modal.getByText("Prepare agent session",{exact:true}).click();
    const composer=page.getByRole("region",{name:"New thread"});
    expect(await composer.getByLabel("Prompt").inputValue()).toContain("SAT-1 Ship the editor");
    await composer.getByRole("button",{name:"Close"}).click();
    await page.locator(".tab.on .tab-main").click();
  });

  it("saves static designs, intent and pen strokes without executing markup",async()=>{
    await page.locator(".navlink",{hasText:"Tasks"}).click();
    await page.getByText("Design canvas",{exact:true}).click();
    const source=page.getByLabel("Design source");
    await source.fill('<button id="ship" onclick="alert(1)">Ship</button><script>throw 1</script><iframe src="https://invalid.invalid"></iframe>');
    const frame=page.frameLocator('iframe[title="Design preview"]');
    await frame.getByText("Ship",{exact:true}).waitFor();
    expect(await frame.locator("script,iframe,[onclick]").count()).toBe(0);
    await page.getByText("Purpose",{exact:true}).click();
    await page.getByLabel("Purpose of ship").fill("Publish changes");
    await frame.locator("button#ship[data-saturn-purpose]").waitFor();
    const sketch=page.getByLabel("Sketch",{exact:true});
    const r=(await sketch.boundingBox())!;
    await page.mouse.move(r.x+8,r.y+10);
    await page.mouse.down();
    await page.mouse.move(r.x+50,r.y+60,{steps:5});
    await page.mouse.up();
    await page.getByText("Save design",{exact:true}).click();
    await page.getByText("Revision 1",{exact:true}).waitFor();
    await page.getByText("← Tasks",{exact:true}).click();
    await page.getByText("Design canvas",{exact:true}).click();
    await page.getByText("Revision 1",{exact:true}).waitFor();
    await page.getByText("Purpose",{exact:true}).click();
    expect(await page.getByLabel("Purpose of ship").inputValue()).toBe("Publish changes");
    expect(await sketch.locator("polyline").count()).toBe(2);
    const projectId = await page.getByLabel("Design project").inputValue();
    const first = (await client.call("design.read", { projectId }))!;
    await page.getByLabel("Purpose of ship").fill("Publish after approval");
    await client.call("design.save", {projectId, version: first.version, strokes: [...first.strokes, [[20,30],[40,50]]]});
    await sketch.locator("polyline").nth(2).waitFor({state:"attached"});
    await page.getByText("Save design",{exact:true}).click();
    await page.getByText("Revision 3",{exact:true}).waitFor();
    expect((await client.call("design.read", { projectId }))?.purposes.ship).toBe("Publish after approval");
    await page.getByRole("button",{name:"History",exact:true}).click();
    await page.getByLabel("Archived revision").selectOption("1");
    await page.locator('.design-page option[value="1"]:checked').waitFor({state:"attached"});
    await page.locator('.design-page polyline').nth(2).waitFor({state:"detached"});
    expect(await page.getByLabel("Purpose of ship").isDisabled()).toBe(true);
    await page.getByText("Restore as draft",{exact:true}).click();
    expect((await client.call("design.read",{projectId}))?.version).toBe(3);
    await page.getByText("Save design",{exact:true}).click();
    await page.getByText("Revision 4",{exact:true}).waitFor();
    expect((await client.call("design.read",{projectId}))?.purposes.ship).toBe("Publish changes");
    const session=(await sessions()).find(s=>s.projectId===projectId)!.id;
    await client.call("design.propose",{session,version:4,html:'<button id="ship">Conflicting</button>'});
    await client.call("design.propose",{session,version:4,html:'<button id="ship">Send</button>'});
    await client.call("design.save",{projectId,version:4,strokes:[[[22,11],[55,88]]]});
    await page.getByText("Revision 5",{exact:true}).waitFor();
    await page.getByText("Proposals",{exact:true}).click();
    await frame.getByText("Send",{exact:true}).waitFor();
    await page.getByText("Use as draft",{exact:true}).click();
    expect((await client.call("design.read",{projectId}))?.version).toBe(5);
    await page.getByText("Save design",{exact:true}).click();
    await page.getByText("Revision 6",{exact:true}).waitFor();
    const published=await client.call("design.read",{projectId});
    expect(published?.html).toContain("Send");
    expect(published?.strokes).toEqual([[[22,11],[55,88]]]);
    expect(await client.call("design.proposals",{projectId})).toHaveLength(1);
    await page.getByText("Proposals",{exact:true}).click();
    await frame.getByText("Conflicting",{exact:true}).waitFor();
    expect(await page.getByText("Use as draft",{exact:true}).isDisabled()).toBe(true);
    await page.getByText("Dismiss proposal",{exact:true}).click();
    await page.getByText("Revision 6",{exact:true}).waitFor();
    expect(await client.call("design.proposals",{projectId})).toEqual([]);
    await page.locator(".tab.on .tab-main").click();
  });

  it("starts an agent chat from the composer and talks to it", async () => {
    await page
      .getByRole("button", { name: /^New thread/ })
      .first()
      .click();
    const composer = page.getByRole("region", { name: "New thread" });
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
    await composer.getByRole("button", { name: "Start thread" }).click();
    await page.locator(".chat-assistant", { hasText: "echo: first message" }).waitFor();
    const session = await eventually("the agent received high effort", async () =>
      (await sessions()).find((s) => s.title === "first message" && s.effort === "high" && s.modelLabel === "Opus 5.5 · high effort"),
    );
    const hints = page.getByRole("button", { name: "Suggest next prompt" });
    await hints.click();
    await page.getByRole("button", { name: "Enable suggestions" }).click();
    await page.locator(".hint-toggle[aria-pressed=true]").waitFor();
    const chatPicker = page.getByRole("button", { name: "Model and reasoning" });
    await chatPicker.click();
    // Hold only the effort request so Enter deterministically precedes its reply.
    await page.evaluate(() => {
      const original = WebSocket.prototype.send;
      WebSocket.prototype.send = function (data) {
        if (typeof data === "string" && JSON.parse(data).method === "chat.effort") {
          WebSocket.prototype.send = original;
          window.addEventListener("release-effort", () => original.call(this, data), { once: true });
        } else original.call(this, data);
      };
    });
    await page.getByRole("menuitemradio", { name: "Extra High", exact: true }).click();
    const input = page.locator(".chat:not(.hidden) .chat-input textarea");
    await input.fill("second message");
    await input.press("Enter");
    await page.evaluate(() => window.dispatchEvent(new Event("release-effort")));
    await eventually("the updated reasoning level", async () => (await sessions()).find((s) => s.id === session.id)?.effort === "xhigh");
    await page.locator(".chat-assistant", { hasText: "echo: second message" }).waitFor();
    await page.locator(".next-prompt").waitFor();
    await input.fill("my own draft");
    expect(await page.locator(".next-prompt").count()).toBe(0);
    await input.fill("");
    await input.press("Tab");
    expect(await input.inputValue()).toBe("Run the tests");
    await input.fill("");
    await hints.click();
    await page.locator(".hint-toggle[aria-pressed=false]").waitFor();
    await eventually("the agent resumed with the new effort", async () =>
      (await sessions()).find((s) => s.id === session.id && s.ref === session.ref && s.modelLabel === "Opus 5.5 · xhigh effort"),
    );
    expect(await page.locator(".chat:not(.hidden) .chat-user").allTextContents()).toEqual(["first message", "second message"]);
  });

  it("limits personal worker access to a selected chat",async()=>{
    await page.getByRole("button",{name:"Session actions"}).click();
    await page.getByText("Personal workers…",{exact:true}).click();
    const modal=page.getByRole("dialog",{name:"Personal workers"});
    await modal.getByText("Save access",{exact:true}).click();
    await modal.waitFor({state:"hidden"});
    const parent=(await sessions()).find(s=>s.title==="first message")!.id;
    await client.call("machines.add",{name:"build",url:odinUrl,token:odinToken});
    await eventually("worker online",async()=> (await client.call("hub.environments",{})).some(m=>m.name==="build" && m.online));
    await client.call("workers.configure",{parent,targets:[{machine:"build",projectId:"unavailable",agent:"fake",model:"m", minFreeMiB:16777216}]});
    await page.getByRole("button",{name:"Session actions"}).click();
    await page.getByText("Personal workers…",{exact:true}).click();
    await modal.getByLabel("build CPU ceiling").waitFor();
    await modal.getByText("Show resource history").click();
    await modal.getByRole("region", {name:"Resource history"}).waitFor();
    await modal.getByText(/recorded intervals would fail/).waitFor();
    await modal.getByText("Hide resource history").click();
    expect(await modal.getByLabel("build follow-ups").isChecked()).toBe(false);
    await modal.getByRole("button",{name:/^Queue \(/}).click();
    const pin = modal.getByLabel("Start from this session’s current commit");
    expect(await pin.isChecked()).toBe(false);
    await pin.check();
    await modal.getByLabel("Task brief").fill("Wait for a bigger machine");
    await modal.getByText("Queue task",{exact:true}).click();
    await modal.getByText("Wait for a bigger machine",{exact:true}).waitFor();
    const [queued] = await client.call("workers.queue",{parent});
    expect(queued.base).toMatch(/^[a-f0-9]{40,64}$/);
    await modal.getByText(queued.base!.slice(0,10),{exact:true}).waitFor();
    await modal.getByText("Cancel task",{exact:true}).click();
    await modal.getByText("No queued jobs for this chat.").waitFor();
    expect(await client.call("workers.queue",{parent})).toEqual([]);
    await modal.getByRole("button",{name:"Close"}).click();
    const checkout = join(root, "worker-copy");
    execFileSync("git", ["clone", "-q", repo, checkout]);
    const remoteProject = await odinClient.call("projects.add", {paths:[checkout]});
    await client.call("workers.configure",{parent,targets:[{machine:"build",projectId:remoteProject.id,agent:"fake",model:"m"}]});
    const launched = await client.call("workers.start",{parent,prompt:"status check",sameCommit:true});
    await client.call("workers.result",{parent,job:launched.job,wait:5});
    await page.getByRole("button",{name:"Session actions"}).click();
    await page.getByText("Personal workers…",{exact:true}).click();
    await modal.getByText("Check result",{exact:true}).click();
    const report = modal.getByRole("region",{name:"Worker result"});
    await report.getByText("echo: status check",{exact:true}).waitFor();
    await report.getByText(/Clean worktree/).waitFor();
    await report.getByText(launched.base!,{exact:true}).waitFor();
    await modal.getByRole("button",{name:"Close"}).click();
    await client.call("workers.configure",{parent,targets:[]});
    await odinClient.call("projects.remove",{id:remoteProject.id});
    await client.call("machines.remove",{name:"build"});
  });

  it("converts a mobile M4A recording for the same transcription service",async()=>{
    const audio=join(root,"dictation.m4a");
    execFileSync("ffmpeg",["-v","error","-f","lavfi","-i","anullsrc=r=44100:cl=mono","-t","1","-c:a","aac",audio]);
    expect(await client.call("voice.transcribe",{data:readFileSync(audio).toString("base64"),m4a:true})).toBe("denne knap");
    expect(await client.call("voice.transcribe",{data:readFileSync(audio).toString("base64"),m4a:true,language:"da"})).toBe("dansk");
  });

  it("dictates into an editable draft and discards unwanted audio", async () => {
    const box = page.getByRole("textbox", { name: "Message", exact: true });
    await box.fill("Ret");
    await page.getByRole("button", { name: "Dictate", exact: true }).click();
    await page.getByText("Discard", { exact: true }).click();
    expect(await box.inputValue()).toBe("Ret");
    await page.keyboard.press("Control+Alt+v");
    await page.getByText("Stop dictation", { exact: true }).click();
    await eventually("dictation in draft", async () => (await box.inputValue()) === "Ret denne knap");
    await box.fill("");
  });

  it("counts the chat's turns and tokens on the Usage page", async () => {
    await page.getByRole("button", { name: "Usage", exact: true }).click();
    const environment = page.getByLabel("Usage environment");
    const remote = page.locator(".spend-table tbody tr").filter({has: page.getByRole("cell", { name: "m", exact: true })});
    await remote.waitFor();
    expect((await remote.locator("td").allTextContents()).slice(2,5)).toEqual(["1", "58", "1,200"]);
    await environment.selectOption({label:"e2e"});
    await remote.waitFor({state:"hidden"});
    const row = page.locator(".spend-table tbody tr", { hasText: "fake-model" });
    await row.waitFor();
    expect((await row.locator("td").allTextContents()).slice(2)).toEqual(["2", "119", "2,400", "$0.020"]);
    const provider = page.getByLabel("Usage provider");
    await provider.selectOption("fake");
    const session = page.getByLabel("Usage session");
    await session.selectOption({ index: 1 });
    expect(await session.inputValue()).not.toBe("");
    await row.waitFor();
    await session.selectOption("");
    const model = page.getByLabel("Usage model");
    await model.selectOption({ index: 1 });
    expect(await model.inputValue()).not.toBe("");
    await page.getByRole("radio", { name: "7 days" }).click();
    await page.keyboard.press("Control+Shift+4");
    expect(await page.getByRole("radio", { name: "90 days" }).getAttribute("aria-checked")).toBe("true");
    await page.keyboard.press("Control+Shift+1");
    expect(await page.getByRole("radio", { name: "24 hours" }).getAttribute("aria-checked")).toBe("true");
    await page.keyboard.press("c");
    expect(await page.getByRole("radio", { name: "Cost" }).getAttribute("aria-checked")).toBe("true");
    await page.keyboard.press("t");
    expect(await page.getByRole("radio", { name: "Tokens" }).getAttribute("aria-checked")).toBe("true");
    await page.keyboard.press("l");
    await page.getByRole("radio", { name: "7 days" }).click();
    await page.getByRole("radio", { name: "Cost" }).click();
    await page.locator(".usage-prices summary").click();
    const prices = page.locator(".usage-prices form", { hasText: "fake-model" });
    for (const name of ["input", "output", "cacheRead", "cacheWrite"]) await prices.locator(`input[name=${name}]`).fill("100");
    await prices.getByText("Apply").click();
    await row.getByText("$0.252").waitFor();
    await prices.getByText("Reset").click();
    await row.getByText("$0.020").waitFor();
    await provider.selectOption("");
    await environment.selectOption("");
    await page.getByRole("radio", { name: "Compute" }).click();
    await page.locator(".group-title", { hasText: "e2e" }).waitFor();
    await page.getByRole("radio", { name: "Agents" }).click();
    await page.locator(".tab.on .tab-main").click();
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
    await page.locator(".tab.on .tab-main").click();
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
    await page.locator(".tab.on .tab-main").click();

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

  it("shows which chats work, which left something running, and the images an agent shows", async () => {
    const project = (await client.call("projects.list", {})).find((p) => p.repos[0]?.path === repo)!;
    const start = (prompt: string) => client.call("compose.start", { projectId: project.id, agent: "fake", model: "m", prompt, view: "chat" });
    const picture = await start("picture please");
    const png = await page.evaluate(() => {
      const c = document.createElement("canvas");
      [c.width, c.height] = [640, 400];
      const g = c.getContext("2d")!;
      g.fillStyle = "#4a7dd6";
      g.fillRect(0, 0, 640, 400);
      return c.toDataURL("image/png").split(",")[1];
    });
    const shot = join(picture.cwd, "shot.png");
    writeFileSync(shot, Buffer.from(png, "base64"));
    const busy = await start("keep working");
    const row = (text: string) => page.locator(".srow", { hasText: text });
    await page.locator(".srow.ph-working", { hasText: "keep working" }).locator(".phase", { hasText: "Working" }).waitFor();
    await page.locator(".project-head", { has: page.getByRole("img", { name: "1 working", exact: true }) }).waitFor();

    await row("picture please").locator("button.session").click();
    const chat = page.locator(".chat:not(.hidden)");
    await chat.locator(".chat-work button.img-thumb img").waitFor();
    const image = chat.getByRole("button", { name: "Open image the shot" }).locator("img");
    await eventually("the linked image", () => image.evaluate((img: HTMLImageElement) => img.naturalWidth === 640));
    await chat.locator(".chat-working", { hasText: "1 running in the background" }).waitFor();
    await page.locator(".srow.ph-background", { hasText: "picture please" }).waitFor();
    if (process.env.SATURN_STATUS_SHOT) await page.screenshot({ path: process.env.SATURN_STATUS_SHOT });
    await image.click();
    await page.getByRole("dialog", { name: "Image" }).waitFor();
    await page.keyboard.press("Escape");

    rmSync(shot);
    for (const s of [picture, busy]) await client.call("sessions.archive", { id: s.id, archived: true });
    await row("picture please").waitFor({ state: "detached" });
    await page.locator(".tab-title", { hasText: "first message" }).click();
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

  it("folds the work between two messages to one line that opens", async () => {
    const chat = page.locator(".chat:not(.hidden)");
    const input = chat.locator(".chat-input textarea");
    await input.fill("do the steps");
    await input.press("Enter");
    const work = chat.locator(".chat-work").last();
    const head = work.locator(".chat-work-head");
    await head.filter({ hasText: "Working…" }).filter({ hasText: "sleep 1" }).waitFor();
    expect(await chat.locator(".chat-working").count()).toBe(0);
    await head.click();
    expect(await work.locator(".chat-tool").count()).toBe(3);
    await chat.locator(".chat-assistant", { hasText: "all steps done" }).waitFor();
    expect(await head.textContent()).toMatch(/^Worked for \ds3 steps1 failed/);
    expect(await head.getAttribute("aria-expanded")).toBe("true");
    await work.locator(".chat-tool-head", { hasText: "cat missing" }).click();
    await work.locator(".chat-out", { hasText: "output of cat missing" }).waitFor();
    await head.click();
    expect(await work.locator(".chat-tool").count()).toBe(0);
  });

  it("moves an independent shell inside the chat workspace and restores the layout",async()=>{
    const old = await sessions();
    const chat=old.find(s=>s.view==="chat"&&!s.archived)!;
    await page.getByRole("button",{name:"Split terminal"}).click();
    const pane = page.getByRole("toolbar",{name:"Session panes"});
    const shell = await eventually("a split terminal",async()=> (await sessions()).find(s=>!old.some(o=>o.id===s.id)));
    expect(shell.cwd).toEqual(chat.cwd);
    await pane.getByText("Terminal 1",{exact:true}).waitFor();
    await page.locator(".workspace-pane.current .xterm-helper-textarea").waitFor({state:"attached"});
    await page.keyboard.type("echo split-$((6*7))");
    await page.keyboard.press("Enter");
    await scrollback(shell.id,"split-42");
    await page.keyboard.press("Control+Alt+Shift+ArrowLeft");
    expect(await pane.locator(".pane-chip").first().innerText()).toContain("Terminal 1");
    await page.keyboard.press("Control+Alt+ArrowRight");
    await page.locator(".workspace-pane.current .chat").waitFor();

    const mode = page.getByRole("status", { name: "Window control" });
    const chips = () => pane.locator(".pane-chip").allInnerTexts();
    await page.locator(".workspace-pane.current .chat-input textarea").focus();
    await page.keyboard.press("Control+c");
    await mode.waitFor();
    if (process.env.SATURN_WINDOWS_SHOT) await page.screenshot({ path: process.env.SATURN_WINDOWS_SHOT });
    await page.keyboard.press("h");
    await page.locator(".workspace-pane.current .xterm").waitFor();
    await page.keyboard.press("Shift+ArrowRight");
    expect((await chips())[1]).toContain("Terminal 1");
    await page.keyboard.press("+");
    expect(await page.getByRole("separator", { name: "Resize panes" }).getAttribute("aria-valuenow")).toBe("45");
    await page.keyboard.press("-");
    await page.keyboard.press("Shift+ArrowLeft");
    await page.keyboard.press("Escape");
    await mode.waitFor({ state: "detached" });
    await page.locator(".workspace-pane.current .xterm-helper-textarea:focus").waitFor({ state: "attached" });
    await page.keyboard.type("sleep 60");
    await page.keyboard.press("Enter");
    await page.waitForTimeout(300);
    await page.keyboard.press("Control+c");
    expect(await mode.count()).toBe(0);
    await page.keyboard.type("echo free-$((40+3))");
    await page.keyboard.press("Enter");
    await scrollback(shell.id, "free-43");
    await page.keyboard.press("Control+Shift+Space");
    await mode.waitFor();
    await page.keyboard.press("ArrowRight");
    await page.keyboard.press("Control+Shift+Space");
    await mode.waitFor({ state: "detached" });
    await page.locator(".workspace-pane.current .chat").waitFor();
    // WebKitGTK names no key for Shift+Tab, and "/" is Shift+7 on a Danish keyboard.
    const press = (key: string, code: string) =>
      page.evaluate((k) => document.activeElement!.dispatchEvent(new KeyboardEvent("keydown", { ...k, ctrlKey: true, shiftKey: true, bubbles: true, cancelable: true })), { key, code });
    await press("Unidentified", "Tab");
    await page.locator(".workspace-pane.current .xterm").waitFor();
    await press("Unidentified", "Tab");
    await page.locator(".workspace-pane.current .chat").waitFor();
    await press("/", "Digit7");
    await page.getByRole("dialog", { name: "Keyboard shortcuts" }).waitFor();
    await page.keyboard.press("Escape");
    await pane.getByLabel("Pane layout").selectOption("rows");
    const divider = page.getByRole("separator", { name: "Resize panes" });
    await divider.press("ArrowDown");
    expect(await divider.getAttribute("aria-valuenow")).toBe("55");
    await pane.getByText("Zoom",{exact:true}).click();
    expect(await page.locator(".workspace-pane:visible").count()).toBe(1);
    await page.keyboard.press("Control+Alt+Enter");
    await page.getByRole("button",{name:"New shell",exact:true}).click();
    await pane.getByText("Terminal 1",{exact:true}).waitFor({state:"hidden"});
    await page.locator(".tab.on .tab-close").click();
    await pane.waitFor();
    await page.reload();
    await pane.getByText("Terminal 1",{exact:true}).waitFor();
    expect(await pane.getByLabel("Pane layout").inputValue()).toBe("rows");
    await pane.getByLabel("Pane layout").selectOption("tabs");
    await pane.getByText("Terminal 1",{exact:true}).click();
    await page.locator(".workspace-pane.current .term").waitFor();
    await pane.getByLabel("Hide Terminal 1").click();
    await page.locator(".workspace-pane.current .chat").waitFor();
    await pane.getByLabel("Add or manage tabs").click();
    await page.getByRole("menuitem", {name:/^Show · /}).first().click();
    await page.locator(".workspace-pane.current .term").waitFor();
    await pane.getByLabel("Add or manage tabs").click();
    await page.getByRole("menuitem", {name:/^Detach · /}).first().click();
    await page.locator(".tab.on", {hasText:"shell"}).waitFor();
    await client.call("sessions.archive",{id:shell.id,archived:true});
    await page.locator(".workspace-pane.current .chat").waitFor();
  });

  it("takes screenshots and recordings for a session, and drops them when the session is settled", async () => {
    const calls = () => page.evaluate(() => (window as unknown as { __capture: unknown[][] }).__capture.map((c) => c[0]));
    const chat = await eventually("the chat", async () => (await sessions()).find((s) => s.view === "chat" && !s.archived));
    const bar = page.getByRole("toolbar", { name: "Snapshots" });
    await page.getByRole("button", { name: "Snapshots", exact: true }).click();
    await bar.waitFor();
    await bar.getByLabel("Window or screen to capture").selectOption("0xfeed");
    const globalKeys = bar.getByRole("button", {name:"Global capture shortcuts"});
    await globalKeys.click();
    await bar.getByText("Stop F9 · Draw F8").waitFor();
    const portalEvent = (event: string) => page.evaluate((event) => {
      (window as unknown as {__captureEvent: (e: {event: string}) => void}).__captureEvent({event});
    }, event);
    await portalEvent("toggleDraw");
    expect(await bar.getByRole("button", { name: "Draw on the capture" }).getAttribute("aria-pressed")).toBe("true");
    await portalEvent("toggleDraw");
    await bar.getByRole("button", { name: "Draw on the capture" }).click();
    await eventually("drawing on", async () => (await bar.getByRole("button", { name: "Draw on the capture" }).getAttribute("aria-pressed")) === "true");

    await bar.getByRole("button", { name: "Screenshot" }).click();
    const box = page.locator(".chat:not(.hidden) .chat-input");
    await eventually("the screenshot in the message", async () => (await box.locator(".img-thumb img").count()) === 1);
    const shots = await client.call("snapshots.list", { session: chat.id });
    expect(shots.map((s) => [s.name, s.kind])).toEqual([["shot-1.png", "image"]]);
    expect(shots[0]!.path).toBe(join(home, "state", "tmp", chat.id, "snapshots", "shot-1.png"));
    await box.getByRole("button", { name: "Remove shot-1.png" }).click();

    expect(await bar.getByLabel("Mic").isChecked()).toBe(false);
    await bar.getByLabel("Window or screen to capture").selectOption("screen:DP-2");
    await bar.getByLabel("Mic").check();
    await bar.getByRole("button", { name: "Record", exact: true }).click();
    await eventually("screen recording", async () => bar.getByLabel("Window or screen to capture").isDisabled());
    expect(await bar.getByLabel("Window or screen to capture").inputValue()).toBe("screen:DP-2");
    await page.evaluate(() => Object.assign(window, { __failCapture: true }) && true);
    await portalEvent("stop");
    await bar.getByRole("button", { name: "Retry upload" }).click();
    await eventually("the recording's path in the message", async () => (await box.locator("textarea").inputValue()).endsWith("rec-2.mp4"));
    await box.locator("textarea").fill("");
    expect((await client.call("snapshots.list", { session: chat.id })).map((s) => s.kind)).toEqual(["image", "video"]);
    await eventually("two snapshots in the bar", async () => (await bar.locator(".snap-chip").count()) === 2);
    expect(await calls()).toEqual(expect.arrayContaining(["overlay", "draw", "shoot", "read", "discard", "record", "stop"]));

    const reads = (await calls()).filter((name) => name === "read").length;
    await bar.getByRole("button", {name: "Record for agent"}).click();
    await bar.getByText("Discard recording").waitFor();
    await page.getByRole("button", {name:"Search threads",exact:true}).click();
    const recording = page.getByRole("toolbar", {name:"Recording in progress"});
    await recording.getByText("Discard recording").click();
    await recording.waitFor({state:"hidden"});
    await page.locator(".tab.on .tab-main").click();
    await eventually("discard without upload", async () => (await calls()).filter((name) => name === "discard").length === 3);
    expect((await calls()).filter((name) => name === "read").length).toBe(reads);
    expect((await client.call("snapshots.list", {session:chat.id})).length).toBe(2);

    await globalKeys.click();
    await bar.getByText("Global shortcuts", {exact:true}).waitFor();
    // A terminal gets the path typed in, and settling the session deletes its tmp folder.
    const had = new Set((await sessions()).map((s) => s.id));
    await page.getByTitle("New shell in this project").click();
    const shell = await eventually("a new shell", async () => (await sessions()).find((s) => !had.has(s.id)));
    await eventually("the shell is active", async () => !(await bar.isVisible()));
    await page.getByRole("button", { name: "Snapshots", exact: true }).click();
    await bar.getByLabel("Window or screen to capture").selectOption("0xfeed");
    await bar.getByRole("button", { name: "Screenshot" }).click();
    await scrollback(shell.id, `tmp/${shell.id}/snapshots/shot-4.png`);
    expect(existsSync(join(home, "state", "tmp", shell.id))).toBe(true);
    await client.call("sessions.settle", { id: shell.id });
    const settled = page.getByRole("group", { name: "Settled threads" });
    expect(await settled.count()).toBe(0);
    const gap = await page.evaluate(() => document.querySelector(".sidebar-foot")!.getBoundingClientRect().top - document.querySelector(".settled-dock")!.getBoundingClientRect().bottom);
    expect(gap).toBeLessThan(12);
    await page.getByRole("button", { name: "Settled", exact: true }).click();
    await settled.locator(".session").waitFor();
    expect(await settled.locator(".session").count()).toBe(1);
    const name = (await client.call("projects.list", {})).find((p) => p.id === shell.projectId)!.name;
    expect(await settled.locator(".session-meta").textContent()).toBe(name);
    const own = page.getByRole("group", { name: `Settled in ${name}`, exact: true });
    expect(await own.count()).toBe(0);
    await page.getByRole("button", { name: `1 settled in ${name}`, exact: true }).click();
    expect(await own.locator(".session-title").textContent()).toBe(await settled.locator(".session-title").textContent());
    await page.getByRole("button", { name: `1 settled in ${name}`, exact: true }).click();
    await settled.locator(".session").hover();
    await settled.getByRole("button", { name: /^More for/ }).click();
    await page.getByRole("menuitem", { name: "Continue in a new thread" }).waitFor();
    await page.keyboard.press("Escape");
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
    await o.clock.install();
    await o.evaluate(() => window.__overlay!({ recording:true }));
    await o.mouse.move(150,295);
    await o.getByText("10s",{exact:true}).click();
    expect(await o.getByText("Stop",{exact:true}).isVisible()).toBe(true);
    await o.mouse.move(150,110);
    expect(await o.getByRole("group",{name:"Drawing tools"}).isVisible()).toBe(false);
    await drag();
    expect(await red()).toBeGreaterThan(500);
    await o.clock.fastForward(10001);
    expect(await red()).toBe(0);
    await o.keyboard.press("Control+Alt+r");
    await o.keyboard.press("Escape");
    expect(await o.evaluate(() => (window as unknown as { told: string[] }).told)).toEqual(["ready", "stroke", "tool:highlight", "stroke", "stop", "escape"]);
    await o.close();
  });

  it("extracts bounded markup and computed styles without input values or URL parameters", async () => {
    const site = await browser.newPage();
    try {
      await site.route("http://demo.test/**", route => route.fulfill({ contentType:"text/html", body:
        '<section id="buy" style="padding: 8px"><button data-secret="private" onclick="window.clicked=true">Buy</button><input value="private"><textarea>private</textarea><div contenteditable>private</div><script>window.secret="private"</script></section>' }));
      await site.goto("http://demo.test/items?key=private#private");
      await site.addScriptTag({path:resolve(import.meta.dirname,"../../../crates/saturn-desktop/src/pick.js")});
      await site.evaluate(()=>{
        const w=window as any;
        w.ipc={postMessage:(v:string)=>w.result=JSON.parse(v)};
        w.__saturnPick(true,42,true);
      });
      await site.locator("#buy").click({position:{x:2,y:2}});
      await site.locator("button").click();
      await site.evaluate(()=>(window as any).__saturnReview(42));
      await site.waitForFunction(()=>!!(window as any).result);
      const result=await site.evaluate(()=>(window as any).result);
      expect(result.id).toBe(42);
      expect(result.picks).toHaveLength(2);
      expect(result.picks[0].css.padding).toBe("8px");
      expect(result.picks[0].html).toContain("<button>Buy</button>");
      expect(JSON.stringify(result)).not.toContain("private");
      expect(await site.evaluate(()=>!!(window as any).clicked)).toBe(false);
      await site.locator("button").click();
      expect(await site.evaluate(()=>!!(window as any).clicked)).toBe(true);
    } finally {await site.close();}
  });

  it("browses beside a session, and hands a picked element to its chat with a picture", async () => {
    type Op = { op: string; url?: string; bounds?: number[]; on?: boolean; id?:number; batch?:boolean };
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
    const id=(await ops()).find(o=>o.op==="pick" && o.on)!.id!;
    await emit({ event: "pick", id, picks:[pick], file: { file: "pick-1.png", size: 70, kind: "image" } });
    const box = page.locator(".chat:not(.hidden) .chat-input");
    await eventually("the element's picture in the message", async () => (await box.locator(".img-thumb img").count()) === 1);
    const draft = await box.locator("textarea").inputValue();
    expect(draft).toContain("`#buy > button` on Demo (http://localhost:5173/)");
    expect(draft).toContain("<button>Buy</button>");
    expect((await client.call("snapshots.list", { session: chat.id })).map((s) => s.name)).toContain("pick-1.png");
    expect(await pane.getByText(/^Click an element/).count()).toBe(0);
    await box.getByRole("button", { name: "Remove pick-1.png" }).click();
    await box.locator("textarea").fill("");

    await box.locator("textarea").fill("Keep my draft");
    const annotate=pane.getByRole("button",{name:"Annotate page"});
    await annotate.click();
    const cancelled=(await ops()).filter(o=>o.op==="pick" && o.batch).at(-1)!.id!;
    await pane.getByRole("button",{name:"Cancel"}).click();
    await annotate.click();
    const batch=(await ops()).filter(o=>o.op==="pick" && o.batch).at(-1)!.id!;
    await emit({event:"pick", id:cancelled, picks:[pick], file:{file:"stale.png",size:70,kind:"image"}});
    expect(await box.locator("textarea").inputValue()).toBe("Keep my draft");
    await pane.getByRole("button",{name:"Draw and review"}).click();
    expect((await ops()).some(o=>o.op==="review" && o.id===batch)).toBe(true);
    await page.evaluate(()=>{
      const canvas=document.createElement("canvas");
      canvas.width=800; canvas.height=600;
      const ctx=canvas.getContext("2d")!; ctx.fillStyle="white";ctx.fillRect(0,0,800,600);
      (window as any).__captured("review.png", canvas.toDataURL().split(",")[1]);
    });
    await emit({event:"pick",id:batch,picks:[{...pick,css:{padding:"6px"}},{...pick,selector:"#cart",rect:[240,120,100,70]}],file:{file:"review.png",size:70,kind:"image"}});
    const dialog=page.getByRole("dialog",{name:"Review page feedback"});
    await dialog.getByLabel("Note 1").fill("Wider");
    await dialog.getByLabel("Note 2").fill("Smaller");
    const canvas=dialog.locator("canvas");
    const r=(await canvas.boundingBox())!;
    const stroke=async()=>{
      await page.mouse.move(r.x+r.width*.5,r.y+r.height*.5);
      await page.mouse.down();
      await page.mouse.move(r.x+r.width*.6,r.y+r.height*.6,{steps:5});
      await page.mouse.up();
    };
    await stroke();
    await dialog.getByRole("button",{name:"Undo"}).click();
    await dialog.getByRole("button",{name:"Black out"}).click();
    await stroke();
    expect(await canvas.evaluate((el:HTMLCanvasElement)=>el.getContext("2d")!.getImageData(440,330,1,1).data[0])).toBe(20);
    await dialog.getByRole("button",{name:"Add to draft"}).click();
    await dialog.waitFor({state:"hidden"});
    const feedback=await box.locator("textarea").inputValue();
    for (const part of ["Keep my draft","#1 Wider","#2 Smaller","padding: 6px","#cart"]) expect(feedback).toContain(part);
    expect((await client.call("snapshots.list", {session:chat.id})).some(s=>s.name==="review.png")).toBe(false);
    await box.getByRole("button",{name:"Remove page-feedback.png"}).click();
    await box.locator("textarea").fill("");

    await page.evaluate(()=>(window as any).__captured("review.png"));
    await annotate.click();
    const privateId=(await ops()).filter(o=>o.op==="pick" && o.batch).at(-1)!.id!;
    await pane.getByRole("button",{name:"Draw and review"}).click();
    await emit({event:"pick",id:privateId,picks:[pick],file:{file:"review.png",size:70,kind:"image"}});
    await dialog.getByLabel("Include page details").uncheck();
    await dialog.getByLabel("Note 1").fill("Private feedback");
    await dialog.getByRole("button",{name:"Add to draft"}).click();
    await dialog.waitFor({state:"hidden"});
    const privateFeedback=await box.locator("textarea").inputValue();
    expect(privateFeedback).toContain("#1 Private feedback");
    expect(privateFeedback).not.toContain("localhost");
    expect(privateFeedback).not.toContain("#buy");
    expect(privateFeedback).not.toContain("<button>");
    await box.getByRole("button",{name:"Remove page-feedback.png"}).click();
    await box.locator("textarea").fill("");

    // A native screenshot can complete after the user switches sessions.
    await annotate.click();
    const previous = (await ops()).filter(o => o.op === "pick" && o.batch && o.on).at(-1)!.id!;
    await page.getByRole("tab").filter({ hasNotText: chat.title }).locator(".tab-main").first().click();
    await eventually("a session switch cancels the selection", async () =>
      (await ops()).some(o => o.op === "pick" && o.id === previous && !o.on));
    await emit({event:"pick", id:previous, picks:[pick], file:{file:"previous.png",size:70,kind:"image"}});
    await page.getByRole("tab").filter({ hasText: chat.title }).locator(".tab-main").click();
    expect(await dialog.count()).toBe(0);
    expect(await box.locator("textarea").inputValue()).toBe("");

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
    await page.locator(".navlink", { hasText: "Tasks" }).click();
    await page.getByRole("heading", { name: "Tasks" }).waitFor();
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
    const demo = await page.locator(".project-head", { hasText: "demo" }).elementHandle();
    await odinClient.call("projects.add", { paths: [odinRepo] });
    await page.locator(".project-on", { hasText: "odin" }).waitFor();
    expect(await demo!.evaluate((el) => el.isConnected)).toBe(true);
    await page.getByRole("button", { name: "New shell in infra" }).click();
    const shell = await eventually("a shell on odin", async () => (await odinClient.call("sessions.list", {})).find((s) => s.kind === "shell"));
    expect((await sessions()).some((s) => s.id === shell.id)).toBe(false);
    expect(await page.locator(".srow.on").count()).toBe(0);
    await page.getByRole("button", {name:"Project display"}).click();
    await page.getByRole("menuitem", {name:"Show standalone terminals"}).click();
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

  it("reads a private Hub copy from thread history and returns to the same tab", async () => {
    await client.call("machines.add", {name:"history", url:odinUrl, token:odinToken});
    await eventually("history environment online", async () => (await client.call("hub.environments", {})).some(m => m.name === "history" && m.online));
    await client.call("hub.historySetting", {enabled:true});
    const project = (await odinClient.call("projects.list", {}))[0];
    await odinClient.call("compose.start", {projectId:project.id, agent:"fake", model:"m", view:"chat", prompt:"show the saved message"});
    await eventually("saved copy", async () => (await client.call("hub.history.list", {name:"history"})).length > 0);
    await page.getByRole("button", {name:"Search threads",exact:true}).click();
    await page.getByLabel("Thread source").selectOption("history");
    await page.getByRole("button", {name:"Read copy"}).click();
    await page.getByRole("article", {name:"Saved conversation"}).getByText("echo: show the saved message").waitFor();
    await page.getByRole("article", {name:"Saved conversation"}).getByText("Send to machine…").click();
    const savedTransfer = page.getByRole("dialog",{name:"Send to machine"});
    await savedTransfer.getByText(/Hub copy ·/).waitFor();
    await savedTransfer.getByText("echo: show the saved message",{exact:false}).waitFor();
    await savedTransfer.getByText("Cancel").click();
    await page.getByText("Delete Hub copy").click();
    await page.getByRole("alertdialog").getByText("Delete and exclude").click();
    await page.getByRole("button",{name:"Resume saving"}).click();
    await page.getByRole("alertdialog").getByText("Resume saving",{exact:true}).click();
    await eventually("saved again", async () => (await client.call("hub.history.list", {name:"history"})).length > 0);
    await page.locator(".tab.on .tab-main").click();
    await page.locator(".term:not(.hidden) .xterm-helper-textarea").waitFor({state:"attached"});
    await client.call("hub.historySetting", {enabled:false});
    await client.call("machines.remove", {name:"history"});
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
      execFileSync("git", ["-c", "user.name=test", "-c", "user.email=t@t", "commit", "--allow-empty", "-qm", "start"], {cwd:dir});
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

    await page.getByRole("button", {name:"Settings"}).click();
    await page.getByRole("navigation", {name:"Settings"}).getByRole("button", {name:"Environments"}).click();
    const always = page.getByRole("switch", {name:"odin Always on"});
    expect(await always.isChecked()).toBe(false);
    await always.check();
    await page.getByLabel("odin automatic chat limit").selectOption("8");
    await page.locator(".tab.on .tab-main").click();
    await page
      .getByRole("button", { name: /^New thread/ })
      .first()
      .click();
    const composer = page.getByRole("region", { name: "New thread" });
    await composer.getByRole("combobox", { name: "Project" }).selectOption({ label: "twin" });
    const env = composer.getByRole("button", { name: "Environment" });
    expect(await composer.getByRole("button", { name: "Working directory" }).innerText()).toContain("New worktree");
    const machines = composer.getByRole("menu", { name: "Environment" }).getByRole("menuitemradio");
    for (const [i, name] of ["odin", "e2e"].entries()) {
      await env.click();
      expect(await machines.allInnerTexts()).toEqual([expect.stringContaining("e2e"), expect.stringContaining("odin"), expect.stringContaining("Automatic"), expect.stringContaining("Always on only")]);
      await machines.nth(1 - i).click();
      expect(await env.innerText()).toContain(name);
    }
    await env.click();
    await machines.filter({hasText:"Automatic"}).click();
    await composer.getByText(/Automatic · e2e, odin/).waitFor();
    await env.click();
    await machines.filter({hasText:"Always on only"}).click();
    await composer.getByText(/Always on only · odin/).waitFor();
    await composer.getByLabel("Prompt").fill("automatically placed chat");
    await composer.getByRole("button", {name:"Start thread"}).click();
    await page.locator(".chat-assistant", {hasText:"echo: automatically placed chat"}).waitFor();
    const placed = (await odinClient.call("sessions.list", {})).find(s => s.title === "automatically placed chat")!;
    expect(placed.projectId).toBe(theirs.id);
    expect((await sessions()).some(s => s.title === placed.title)).toBe(false);
    await head.getByRole("button",{name:"New thread in twin"}).click();
    expect(await env.innerText()).toContain("Always on only");
    await env.click();
    await machines.first().click();
    expect(await env.innerText()).toContain("e2e");
    await composer.getByLabel("Prompt").fill("manually placed chat");
    await composer.getByRole("button", {name:"Start thread"}).click();
    await page.locator(".chat-assistant", {hasText:"echo: manually placed chat"}).waitFor();
    const manual = (await sessions()).find(s => s.title === "manually placed chat")!;
    expect(manual.projectId).toBe(mine.id);
    const gitHere = (...args:string[]) => execFileSync("git", args, {cwd:manual.cwd,encoding:"utf8"}).trim();
    writeFileSync(join(manual.cwd,"committed.txt"), "local commit");
    writeFileSync(join(manual.cwd,"remove.txt"), "delete");
    writeFileSync(join(manual.cwd,".gitignore"), "private.env\n");
    gitHere("add","-A");
    gitHere("-c","user.name=test","-c","user.email=t@t","commit","-qm","local only");
    gitHere("rm","-q","remove.txt");
    writeFileSync(join(manual.cwd,"pending.txt"),"staged");
    gitHere("add","pending.txt");
    writeFileSync(join(manual.cwd,"pending.txt"),"working copy");
    writeFileSync(join(manual.cwd,"private.env"),"ignored");
    const bytes = randomBytes(3400000);
    writeFileSync(join(manual.cwd,"binary.dat"),bytes);
    const beforeSync = [gitHere("rev-parse","HEAD"),gitHere("status","--porcelain"),gitHere("write-tree")];
    await page.getByRole("button",{name:"Session actions"}).click();
    await page.getByRole("menuitem",{name:"Send to machine…"}).click();
    const transfer = page.getByRole("dialog",{name:"Send to machine"});
    const target = transfer.getByLabel("Destination");
    expect(await target.locator("option").allTextContents()).not.toContain("e2e · twin");
    await target.selectOption(theirs.id);
    await transfer.getByLabel("Agent",{exact:true}).selectOption("fake");
    await transfer.getByLabel("Start from").selectOption("main");
    await transfer.getByLabel("Next instruction").fill("Continue on odin");
    await transfer.getByRole("checkbox").last().uncheck();
    await transfer.getByRole("button",{name:"Review Git snapshot"}).click();
    await transfer.locator(".sync-review",{hasText:"binary.dat"}).waitFor();
    await transfer.getByRole("button",{name:"Send and open chat"}).click();
    await transfer.waitFor({state:"hidden"});
    await page.locator(".workspace-pane.current .chat-assistant",{hasText:"echo: Continue on odin"}).waitFor();
    const sent = (await odinClient.call("sessions.list",{})).find(s => s.prompt?.startsWith("Continue on odin"))!;
    expect(sent.projectId).toBe(theirs.id);
    expect(readFileSync(join(sent.cwd,"binary.dat")).equals(bytes)).toBe(true);
    expect(readFileSync(join(sent.cwd,"pending.txt"),"utf8")).toBe("working copy");
    expect(readFileSync(join(sent.cwd,"committed.txt"),"utf8")).toBe("local commit");
    expect(existsSync(join(sent.cwd,"remove.txt"))).toBe(false);
    expect(existsSync(join(sent.cwd,"private.env"))).toBe(false);
    expect(execFileSync("git",["rev-parse","HEAD^"],{cwd:sent.cwd,encoding:"utf8"}).trim()).toBe(beforeSync[0]);
    expect([gitHere("rev-parse","HEAD"),gitHere("status","--porcelain"),gitHere("write-tree")]).toEqual(beforeSync);
    expect(sent.prompt).toContain("User: manually placed chat");
    expect(sent.prompt).not.toContain("Assistant: echo:");
    expect(sent.access).toBe("ask");
    expect((await client.call("chat.get",{id:manual.id})).items.filter(i=>i.kind==="user")).toHaveLength(1);
    await odinClient.call("sessions.archive",{id:sent.id,archived:true});
    await client.call("sessions.archive",{id:manual.id,archived:true});
    await odinClient.call("sessions.archive",{id:placed.id,archived:true});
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
    await eventually("automatic sync enabled", async () => (await client.call("app.get", {})).sync_auto === true);
    await client.call("app.set", { patch: { reasoning: "hidden" } });
    await eventually("the change on odin", async () => (await odinClient.call("app.get", {})).reasoning === "hidden");

    await row.getByRole("button", { name: "Remove loki" }).click();
    await page.getByRole("alertdialog").getByRole("button", { name: "Remove" }).click();
    await row.waitFor({ state: "detached" });
    expect(readFileSync(join(home, "config", "config.toml"), "utf8")).not.toContain("loki");
    expect(existsSync(file)).toBe(false);
    await client.call("app.set", { patch: { chat_width: null, reasoning: null, sync_to: null, sync_auto: null } });
    await odinClient.call("app.set", { patch: { chat_width: null, reasoning: null } });
    await page.locator(".tab.on .tab-main").click();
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
  saturn.pane({id:"notes",title:"Scratchpad",mount(el,id){
    const text = document.createElement("textarea");
    text.setAttribute("aria-label","Session notes");
    text.placeholder = id;
    el.append(text);
    return () => document.body.dataset.paneDisposed = "yes";
  }});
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

    await page.locator(".tab.on .tab-main").click();
    await page.getByRole("button",{name:"Session actions"}).click();
    await page.getByText("Open Scratchpad pane",{exact:true}).click();
    const notes=page.getByLabel("Session notes");
    await notes.fill("Keep me");
    await page.keyboard.press("Control+Shift+P");
    await search.fill("Open Scratchpad pane");
    await search.press("Enter");
    expect(await notes.inputValue()).toBe("Keep me");
    await page.locator(".navlink", {hasText:"Hello"}).click();
    await page.locator(".tab.on .tab-main").click();
    expect(await notes.inputValue()).toBe("Keep me");

    const win = () => page.evaluate(() => getComputedStyle(document.documentElement).getPropertyValue("--win").trim());
    await page.getByRole("button", { name: "Settings", exact: true }).click();
    await page.getByRole("radio", { name: /^Nord/ }).click();
    await eventually("the Nord colours", async () => ["#2e3440", "#eceff4"].includes(await win()));
    await page.getByRole("radio", { name: /^Saturn/ }).click();
    await eventually("Saturn's colours", async () => !["#2e3440", "#eceff4"].includes(await win()));

    await page.getByRole("switch", { name: "Turn on E2E layout" }).click();
    await eventually("the plugin gone", async () => (await page.locator(".app").getAttribute("data-sidebar")) === "left");
    expect(await notes.count()).toBe(0);
    expect(await page.locator("body").getAttribute("data-pane-disposed")).toBe("yes");
    expect(await page.locator('.slot[data-slot="statusbar"]').count()).toBe(0);
    expect(await page.locator(".navlink", { hasText: "Hello" }).count()).toBe(0);
    expect(readFileSync(join(home, "config", "config.toml"), "utf8")).toContain("enabled = []");
  });

  it("creates a bot, schedules and pauses it, then runs it with memory", async () => {
    await page.locator(".navlink", { hasText: "Bots" }).click();
    await page.getByRole("button", { name: "New bot" }).click();
    const form = page.locator(".bot-form");
    await form.getByLabel("Name").fill("Release reviewer");
    await form.getByLabel("Agent").selectOption("fake");
    await form.getByLabel("Model").fill("m");
    await form.getByLabel("Instructions").fill("Review carefully");
    await form.getByLabel("Memory").fill("Target Linux");
    await form.getByLabel("Default task").fill("Review the release");
    await form.getByLabel("Schedule").selectOption("24");
    await form.getByText("Save bot").click();
    const card = page.locator(".bot-card");
    await card.getByText("Edit").waitFor();
    const [bot] = await client.call("bots.list", {});
    expect(bot.nextRun).toBeGreaterThan(Date.now());
    await card.getByText("Edit").click();
    await form.getByLabel("Schedule").selectOption("0");
    await form.getByText("Save bot").click();
    await card.getByText("Manual", {exact:true}).waitFor();
    expect((await client.call("bots.list", {}))[0].nextRun).toBeNull();
    await card.getByLabel("Pin Release reviewer to sidebar").click();
    const pin = page.locator(".pin-row", {hasText:"Release reviewer"});
    await pin.waitFor();
    await card.getByText("Run bot").click();
    await page.locator(".chat-user", {hasText:"Target Linux"}).waitFor();
    const [ran] = await client.call("bots.list", {});
    expect(ran.threads).toHaveLength(1);
    const thread = (await sessions()).find(s => s.id === ran.threads[0])!;
    expect(thread.prompt).toContain("Review carefully");
    expect(thread.access).toBe("ask");
    await page.reload();
    await pin.locator(".dot").waitFor();
    await page.getByRole("button", { name: "Usage", exact: true }).click();
    await pin.locator(".navlink").click();
    await page.locator(".chat-user:visible", {hasText:"Target Linux"}).waitFor();
    await pin.getByLabel("Manage Release reviewer").click();
    await page.getByRole("menuitem", {name:"Unpin from sidebar"}).click();
    await pin.waitFor({state:"hidden"});
    await client.call("bots.delete", {id:bot.id});
    expect(await client.call("bots.list", {})).toHaveLength(0);
    await client.call("sessions.archive", {id:thread.id, archived:true});
  });

  it("runs an orchestrator across all sessions instead of in a project", async () => {
    await page.locator(".navlink", { hasText: "Bots" }).click();
    await page.getByText("New bot").click();
    const form = page.locator(".bot-form");
    await form.getByLabel("Project").waitFor();
    await form.getByLabel("Orchestrator for all sessions").check();
    expect(await form.getByLabel("Project").count()).toBe(0);
    expect(await form.getByLabel("Name").inputValue()).toBe("J.A.R.V.I.S");
    await form.getByLabel("Agent").selectOption("fake");
    await form.getByLabel("Model").fill("m");
    if (process.env.SATURN_BOTS_SHOT) await page.screenshot({ path: process.env.SATURN_BOTS_SHOT });
    await form.getByText("Save bot").click();
    const pin = page.locator(".pin-row", { hasText: "J.A.R.V.I.S" });
    await pin.waitFor();
    const card = page.locator(".bot-card");
    await card.getByText("Orchestrator · All sessions").waitFor();
    await card.getByLabel("Task for J.A.R.V.I.S").fill("What needs me");
    await card.getByText("Run bot").click();
    await page.locator(".chat-user:visible", { hasText: "What needs me" }).waitFor();
    const [bot] = await client.call("bots.list", {});
    expect(bot.projectId).toBe("");
    const thread = (await sessions()).find((s) => s.id === bot.threads[0])!;
    expect((await client.call("projects.list", {})).some((p) => p.id === thread.projectId)).toBe(false);
    expect(await page.locator(".project .srow", { hasText: "J.A.R.V.I.S" }).count()).toBe(0);
    await page.getByRole("button", { name: "Usage", exact: true }).click();
    await pin.locator(".navlink").click();
    await page.locator(".chat-user:visible", { hasText: "What needs me" }).waitFor();
    if (process.env.SATURN_BOTS_SHOT) await page.screenshot({ path: process.env.SATURN_BOTS_SHOT.replace(".png", "-run.png") });
    await pin.getByLabel("Manage J.A.R.V.I.S").click();
    await page.getByRole("menuitem", { name: "Unpin from sidebar" }).click();
    await client.call("bots.delete", { id: bot.id });
    await client.call("sessions.archive", { id: thread.id, archived: true });
  });

  it("keeps a second chat and a terminal tab inside one session", async () => {
    await page.locator(".project", {has:page.locator(".project-name",{hasText:"demo"})}).getByTitle("New shell in this project").first().click();
    await page.locator(".tab.on", {hasText:"shell"}).waitFor();
    const count = await page.locator(".tab").count();
    expect((await page.locator(".pane-controls").boundingBox())!.y).toBeGreaterThan((await page.locator(".pane-grid").boundingBox())!.y);
    const bar = page.getByRole("toolbar", {name:"Session panes"});
    await bar.getByLabel("Add or manage tabs").click();
    await page.getByRole("menuitem", {name:"New chat tab"}).click();
    const form = page.getByRole("region", {name:"New chat tab"});
    const picker = form.getByRole("button", {name:"Agent and model"});
    await picker.click();
    await form.getByRole("group", {name:"Agents"}).getByRole("menuitemradio", {name:"fake",exact:true}).click();
    await form.getByRole("menuitemradio", {name:"fake default"}).click();
    await picker.click();
    await form.getByLabel("Prompt").fill("additional workspace chat");
    await form.getByRole("button", {name:"Start thread"}).click();
    const chat = page.locator(".workspace-pane.current .chat-assistant", {hasText:"echo: additional workspace chat"});
    await chat.waitFor();
    expect(await page.locator(".tab").count()).toBe(count);
    expect(await page.locator(".srow", {hasText:"additional workspace chat"}).count()).toBe(0);
    await bar.getByLabel("Add or manage tabs").click();
    await page.getByRole("menuitem", {name:/^New terminal tab/}).click();
    await bar.getByText("Terminal 1",{exact:true}).waitFor();
    expect(await bar.getByLabel("Pane layout").inputValue()).toBe("tabs");
    expect(await page.locator(".workspace-pane:visible").count()).toBe(1);
    await bar.getByText("additional workspace chat",{exact:true}).click();
    await chat.waitFor();
    await page.reload();
    await chat.waitFor();
    expect(await bar.locator(".pane-chip").count()).toBe(3);
    await bar.getByLabel("Pane layout").selectOption("grid");
    expect(await page.locator(".workspace-pane:visible").count()).toBe(3);
    const last = page.locator(".workspace-pane:visible", { hasText: "Terminal 1" });
    expect((await last.boundingBox())!.width).toBeCloseTo((await page.locator(".pane-grid").boundingBox())!.width, 0);
    await last.locator(".pane-caption").dblclick();
    expect(await page.locator(".workspace-pane:visible").count()).toBe(1);
    await bar.getByRole("button", {name: "Restore"}).click();
    expect(await page.locator(".workspace-pane:visible").count()).toBe(3);
  });

  it("reviews a side chat handoff and appends only selected messages to the main draft", async () => {
    const project = (await client.call("projects.list", {})).find(p=>p.name==="demo")!;
    const rootChat = await client.call("compose.start", {projectId:project.id,agent:"fake",model:"m",view:"chat",prompt:"Main implementation plan"});
    await page.locator(".srow", {hasText:"Main implementation plan"}).locator(".session").click();
    const current = page.locator(".workspace-pane.current");
    await current.locator(".chat-assistant", {hasText:"echo: Main implementation plan"}).waitFor();
    const box = current.getByLabel("Message", {exact:true});
    await box.fill("Preserve my draft.");
    const bar = page.getByRole("toolbar", {name:"Session panes"});
    await bar.getByLabel("Add or manage tabs").click();
    await page.getByRole("menuitem", {name:"New side chat"}).click();
    const form = page.getByRole("region", {name:"New side chat"});
    await form.getByLabel("Prompt").fill("Choose the blue theme");
    await form.getByRole("button", {name:"Start thread"}).click();
    await current.locator(".chat-assistant", {hasText:"echo: Choose the blue theme"}).waitFor();
    const dialog = page.getByRole("dialog",{name:"Handoff to main chat"});
    await current.getByRole("button",{name:"Handoff"}).click();
    await dialog.getByText("Cancel").click();
    await box.fill("/handoff Implement the chosen theme");
    await current.getByRole("button",{name:"Send",exact:true}).click();
    await dialog.getByRole("checkbox").first().uncheck();
    await dialog.getByText("Add to main draft").click();
    await bar.locator(".pane-chip.selected",{hasText:"Main chat"}).waitFor();
    const draft = await box.inputValue();
    expect(draft.startsWith("Preserve my draft.")).toBe(true);
    expect(draft).toContain("Implement the chosen theme");
    expect(draft).toContain("Assistant: echo: Choose the blue theme");
    expect(draft).not.toContain("User: Choose the blue theme");
    expect(await current.locator(".chat-user").count()).toBe(1);
    await current.getByRole("button",{name:"Send",exact:true}).click();
    await current.locator(".chat-user",{hasText:"Implement the chosen theme"}).waitFor();
    expect((await client.call("chat.get",{id:rootChat.id})).items.filter(i=>i.kind==="user")).toHaveLength(2);
  });

  it("rejoins a live shell through another machine's Hub without restarting it", async () => {
    const thor = join(root,"thor");
    mkdirSync(join(thor,"config"),{recursive:true});
    writeFileSync(join(thor,"config","config.toml"), '[daemon]\nname = "thor"\nshell = "/bin/sh"\n');
    const [processThor, portThor] = await spawnDaemon(0, {...env,SATURN_HOME:thor});
    const url = "ws://127.0.0.1:" + portThor;
    const token = readToken(thor);
    const original = new SaturnClient(url,token,false);
    try {
      await original.connect();
      const project = await original.call("projects.add",{paths:[repo]});
      const shell = await original.call("sessions.create",{projectId:project.id,kind:"shell"});
      const id = shell.id;
      const output = async () => (await original.call("pty.attach",{id,cols:90,rows:30})).scrollback;
      await original.call("pty.input",{id,data:"export SATURN_TEST=47; echo shell-$((1+2))\r"});
      await eventually("original shell", async () => (await output()).includes("shell-3"));
      await odinClient.call("hub.configure",{enabled:true,organization:"Test"});
      await odinClient.call("machines.add",{name:"thor",url,token});
      await eventually("Thor on the Hub", async () => (await odinClient.call("hub.environments",{})).some(m=>m.name==="thor" && m.online));
      const replay = await odinClient.call("hub.pty",{name:"thor",method:"pty.attach",params:{id,cols:90,rows:30}});
      expect(replay?.scrollback).toContain("shell-3");
      let stream = "";
      const off = odinClient.on("hub.pty.data",e => { if(e.name==="thor" && e.id===id) stream+=e.data; });
      const picker = page.getByRole("dialog",{name:"Running terminals"});
      for (const n of [1,2]) {
        await page.getByRole("button",{name:"Running terminals"}).click();
        await picker.getByRole("button",{name:/thor .*via odin/}).click();
        await picker.locator(".xterm-helper-textarea").waitFor({state:"attached"});
        await picker.locator('.term[aria-busy="false"]').waitFor();
        await eventually("remote terminal focus", () => page.evaluate(() => document.activeElement?.classList.contains("xterm-helper-textarea")));
        await page.keyboard.type("echo resumed-$(($SATURN_TEST+"+n+"))");
        await page.keyboard.press("Enter");
        await eventually("shared environment",async () => (await output()).includes("resumed-"+(47+n)));
        await picker.getByRole("button",{name:"Detach"}).click();
      }
      await eventually("shell output via Hub",async () => stream.includes("resumed-49"));
      off();
      await odinClient.call("hub.pty",{name:"thor",method:"pty.detach",params:{id}});
      expect((await original.call("sessions.list",{})).filter(s=>s.kind==="shell")).toHaveLength(1);
    } finally {
      await odinClient.call("machines.remove",{name:"thor"}).catch(()=>{});
      await odinClient.call("hub.configure",{enabled:false,organization:"Test"}).catch(()=>{});
      original.close();
      processThor.kill("SIGTERM");
      await processThor.exited;
    }
  });

  it("continues from visible text after the source daemon shuts down", async () => {
    const source = (await odinClient.call("projects.list", {})).find(p => p.name === "infra")
      ?? await odinClient.call("projects.add", {paths:[odinRepo]});
    const dest = (await client.call("projects.list", {})).find(p => p.name === "demo")!;
    await odinClient.call("compose.start", {projectId:source.id,agent:"fake",model:"m",view:"chat",prompt:"offline transfer source"});
    await page.locator(".srow", {hasText:"offline transfer source"}).locator(".session").click();
    await page.locator(".workspace-pane.current .chat-assistant",{hasText:"echo: offline transfer source"}).waitFor();
    odinClient.close();
    odin.kill("SIGTERM");
    await odin.exited;
    await page.locator(".workspace-pane.current .offline-chat").getByText("Send to machine…").click();
    const modal = page.getByRole("dialog",{name:"Send to machine"});
    await modal.getByText(/Last visible messages/).waitFor();
    await modal.getByLabel("Destination").selectOption(dest.id);
    await modal.getByLabel("Next instruction").fill("Recover after shutdown");
    await modal.getByText("Send and open chat").click();
    await page.locator(".workspace-pane.current .chat-assistant",{hasText:"echo: Recover after shutdown"}).waitFor();
    const copy = (await sessions()).find(s => s.prompt?.startsWith("Recover after shutdown"))!;
    expect(copy.prompt).toContain("Assistant: echo: offline transfer source");
    expect(copy.projectId).toBe(dest.id);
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
