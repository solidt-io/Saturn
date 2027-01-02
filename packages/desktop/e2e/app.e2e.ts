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
  SATURN_WHISPER_MODEL: join(root, "test-model"),
  SATURN_E2E_FORGE:"fixture",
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
  writeFileSync(join(root, "test-model"), "fixture");
  writeFileSync(join(root, "whisper-cli"), '#!/bin/sh\ntest "$1" = "--no-timestamps" && test -s "$7" && { test "$5" = "da" && echo dansk && exit 0; true; } && echo "denne knap"\n', { mode: 0o755 });
  if (!existsSync(join(dist, "index.html"))) throw new Error("No built UI. Run `bun run --filter @saturn/desktop build:renderer` first.");
  mkdirSync(join(home, "config"), { recursive: true });
  writeFileSync(
    join(home, "config", "config.toml"),
    `[daemon]\nshell = "/bin/sh"\nname = "e2e"\n\n[agents.fake]\nrun = "${fake} --model {model} {prompt}"\nchat = "claude"\n\n[agents.codex]\nmodels = ["gpt-6.3-astra", "gpt-6.2-sol"]\n\n[forge]\nclone_dir = "${join(root, "clones")}"\n\n[forge.github]\nenabled = false\n\n[update]\nrepo = "${repo}"\nagents = false\n`,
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
  writeFileSync(join(odinHome, "config", "config.toml"), `[daemon]\nshell = "/bin/sh"\nname = "odin"\n\n[agents.fake]\nrun = "${fake} --model {model} {prompt}"\nchat = "claude"\n\n[forge.github]\nenabled = false\n\n[update]\nrepo = "${repo}"\nagents = false\n`);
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

  browser = await ({ webkit, chromium }[process.env.SATURN_E2E_BROWSER ?? "webkit"] ?? webkit).launch({ executablePath: process.env.SATURN_E2E_EXECUTABLE });
  const ctx = await browser.newContext({ viewport: { width: 1280, height: 800 } });
  // Stands in for src/host.ts: the same Host interface, answered from the test instead of Electrobun's main process.
  const clipPath = join(root, "fixture.mp4");
  execFileSync("ffmpeg", ["-v","error","-f","lavfi","-i","color=size=64x64:duration=1","-f","lavfi","-i","anullsrc","-shortest","-c:a","aac","-c:v","mpeg4",clipPath]);
  await ctx.addInitScript(
    ({ url, token, repo, machines, video }) => {
      const w = window as unknown as Record<string, unknown>;
      let clip = "";
      w.__opened = [];
      const NativeSocket = window.WebSocket;
      const remoteSockets = new Set<WebSocket>();
      w.__disconnectRemote = () => remoteSockets.forEach(socket=>socket.close());
      window.WebSocket = class extends NativeSocket {
        constructor(address: string | URL, protocols?: string | string[]) {
          super(address, protocols);
          if (String(address).startsWith(url + "?")) w.__localSocket = this;
          if (String(address).startsWith(machines[0].url + "?")) {
            remoteSockets.add(this);
            this.addEventListener("close",()=>remoteSockets.delete(this));
          }
        }
      };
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
          stop: note("stop", () => made("video", video)),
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
    { video: readFileSync(clipPath).toString("base64"), url: `ws://127.0.0.1:${port}`, token, repo, machines: [{ name: "odin", url: odinUrl, token: odinToken, icon: "🛰️", error: null }] },
  );
  // A failing run leaves a Playwright trace (DOM snapshots, screenshots, console) at $SATURN_E2E_TRACE.
  if (process.env.SATURN_E2E_TRACE) await ctx.tracing.start({ screenshots: true, snapshots: true });
  page = await ctx.newPage();
  page.setDefaultTimeout(10_000);
  page.on("pageerror", (e) => console.error("page error:", e.message, e.stack));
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
    await page.getByRole("button", {name:"New project",exact:true}).click();
    const sheet=page.getByRole("dialog",{name:"New project"});
    await sheet.getByRole("button",{name:"Use existing folder"}).click();
    expect(await sheet.getByLabel("Project name").inputValue()).toBe("demo");
    await page.keyboard.press("Escape");
    await sheet.waitFor({state:"detached"});
    await page.getByRole("button", { name: "Choose folders" }).click();
    await page.locator(".launch-actions").getByText("Open terminal").waitFor();
    const order=page.getByRole("button",{name:"Sort sessions by status"});
    if(await order.getAttribute("aria-pressed")==="true") await order.click();
    await page.locator(".project-name", { hasText: "demo" }).waitFor();
    expect(await page.locator("html").getAttribute("data-theme")).toBe("dark");
    expect((await client.call("projects.list", {})).map((p) => p.name)).toContain("demo");
  });

  it("shows live input in the floating recorder and sends tool commands", async () => {
    const tab = await page.context().newPage();
    try {
      await tab.setViewportSize({width:600,height:92});
      await tab.goto(new URL("/recorder.html", page.url()).href);
      await tab.evaluate(() => {
        window.ipc = {postMessage: value => { document.title = JSON.parse(value).event; }};
        window.__saturnEvent!("toolbar", {microphone:true, chat:true, tool:"pen", recording:Date.now()});
        window.__saturnEvent!("level", -12);
      });
      expect(await tab.getByRole("meter").getAttribute("aria-valuenow")).toBe("-12");
      expect(await tab.evaluate(() => document.body.scrollWidth <= innerWidth && document.body.scrollHeight <= innerHeight)).toBe(true);
      await tab.getByRole("button", {name:"Arrow"}).click();
      expect(await tab.title()).toBe("tool:arrow");
      await tab.keyboard.press("Escape");
      expect(await tab.title()).toBe("interact");
      await tab.getByRole("button",{name:"Preview"}).click();
      expect(await tab.title()).toBe("preview");
      await tab.getByRole("button", {name:/Stop/}).click();
      expect(await tab.title()).toBe("stop");
    } finally { await tab.close(); }
  });

  it("projects plan limits from readings collected outside Usage", async () => {
    await page.locator(".toast").first().waitFor({state:"hidden"});
    await page.evaluate(() => {
      const now = Date.now(), hour = 3600000;
      const socket = (window as any).__localSocket as WebSocket;
      for (const [i, used] of [15, 22, 38, 42, 63, 74, 82].entries()) {
        const plans = [
          { provider:"codex", label:"Codex Pro", accountKey:"demo", resetCredits:{count:2, expiresAt:now+72*hour}, windows:[
            { label:"5h", used, resetsAt:now + 2 * hour },
            { label:"week", used:31 + i, resetsAt:now + 48 * hour },
          ] },
          { provider:"claude", label:"Claude Max", accountKey:"demo2", windows:[
            { label:"5h", used:4 + 3*i, resetsAt:now + 1.5 * hour },
            { label:"week", used:24 + i, resetsAt:now + 36 * hour },
          ] },
        ].map(p => ({...p, source:"CLI", error:null, fetchedAt:now - (6-i)*hour/2}));
        socket.dispatchEvent(new MessageEvent("message",{data:JSON.stringify({event:"usage.changed",data:{plans}})}));
      }
    });
    await page.getByRole("button",{name:"Usage",exact:true}).first().click();
    await page.getByRole("radio",{name:"Limits",exact:true}).click();
    await page.getByLabel("Usage environment").selectOption("local");
    await page.getByText("Codex Pro",{exact:true}).first().waitFor();
    const panel = page.locator(".quota-monitor");
    await panel.getByText("At risk", {exact:true}).waitFor();
    expect(await panel.locator("tbody tr").count()).toBe(4);
    expect(await panel.locator("header b").innerText()).toContain("Codex Pro · 5h");
    expect(await panel.locator(".q-advice").innerText()).toContain("9.00 pp/h");
    if (process.env.SATURN_LIMIT_SHOT) {
      await page.locator(".toast").first().waitFor({state:"hidden"});
      await page.locator(".usage-page").screenshot({path:process.env.SATURN_LIMIT_SHOT});
    }
    const redeem = page.getByRole("button",{name:"Redeem reset"});
    await page.evaluate(() => {
      const w = window as any;
      w.resetRequests = [];
      const socket = w.__localSocket;
      const send = socket.send.bind(socket);
      socket.send = (raw:string) => {
        const request = JSON.parse(raw);
        if (request.method !== "usage.redeem") return send(raw);
        w.resetRequests.push(request.params);
        queueMicrotask(() => socket.dispatchEvent(new MessageEvent("message", {data: JSON.stringify({
          id: request.id, result: {outcome:"nothingToReset",refreshed:true},
        })})));
      };
      w.restoreSend = () => {socket.send = send;};
    });
    try {
      await redeem.click();
      const confirmation = page.getByRole("alertdialog",{name:"Use a reset credit?"});
      await confirmation.getByText(/Codex Pro/).waitFor();
      if (process.env.SATURN_RESET_SHOT) await page.screenshot({path:process.env.SATURN_RESET_SHOT});
      await confirmation.getByText("Cancel").click();
      expect(await page.evaluate(() => (window as any).resetRequests.length)).toBe(0);
      await redeem.click();
      await confirmation.getByText("Use credit").click();
      await page.getByText(/No credit was used/).waitFor();
      expect(await page.evaluate(() => (window as any).resetRequests)).toEqual([{provider:"codex",accountKey:"demo",count:2}]);
    } finally {
      await page.evaluate(() => (window as any).restoreSend());
    }
    await panel.getByRole("button",{name:"Claude Max 5h"}).click();
    expect(await panel.locator("header .q-badge").innerText()).toBe("On track");
    await panel.getByRole("img").hover();
    await panel.locator(".q-tip").waitFor();
    await page.getByRole("button",{name:"Clear filters"}).click();
    await page.getByRole("radio",{name:"Overview",exact:true}).click();
    await page.keyboard.press("Escape");
  });

  it("retains task navigation and keeps Usage in the footer", async () => {
    expect(await page.locator(".navlink", {hasText:"Usage"}).count()).toBe(0);
    await page.getByRole("button",{name:"Usage",exact:true}).first().click();
    await page.getByLabel("Usage environment").waitFor();
    await page.getByRole("button",{name:"Tasks",exact:true}).first().click();
    await page.locator(".task-nav").waitFor();
    await page.keyboard.press("Escape");
    await page.locator(".project-name", {hasText:"demo"}).waitFor();
  });

  it("creates and switches task projects without a pre-existing repository", async () => {
    await page.getByRole("button",{name:"Tasks",exact:true}).first().click();
    const picker=page.getByRole("button",{name:/^Switch project,/});
    await picker.click();
    await page.getByRole("dialog",{name:"Switch project"}).getByRole("button",{name:"New project"}).click();
    const form=page.getByRole("dialog",{name:"New project"});
    await form.getByLabel("Project name").fill("demo");
    await form.getByRole("button",{name:"Create project"}).click();
    await form.getByRole("alert").getByText(/already used/).waitFor();
    await form.getByLabel("Project name").fill("Launch checklist");
    await form.getByRole("button",{name:"Use Mint"}).click();
    await form.getByRole("button",{name:"Create project"}).click();
    await page.getByRole("button",{name:"Switch project, Launch checklist"}).waitFor();
    const created=(await client.call("projects.list",{})).find(p=>p.name==="Launch checklist")!;
    expect(existsSync(created.repos[0].path)).toBe(true);
    const task=await client.call("board.create",{project:created.id,title:"Publish preview"});
    try {
      const card=page.getByRole("button",{name:"Task: Publish preview"});
      await card.waitFor();
      await picker.click();
      await page.getByLabel("Find project").fill("demo");
      await page.getByLabel("Find project").press("Enter");
      await card.waitFor({state:"detached"});
      await picker.click();
      await page.getByRole("button",{name:"All projects",exact:true}).click();
      await card.waitFor();
      await picker.click();
      await page.getByRole("button",{name:"Launch checklist",exact:true}).click();
      expect(await page.getByRole("button",{name:"Use Mint"}).getAttribute("aria-pressed")).toBe("true");
      await page.keyboard.press("Escape");
      await page.locator(".project-name",{hasText:"Launch checklist"}).waitFor();
      await page.getByRole("button",{name:"Tasks",exact:true}).first().click();
      await page.getByRole("button",{name:"Switch project, Launch checklist"}).waitFor();
      await picker.click();
      await page.getByRole("dialog",{name:"Switch project"}).getByRole("button",{name:"demo",exact:true}).click();
      await page.keyboard.press("Escape");
    } finally {
      await client.call("board.remove",{ref:task.ref});
      await client.call("projects.remove",{id:created.id});
    }
  });

  it("organizes project tasks by area, label and priority with a change history", async () => {
    const refs: string[] = [];
    try {
      for (const [title, status, module, label] of [
        ["Design workspace shortcuts", "backlog", "Desktop", "UX"],
        ["Import existing projects", "backlog", "Onboarding", "Data"],
        ["Add keyboard navigation", "review", "Desktop", "UX"],
        ["Set up workspace", "doing", "Onboarding", "Data"],
      ] as const) {
        const { ref } = await client.call("board.create", {
          project: "demo",
          title,
          status,
          module,
          labels: [label],
          priority: "high",
          workType: "feature",
        });
        refs.push(ref);
      }
      await client.call("board.update", { ref: refs[3], status: "done" });
      await page.getByRole("button",{name:"Tasks",exact:true}).first().click();
      await page.getByRole("button",{name:/^Switch project,/}).click();
      await page.getByRole("dialog",{name:"Switch project"}).getByRole("button",{name:"demo",exact:true}).click();
      await page.getByRole("button", { name: "Add to Doing" }).click();
      const form = page.getByRole("dialog", { name: "New task" });
      expect(await form.getByLabel("Column").inputValue()).toBe("doing");
      await form.getByLabel("Title").fill("Restore session tabs");
      await form.getByLabel("Priority").selectOption("high");
      await form.getByLabel("Due date").fill("2028-03-16");
      await form.getByLabel("Area").fill("App");
      await form.getByLabel("Labels").fill("UX, Storage");
      await form.getByRole("button", { name: "Create" }).click();
      const ref = "demo/restore-session-tabs";
      refs.push(ref);
      const detail = page.getByRole("dialog", { name: "Restore session tabs" });
      await detail.waitFor();
      expect(await client.call("board.get", { ref })).toMatchObject({
        priority: "high",
        due: "2028-03-16",
        labels: ["UX", "Storage"],
        module: "App",
        status: "doing",
      });
      await detail.getByLabel("Area").fill("Desktop");
      await detail.getByLabel("Area").blur();
      await eventually("an area change", async () => (await client.call("board.get", {ref})).module === "Desktop");
      await detail.getByLabel("Priority").selectOption("urgent");
      await eventually(
        "a priority change",
        async () => (await client.call("board.get", { ref })).priority === "urgent",
      );

      await detail.locator('.priority-icon[data-level="0"]').waitFor();
      await detail.getByRole("button", { name: "History" }).click();
      await detail.getByText("Priority · high → urgent").waitFor();
      await detail.getByText("Area · App → Desktop").waitFor();
      await detail.getByRole("button", { name: "Close task" }).click();
      const card = page.getByRole("button", { name: "Task: Restore session tabs" });
      await card.click();
      await detail.getByRole("button", { name: "Edit", exact: true }).click();
      await detail.getByLabel("Markdown").fill("Unsaved work");
      await page.getByRole("button", { name: "Task: Import existing projects" }).click();
      await card.click();
      expect(await detail.getByLabel("Markdown").inputValue()).toBe("Unsaved work");
      await detail.getByRole("button", { name: "Cancel", exact: true }).click();
      await detail.getByRole("button", { name: "Close task" }).click();
      await page.getByRole("button",{name:"Filter by priority"}).click();
      await page.getByRole("menuitem",{name:"Urgent"}).click();
      expect(await page.locator(".board-card").count()).toBe(1);
      await page.getByRole("button",{name:"Clear priority filter"}).click();
      const nav = page.locator(".task-nav");
      await nav.locator("summary", { hasText: "Areas" }).waitFor();
      await nav.locator(".navlink", { hasText: "Areas" }).click();
      await page.locator(".space-group", { hasText: "Desktop" }).click();
      expect(await page.locator(".board-card").count()).toBe(3);
      await nav.locator(".navlink", { hasText: "Storage" }).click();
      expect(await page.locator(".board-card").count()).toBe(1);
      await nav.getByText("Saved views").click();
      await nav.getByPlaceholder("Save current view as…").fill("Stored work");
      await nav.getByRole("button", { name: "Save view" }).click();
      await nav.locator(".navlink", { hasText: "Work items" }).click();
      expect(await page.locator(".board-card").count()).toBe(5);
      await nav.getByText("Stored work").click();
      expect(await page.locator(".board-card").count()).toBe(1);
      await nav.getByLabel("Remove Stored work").click();
      await nav.locator(".navlink", { hasText: "Work items" }).click();
      await page.keyboard.press("Escape");
      await page.locator(".project-name", { hasText: "demo" }).waitFor();
    } finally {
      for (const ref of refs) await client.call("board.remove", { ref });
    }
  });

  it("opens a shell and sends keystrokes to it", async () => {
    await page.locator(".project-name", {hasText:"demo"}).first().click({button:"right"});
    await page.getByText("New shell", {exact:true}).click();
    await page.locator(".term:visible").waitFor();
    await page.locator(".term:not(.hidden) .xterm-helper-textarea").waitFor({ state: "attached" });
    const shell = await eventually("a shell session", async () => (await sessions()).find((s) => s.kind === "shell"));
    await eventually("terminal focus", () => page.evaluate(() => document.activeElement?.classList.contains("xterm-helper-textarea")));
    await page.keyboard.type("echo typed-$((6*7))\n");
    await scrollback(shell.id, "typed-42");
    await page.locator(".project-name", { hasText: "demo" }).click();
    await page.locator(".recent-session").first().click();
    await page.locator(".term:visible").waitFor();
    expect(await page.locator(".term:visible").count()).toBe(1);
  });

  it("runs a project command from the palette", async () => {
    await page.keyboard.press("Control+Shift+P");
    const search = page.getByRole("dialog", { name: "Command palette" }).getByLabel("Search");
    await search.fill("hello");
    await page.getByRole("group", { name: "Commands" }).getByRole("option", { name: /hello/ }).waitFor();
    await search.press("Enter");
    const cmd = await eventually("the command session", async () => (await sessions()).find((s) => s.kind !== "shell" && s.title.includes("hello")));
    await scrollback(cmd.id, "hello-from-42");
    await eventually("two tabs", async () => await page.evaluate(()=>JSON.parse(localStorage.getItem("saturn.tabs")!).tabs.length === 2));
  });

  it("opens a session file, edits with Vim and keeps the buffer when hidden", async () => {
    writeFileSync(join(repo, "example.txt"), "before");
    await page.keyboard.press("Control+Alt+e");
    const editor = page.getByRole("region", { name: "Session editor" });
    await editor.getByLabel("File path").fill("example.txt");
    await editor.getByRole("button", { name: "Open" }).click();
    await editor.locator(".cm-content").waitFor();
    expect(await editor.getByRole("button",{name:/^Vim/}).count()).toBe(0);
    await editor.locator(".cm-content").focus();
    const mode = editor.getByRole("status", { name: "Vim mode" });
    const checkMode = (name: string) => mode.filter({ hasText: new RegExp("^" + name + "$") }).waitFor();
    await checkMode("NORMAL");
    await page.keyboard.type("100");
    await editor.locator(".vim-status kbd",{hasText:"100"}).waitFor();
    await page.keyboard.press("Escape");
    for (const [key, label] of [
      ["i", "INSERT"],
      ["v", "VISUAL"],
      ["V", "VISUAL LINE"],
      ["Control+v", "VISUAL BLOCK"],
      ["R", "REPLACE"],
      [":", "COMMAND"],
      ["/", "SEARCH"],
      ["?", "SEARCH"],
    ]) {
      await page.keyboard.press(key);
      await checkMode(label);
      if (key === "i" && process.env.SATURN_TEST_VIEWS)
        await page.screenshot({ path: join(process.env.SATURN_TEST_VIEWS, "mode.png") });
      await page.keyboard.press("Escape");
      await checkMode("NORMAL");
    }
    const changeVim = async (enabled: boolean) => {
      await page.getByRole("button", { name: "Settings", exact:true }).click();
      const nav = page.getByRole("navigation", { name: "Settings" });
      await nav.getByRole("button", { name: "Keyboard" }).click();
      await page.getByRole("switch", { name: "Vim mode" }).setChecked(enabled);
      await nav.getByRole("button", { name: "General" }).click();
      await page.keyboard.press("Escape");
      await editor.locator(".cm-content").focus();
    };
    await changeVim(false);
    expect(await editor.locator(".vim-status").count()).toBe(0);
    await changeVim(true);
    await page.keyboard.press("i");
    await checkMode("INSERT");
    await page.keyboard.press("Escape");
    await checkMode("NORMAL");
    await page.keyboard.press("Space");
    const help=editor.getByRole("group",{name:"Space commands"});
    await help.getByText("Toggle file tree").waitFor();
    await page.keyboard.press("s");
    await help.getByText("Find files").waitFor();
    if(process.env.SATURN_TEST_VIEWS)await page.screenshot({path:join(process.env.SATURN_TEST_VIEWS,"commands.png")});
    await page.keyboard.press("Escape");
    await help.waitFor({state:"detached"});
    await page.keyboard.type("A a");
    await page.keyboard.press("Escape");
    expect(await editor.locator(".cm-line").first().innerText()).toBe("before a");
    await page.keyboard.press("u");
    const tree = editor.getByRole("tree");
    await page.keyboard.press("Control+h");
    await tree.locator('[role="treeitem"]:focus').waitFor();
    await page.keyboard.press("Control+l");
    await editor.locator(".cm-content:focus").waitFor();
    await page.keyboard.press("Space");
    await page.keyboard.press("e");
    await tree.waitFor({state:"hidden"});
    await page.keyboard.press("Space");
    await page.keyboard.press("e");
    await tree.locator('[role="treeitem"]:focus').waitFor();
    await page.keyboard.press("q");
    await tree.waitFor({state:"hidden"});
    await page.keyboard.press("Control+b");
    await tree.getByRole("treeitem",{name:"example.txt"}).click();
    await page.keyboard.type(" sf");
    await page.getByRole("dialog",{name:"Find file"}).getByRole("textbox").fill("example.txt");
    await page.getByRole("option",{name:"example.txt"}).click();
    await editor.locator(".cm-content:focus").waitFor();
    await page.keyboard.type(" /");
    await page.getByRole("dialog",{name:"Find line"}).getByRole("option",{name:/before/}).click();
    await page.keyboard.type(" sw");
    await page.getByRole("dialog",{name:"Search in files"}).getByRole("option",{name:/example.txt:1.*before/}).click();
    await page.keyboard.type(" sg");
    await page.getByRole("dialog",{name:"Search in files"}).getByRole("textbox").fill("BEFORE");
    await page.getByRole("option",{name:/example.txt:1/}).click();
    await page.keyboard.type(" s.");
    await page.getByRole("dialog",{name:"Recent files"}).getByRole("option",{name:"example.txt"}).click();
    await page.keyboard.type("A!");
    await page.keyboard.press("Escape");
    writeFileSync(join(repo,"other.txt"),"second");
    await editor.getByLabel("File path").fill("other.txt");
    await editor.getByRole("button",{name:"Open",exact:true}).click();
    await editor.getByRole("button",{name:"other.txt",exact:true}).waitFor();
    await page.keyboard.press("i");
    await checkMode("INSERT");
    await editor.getByText("● example.txt",{exact:true}).click();
    await checkMode("NORMAL");
    await editor.getByRole("button",{name:"other.txt",exact:true}).click();
    await checkMode("INSERT");
    await page.keyboard.press("Escape");
    await page.keyboard.type("  ");
    await page.getByRole("dialog",{name:"Switch buffer"}).getByRole("option",{name:"example.txt"}).click();
    await editor.locator(".cm-content:focus").waitFor();
    await editor.getByText("● example.txt",{exact:true}).click();
    expect(await page.locator(".navlink", {hasText:"Workspace"}).count()).toBe(0);
    await page.keyboard.press("Control+Shift+S");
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

  it("previews Markdown, expands math and quotes a Vim selection",async()=>{
    writeFileSync(join(repo,"math.md"),"# Math\n\n");
    const editor=page.getByRole("region",{name:"Session editor"});
    await editor.waitFor({state:"hidden"});
    await page.keyboard.press("Control+Alt+e");
    await editor.getByRole("textbox",{name:"Text of example.txt"}).waitFor();
    const path = editor.getByLabel("File path");
    await path.fill("math.md");
    await path.press("Enter");
    const source=editor.getByRole("textbox",{name:"Text of math.md"});
    await source.focus();
    await page.keyboard.press("G");
    await page.keyboard.press("i");
    await page.keyboard.type("dmx=2");
    await page.keyboard.press("Escape");
    await editor.getByRole("button",{name:"Preview",exact:true}).click();
    expect(await source.innerText()).toContain("$$\nx=2\n$$");
    await editor.locator(".md-reading .katex").first().waitFor();
    await editor.getByRole("button",{name:"Source",exact:true}).click();
    await source.focus();
    await page.keyboard.press("V");
    await editor.locator(".code-pop").getByText("Comment").click();
    await editor.getByPlaceholder("Comment on selection").fill("Explain the equation");
    await editor.locator(".code-pop button",{hasText:"Cancel"}).click();
    await editor.getByRole("button",{name:"Save",exact:true}).click();
    await page.keyboard.press("Control+Alt+e");
    await page.keyboard.press("Escape");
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
    await page.getByRole("button", { name: "Settings", exact:true }).click();
    await page.getByRole("navigation", {name:"Settings"}).getByRole("button", {name:"Environments"}).click();
    const history = page.getByRole("region", {name:"Resource history"});
    await history.getByRole("img", {name:"CPU · e2e"}).waitFor();
    await history.getByRole("img", {name:"Available RAM (GiB) · e2e"}).waitFor();
    await history.getByRole("img", {name:"CPU · odin"}).waitFor();
    await history.getByRole("radio", {name:"1 hour"}).click();
    await history.getByRole("img", {name:"CPU · e2e"}).press("ArrowLeft");
    await history.locator(".chart-tip").waitFor();
    await page.getByRole("navigation", {name:"Settings"}).getByRole("button", {name:"General"}).click();
    await page.keyboard.press("Escape");
  });

  it("hosts issues from Settings and edits a labeled ticket on the board", async () => {
    await page.getByRole("button", { name: "Settings", exact:true }).click();
    await page.getByRole("navigation", { name: "Settings" }).getByRole("button", { name: "Environments" }).click();
    await page.getByRole("region", {name:"Resource history"}).getByRole("img", {name:"CPU · odin"}).waitFor();
    await page.getByLabel("Host on this machine").click();
    await page.getByLabel("Organization", { exact: true }).waitFor();
    await page.getByRole("navigation", { name: "Settings" }).getByRole("button", { name: "General" }).click();
    await page.getByRole("button",{name:"Tasks",exact:true}).first().click();
    await page.locator(".task-nav").getByRole("button", { name: "Docs", exact: true }).click();
    await page.getByRole("button", { name: "New page", exact: true }).click();
    await page.getByLabel("Page title").fill("Personal handbook");
    await page.getByLabel("Markdown", { exact: true }).fill("## Notes\n\n**Local only**");
    await page.getByText("Save page", { exact: true }).click();
    await page.locator(".docs-prose").getByText("Local only").waitFor();
    await page.getByRole("button", { name: "Shared tasks" }).click();
    await page.locator(".board-page").getByRole("button", { name: "Docs", exact: true }).click();
    await page.getByText("No pages yet").waitFor();
    await page.getByRole("button", { name: "New page", exact: true }).click();
    await page.getByLabel("Page title").fill("Team handbook");
    await page.getByLabel("Markdown", { exact: true }).fill("## Release notes");
    await page.getByText("Save page", { exact: true }).click();
    await page.locator(".docs-prose").getByText("Release notes").waitFor();
    await page.locator(".docs-head").getByRole("button", { name: "Tasks", exact: true }).click();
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
    expect(await composer.getByLabel("Prompt",{exact:true}).inputValue()).toContain("SAT-1 Ship the editor");
    await composer.getByRole("button",{name:"Close"}).click();
    await page.keyboard.press("Escape");
  });

  it("saves static designs, intent and pen strokes without executing markup",async()=>{
    await page.getByRole("button",{name:"Tasks",exact:true}).first().click();
    expect(await page.getByRole("button",{name:"Design canvas"}).count()).toBe(0);
    await page.keyboard.press("Escape");
    await page.getByRole("button",{name:"Design canvas"}).click();
    await page.getByRole("button",{name:"Avanceret HTML/CSS",exact:true}).click();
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
    await page.getByRole("button",{name:"Back to session"}).click();
    await page.getByRole("button",{name:"Design canvas"}).click();
    await page.getByText("Revision 1",{exact:true}).waitFor();
    await page.getByRole("button",{name:"Avanceret HTML/CSS",exact:true}).click();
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
    await page.keyboard.press("Escape");
  });

  it("moves, scales, saves and reloads visual components", async () => {
    await page.getByRole("button",{name:"Tasks",exact:true}).first().click();
    await page.keyboard.press("Escape");
    await page.getByRole("button",{name:"Design canvas"}).click();
    const projectId = await page.getByLabel("Design project").inputValue();
    const before = (await client.call("design.read", { projectId }))!;
    await page.getByRole("button",{name:"Knap",exact:true}).click();
    const hit = page.getByRole("button",{name:/^Vælg component-/});
    await hit.waitFor();
    const id = (await hit.getAttribute("aria-label"))!.replace("Vælg ", "");
    await page.getByLabel("Tekst",{exact:true}).fill("Gem");
    const box = (await hit.boundingBox())!;
    await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2);
    await page.mouse.down();
    await page.mouse.move(box.x + box.width / 2 + 40, box.y + box.height / 2 + 30, { steps: 5 });
    await page.mouse.up();
    const handle = page.locator('[aria-label="Skalér komponent"]');
    const grip = (await handle.boundingBox())!;
    await page.mouse.move(grip.x + grip.width / 2, grip.y + grip.height / 2);
    await page.mouse.down();
    await page.mouse.move(grip.x + grip.width / 2 + 30, grip.y + grip.height / 2 + 20, { steps: 5 });
    await page.mouse.up();
    await page.getByText("Save design",{exact:true}).click();
    await page.getByText(`Revision ${before.version + 1}`,{exact:true}).waitFor();
    const saved = (await client.call("design.read", { projectId }))!;
    const visual = saved.components!;
    expect(visual).toHaveLength(1);
    expect(visual[0].id).toBe(id);
    expect(visual[0].text).toBe("Gem");
    expect(visual[0].x).toBeGreaterThan(320);
    expect(visual[0].w).toBeGreaterThan(240);
    await page.getByRole("button",{name:"Reload",exact:true}).click();
    await page.getByLabel("Tekst",{exact:true}).waitFor();
    expect(await page.getByLabel("Tekst",{exact:true}).inputValue()).toBe("Gem");
    await page.getByRole("button",{name:"Back to session"}).click();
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

  it("completes repository pull requests in new and existing chats", async () => {
    const config = join(home, "config", "config.toml");
    const original = readFileSync(config, "utf8");
    const requests: string[] = [];
    const forge = Bun.serve({hostname:"127.0.0.1", port:0, fetch(req) {
      const url = new URL(req.url);
      if (url.pathname !== "/api/v1/repos/o/demo/pulls" || url.searchParams.get("state") !== "all") return new Response(null, {status:404});
      const cursor = url.searchParams.get("page")!;
      requests.push(cursor);
      return Response.json(cursor === "1" ? Array.from({length:50}, (_,i) => ({
        number: 82-i, title: i===49 ? "Recording tools" : "Change " + i, state:"open", draft:i===0,
      })) : [{number:4, title:"Early feature", state:"closed", merged:true}]);
    }});
    const tab = await page.context().newPage();
    tab.setDefaultTimeout(5000);
    const git = (...args:string[]) => execFileSync("git", args, {cwd:repo});
    try {
      const url = "http://127.0.0.1:" + forge.port;
      writeFileSync(config, original + '\n[forge.pulls]\nkind = "forgejo"\nurl = "' + url + '"\n');
      git("remote","add","origin",url+"/o/demo.git");
      await tab.goto(page.url());
      await tab.getByRole("button", {name:/^New thread/}).first().click();
      const prompt = tab.getByRole("textbox", {name:"Prompt",exact:true});
      await prompt.fill("Review #");
      const menu = tab.getByRole("listbox",{name:"Message suggestions"});
      await menu.getByRole("option",{name:/#82 .*draft/}).waitFor();
      await menu.getByText("Load older pull requests").click();
      await menu.getByRole("option",{name:/#4 Early feature merged/}).waitFor();
      await prompt.fill("Review #record");
      await prompt.press("Tab");
      expect(await prompt.inputValue()).toBe("Review #33 ");
      expect(requests).toEqual(["1","2"]);
      await prompt.fill("");
      await prompt.press("Escape");
      const chat = page.locator(".chat:visible");
      const input = chat.getByRole("textbox",{name:"Message",exact:true});
      await input.fill("See #33");
      await chat.getByRole("option",{name:/#33 Recording tools/}).waitFor();
      await input.press("Enter");
      expect(await input.inputValue()).toBe("See #33 ");
      await input.fill("");
      await chat.getByLabel("Rich text",{exact:true}).click();
      const rich = chat.locator(".formatted-draft");
      await rich.click();
      await page.keyboard.type("See #33");
      await chat.getByRole("option",{name:/#33 Recording tools/}).waitFor();
      await rich.press("Tab");
      expect(await rich.innerText()).toContain("See #33");
      await chat.getByLabel("Rich text",{exact:true}).click();
      await input.fill("abc#33");
      expect(await chat.getByRole("listbox",{name:"Message suggestions"}).count()).toBe(0);
      git("remote","set-url","origin",url+"/o/other.git");
      await input.fill("#");
      await chat.getByText("Pull requests unavailable for this repository").waitFor();
      expect(await chat.getByRole("option",{name:/Recording tools/}).count()).toBe(0);
      await input.fill("");
    } finally {
      await tab.close();
      writeFileSync(config,original);
      git("remote","remove","origin");
      forge.stop(true);
    }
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

  it("counts the chat's turns and tokens on the Usage page", async () => {
    expect(await page.locator(".navlink", {hasText:"Usage"}).count()).toBe(0);
    await page.getByRole("button",{name:"Usage",exact:true}).first().click();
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
    await page.getByRole("radio", { name: "7d" }).click();
    await page.keyboard.press("Control+Shift+4");
    expect(await page.getByRole("radio", { name: "90d" }).getAttribute("aria-checked")).toBe("true");
    await page.keyboard.press("Control+Shift+1");
    expect(await page.getByRole("radio", { name: "24h" }).getAttribute("aria-checked")).toBe("true");
    await page.keyboard.press("c");
    expect(await page.getByRole("radio", { name: "Cost" }).getAttribute("aria-checked")).toBe("true");
    await page.keyboard.press("t");
    expect(await page.getByRole("radio", { name: "Tokens" }).getAttribute("aria-checked")).toBe("true");
    await page.keyboard.press("l");
    expect(await page.getByRole("radio", { name: "Limits" }).getAttribute("aria-checked")).toBe("true");
    expect(await provider.inputValue()).toBe("fake");
    await page.getByRole("button", {name:"Clear filters"}).click();
    expect(await provider.inputValue()).toBe("");
    expect(await environment.inputValue()).toBe("");
    await page.getByRole("radio", { name: "Overview", exact:true }).click();
    await page.getByRole("radio", { name: "7d" }).click();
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
    await page.getByRole("radio", { name: "Machines" }).click();
    await page.locator(".group-title", { hasText: "e2e" }).waitFor();
    await page.getByRole("radio", { name: "Overview", exact:true }).click();
    await page.keyboard.press("Escape");
  });

  it("compares two models with separate branches and an explicit send count", async () => {
    const source=(await sessions()).find(s=>s.title==="first message")!;
    await page.getByRole("button",{name:/^New thread/}).first().click();
    const sheet=page.getByRole("region",{name:"New thread"});
    const prompt=sheet.getByLabel("Prompt",{exact:true});
    mkdirSync(join(repo,"nested-fixture"),{recursive:true});
    writeFileSync(join(repo,"nested-fixture","unique-target.md"),"test");
    try{
      await prompt.fill("Review @unique-target");
      await sheet.getByRole("option",{name:/nested-fixture\/unique-target.md/}).click();
      expect(await prompt.inputValue()).toBe("Review @nested-fixture/unique-target.md ");
    }finally{rmSync(join(repo,"nested-fixture"),{recursive:true,force:true});}
    await prompt.fill("/mod");
    await sheet.getByRole("option",{name:/model.*Choose/}).waitFor();
    await prompt.press("Tab");
    await sheet.getByLabel("Search models").waitFor();
    await page.keyboard.press("Escape");
    await prompt.fill("compare two models");
    await sheet.locator('input[type="file"]').first().setInputFiles([{name:"draft-check.txt",mimeType:"text/plain",buffer:Buffer.from("restore me")}]);
    await sheet.locator(".chip",{hasText:"draft-check.txt"}).waitFor();
    await sheet.getByRole("button",{name:"Close",exact:true}).click();
    const draftRow=page.locator(".sidebar-draft",{hasText:"compare two models"});
    await draftRow.getByRole("button",{name:/Discard draft/}).click();
    await draftRow.waitFor({state:"detached"});
    await page.getByRole("button",{name:"Undo",exact:true}).click();
    await page.keyboard.down("Control");
    await draftRow.locator('[data-jump-hint="1"]').waitFor();
    await page.keyboard.press("1");
    await page.keyboard.up("Control");
    await sheet.locator(".chip",{hasText:"draft-check.txt"}).click();
    expect(await prompt.inputValue()).toBe("compare two models");
    await sheet.getByLabel("Compare models").click();
    const start=sheet.getByLabel("Start thread");
    expect(await start.isDisabled()).toBe(true);
    const picker=sheet.getByRole("button",{name:"Agent and model"});
    await picker.click();
    await sheet.getByLabel("Other model").fill("another-model");
    await sheet.getByLabel("Other model").press("Enter");
    await start.click();
    await page.getByRole("button",{name:"Start 2 chats"}).click();
    await sheet.waitFor({state:"hidden"});
    const created=(await sessions()).filter(s=>s.title==="compare two models");
    expect(created.length).toBe(2);
    expect(new Set(created.map(s=>s.model)).size).toBe(2);
    expect(new Set(created.map(s=>s.cwd)).size).toBe(2);
    expect(new Set(created.map(s=>s.branch)).size).toBe(2);
    await page.locator('.session[data-thread-id="'+source.id+'"]').click();
    for(const s of created) await client.call("sessions.archive",{id:s.id,archived:true});
  });

  it("branches and rewinds without sharing provider state, edits Markdown visually", async () => {
    const current = page.locator(".chat:visible");
    const source = (await sessions()).find(s=>s.title==="first message")!;
    const original = await client.call("chat.get",{id:source.id});
    const box = current.getByRole("textbox",{name:"Message",exact:true});
    await current.getByLabel("Fork from reply").first().click();
    await page.getByRole("button",{name:"Fork chat",exact:true}).click();
    await page.locator(".srow.on",{hasText:"Fork · first message"}).waitFor();
    await current.locator(".chat-assistant",{hasText:"echo: first message"}).waitFor();
    expect(await current.locator(".chat-user").allTextContents()).toEqual(["first message"]);
    const fork = (await sessions()).find(s=>s.title==="Fork · first message")!;
    expect(fork.ref).toBeFalsy();
    expect(fork.access).toBe(source.access);
    await box.fill("branch draft");
    const format = current.getByLabel("Rich text",{exact:true});
    await format.click();
    const rich = current.locator(".formatted-draft");
    await rich.waitFor();
    await rich.press("Control+a");
    await current.getByRole("button",{name:"Bold",exact:true}).click();
    await rich.locator("strong").waitFor();
    await format.click();
    expect(await box.inputValue()).toBe("**branch draft**");
    await format.click();
    await rich.press("Control+Enter");
    await current.locator(".chat-assistant",{hasText:"branch draft"}).waitFor();
    await rich.press("ArrowUp");
    await rich.locator("strong",{hasText:"branch draft"}).waitFor();
    await rich.press("ArrowDown");
    await rich.locator("strong").waitFor({state:"detached"});
    await current.getByRole("button",{name:"Code block",exact:true}).click();
    await current.getByLabel("Code block language").selectOption("typescript");
    await rich.pressSequentially("const value = 42");
    await format.click();
    expect(await box.inputValue()).toContain("```typescript\nconst value = 42");
    await box.fill("");
    await page.locator(".session[data-thread-id='"+source.id+"']").click();
    await current.getByLabel("Rewind to prompt").last().click();
    await page.getByRole("button",{name:"Rewind",exact:true}).click();
    await page.locator(".srow.on",{hasText:"Rewind · first message"}).waitFor();
    await current.locator(".chat-assistant",{hasText:"echo: first message"}).waitFor();
    expect(await box.inputValue()).toBe("second message");
    expect(await current.locator(".chat-user").allTextContents()).toEqual(["first message"]);
    expect((await client.call("chat.get",{id:source.id})).items).toEqual(original.items);
    const rewind = (await sessions()).find(s=>s.title==="Rewind · first message")!;
    await page.locator(".session[data-thread-id='"+source.id+"']").click();
    for (const id of [fork.id,rewind.id]) await client.call("sessions.archive",{id,archived:true});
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
    await page.getByRole("button", { name: /^Stop \(\d+s\)$/ }).click();
    await eventually("dictation in draft", async () => (await box.inputValue()) === "Ret denne knap");
    await box.fill("");
  });

  it("changes access without losing the chat and finds a pinned session", async () => {
    const row = page.locator(".projects .session", { hasText: "first message" });
    await row.click({ button: "right" });
    await page.getByText("Pin session", { exact: true }).click();
    await page.locator(".pinned-threads .session", { hasText: "first message" }).waitFor();
    await page.getByRole("button", { name: "Search sessions", exact: true }).click();
    const search = page.getByRole("textbox", { name: "Filter sessions" });
    await search.fill("message first");
    await row.waitFor();
    expect(await page.locator(".projects .session").count()).toBe(1);
    await search.press("Enter");
    await row.hover();
    await page.getByRole("tooltip").filter({hasText:"first message"}).waitFor();
    await row.click({ button: "right" });
    await page.locator(".thread-preview").waitFor({state:"detached"});
    await page.getByText("Unpin session", { exact: true }).click();
    const chat = page.locator(".chat:not(.hidden)");
    await chat.getByRole("button", { name: "Access", exact: true }).click();
    await chat.getByRole("menuitemradio", { name: /Ask first/ }).click();
    await eventually("access applied", async () => (await sessions()).some(s => s.title === "first message" && s.access === "ask"));
    expect(await chat.locator(".chat-user").allTextContents()).toEqual(["first message", "second message"]);
    const input = chat.getByRole("textbox", { name: "Message" });
    await input.press("ArrowUp");
    expect(await input.inputValue()).toBe("second message");
    await input.press("ArrowUp");
    expect(await input.inputValue()).toBe("first message");
    await input.press("ArrowDown");
    await input.press("ArrowDown");
    expect(await input.inputValue()).toBe("");
  });

  it("quotes selections, favorites models, drops threads and wakes snoozed work for approvals", async () => {
    const chat = page.locator(".chat:visible");
    const input = chat.getByRole("textbox",{name:"Message",exact:true});
    await chat.locator(".chat-assistant p").last().evaluate(el=>document.getSelection()!.selectAllChildren(el));
    await page.getByRole("toolbar",{name:"Selected text"}).getByText("Quote").click();
    expect(await input.inputValue()).toContain("> echo: second message");
    await input.fill("");
    await chat.getByRole("button",{name:"Model and reasoning"}).click();
    const star=page.locator(".model-star").first();
    await star.click();
    expect(await star.getAttribute("aria-pressed")).toBe("true");
    await page.keyboard.press("Escape");
    await star.waitFor({state:"detached"});
    const project = (await client.call("projects.list", {})).find(p=>p.repos[0]?.path===repo)!;
    const s = await client.call("compose.start",{projectId:project.id,agent:"fake",model:"m",prompt:"later project",view:"chat"});
    const row=page.locator(".srow",{has:page.locator('[data-thread-id="'+s.id+'"]')});
    await row.waitFor();
    await input.fill("@thread:later");
    await chat.getByRole("option",{name:/later project/}).click();
    expect(await input.inputValue()).toContain("saturn://thread/");
    await input.fill("");
    const dataTransfer = await page.evaluateHandle(()=>new DataTransfer());
    await row.dispatchEvent("dragstart",{dataTransfer});
    await chat.dispatchEvent("dragover",{dataTransfer});
    await chat.dispatchEvent("drop",{dataTransfer});
    expect(await input.inputValue()).toContain("saturn://thread/");
    await input.fill("");
    await row.click({button:"right"});
    await page.getByText("Snooze…",{exact:true}).click();
    await page.getByText("In an hour").click();
    const snoozed=page.getByText("Snoozed (1)");
    await snoozed.waitFor();
    await page.locator(".sidebar").getByRole("button",{name:"Undo",exact:true}).click();
    await snoozed.waitFor({state:"detached"});
    await row.click({button:"right"});
    await page.getByText("Snooze…",{exact:true}).click();
    await page.getByText("In an hour").click();
    await snoozed.waitFor();
    await client.call("chat.send",{id:s.id,text:"use a tool"});
    await snoozed.waitFor({state:"detached"});
    await row.locator(".phase",{hasText:"Needs approval"}).waitFor();
    const approval=(await client.call("chat.statuses",{})).find(a=>a.sessionId===s.id)!.approvals[0];
    await client.call("chat.approve",{id:s.id,approval:approval.id,decision:"allow"});
    await client.call("sessions.archive",{id:s.id,archived:true});
  });

  it("completes commands, file paths and lists, restores drafts and quotes replies", async () => {
    const chat = page.locator(".chat:visible");
    const input = chat.getByRole("textbox",{name:"Message",exact:true});
    const format = chat.getByLabel("Rich text",{exact:true});
    await format.click();
    const rich=chat.locator(".formatted-draft");
    await rich.click();
    await page.keyboard.type("Read @satu");
    await chat.getByRole("option",{name:/saturn.toml/}).waitFor();
    await rich.press("Tab");
    expect(await rich.innerText()).toContain("Read @saturn.toml");
    await format.click();
    await input.fill("/fi");
    await chat.getByRole("option",{name:/find/}).waitFor();
    await input.press("Enter");
    await chat.getByLabel("Find in conversation",{exact:true}).fill("first message");
    await chat.locator(".find-match").waitFor();
    await page.keyboard.press("Escape");
    await input.fill("Read @satu");
    await chat.getByRole("option",{name:/saturn.toml/}).waitFor();
    await input.press("Tab");
    expect(await input.inputValue()).toBe("Read @saturn.toml ");
    const stash = chat.getByRole("button",{name:"Prompt stash"});
    await stash.click();
    await chat.getByText("Stash prompt text",{exact:true}).click();
    expect(await input.inputValue()).toBe("");
    await stash.click();
    await chat.getByText("Read @saturn.toml",{exact:true}).click();
    expect(await input.inputValue()).toBe("Read @saturn.toml ");
    await input.fill("1. Check");
    await input.press("Shift+Enter");
    expect(await input.inputValue()).toBe("1. Check\n2. ");
    await input.fill("");
    await chat.getByLabel("Quote reply",{exact:true}).last().click();
    expect(await input.inputValue()).toContain("> echo: second message");
    await input.fill("");
    await chat.getByLabel("Reuse prompt",{exact:true}).first().click();
    expect(await input.inputValue()).toBe("first message");
    await input.fill("");
  });

  it("selects a range and pins multiple threads together", async () => {
    const project = (await client.call("projects.list",{})).find(p => p.name === "demo")!;
    const extra = await client.call("sessions.create",{projectId:project.id,kind:"shell"});
    const display = page.getByRole("button",{name:"Project display"});
    await display.click();
    await page.getByText("Show standalone terminals",{exact:true}).click();
    const rows = page.locator(".projects button[data-thread-id]:visible");
    await rows.nth(1).waitFor();
    await rows.first().click({modifiers:["Control"]});
    await rows.nth(1).click({modifiers:["Shift"]});
    await page.getByText("2 selected",{exact:true}).waitFor();
    await page.getByLabel("Selection actions").click();
    await page.getByRole("menuitem",{name:"Group threads…"}).click();
    await page.getByLabel("Group name").fill("Weekend");
    await page.getByRole("button",{name:"Create group"}).click();
    const group=page.locator(".thread-group",{hasText:"Weekend"});
    await group.locator(".thread-members button.session").nth(1).waitFor();
    const head=group.getByRole("button",{name:/◇ Weekend/});
    await head.click();
    expect(await group.locator("button.session").count()).toBe(0);
    await head.click();
    await group.locator("button.session").first().click({button:"right"});
    await page.getByRole("menuitem",{name:"Pin session",exact:true}).click();
    await page.locator(".pinned-threads .thread-members button.session").nth(1).waitFor();
    await group.getByLabel("Manage Weekend").click();
    await page.getByRole("menuitem",{name:"Ungroup all"}).click();
    await group.waitFor({state:"detached"});
    await page.locator(".pinned-threads button.session").first().click({button:"right"});
    await page.getByRole("menuitem",{name:"Unpin session",exact:true}).click();
    await rows.first().click({modifiers:["Control"]});
    await rows.nth(1).click({modifiers:["Shift"]});
    await page.locator(".bulk-threads").getByText("Pin",{exact:true}).click();
    const pinned = page.locator(".pinned-threads button[data-thread-id]");
    await pinned.nth(1).waitFor();
    await pinned.first().click({modifiers:["Control"]});
    await pinned.nth(1).click({modifiers:["Shift"]});
    await page.locator(".bulk-threads").getByText("Unpin",{exact:true}).click();
    expect(await pinned.count()).toBe(0);
    await display.click();
    await page.getByText("Hide standalone terminals",{exact:true}).click();
    await client.call("sessions.archive",{id:extra.id,archived:true});
  });

  it("recovers remote chat messages missed during a disconnect", async () => {
    const project = (await odinClient.call("projects.list",{})).find(p => p.name === "infra")
      ?? await odinClient.call("projects.add",{paths:[odinRepo]});
    const remote = await odinClient.call("compose.start",{projectId:project.id, agent:"fake",model:"m",view:"chat",prompt:"remote test before"});
    await page.locator(".projects .session",{hasText:"remote test before"}).click();
    await page.locator(".chat-assistant:visible",{hasText:"echo: remote test before"}).waitFor();
    await page.getByLabel("Filter environments",{exact:true}).click();
    await page.getByText("odin",{exact:true}).last().click();
    expect(await page.locator(".projects .session",{hasText:"first message"}).count()).toBe(0);
    await page.locator(".projects .session",{hasText:"remote test before"}).waitFor();
    await page.getByLabel("Clear environment filter").click();
    await page.evaluate(() => (window as any).__disconnectRemote());
    await page.locator(".offline-chat:visible").waitFor();
    await odinClient.call("chat.send",{id:remote.id,text:"remote reply while away"});
    await page.locator(".offline-chat:visible").waitFor({state:"hidden"});
    await page.locator(".chat-assistant:visible",{hasText:"echo: remote reply while away"}).waitFor();
    expect(await page.locator(".chat-user:visible",{hasText:"remote reply while away"}).count()).toBe(1);
    await page.locator(".projects .session",{hasText:"first message"}).first().click();
    await odinClient.call("sessions.archive",{id:remote.id,archived:true});
  });

  it("shows settings in panes", async () => {
    await page.getByRole("button", { name: "Settings", exact:true }).click();
    const nav = page.getByRole("navigation", { name: "Settings" });
    await nav.getByRole("button", {name:"Appearance"}).click();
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
    const vim=page.getByRole("switch",{name:"Vim mode"});
    await vim.uncheck();
    expect(await page.evaluate(()=>localStorage.getItem("saturn.editor.vim"))).toBe("0");
    await vim.check();
    await nav.getByRole("button", { name: "General" }).click();
    await page.keyboard.press("Escape");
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
    await page.evaluate(()=>{
      const decode=window.createImageBitmap.bind(window);
      const gate=Promise.withResolvers<void>();
      (window as any).releaseImage=()=>{window.createImageBitmap=decode;gate.resolve();};
      window.createImageBitmap=(async(...args:any[])=>{await gate.promise;return (decode as any)(...args);}) as typeof createImageBitmap;
    });
    await box.locator('input[type="file"]').setInputFiles([{ name: "shot.png", mimeType: "image/png", buffer: Buffer.from(big, "base64") }]);
    await box.locator("textarea").fill("please wait");
    await box.locator("textarea").press("Enter");
    await box.getByRole("button",{name:"Cancel send"}).click();
    await page.evaluate(()=>(window as any).releaseImage());
    const pending = box.locator(".img-thumb img");
    await eventually("the preview", () => pending.evaluate((img: HTMLImageElement) => img.complete && img.naturalWidth > 0));
    expect(await box.locator("textarea").inputValue()).toBe("please wait");
    await box.getByRole("button",{name:"Annotate shot.png"}).click();
    const editor=page.getByRole("dialog",{name:"Annotate shot.png"});
    await editor.getByRole("button",{name:/^Arrow /}).click();
    const rect=(await editor.locator("canvas").boundingBox())!;
    await page.mouse.move(rect.x+rect.width*.2,rect.y+rect.height*.5);
    await page.mouse.down();
    await page.mouse.move(rect.x+rect.width*.8,rect.y+rect.height*.5,{steps:10});
    await page.mouse.up();
    await editor.getByRole("button",{name:/^Undo /}).click();
    await editor.getByRole("button",{name:/^Redo /}).click();
    await editor.getByRole("button",{name:"Apply to attachment"}).click();
    await editor.waitFor({state:"detached"});
    await box.locator('input[type="file"]').setInputFiles([{ name:"notes.txt",mimeType:"text/plain",buffer:Buffer.from("save me") }]);
    await box.locator("textarea").fill("what is this");
    const stash=box.getByRole("button",{name:"Prompt stash"});
    await stash.click();
    await box.getByText("Stash with attachments").click();
    await pending.waitFor({state:"detached"});
    expect(await box.locator("textarea").inputValue()).toBe("");
    await page.reload();
    await stash.click();
    await box.getByRole("button",{name:/what is this.*2 attached/}).click();
    await pending.waitFor();
    await box.locator(".chip",{hasText:"notes.txt"}).click();
    expect(await box.locator("textarea").inputValue()).toBe("what is this");
    await page.locator(".srow.on .draft-marker").waitFor();
    await page.reload();
    await pending.waitFor();
    expect(await box.locator(".chip",{hasText:"notes.txt"}).count()).toBe(0);
    expect(await box.locator("textarea").inputValue()).toBe("what is this");
    await box.locator("textarea").press("Enter");
    await page.locator(".chat-assistant", { hasText: /echo: what is this \[image\/png \d+b\]/ }).waitFor();
    expect(await box.locator(".img-thumb").count()).toBe(0);
    const shown = page.locator(".chat:not(.hidden) .chat-user button.img-thumb img");
    await eventually("the image to load", () => shown.evaluate((img: HTMLImageElement) => img.complete && img.naturalWidth > 0));
    // Scaled to 2000px on the long side before it was sent.
    expect(await shown.evaluate((img: HTMLImageElement) => [img.naturalWidth, img.naturalHeight])).toEqual([2000, 1000]);
    expect(await shown.evaluate((img:HTMLImageElement)=>{
      const ctx=document.createElement("canvas").getContext("2d")!;
      ctx.drawImage(img,-1000,-500);
      return Array.from(ctx.getImageData(0,0,1,1).data);
    })).toEqual([239,68,68,255]);
    await shown.click();
    await page.getByRole("dialog", { name: "Image" }).waitFor();
    await page.keyboard.press("Escape");
    await page.getByRole("dialog", { name: "Image" }).waitFor({ state: "hidden" });
  });

  it("follows the Thread settings: send key and a queue while the agent works", async () => {
    await page.getByRole("button", { name: "Settings", exact:true }).click();
    await page.getByRole("navigation", { name: "Settings" }).getByRole("button", { name: "Thread" }).click();
    const layout=page.locator(".row-editor");
    await layout.getByRole("button",{name:"Compact",exact:true}).click();
    expect(await page.locator(".projects .thread-monogram").count()).toBe(0);
    await layout.getByRole("button",{name:"Detailed",exact:true}).click();
    await layout.getByRole("button",{name:"All threads together"}).click();
    await layout.getByRole("button",{name:"Group by project"}).waitFor();
    await page.keyboard.press("Escape");
    await page.locator(".projects .thread-monogram").first().waitFor();
    expect(await page.locator(".projects .project-head").count()).toBe(0);
    await page.getByRole("button",{name:"Project display"}).click();
    await page.getByRole("menuitem",{name:"Group by project"}).click();
    await page.locator(".projects .project-head").first().waitFor();
    await page.getByRole("button", { name: "Settings", exact:true }).click();
    await page.getByRole("radio", { name: "Ctrl+Enter" }).click();
    await eventually("send_key in config.toml", async () => (await client.call("app.get", {})).send_key === "mod-enter");
    expect(readFileSync(join(home, "config", "config.toml"), "utf8")).toContain('send_key = "mod-enter"');
    await page.keyboard.press("Escape");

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
    await input.fill("move me");
    await input.press("Control+Enter");
    await page.getByRole("button",{name:"Pause queue"}).click();
    await page.locator(".chat-queued",{hasText:"move me"}).getByLabel("Move earlier").click();
    await page.locator(".chat-queued-text").first().click();
    const edit = page.getByRole("textbox",{name:"Edit queued message"});
    await edit.fill("send first");
    await edit.press("Enter");
    await page.getByRole("button",{name:"Resume queue"}).click();
    await page.reload();
    await page.getByRole("button",{name:"Resume queue"}).waitFor();
    expect(await page.locator(".chat-queued-text").first().innerText()).toContain("send first");
    await approval.getByRole("button", { name: "Allow" }).click();
    await page.getByRole("alertdialog").waitFor({state:"hidden"});
    expect(await page.locator(".chat-queued").count()).toBe(2);
    await page.getByRole("button",{name:"Resume queue"}).click();
    await page.locator(".chat-assistant", { hasText: "echo: after the wait" }).waitFor();
    expect((await page.locator(".chat:visible .chat-user").allTextContents()).slice(-2)).toEqual(["send first","after the wait"]);
    expect(await page.locator(".chat-queued").count()).toBe(0);

    await client.call("app.set", { patch: { send_key: null } });
    await eventually("Enter sends again", async () => (await page.locator(".chat:not(.hidden) .send").getAttribute("title"))?.endsWith("(Enter)"));
    expect(readFileSync(join(home, "config", "config.toml"), "utf8")).not.toContain("send_key");
  });

  it("renders highlighted code, wraps long lines and finds individual occurrences", async () => {
    const chat = page.locator(".chat:visible");
    const input = chat.getByRole("textbox",{name:"Message",exact:true});
    await input.fill("/model");
    await input.press("Enter");
    await chat.getByLabel("Search models").waitFor();
    await page.keyboard.press("Escape");
    const code = "const kiwi = 1; console.log(kiwi);";
    await input.fill("example\n```javascript\n" + code + "\n```");
    await input.press("Enter");
    const block = chat.locator(".code-frame").last();
    await block.locator(".tok-keyword").first().waitFor();
    expect(await block.locator("code").innerText()).toBe(code);
    await block.getByRole("button",{name:"Wrap",exact:true}).click();
    await block.locator(".md-code.wrapped").waitFor();
    await block.getByRole("button",{name:"Copy code",exact:true}).click();
    expect(await page.evaluate(() => (window as any).saturnHost.clipboardRead())).toBe(code);
    await input.press("Control+f");
    const find = chat.getByLabel("Find in conversation",{exact:true});
    await find.fill("kiwi");
    await chat.getByText("1/4",{exact:true}).waitFor();
    await find.press("Shift+Enter");
    await chat.getByText("4/4",{exact:true}).waitFor();
    await find.press("Escape");
  });

  it("renders a diagram, keeps its source and copies a formatted table",async()=>{
    const chat=page.locator(".chat:visible");
    const input=chat.locator(".chat-input textarea");
    await input.fill("Chart\n\n```mermaid\nflowchart LR\n  A[Start] --> B[Finish]\n```\n\n| Name | Count |\n| --- | --- |\n| Apples, red | 3 |");
    await input.press("Enter");
    const diagram=chat.locator(".chat-assistant .diagram-frame").last();
    await diagram.locator(".sat-diagram svg").first().waitFor();
    await diagram.getByRole("button",{name:"Source",exact:true}).click();
    expect(await diagram.locator("code").innerText()).toContain("A[Start]");
    await diagram.getByRole("button",{name:"Diagram",exact:true}).click();
    await diagram.getByRole("button",{name:"Expand"}).click();
    await page.locator(".lightbox img").waitFor();
    await page.keyboard.press("Escape");
    for(const [format,expected] of [["CSV",'Name,Count\n"Apples, red",3'],["Markdown","Apples, red"],["HTML","<table"],["Chat","Name"]]){
      await chat.getByRole("button",{name:"Copy table",exact:true}).last().click();
      await page.getByRole("menuitem",{name:format,exact:true}).click();
      await eventually("copied "+format,async()=>String(await page.evaluate(()=>(window as any).saturnHost.clipboardRead())).includes(expected));
    }
  });

  it("comments on an assistant passage, jumps back to it and sends it with the prompt",async()=>{
    const chat=page.locator(".chat:visible");
    const cell=chat.locator(".chat-assistant tbody td").filter({hasText:"Apples, red"}).last();
    await cell.scrollIntoViewIfNeeded();
    await cell.click({clickCount:3});
    await page.getByRole("toolbar",{name:"Selected text"}).getByRole("button",{name:"Cite"}).click();
    const comment=chat.getByLabel("Comment on quote");
    await comment.fill("Explain this row");
    await chat.getByRole("button",{name:"Show source"}).click();
    await eventually("source highlighted",async()=>page.evaluate(()=>CSS.highlights.has("saturn-citation")));
    await comment.press("Control+Enter");
    await chat.locator(".chat-assistant",{hasText:"Explain this row"}).last().waitFor();
    await comment.waitFor({state:"detached"});
    expect(await chat.locator(".chat-user").last().locator("blockquote").innerText()).toContain("Apples, red");
  });

  it("reveals collapsed Markdown in search and reads prose with a local voice",async()=>{
    const chat=page.locator(".chat:visible");
    const input=chat.locator(".chat-input textarea");
    await input.fill("Summary\n<details><summary>Test output</summary>\nFolded phrase\n\n~~~js\nskipThisCode()\n~~~\n</details>");
    await input.press("Enter");
    const reply=chat.locator(".chat-assistant").last();
    const details=reply.locator("details[data-markdown-details]");
    await details.waitFor();
    expect(await details.evaluate((el:HTMLDetailsElement)=>el.open)).toBe(false);
    await input.press("Control+f");
    const find=chat.getByLabel("Find in conversation",{exact:true});
    await find.fill("Folded phrase");
    await chat.getByText("1/2",{exact:true}).waitFor();
    await find.press("Enter");
    await reply.locator("details[open]").waitFor();
    await find.press("Escape");
    await page.evaluate(()=>{
      const synth=window.speechSynthesis;
      Object.defineProperty(synth,"getVoices",{configurable:true,value:()=>[{localService:true,lang:"en",default:true}]});
      Object.defineProperty(synth,"speak",{configurable:true,value:(u:SpeechSynthesisUtterance)=>{(window as any).spoken=u.text;}});
      (window as any).UtteranceBackup=window.SpeechSynthesisUtterance;
      (window as any).SpeechSynthesisUtterance=class{text:string;constructor(text:string){this.text=text;}};
      synth.dispatchEvent(new Event("voiceschanged"));
    });
    await reply.getByRole("button",{name:"Read aloud",exact:true}).click();
    const spoken=await page.evaluate(()=>(window as any).spoken);
    expect(spoken).toContain("Folded phrase");
    expect(spoken).not.toContain("skipThisCode");
    await reply.getByRole("button",{name:"Stop reading"}).click();
    await page.evaluate(()=>{
      Reflect.deleteProperty(speechSynthesis,"getVoices");
      Reflect.deleteProperty(speechSynthesis,"speak");
      window.SpeechSynthesisUtterance=(window as any).UtteranceBackup;
      speechSynthesis.dispatchEvent(new Event("voiceschanged"));
    });
  });

  it("previews static HTML without loading active content",async()=>{
    const chat=page.locator(".chat:visible");
    const input=chat.locator(".chat-input textarea");
    await input.fill('Sample\n\n```html\n<h1>Local demo</h1><script>alert(1)</script><img src="https://invalid.invalid/a">\n```');
    await input.press("Enter");
    await chat.locator(".chat-assistant .code-frame").last().getByRole("button",{name:"Preview",exact:true}).click();
    const modal=page.getByRole("dialog",{name:"HTML preview"});
    const frame=modal.frameLocator("iframe");
    await frame.getByRole("heading",{name:"Local demo"}).waitFor();
    expect(await frame.locator("script,img").count()).toBe(0);
    await page.keyboard.press("Escape");
    await modal.waitFor({state:"detached"});
  });

  it("opens a linked line and confirms shell commands before running them",async()=>{
    const chat=page.locator(".chat:visible");
    const input=chat.locator(".chat-input textarea");
    const before=new Set((await sessions()).map(s=>s.id));
    const flag=join(root,"confirmed-run");
    await input.fill('Details [project](saturn.toml:2:3)\n\n```sh title="Build demo"\nprintf ok > "'+flag+'"\n```');
    await input.press("Enter");
    await chat.locator(".chat-assistant .md-file").last().click();
    const editor=page.getByRole("region",{name:"Session editor"});
    await editor.locator(".cm-activeLine").filter({hasText:"hello-from"}).waitFor();
    expect(await editor.getByLabel("File path").inputValue()).toBe("saturn.toml");
    await page.keyboard.press("Control+Alt+e");
    await editor.waitFor({state:"hidden"});
    const frame=chat.locator(".chat-assistant .code-frame").filter({hasText:"Build demo"}).last();
    const run=frame.getByRole("button",{name:"Run in terminal"});
    await run.focus();
    await run.click();
    const dialog=page.getByRole("alertdialog");
    expect(await dialog.innerText()).toContain(flag);
    await dialog.getByText("Cancel").click();
    expect(existsSync(flag)).toBe(false);
    await run.click();
    await dialog.getByRole("button",{name:"Run in terminal"}).click();
    await eventually("command in new shell",async()=>existsSync(flag) && readFileSync(flag,"utf8")==="ok");
    const shell=(await sessions()).find(s=>!before.has(s.id))!;
    await client.call("sessions.archive",{id:shell.id,archived:true});
    await page.locator(".workspace-pane.current .chat").waitFor();
    await input.click();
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
    const waiting = await client.call("tasks.start", {parent:parent.id, agent:"fake", prompt:"use a tool", title:"Review output"});
    const requests = page.locator(".chat:not(.hidden) .child-approvals");
    await requests.getByText(/Review output/).waitFor();
    await requests.getByRole("button",{name:"Allow",exact:true}).click();
    await requests.waitFor({state:"detached"});
    await eventually("tool approved from parent",async () => (await client.call("chat.get",{id:waiting.id})).items.some(i=>i.kind==="assistant" && i.text==="ran it"));
    await client.call("sessions.archive",{id:waiting.id,archived:true});
    await row.getByRole("button", { name: "Open" }).click();
    await page.locator(".chat:not(.hidden) .chat-user[data-message]", { hasText: "second job" }).waitFor();
    for (const k of kids) await client.call("sessions.archive", { id: k.id, archived: true });
    await page.locator(".projects .session", { hasText: "first message" }).first().click();
    await page.locator(".chat:not(.hidden) .chat-user", { hasText: "first message" }).waitFor();
    await bar.waitFor({ state: "detached" });
  });

  it("shows in the sidebar when an agent waits on you and when it is done, also sorted by status", async () => {
    const project = (await client.call("projects.list", {})).find((p) => p.repos[0]?.path === repo)!;
    const s = await client.call("compose.start", { projectId: project.id, agent: "fake", model: "m", prompt: "use a tool", view: "chat" });
    const row = page.locator(".srow", { hasText: "use a tool" });
    await row.locator(".phase", { hasText: "Needs approval" }).waitFor();
    expect(await row.getAttribute("class")).toContain("ph-approval");

    const active = await page.evaluate(()=>JSON.parse(localStorage.getItem("saturn.tabs")!).active);
    const needsFilter = page.locator(".activity-summary button",{hasText:"Needs you"});
    await needsFilter.click();
    expect(await needsFilter.getAttribute("aria-pressed")).toBe("true");
    await row.waitFor();
    expect(await page.locator(".projects .srow:not(.ph-approval,.ph-question,.ph-done)").count()).toBe(0);
    await page.locator(".activity-summary button",{hasText:"Working"}).click();
    await row.waitFor({state:"detached"});
    expect(await page.locator(".projects .srow:not(.ph-working,.ph-background)").count()).toBe(0);
    await page.getByRole("button",{name:"Clear filter"}).click();
    expect(await page.evaluate(()=>JSON.parse(localStorage.getItem("saturn.tabs")!).active)).toBe(active);
    await needsFilter.click();
    await needsFilter.click();
    expect(await needsFilter.getAttribute("aria-pressed")).toBe("false");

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

  it("folds completed work and reveals matching progress during search", async () => {
    const project = (await client.call("projects.list", {})).find(p => p.repos[0]?.path === repo)!;
    const s = await client.call("compose.start", { projectId: project.id, agent:"fake", model:"m", view:"chat", prompt:"Review the release notes" });
    await page.locator(`button[data-thread-id="${s.id}"]`).click();
    const chat = page.locator(".chat:not(.hidden)");
    const work = chat.locator(".turn-disclosure");
    await chat.getByText("The release notes are up to date.", {exact:true}).waitFor();
    await work.waitFor();
    const changes = chat.locator(".working-changes");
    await changes.getByRole("button",{name:/Workspace changes/}).click();
    await changes.getByRole("button",{name:/example.txt/}).click();
    await changes.locator(".change-patch",{hasText:"+before!"}).waitFor();
    await changes.getByRole("button",{name:"Comment on added line 1"}).click();
    const draft = chat.locator(".chat-input textarea");
    expect(await draft.inputValue()).toContain("example.txt:1\n> before!");
    await draft.fill("");
    await expect(client.call("sessions.changes",{id:s.id,path:"../outside"})).rejects.toThrow(/Invalid change path/);
    if (process.env.SATURN_TURN_SHOT) await page.screenshot({path:process.env.SATURN_TURN_SHOT});
    const progress = chat.getByText("Checking the changelog.", {exact:true});
    expect(await progress.count()).toBe(0);
    await work.click();
    await progress.waitFor();
    await chat.locator(".chat-tool-head",{hasText:"CHANGELOG.md"}).click();
    await chat.locator(".file-read code",{hasText:"Release notes"}).waitFor();
    await chat.getByRole("button",{name:"Open line 1",exact:true}).waitFor();
    await work.click();
    await progress.waitFor({state:"detached"});
    await chat.locator(".chat-input textarea").press("Control+f");
    const find = chat.getByLabel("Find in conversation",{exact:true});
    await find.fill("changelog");
    await progress.waitFor();
    await find.press("Escape");
    await progress.waitFor({state:"detached"});
    await page.locator(".projects .session", { hasText: "first message" }).first().click();
    await page.keyboard.down("Control");
    await page.keyboard.press("Tab");
    await page.getByRole("listbox",{name:"Recent threads"}).getByRole("option",{selected:true}).filter({hasText:"Review the release notes"}).waitFor();
    await page.keyboard.up("Control");
    await work.waitFor();
    await page.keyboard.press("Control+Tab");
    await chat.locator(".chat-user",{hasText:"first message"}).first().waitFor();
    await client.call("sessions.archive", {id:s.id, archived:true});
  });

  it("restores an older search hit across reload beyond the initial timeline window", async()=>{
    const project=(await client.call("projects.list",{})).find(p=>p.repos[0]?.path===repo)!;
    const s=await client.call("compose.start",{projectId:project.id,agent:"fake",model:"m",prompt:"Scroll history fixture",view:"chat"});
    try {
      // Open a finished history. Streaming the fixture into an already open
      // thread can leave earlier rows visible while it follows the last row.
      await eventually("history fixture ready",async () => (await client.call("chat.get",{id:s.id})).items.some(
        item => item.kind==="assistant" && item.text==="Reached the end of history."
      ));
      await page.locator(`button[data-thread-id="${s.id}"]`).click();
      const chat=page.locator(".chat:visible");
      await chat.getByText("Reached the end of history.",{exact:true}).waitFor();
      const older=chat.getByText("History row #45.",{exact:true});
      expect(await older.count()).toBe(0);
      await chat.locator(".chat-input textarea").press("Control+f");
      const find=chat.getByLabel("Find in conversation",{exact:true});
      await find.fill("History row #45.");
      const inView=async()=>await older.evaluate(el=>{
        const top=el.getBoundingClientRect().top-el.closest(".chat-list")!.getBoundingClientRect().top;
        return top>=0 && top<100;
      });
      await eventually("jump to older page",inView);
      await find.press("Escape");
      await page.evaluate(()=>new Promise<void>(resolve=>requestAnimationFrame(()=>requestAnimationFrame(()=>resolve()))));
      await page.reload();
      await eventually("restore older page",inView);
      await chat.getByRole("button",{name:"Jump to latest"}).click();
      await eventually("return to latest",async()=>chat.locator(".chat-list").evaluate(el=>el.scrollHeight-el.scrollTop-el.clientHeight<5));
    } finally {await client.call("sessions.archive",{id:s.id,archived:true});}
    await page.locator(".projects .session",{hasText:"first message"}).first().click();
  });

  it("follows a working agent until you scroll up, and again from the end", async () => {
    const project = (await client.call("projects.list", {})).find((p) => p.repos[0]?.path === repo)!;
    const s = await client.call("compose.start", { projectId: project.id, agent: "fake", model: "m", prompt: "before the stream", view: "chat" });
    try {
      await page.locator(`button[data-thread-id="${s.id}"]`).click();
      const chat = page.locator(".chat:visible");
      await chat.getByText("echo: before the stream", { exact: true }).waitFor();
      await chat.locator(".chat-input textarea").fill("Stream a long answer");
      await chat.locator(".chat-input textarea").press("Enter");
      const list = chat.locator(".chat-list");
      const gap = () => list.evaluate((el) => el.scrollHeight - el.scrollTop - el.clientHeight);
      const top = () => list.evaluate((el) => el.scrollTop);
      const row = (n: number) => chat.getByText(`Streamed row #${n}.`, { exact: true });
      await row(40).waitFor();
      expect(await top()).toBeGreaterThan(0);
      await eventually("follow past the sent prompt", async () => (await gap()) < 5);

      await list.click({ position: { x: 5, y: 50 } });
      await list.hover();
      await page.mouse.wheel(0, 200);
      await row(60).waitFor();
      await eventually("follow after a click and a scroll down", async () => (await gap()) < 5);

      await page.mouse.wheel(0, -400);
      await eventually("leave the end", async () => (await gap()) > 200);
      await Bun.sleep(300);
      const left = await top();
      await row(85).waitFor({ state: "attached" });
      expect(Math.abs((await top()) - left)).toBeLessThan(2);

      await eventually("scroll back to the end", async () => {
        await page.mouse.wheel(0, 20_000);
        return (await gap()) < 5;
      });
      await chat.getByText("Reached the end of the stream.", { exact: true }).waitFor();
      await eventually("follow again from the end", async () => (await gap()) < 5);
    } finally {
      await client.call("sessions.archive", { id: s.id, archived: true });
    }
    await page.locator(".projects .session", { hasText: "first message" }).first().click();
  });

  it("plans in read-only mode and reviews just the edits during implementation", async () => {
    const project=(await client.call("projects.list",{})).find(p=>p.repos[0]?.path===repo)!;
    const file=join(repo,"turn-example.txt");
    writeFileSync(file,"existing draft\n");
    const s=await client.call("compose.plan",{projectId:project.id,agent:"fake",model:"m",prompt:"Draft a release checklist",view:"chat"});
    try {
      await page.locator(`button[data-thread-id="${s.id}"]`).click();
      const chat=page.locator(".chat:not(.hidden)");
      const plan=chat.locator(".proposed-plan");
      await plan.getByText("Release checklist",{exact:true}).waitFor();
      const draft=chat.locator(".chat-input textarea");
      await plan.getByRole("button",{name:"Save to workspace"}).click();
      await page.getByRole("alertdialog").getByRole("button",{name:"Save plan"}).click();
      await eventually("saved plan",async()=>existsSync(join(repo,"release-checklist.md")));
      expect(readFileSync(join(repo,"release-checklist.md"),"utf8")).toContain("# Release checklist");
      await plan.getByRole("button",{name:"Revise"}).click();
      expect(await draft.inputValue()).toContain("Requested changes");
      await draft.fill("");
      await plan.getByRole("button",{name:"Implement plan"}).click();
      expect(await draft.inputValue()).toContain("PLEASE IMPLEMENT THIS PLAN:");
      expect(await chat.locator(".plan-toggle").getAttribute("aria-pressed")).toBe("false");
      await draft.press("Enter");
      await chat.getByText("Checklist implemented.",{exact:true}).waitFor();
      const changes=chat.locator(".working-changes").filter({hasText:"Changes during this turn"});
      await changes.getByRole("button",{name:/Changes during this turn/}).click();
      await changes.getByRole("button",{name:/turn-example.txt/}).click();
      await changes.locator(".change-patch",{hasText:"+release ready"}).waitFor();
      await changes.getByRole("button",{name:"Side by side"}).click();
      await changes.locator(".patch-pair",{hasText:"+release ready"}).waitFor();
      await changes.getByRole("button",{name:"Select lines"}).click();
      await changes.getByRole("button",{name:"Comment on context line 1"}).click();
      await changes.getByRole("button",{name:"Comment on added line 2"}).click();
      expect(await draft.inputValue()).toContain("turn-example.txt:1-2\n> existing draft\n> release ready");
      await draft.fill("");
      expect(await changes.innerText()).not.toContain("+existing draft");
      expect(await changes.innerText()).not.toContain("other.txt");
      for(const action of ["Undo change","Redo change"]) {
        await changes.getByRole("button",{name:action}).click();
        await page.getByRole("alertdialog").getByRole("button",{name:action}).click();
        await eventually(action,async()=>readFileSync(file,"utf8")===(action==="Undo change"?"existing draft\n":"existing draft\nrelease ready\n"));
      }
      await chat.locator(".context-meter.warn",{hasText:"90% context"}).click();
      await page.getByRole("alertdialog").getByRole("button",{name:"Cancel"}).click();
      const history=await client.call("chat.turns",{id:s.id});
      expect(history.map(t=>t.plan)).toEqual([true,false]);
      const range={id:s.id,messages:history.map(t=>t.id)};
      const rewind=chat.getByRole("button",{name:"Rewind conversation and files"});
      await rewind.first().click();
      await page.getByRole("alertdialog").filter({hasText:"before 2 turns"}).getByRole("button",{name:"Rewind files"}).click();
      await page.locator(".srow.on",{hasText:"Rewind ·"}).waitFor();
      const branchId=await page.locator(".srow.on .session").getAttribute("data-thread-id");
      expect(branchId).toBeTruthy();
      expect(branchId).not.toBe(s.id);
      expect(await draft.inputValue()).toContain("Draft a release checklist");
      await page.locator(`button[data-thread-id="${s.id}"]`).click();
      await client.call("sessions.archive",{id:branchId!,archived:true});
      expect(readFileSync(file,"utf8")).toBe("existing draft\n");
      await client.call("chat.rewindFiles",{...range,redo:true});
      expect(readFileSync(file,"utf8")).toBe("existing draft\nrelease ready\n");
      writeFileSync(file,"later work\n");
      await expect(client.call("chat.rewindFiles",range)).rejects.toThrow(/changed outside/);
      expect(history[1].changes?.files[0].patch).toContain("+release ready");
      await expect(client.call("chat.restoreFile",{id:s.id,message:history[1].id,path:"turn-example.txt",redo:false})).rejects.toThrow(/newer edits/);
      expect(readFileSync(file,"utf8")).toBe("later work\n");
      if(process.env.SATURN_PLAN_SHOT)await page.screenshot({path:process.env.SATURN_PLAN_SHOT});
      await draft.fill("A long message\n"+"Line of context\n".repeat(34)+"specific ending");
      await draft.press("Enter");
      const long=chat.locator(".chat-user").filter({hasText:"specific ending"});
      await long.locator(".prompt-fold").waitFor();
      await long.getByRole("button",{name:"Show more"}).click();
      await long.getByRole("button",{name:"Show less"}).click();
      await draft.press("Control+f");
      const find=chat.getByLabel("Find in conversation",{exact:true});
      await find.fill("specific ending");
      await long.locator(".prompt-fold").waitFor({state:"detached"});
      await find.press("Escape");
    } finally {
      rmSync(file,{force:true});
      rmSync(join(repo,"release-checklist.md"),{force:true});
      await client.call("sessions.archive",{id:s.id,archived:true});
    }
    await page.locator(".projects .session",{hasText:"first message"}).first().click();
  });

  it("can cancel a fresh session or send without sharing earlier turns", async () => {
    const chat=page.locator(".chat:not(.hidden)");
    const input=chat.locator(".chat-input textarea");
    for(let i=0;i<2;i++) {
      await input.fill("/clear");
      await chat.getByRole("option",{name:/clear.*Start fresh/}).click();
      await chat.locator(".fresh-session").waitFor();
      if(!i)await chat.getByText("Keep current chat").click();
    }
    await input.fill("fresh session example");
    await input.press("Enter");
    await chat.getByText("echo: fresh session example",{exact:true}).waitFor();
    expect(await chat.locator(".chat-user").allTextContents()).toEqual(["fresh session example"]);
    const created=(await sessions()).find(s=>s.title==="fresh session example")!;
    const original=(await sessions()).find(s=>s.title==="first message")!;
    expect(created.cwd).toEqual(original.cwd);
    await page.locator(".projects .session",{hasText:"first message"}).first().click();
    await chat.locator(".chat-user",{hasText:"first message"}).first().waitFor();
    await client.call("sessions.archive",{id:created.id,archived:true});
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
    const working = page.locator(".project", {has:page.locator(".project-head .project-name",{hasText:/^Working$/})});
    await working.locator(`[data-thread-id="${busy.id}"]`).waitFor();
    expect(Number(await working.locator(".project-head .count").innerText())).toBe(await working.locator(".srow").count());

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
    await page.locator(".projects .session", { hasText: "first message" }).first().click();
  });

  it("keeps tabs and the conversation across a reload", async () => {
    const before = await page.locator(".projects .srow.on .session").getAttribute("data-thread-id");
    const mounted = await page.locator(".workspace-pane .chat").count();
    expect(before).toBeTruthy();
    await page.reload();
    await page.locator(".machine-here .conn-open").waitFor();
    await eventually("restored tabs", async () => (await page.locator(".projects .srow.on .session").getAttribute("data-thread-id")) === before);
    expect(await page.locator(".workspace-pane .chat").count()).toBe(mounted);
    await page.locator(".chat-assistant", { hasText: "echo: second message" }).waitFor();
    const shown = page.locator(".chat:not(.hidden) .chat-user button.img-thumb img");
    await page.locator(".chat:visible .chat-user .img-thumb").first().scrollIntoViewIfNeeded();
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
    const chip=pane.locator('[data-pane-id="'+shell.id+'"]');

    await chip.locator("button").first().waitFor();
    await page.locator(".workspace-pane.current .xterm-helper-textarea").waitFor({state:"attached"});
    await page.keyboard.type("echo split-$((6*7))");
    await page.keyboard.press("Enter");
    await scrollback(shell.id,"split-42");
    const box=(await page.locator(".workspace-pane.current .xterm-screen").boundingBox())!;
    await page.mouse.move(box.x+2,box.y+7);
    await page.mouse.down();
    await page.mouse.move(box.x+210,box.y+25,{steps:10});
    await page.mouse.up();
    await page.getByRole("button",{name:"Add to chat"}).click();
    await page.locator(".chat:visible .terminal-context summary").click();
    await page.locator(".chat:visible .terminal-context pre").waitFor();
    await page.getByRole("button",{name:"Remove terminal output"}).click();
    await chip.locator("button").first().click();
    await page.keyboard.press("Control+Alt+Shift+ArrowLeft");
    expect(await pane.locator(".pane-chip").first().getAttribute("data-pane-id")).toBe(shell.id);
    await page.keyboard.press("Control+Alt+ArrowRight");
    await page.locator(".workspace-pane.current .chat").waitFor();

    const mode = page.getByRole("status", { name: "Window control" });
    const chips = () => pane.locator(".pane-chip").evaluateAll(nodes=>nodes.map(el=>el.getAttribute("data-pane-id")));
    await page.locator(".workspace-pane.current .chat-input textarea").focus();
    await page.keyboard.press("Control+c");
    await mode.waitFor();
    if (process.env.SATURN_WINDOWS_SHOT) await page.screenshot({ path: process.env.SATURN_WINDOWS_SHOT });
    await page.keyboard.press("h");
    await page.locator(".workspace-pane.current .xterm").waitFor();
    await page.keyboard.press("Shift+ArrowRight");
    expect((await chips())[1]).toBe(shell.id);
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
    await pane.getByLabel("Add or manage tabs").click();
    await page.getByRole("menuitem",{name:"New standalone terminal"}).click();
    await chip.locator("button").first().waitFor({state:"hidden"});
    await page.keyboard.press("Control+Shift+W");
    await pane.waitFor();
    await page.reload();
    await chip.locator("button").first().waitFor();
    expect(await pane.getByLabel("Pane layout").inputValue()).toBe("rows");
    await pane.getByLabel("Pane layout").selectOption("tabs");
    await chip.locator("button").first().click();
    await page.locator(".workspace-pane.current .term").waitFor();
    await chip.getByLabel(/^Hide /).click();
    await page.locator(".workspace-pane.current .chat").waitFor();
    await pane.getByLabel("Add or manage tabs").click();
    await page.getByRole("menuitem", {name:/^Show · /}).first().click();
    await page.locator(".workspace-pane.current .term").waitFor();
    await pane.getByLabel("Add or manage tabs").click();
    await page.getByRole("menuitem", {name:/^Detach · /}).first().click();
    await eventually("detached terminal is active",async()=>await page.evaluate(()=>JSON.parse(localStorage.getItem("saturn.tabs")!).active)===shell.id);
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
    const annotation = page.getByRole("dialog", {name:"Annotate screenshot"});
    await annotation.getByPlaceholder("Add an overall note for the agent…").fill("Screenshot");
    await annotation.getByText("Add to draft").click();
    const box = page.locator(".chat:not(.hidden) .chat-input");
    await eventually("the screenshot in the message", async () => (await box.locator(".img-thumb img").count()) === 1);
    const shots = await client.call("snapshots.list", { session: chat.id });
    expect(shots).toEqual([]); // The unedited screenshot stays local.
    await box.getByRole("button", { name: "Remove screenshot.png" }).click();

    await box.locator("textarea").fill("");
    expect(await bar.getByLabel("Mic").isChecked()).toBe(false);
    await bar.getByLabel("Window or screen to capture").selectOption("screen:DP-2");
    await bar.getByLabel("Mic").check();
    await bar.getByRole("button", { name: "Record", exact: true }).click();
    await eventually("screen recording", async () => bar.getByLabel("Window or screen to capture").isDisabled());
    expect(await bar.getByLabel("Window or screen to capture").inputValue()).toBe("screen:DP-2");
    await bar.getByText("Discard recording").waitFor();
    await page.evaluate(() => Object.assign(window, { __failCapture: true }) && true);
    await portalEvent("stop");
    await bar.getByRole("button", { name: "Retry and send" }).click();
    await page.locator(".chat-user", {hasText:"Review my screen recording"}).last().waitFor();
    expect((await client.call("snapshots.list", { session: chat.id })).map((s) => s.kind)).toEqual(["video"]);
    await eventually("the recording in the bar", async () => (await bar.locator(".snap-chip").count()) === 1);
    expect(await calls()).toEqual(expect.arrayContaining(["overlay", "draw", "shoot", "read", "discard", "record", "stop"]));

    const reads = (await calls()).filter((name) => name === "read").length;
    await bar.getByRole("button", {name: "Record", exact:true}).click();
    await bar.getByText("Discard recording").waitFor();
    await page.keyboard.press("Control+Shift+S");
    const recording = page.getByRole("toolbar", {name:"Recording in progress"});
    await recording.getByText("Discard recording").click();
    await recording.waitFor({state:"hidden"});
    await page.keyboard.press("Escape");
    await eventually("discard without upload", async () => (await calls()).filter((name) => name === "discard").length === 3);
    expect((await calls()).filter((name) => name === "read").length).toBe(reads);
    expect((await client.call("snapshots.list", {session:chat.id})).length).toBe(1);

    await globalKeys.click();
    await bar.getByText("Global shortcuts", {exact:true}).waitFor();
    // A terminal gets the path typed in, and settling the session deletes its tmp folder.
    const had = new Set((await sessions()).map((s) => s.id));
    await page.locator(".project-name", {hasText:"demo"}).first().click({button:"right"});
    await page.getByText("New shell", {exact:true}).click();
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
    const gap = await page.evaluate(() => document.querySelector(".side-bottom-nav, .sidebar-foot")!.getBoundingClientRect().top - document.querySelector(".settled-dock")!.getBoundingClientRect().bottom);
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

  it("sends a recording as the first message, without a timer or placeholder prompt", async () => {
    const tab = await page.context().newPage();
    tab.setDefaultTimeout(6000);
    const existing = new Set((await sessions()).map(s => s.id));
    try {
      await tab.goto(page.url());
      await tab.getByRole("button", { name: /^New thread/ }).first().click();
      const composer = tab.getByRole("region", { name: "New thread" });
      await composer.getByRole("button", {name:"Agent and model"}).click();
      await composer.getByRole("group", {name:"Agents"}).getByRole("menuitemradio", {name:"fake",exact:true}).click();
      await composer.getByRole("menuitemradio", {name:"fake default"}).click();
      await composer.getByRole("button", {name:"Agent and model"}).click();
      await composer.getByRole("radio", {name:"Chat"}).click();
      const paste = async (label: string) => {
        const input = tab.getByRole("textbox", { name: label, exact: true });
        await input.fill("here  there");
        await input.evaluate(el => {
          (el as HTMLTextAreaElement).setSelectionRange(5,6);
          const data = new DataTransfer();
          const canvas = document.createElement("canvas");
          const bytes = Uint8Array.from(atob(canvas.toDataURL().split(",")[1]), c => c.charCodeAt(0));
          data.items.add(new File([bytes], "image.png", {type:"image/png"}));
          el.dispatchEvent(new ClipboardEvent("paste", {clipboardData:data, bubbles:true, cancelable:true}));
        });
        expect(await input.inputValue()).toBe("here 🖼 image.png there");
        await tab.getByRole("button", {name:"Remove image.png"}).click();
        expect(await input.inputValue()).toBe("here there");
        await input.fill("");
      };
      await paste("Prompt");
      await composer.getByRole("button", {name:"Record", exact:true}).click();
      const bar = tab.getByRole("toolbar", { name: "Snapshots" });
      await bar.getByLabel("Window or screen to capture").selectOption("0xfeed");
      expect(await tab.locator(".chat:not(.hidden) .chat-user").count()).toBe(0);
      await paste("Message");
      await bar.getByLabel("Mic").check();
      await tab.clock.install();
      const record = bar.getByRole("button", {name:"Record", exact:true});
      await record.click();
      await tab.getByText("Cancel recording").click();
      await tab.clock.fastForward(1100);
      await record.click();
      await tab.clock.runFor(3200);
      await bar.getByText("Discard recording").waitFor();
      await tab.clock.fastForward(3700000);
      await bar.getByRole("button", {name:/Stop 61:/}).click();
      await tab.locator(".chat:not(.hidden) .chat-assistant", {hasText:"Review my screen recording"}).waitFor();
      expect(await tab.locator(".chat:not(.hidden) .chat-user").count()).toBe(1);
      expect(await tab.locator(".chat:not(.hidden) .chat-user").innerText()).toContain("Microphone signal was too low");
    } finally {
      await tab.close();
      for (const s of await sessions()) {
        if (!existing.has(s.id) && s.title === "Screen recording") await client.call("sessions.settle", {id:s.id});
      }
    }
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
        for (let i = 0; i < d.length; i += 4) if (d[i]! > 200 && d[i + 3]! > 90) n++;
        return n;
      });
    const drag = async (button: "left" | "middle" = "left") => {
      await o.mouse.move(50, 150);
      await o.mouse.down({button});
      await o.mouse.move(200, 150, { steps: 5 });
      await o.mouse.move(350, 160, { steps: 5 });
      await o.mouse.up({button});
    };
    await drag();
    expect(await red()).toBe(0);
    await o.evaluate(() => window.__overlay!({ draw: true, tool: "pen", color: "#ff0000", width: 8 }));
    expect(await o.locator(".frame").isVisible()).toBe(true);
    await drag("middle");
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
    expect(await o.getByText("Stop recording",{exact:true}).isVisible()).toBe(true);
    await o.mouse.move(150,110);
    expect(await o.getByRole("group",{name:"Drawing tools"}).isVisible()).toBe(false);
    await drag();
    expect(await red()).toBeGreaterThan(500);
    await o.clock.fastForward(10001);
    expect(await red()).toBe(0);
    await o.keyboard.press("Control+Alt+r");
    await o.keyboard.press("Escape");
    expect(await o.evaluate(() => (window as unknown as { told: string[] }).told)).toEqual(["ready", "stroke", "tool:temporary", "stroke", "stop", "escape"]);
    await o.close();
  });

  it("extracts bounded markup and computed styles without input values or URL parameters", async () => {
    const site = await browser.newPage();
    try {
      await site.route("http://demo.test/**", route => route.fulfill({ contentType:"text/html", body:
        '<section id="buy" style="padding: 8px"><button data-secret="private" onclick="window.clicked=true">Buy</button><input value="private"><textarea>private</textarea><div contenteditable>private</div><script>window.secret="private"</script></section>' }));
      await site.goto("http://demo.test/items?key=private#private");
      await site.addScriptTag({path:resolve(import.meta.dirname,"../electron/pick.js")});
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
    await page.locator('.session[data-thread-id="'+chat.id+'"]').click();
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
    const dialog=page.getByRole("dialog",{name:/^Annotate http/});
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
    await dialog.getByRole("button",{name:/^Pen /}).click();
    await stroke();
    await dialog.getByRole("button",{name:"Undo"}).click();
    await dialog.getByRole("button",{name:/Cover up/}).click();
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
    await dialog.getByLabel(/Include page URL/).uncheck();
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
    await page.keyboard.press("Control+Shift+Tab");
    await eventually("a session switch cancels the selection", async () =>
      (await ops()).some(o => o.op === "pick" && o.id === previous && !o.on));
    await emit({event:"pick", id:previous, picks:[pick], file:{file:"previous.png",size:70,kind:"image"}});
    await page.locator('.session[data-thread-id="'+chat.id+'"]').click();
    expect(await dialog.count()).toBe(0);
    expect(await box.locator("textarea").inputValue()).toBe("");

    // Shortcuts pressed inside the page come back as events.
    await emit({ event: "key", key: "toggle" });
    await pane.waitFor({ state: "hidden" });
    expect((await ops()).at(-1)?.op).toBe("close");
  });

  it("clones a git repo from the Add project dialog", async () => {
    await page.getByRole("button",{name:"Project display"}).click();
    await page.getByRole("menuitem",{name:"Add project…"}).click();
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
    await page.getByRole("button",{name:"Tasks",exact:true}).first().click();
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
    await second.getByLabel("Agent", {exact:true}).selectOption("fake");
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
    await page.getByRole("button",{name:"List",exact:true}).click();
    await page.locator(".task-list .task-name", {hasText:"Set up API keys"}).waitFor();
    await page.getByRole("button", {name:"Board", exact:true}).click();
    const card = page.getByRole("button", { name: "Task: Set up API keys" });
    await page.getByRole("region", { name: "Review" }).getByRole("button", { name: "Task: Set up API keys" }).waitFor();
    const dataTransfer = await page.evaluateHandle(() => new DataTransfer());
    await card.dispatchEvent("dragstart", { dataTransfer });
    await page.getByRole("region", { name: "Done" }).dispatchEvent("dragover", { dataTransfer });
    await page.getByRole("region", { name: "Done" }).dispatchEvent("drop", { dataTransfer });
    await page.getByRole("region", { name: "Done" }).getByRole("button", { name: "Task: Set up API keys" }).waitFor();
    expect((await client.call("board.get", { ref: task.ref })).status).toBe("done");
    await page.keyboard.press("Escape");
    await page.locator(`[data-thread-id="${sent.subtasks[1].sessionId}"] .thread-ref`,{hasText:task.id}).waitFor();
  });

  it("shows and drives sessions on another machine", async () => {
    if (await page.locator(".task-nav").isVisible()) await page.keyboard.press("Escape");
    const demo = await page.locator(".project-head", { hasText: "demo" }).elementHandle();
    if (!(await odinClient.call("projects.list",{})).some(p=>p.repos[0]?.path===odinRepo)) await odinClient.call("projects.add", { paths: [odinRepo] });
    await page.locator(".project-on", { hasText: "odin" }).waitFor();
    expect(await demo!.evaluate((el) => el.isConnected)).toBe(true);
    await page.locator(".project-name",{hasText:"infra"}).click({button:"right"});
    await page.getByRole("menuitem",{name:"New shell",exact:true}).click();
    const shell = await eventually("a shell on odin", async () => (await odinClient.call("sessions.list", {})).find((s) => s.kind === "shell"));
    expect((await sessions()).some((s) => s.id === shell.id)).toBe(false);
    await eventually("remote shell active",async()=>await page.evaluate(()=>JSON.parse(localStorage.getItem("saturn.tabs")!).active)===shell.id);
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
    if (!(await client.call("hub.settings",{})).enabled) await client.call("hub.configure",{enabled:true,organization:"Test"});
    await client.call("machines.add", {name:"history", url:odinUrl, token:odinToken});
    await eventually("history environment online", async () => (await client.call("hub.environments", {})).some(m => m.name === "history" && m.online));
    await client.call("hub.historySetting", {enabled:true});
    const project = (await odinClient.call("projects.list", {}))[0];
    await odinClient.call("compose.start", {projectId:project.id, agent:"fake", model:"m", view:"chat", prompt:"show the saved message"});
    await eventually("saved copy", async () => (await client.call("hub.history.list", {name:"history"})).length > 0);
    await page.keyboard.press("Control+Shift+S");
    await page.getByLabel("Thread source").selectOption("history");
    await page.getByRole("button", {name:"Read copy of show the saved message"}).click();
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
    await page.keyboard.press("Escape");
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
    await page.keyboard.press("Escape");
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
    await composer.getByLabel("Prompt",{exact:true}).fill("automatically placed chat");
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
    await composer.getByLabel("Prompt",{exact:true}).fill("manually placed chat");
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
    await page.getByRole("button", { name: "Settings", exact:true }).click();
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
    await eventually("removed machine saved", async () => !readFileSync(join(home, "config", "config.toml"), "utf8").includes("loki"));
    expect(existsSync(file)).toBe(false);
    await client.call("app.set", { patch: { chat_width: null, reasoning: null, sync_to: null, sync_auto: null } });
    await odinClient.call("app.set", { patch: { chat_width: null, reasoning: null } });
    await page.keyboard.press("Escape");
  });

  it("opens Skills directly without requiring a wiki", async () => {
    await page.getByRole("button",{name:"Skills",exact:true}).first().click();
    await page.getByLabel("Skills scope").waitFor();
    await page.getByLabel("Find skills").waitFor();
    expect(await page.getByText("Manage all skills").count()).toBe(0);
    expect(await page.getByText("Git remote",{exact:true}).count()).toBe(0);
    expect(await page.locator(".settings-split").count()).toBe(0);
  });

  it("edits wiki pages, AGENTS.md and skills", async () => {
    const wiki = join(root, "wiki");
    await client.call("wiki.setup", { path: wiki });
    await page.getByRole("button",{name:"LLM Wiki",exact:true}).first().click();
    const nav = page.getByRole("navigation", { name: "Wiki" });
    await nav.getByRole("button", { name: "index" }).waitFor();

    await nav.getByRole("button", { name: "New page" }).click();
    await nav.getByRole("textbox", { name: "New page" }).fill("notes/plan");
    await nav.getByRole("textbox", { name: "New page" }).press("Enter");
    const text = page.getByRole("textbox", { name: "Text of notes/plan.md" });
    await page.locator(".document-editor .cm-content").waitFor();
    await text.focus();
    await page.locator(".document-editor .vim-status").getByText("NORMAL").waitFor();
    await page.keyboard.press("Space");
    await page.locator(".document-editor .leader-guide").waitFor();
    await page.keyboard.press("Escape");
    const replace = async (target:typeof text,value:string)=>{
      await target.focus();
      await page.keyboard.type("ggVGc");
      await page.keyboard.insertText(value);
      await page.keyboard.press("Escape");
    };
    await replace(text,"# Plan\n\nShip **it**.\n");
    await text.press("Control+s");
    await eventually("the page on disk", async () => readFileSync(join(wiki, "notes/plan.md"), "utf8").includes("Ship **it**."));
    await page.getByRole("radio", { name: "Preview" }).click();
    await page.locator(".wiki-preview strong", { hasText: "it" }).waitFor();
    await page.getByRole("radio", { name: "Write" }).click();

    writeFileSync(join(wiki, "notes/plan.md"), "edited by an agent\n");
    await replace(text,"mine");
    await page.getByRole("button", { name: "Save", exact: true }).click();
    await page.locator(".toast", { hasText: "changed on disk" }).waitFor();
    expect(readFileSync(join(wiki, "notes/plan.md"), "utf8")).toBe("edited by an agent\n");

    await nav.getByRole("radio", { name: "Skills" }).click();
    await page.getByRole("alertdialog").getByRole("button",{name:"Cancel"}).click();
    expect(await text.innerText()).toBe("mine");
    await nav.getByRole("radio", { name: "Skills" }).click();
    await page.getByRole("button", { name: "Discard" }).click();
    const agents = page.getByRole("textbox", { name: "Text of AGENTS.md" });
    await replace(agents,"Use bun, never npm.\n");
    await page.getByRole("button", { name: "Save", exact: true }).click();
    await nav.getByRole("button", { name: "New skill" }).click();
    await nav.getByRole("textbox", { name: "New skill" }).fill("release");
    await nav.getByRole("textbox", { name: "New skill" }).press("Enter");
    const skill = page.getByRole("textbox", { name: "Text of skills/release/SKILL.md" });
    await replace(skill,"---\nname: release\ndescription: How we cut a release\n---\n\nTag, then push.\n");
    await page.getByRole("button", { name: "Save", exact: true }).click();

    await nav.locator(".wiki-item-sub", { hasText: "How we cut a release" }).waitFor();
    expect(await client.call("wiki.guide", {})).toEqual({
      agents: "Use bun, never npm.\n",
      skills: [{ name: "release", description: "How we cut a release", path: "skills/release/SKILL.md" }],
    });
    expect((await client.call("wiki.skill", { name: "release" })).text).toContain("Tag, then push.");
    await page.getByRole("button",{name:"Skills",exact:true}).first().click();
    const release = page.getByRole("switch",{name:"release",exact:true});
    await release.check();
    await page.getByRole("button",{name:"Edit Wiki skills"}).click();
    await nav.getByRole("button",{name:"New skill"}).waitFor();
    await page.getByRole("button",{name:"New thread",exact:true}).click();
    const sheet=page.getByRole("region",{name:"New thread"});
    await sheet.getByRole("combobox",{name:"Project"}).selectOption({label:"demo"});
    const draft=sheet.getByLabel("Prompt",{exact:true});
    await draft.fill("Use $rel");
    await sheet.getByRole("option",{name:/release.*How we cut/}).waitFor();
    await draft.press("Tab");
    expect(await draft.inputValue()).toBe("Use $release ");
    await draft.fill("");
    await page.keyboard.press("Escape");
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

    await page.getByRole("button",{name:"Hello",exact:true}).first().click();
    await page.getByRole("heading", { name: "Plugin page" }).waitFor();
    await page.keyboard.press("Control+Shift+P");
    const search = page.getByRole("dialog", { name: "Command palette" }).getByLabel("Search");
    await search.fill("Plugin says hi");
    await search.press("Enter");
    await page.locator(".toast", { hasText: "hi from e2e-layout" }).waitFor();

    await page.keyboard.press("Escape");
    await page.getByRole("button",{name:"Session actions"}).click();
    await page.getByText("Open Scratchpad pane",{exact:true}).click();
    const notes=page.getByLabel("Session notes");
    await notes.fill("Keep me");
    await page.keyboard.press("Control+Shift+P");
    await search.fill("Open Scratchpad pane");
    await search.press("Enter");
    expect(await notes.inputValue()).toBe("Keep me");
    await page.getByRole("button",{name:"Hello",exact:true}).first().click();
    await page.keyboard.press("Escape");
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
    expect(await page.getByRole("button",{name:"Hello",exact:true}).first().count()).toBe(0);
    expect(readFileSync(join(home, "config", "config.toml"), "utf8")).toContain("enabled = []");
  });

  it("manages task agents from the sidebar and runs one with memory", async () => {
    expect(await page.getByRole("button",{name:"Bots",exact:true}).count()).toBe(0);
    await page.getByRole("button",{name:"Manage agents",exact:true}).click();
    await page.getByRole("button", { name: "New agent" }).click();
    const form = page.locator(".bot-form");
    await form.getByLabel("Agent type").selectOption("task");
    await form.getByLabel("Name").fill("Release reviewer");
    await form.getByRole("button",{name:"Agent and model"}).click();
    await form.getByRole("group",{name:"Agents"}).getByRole("menuitemradio",{name:"fake",exact:true}).click();
    await form.getByLabel("Other model").fill("m");
    await form.getByLabel("Other model").press("Enter");
    await form.getByLabel("Instructions").fill("Review carefully");
    await form.getByLabel("Private notes").fill("Target Linux");
    await form.getByLabel("Default task").fill("Review the release");
    await form.getByText("Save agent").click();
    const card = page.locator(".bot-card");
    await card.getByText("Edit").waitFor();
    const [bot] = await client.call("bots.list", {});
    await card.getByLabel("Pin Release reviewer to sidebar").click();
    const pin = page.locator(".agent-tile", {hasText:"Release reviewer"});
    await pin.waitFor();
    await card.getByText("Run agent").click();
    await page.locator(".chat-user", {hasText:"Target Linux"}).waitFor();
    const [ran] = await client.call("bots.list", {});
    expect(ran.threads).toHaveLength(1);
    const thread = (await sessions()).find(s => s.id === ran.threads[0])!;
    expect(thread.prompt).toContain("Review carefully");
    expect(thread.access).toBe("ask");
    await page.reload();
    await pin.locator(".dot").waitFor();
    expect(await page.locator(".navlink", {hasText:"Usage"}).count()).toBe(0);
    await page.getByRole("button",{name:"Usage",exact:true}).first().click();
    await pin.locator("button").first().click();
    await page.locator(".chat-user:visible", {hasText:"Target Linux"}).waitFor();
    await pin.getByLabel("Manage Release reviewer").click();
    await page.getByRole("menuitem", {name:"Unpin from sidebar"}).click();
    await pin.waitFor({state:"hidden"});
    await client.call("bots.delete", {id:bot.id});
    expect(await client.call("bots.list", {})).toHaveLength(0);
    await client.call("sessions.archive", {id:thread.id, archived:true});
  });

  it("runs an orchestrator across all sessions instead of in a project", async () => {
    expect(await page.getByRole("button",{name:"Bots",exact:true}).count()).toBe(0);
    await page.getByRole("button",{name:"Manage agents",exact:true}).click();
    await page.getByText("New agent").click();
    const form = page.locator(".bot-form");
    await form.getByLabel("Project").waitFor();
    await form.getByLabel("Agent type").selectOption("orchestrator");
    expect(await form.getByLabel("Project").count()).toBe(0);
    expect(await form.getByLabel("Name").inputValue()).toBe("J.A.R.V.I.S");
    await form.getByRole("button",{name:"Agent and model"}).click();
    await form.getByRole("group",{name:"Agents"}).getByRole("menuitemradio",{name:"fake",exact:true}).click();
    await form.getByLabel("Other model").fill("m");
    await form.getByLabel("Other model").press("Enter");
    if (process.env.SATURN_BOTS_SHOT) await page.screenshot({ path: process.env.SATURN_BOTS_SHOT });
    await form.getByText("Save agent").click();
    const pin = page.locator(".agent-tile", { hasText: "J.A.R.V.I.S" });
    await pin.waitFor();
    const card = page.locator(".bot-card");
    await card.getByText("Orchestrator · All sessions").waitFor();
    await card.getByLabel("Task for J.A.R.V.I.S").fill("What needs me");
    await card.getByText("Run agent").click();
    await page.locator(".chat-user:visible", { hasText: "What needs me" }).waitFor();
    const [bot] = await client.call("bots.list", {});
    expect(bot.projectId).toBe("");
    const thread = (await sessions()).find((s) => s.id === bot.threads[0])!;
    expect((await client.call("projects.list", {})).some((p) => p.id === thread.projectId)).toBe(false);
    expect(await page.locator(".project .srow", { hasText: "J.A.R.V.I.S" }).count()).toBe(0);
    expect(await page.locator(".navlink", {hasText:"Usage"}).count()).toBe(0);
    await page.getByRole("button",{name:"Usage",exact:true}).first().click();
    await pin.locator("button").first().click();
    await page.locator(".chat-user:visible", { hasText: "What needs me" }).waitFor();
    if (process.env.SATURN_BOTS_SHOT) await page.screenshot({ path: process.env.SATURN_BOTS_SHOT.replace(".png", "-run.png") });
    await pin.getByLabel("Manage J.A.R.V.I.S").click();
    await page.getByRole("menuitem", { name: "Unpin from sidebar" }).click();
    await client.call("bots.delete", { id: bot.id });
    await client.call("sessions.archive", { id: thread.id, archived: true });
  });

  it("keeps a second chat and a terminal tab inside one session", async () => {
    const previous = await page.evaluate(()=>JSON.parse(localStorage.getItem("saturn.tabs")!).active);
    await page.locator(".project-name", {hasText:"demo"}).first().click({button:"right"});
    await page.getByText("New shell", {exact:true}).click();
    await eventually("new shell selected",async()=>await page.evaluate(()=>JSON.parse(localStorage.getItem("saturn.tabs")!).active)!==previous);
    await page.locator(".workspace-pane.current .term").waitFor();
    const count = await page.evaluate(()=>JSON.parse(localStorage.getItem("saturn.tabs")!).tabs.length);
    expect((await page.locator(".pane-controls").boundingBox())!.y).toBeLessThan((await page.locator(".pane-grid").boundingBox())!.y);
    const bar = page.getByRole("toolbar", {name:"Session panes"});
    await bar.getByLabel("Add or manage tabs").click();
    await page.getByRole("menuitem", {name:"New chat tab"}).click();
    const form = page.getByRole("region", {name:"New chat tab"});
    const picker = form.getByRole("button", {name:"Agent and model"});
    await picker.click();
    await form.getByRole("group", {name:"Agents"}).getByRole("menuitemradio", {name:"fake",exact:true}).click();
    await form.getByRole("menuitemradio", {name:"fake default"}).click();
    await picker.click();
    await form.getByLabel("Prompt",{exact:true}).fill("additional workspace chat");
    await form.getByRole("button", {name:"Start thread"}).click();
    const chat = page.locator(".workspace-pane.current .chat-assistant", {hasText:"echo: additional workspace chat"});
    await chat.waitFor();
    expect(await page.evaluate(()=>JSON.parse(localStorage.getItem("saturn.tabs")!).tabs.length)).toBe(count);
    expect(await page.locator(".srow", {hasText:"additional workspace chat"}).count()).toBe(0);
    await bar.getByLabel("Add or manage tabs").click();
    await page.getByRole("menuitem", {name:/^New terminal tab/}).click();
    await bar.locator(".pane-chip").nth(2).waitFor();
    expect(await bar.getByLabel("Pane layout").inputValue()).toBe("tabs");
    expect(await page.locator(".workspace-pane:visible").count()).toBe(1);
    await bar.getByText("additional workspace chat",{exact:true}).click();
    await chat.waitFor();
    await page.reload();
    await chat.waitFor();
    expect(await bar.locator(".pane-chip").count()).toBe(3);
    await bar.getByLabel("Pane layout").selectOption("grid");
    expect(await page.locator(".workspace-pane:visible").count()).toBe(3);
    const last = page.locator(".workspace-pane:visible", { has: page.locator(".term") }).last();
    expect((await last.boundingBox())!.width).toBeCloseTo((await page.locator(".pane-grid").boundingBox())!.width, 0);
    await last.locator(".pane-caption").dblclick();
    expect(await page.locator(".workspace-pane:visible").count()).toBe(1);
    await bar.getByRole("button", {name: "Restore"}).click();
    expect(await page.locator(".workspace-pane:visible").count()).toBe(3);
  });

  it("reviews a side chat handoff and appends only selected messages to the main draft", async () => {
    if (await page.locator(".task-nav").isVisible()) await page.keyboard.press("Escape");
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
    await form.getByLabel("Prompt",{exact:true}).fill("Choose the blue theme");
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

  it("copies thread context and opens a read-only side chat", async () => {
    if (await page.locator(".task-nav").isVisible()) await page.keyboard.press("Escape");
    const projectId = (await client.call("projects.list", {})).find(p => p.name === "demo")!.id;
    const source = await client.call("compose.start", {projectId, agent:"fake", model:"", prompt:"violet source", view:"chat"});
    const row = page.locator(".sidebar .session", {hasText:"violet source"}).first();
    await row.click();
    await page.locator(".chat-assistant:visible", {hasText:"echo: violet source"}).waitFor();
    await row.click({button:"right"});
    await page.getByRole("menuitem", {name:"Copy thread"}).click();
    const link = await page.evaluate(() => (window as any).saturnHost.clipboardRead());
    expect(link).toBe("saturn://thread/" + source.id);
    const dest = await client.call("compose.start", {projectId, agent:"fake", model:"", prompt:"green destination", view:"chat"});
    await page.locator(".sidebar .session", {hasText:"green destination"}).first().click();
    await page.locator(".chat-assistant:visible", {hasText:"echo: green destination"}).waitFor();
    const draft = page.locator(".workspace-pane.current .chat-input textarea:visible");
    await draft.fill("Compare " + link);
    await draft.press("Enter");
    await page.getByRole("button", {name:"Include and send"}).click();
    await page.locator(".chat-assistant:visible", {hasText:"Assistant: echo: violet source"}).waitFor();
    await page.getByRole("button", {name:"Open thread · violet source"}).waitFor();
    const reference=page.locator(".chat-assistant:visible .md-thread-link").first();
    await reference.hover();
    await page.locator("#thread-preview",{hasText:"violet source"}).waitFor();
    await reference.click();
    await page.locator(".chat-assistant:visible",{hasText:"echo: violet source"}).first().waitFor();
    await page.locator(".sidebar .session",{hasText:"green destination"}).first().click();
    await draft.press("Control+Alt+a");
    await page.keyboard.press("s");
    await page.getByRole("heading", {name:"New side chat"}).waitFor();
    await page.getByLabel("Prompt", {exact:true}).fill("Discuss only");
    await page.getByRole("button", {name:"Start thread"}).click();
    await page.locator(".chat-assistant:visible", {hasText:"echo: Discuss only"}).waitFor();
    const side = (await sessions()).find(s => s.title.startsWith("Discuss only"))!;
    // The workspace prefix requires focus inside the newly opened side chat.
    await draft.press("Control+Alt+a");
    await page.keyboard.press("p");
    const toolbar = page.getByRole("toolbar", {name:"Snapshots"});
    await toolbar.getByLabel("Window or screen to capture").selectOption("0xfeed");
    await toolbar.getByRole("button", {name:"Screenshot",exact:true}).click();
    const review = page.getByRole("dialog", {name:"Annotate screenshot"});
    await review.getByPlaceholder("Add an overall note for the agent…").fill("Side chat screenshot");
    await review.getByRole("button", {name:"Add to draft"}).click();
    await page.locator(".chat-input:visible .img-thumb img").waitFor();
    await toolbar.getByRole("button", {name:"Close Snapshots"}).click();
    expect(side.access).toBe("readonly");
    const prefix = async (keys:string) => {
      // focusPane moves keyboard focus on the next animation frame. A visible pane alone
      // cannot receive the next workspace shortcut yet.
      await page.locator(".workspace-pane.current:focus-within").waitFor();
      await page.keyboard.press("Control+Alt+a");
      for (const key of keys) await page.keyboard.press(key);
    };
    await draft.focus();
    // Side chats share the first window. Open the editor separately, then split it into that window.
    await prefix("e");
    await page.locator(".file-browser:visible").waitFor();
    expect(await page.locator(".workspace-pane:visible").count()).toBe(1);
    await prefix("1");
    await page.locator(".workspace-pane.current .chat-assistant:visible", {hasText:"echo: green destination"}).waitFor();
    await page.locator(".chat-assistant:visible", {hasText:"echo: Discuss only"}).waitFor();
    expect(await page.locator(".workspace-pane:visible").count()).toBe(2);
    await prefix("2");
    await page.locator(".file-browser:visible").waitFor();
    await prefix("1");
    await prefix("ve");
    await page.locator(".file-browser:visible").waitFor();
    expect(await page.locator(".workspace-pane:visible").count()).toBe(3);
    if (process.env.SATURN_TEST_VIEWS) {
      const shot = async (name:string) => page.screenshot({path:join(process.env.SATURN_TEST_VIEWS!,name+".png")});
      await shot("split");
      await page.getByRole("button",{name:"Tasks",exact:true}).first().click();
      await page.locator(".task-nav").waitFor();
      await shot("tasks");
      await page.keyboard.press("Escape");
      await page.keyboard.press("Control+Alt+u");
      await page.waitForTimeout(500);
      await shot("usage");
      await client.call("wiki.setup",{path:join(root,"wiki")});
      await page.getByRole("button",{name:"LLM Wiki",exact:true}).first().click();
      await page.locator(".wiki-status").waitFor();
      await shot("wiki");
    }
    for (const id of [side.id, dest.id, source.id]) await client.call("sessions.archive", {id,archived:true});
  });

  it("offers Persistent only for a supported Codex model", async () => {
    await page.getByRole("button",{name:"New thread",exact:true}).click();
    const sheet=page.getByRole("region",{name:"New thread"});
    const picker=sheet.getByRole("button",{name:"Agent and model"});
    await picker.click();
    await sheet.getByRole("group",{name:"Agents"}).getByRole("menuitemradio",{name:"codex",exact:true}).click();
    await sheet.getByRole("menuitemradio",{name:"codex gpt-6.3-astra",exact:true}).click();
    const persistent=sheet.getByRole("menuitemradio",{name:"Persistent",exact:true});
    await persistent.click();
    expect(await picker.innerText()).toContain("Persistent");
    await sheet.getByRole("menuitemradio",{name:"codex gpt-6.2-sol",exact:true}).click();
    await persistent.waitFor({state:"detached"});
    expect(await picker.innerText()).not.toContain("Persistent");
    await picker.click();
    await page.keyboard.press("Escape");
  });

  it("reads a pull request and opens its exact revision and line in the editor", async () => {
    const project = join(root,"review-demo");
    const bare = join(root,"review-demo.git");
    mkdirSync(join(project,"src"),{recursive:true});
    const git=(...args:string[])=>execFileSync("git",args,{cwd:project,encoding:"utf8"}).trim();
    git("init","-q","-b","main");
    const file=join(project,"src/cache.ts");
    writeFileSync(file,"export const size = 8;\n");
    git("add",".");
    git("-c","user.name=t","-c","user.email=t@t","commit","-qm","init");
    git("checkout","-qb","cache");
    writeFileSync(file,"export const size = 8;\nexport const cache = new Map();\n");
    writeFileSync(join(project,"src/options.ts"),"export const enabled = true;\n");
    for (let i=0;i<300;i++) writeFileSync(join(project,"z"+i+".txt"),"extra file");
    git("add",".");
    git("-c","user.name=t","-c","user.email=t@t","commit","-qam","Add cache");
    const sha=git("rev-parse","HEAD");
    const patch=git("diff","main...HEAD");
    git("checkout","-q","main");
    git("clone","-q","--bare",".",bare);
    const requested=new Set(["lee"]);
    const mutations:string[]=[];
    const forge=Bun.serve({hostname:"127.0.0.1",port:0,async fetch(req){
      const {pathname,search,origin}=new URL(req.url);
      const path=pathname.slice("/api/v1".length);
      const pr="/repos/o/demo/pulls/7";
      if(path===pr+".diff")return new Response(patch);
      if(path===pr+"/requested_reviewers"){
        const body=await req.json() as {reviewers?:string[]};
        for(const user of body.reviewers??[]){
          mutations.push(req.method+" "+user);
          if(req.method==="POST")requested.add(user);else requested.delete(user);
        }
        return new Response(null,{status:204});
      }
      const routes:Record<string,unknown>={
        "/user":{login:"me"},
        "/user/repos":[{full_name:"o/demo",html_url:origin+"/o/demo",clone_url:origin+"/o/demo.git",updated_at:"2026-11-24T00:00:00Z",default_branch:"main"}],
        "/repos/issues/search":search.includes("review_requested=true")?[{number:7,title:"Speed up cache",html_url:origin+"/o/demo/pulls/7",user:{login:"ann"},updated_at:"2026-11-24T00:00:00Z",labels:[],repository:{full_name:"o/demo"},pull_request:{}}]:[],
        "/repos/o/demo/collaborators":[{login:"ann"},{login:"bo",full_name:"Bo Jensen"},{login:"lee"}],
        "/repos/o/demo/teams":[{name:"infra"}],
        [pr]:{requested_reviewers:[...requested].map(login=>({login})),body:"## Motivation\n\nReuse **cached data** for lookups.",head:{ref:"cache",sha,repo:{full_name:"o/demo"}},base:{ref:"main"},additions:1,deletions:0},
        [pr+"/reviews"]:[{id:12,state:"COMMENTED",user:{login:"amy"},comments_count:1}],
        [pr+"/reviews/12/comments"]:[{body:"Could this grow?",path:"src/cache.ts",new_position:2,user:{login:"amy"}}],
        [pr+"/commits"]:[{sha,commit:{message:"Add cache",author:{name:"ann"}}}],
      };
      return Response.json(path.endsWith("/status")?{state:"success",total_count:1}:routes[path]??[]);
    }});
    const config=join(home,"config","config.toml");
    const before=readFileSync(config,"utf8");
    try{
      const url="http://127.0.0.1:"+forge.port;
      git("remote","add","origin",url+"/o/demo.git");
      git("config","url."+bare+".insteadOf",url+"/o/demo.git");
      await client.call("projects.add",{paths:[project]});
      writeFileSync(config,before+'\n[forge.fixture]\nkind="forgejo"\nurl="'+url+'"\ntoken_env="SATURN_E2E_FORGE"\n');
      await client.call("forge.get",{refresh:true});
      await page.getByRole("button",{name:"Code review",exact:true}).first().click();
      const review=page.locator(".review-detail");
      const section=(name:RegExp)=>review.locator(".review-tabs").getByRole("button",{name});
      const shot=async(name:string)=>{if(process.env.SATURN_TEST_VIEWS)await page.screenshot({path:join(process.env.SATURN_TEST_VIEWS,name+".png")})};
      await review.locator("strong",{hasText:"cached data"}).waitFor();
      await shot("review");
      await page.keyboard.press("Space");
      await review.locator(".leader-guide").waitFor();
      await page.keyboard.press("r");
      const people=page.getByRole("dialog",{name:"Reviewers"});
      await people.getByRole("checkbox",{name:"@bo"}).check();
      expect(await people.getByRole("checkbox",{name:"@ann"}).count()).toBe(0);
      await people.getByRole("checkbox",{name:"@lee"}).uncheck();
      await shot("people");
      expect(mutations).toEqual([]);
      await people.getByRole("button",{name:"Save reviewers"}).click();
      await review.getByRole("button",{name:"@bo"}).waitFor();
      expect(mutations).toEqual(["POST bo","DELETE lee"]);
      await section(/^Timeline/).click();
      await review.getByText("Could this grow?").waitFor();
      await section(/^Commits/).click();
      await review.getByText("Add cache").waitFor();
      await section(/^Code$/).click();
      await review.getByText("+export const cache = new Map();",{exact:true}).waitFor();
      await review.locator(".diff-note",{hasText:"Could this grow?"}).waitFor();
      const split=review.getByRole("button",{name:"Split diff"});
      await split.click();
      await review.locator(".diff-pair").getByRole("button",{name:"Open line 2"}).waitFor();
      await split.click();
      await review.locator(".review-diff").focus();
      await page.keyboard.type(" r");
      await people.getByRole("checkbox",{name:"Team · infra"}).check();
      await people.getByRole("button",{name:"Cancel"}).click();
      expect(mutations).toEqual(["POST bo","DELETE lee"]);
      await review.locator(".review-diff").focus();
      await page.keyboard.press("J");
      await review.getByText("+export const enabled = true;",{exact:true}).waitFor();
      await page.keyboard.press("K");
      await review.getByText("+export const cache = new Map();",{exact:true}).waitFor();
      await page.keyboard.type("gg");
      await review.locator(".vim-line[data-kind=meta]").waitFor();
      await page.keyboard.press("G");
      await review.locator(".vim-line[data-kind=add]").waitFor();
      await page.keyboard.press("k");
      await review.locator(".vim-line[data-kind=context]").waitFor();
      await page.keyboard.press("j");
      await page.keyboard.press("Space");
      await review.locator(".leader-guide").getByText("Toggle viewed").waitFor();
      await page.keyboard.press("v");
      expect(await review.getByLabel("Viewed").isChecked()).toBe(true);
      await shot("code");
      await review.getByRole("button",{name:"Open in Saturn"}).click();
      const editor=page.getByRole("region",{name:"Session editor"});
      await editor.getByText("1 viewed").waitFor();
      await editor.getByText("302 files").waitFor();
      await editor.getByText("+export const cache = new Map();",{exact:true}).waitFor();
      await editor.locator(".review-diff").focus();
      await page.keyboard.press("G");
      await editor.locator(".vim-line[data-kind=add]").waitFor();
      await page.keyboard.press("Enter");
      await editor.getByText("src/cache.ts · 2:1").waitFor();
      await editor.getByRole("treeitem",{name:"cache.ts"}).waitFor();
      await shot("review-editor");
      expect(git("branch","--show-current")).toBe("main");
      expect(readFileSync(file,"utf8")).not.toContain("new Map");
      await editor.getByRole("button",{name:"PR #7"}).click();
      await editor.getByRole("button",{name:"Code review"}).click();
      await review.locator("strong",{hasText:"cached data"}).waitFor();
      await section(/^Timeline/).click();
      await review.getByRole("button",{name:"src/cache.ts:2"}).click();
      await editor.getByText("src/cache.ts · 2:1").waitFor();
      expect((await sessions()).filter(s=>s.title.startsWith("Review #7"))).toHaveLength(1);
    }finally{
      forge.stop(true);
      writeFileSync(config,before);
    }
  });

  it("reconnects when saturnd restarts", async () => {
    client.close();
    daemon.kill("SIGTERM");
    await daemon.exited;
    await page.getByText("Lost connection to saturnd. Retrying…").waitFor();
    await startDaemon(port);
    client = new SaturnClient(`ws://127.0.0.1:${port}`, readToken(home), false);
    await client.connect();
    await page.locator(".machine-here .conn-open").waitFor({ timeout: 20_000 });
    await page.getByText("Lost connection to saturnd").waitFor({ state: "hidden" });
  });
});

it("promotes a side chat from the sidebar with history and draft intact", async () => {
  const project = (await client.call("projects.list", {})).find(p=>p.name==="demo")!;
  const parent = await client.call("compose.start",{projectId:project.id,agent:"fake",model:"m",view:"chat",prompt:"Promotion parent"});
  const sub = await client.call("tasks.start",{parent:parent.id,agent:"fake",model:"m",prompt:"Check promotion"});
  await client.call("tasks.get",{id:sub.id,wait:5});
  const row = page.locator(".srow",{hasText:"Promotion parent"}).first();
  await row.locator(".session").click();
  await page.getByRole("toolbar",{name:"Session panes"}).getByLabel("Add or manage tabs").click();
  await page.getByRole("menuitem",{name:"New side chat"}).click();
  const form = page.getByRole("region",{name:"New side chat"});
  await form.getByLabel("Prompt",{exact:true}).fill("Promotion child");
  await form.getByRole("button",{name:"Start thread"}).click();
  const current = page.locator(".workspace-pane.current");
  await current.locator(".chat-assistant",{hasText:"echo: Promotion child"}).waitFor();
  await current.getByLabel("Message",{exact:true}).fill("Carry this draft");
  const before = (await sessions()).map(s=>s.id).sort();
  await row.getByLabel("Subagents and side chats").click();
  await page.locator(".child-threads button",{hasText:"Check promotion"}).waitFor();
  expect(await page.locator(".child-threads button").first().innerText()).toContain("Promotion child");
  await page.locator(".child-threads button",{hasText:"Promotion child"}).click({button:"right"});
  await page.getByRole("menuitem",{name:"Move to Threads",exact:true}).click();
  await page.locator(".srow",{hasText:"Promotion child"}).first().waitFor();
  await current.locator(".chat-assistant",{hasText:"echo: Promotion child"}).waitFor();
  await eventually("preserved draft",async()=>await current.getByLabel("Message",{exact:true}).inputValue()==="Carry this draft");
  expect((await sessions()).map(s=>s.id).sort()).toEqual(before);
});

it("keeps a persistent agent tile and reuses the same chat", async () => {
  await page.getByRole("button",{name:"Add agent",exact:true}).click();
  const form = page.locator(".bot-form");
  await form.getByLabel("Name",{exact:true}).fill("Guide");
  await form.getByLabel("Job",{exact:true}).fill("Keep track of reviews");
  await form.getByRole("button",{name:"Agent and model"}).click();
  await form.getByRole("group",{name:"Agents"}).getByRole("menuitemradio",{name:"fake",exact:true}).click();
  await form.getByLabel("Other model").fill("m");
  await form.getByLabel("Other model").press("Enter");
  await form.getByLabel("Default task").fill("Review daily");
  await form.getByLabel("Schedule").selectOption("24");
  await form.getByRole("button",{name:"Add agent"}).click();
  const tile = page.locator(".agent-tile",{hasText:"Guide"});
  await tile.locator(".dot").waitFor();
  await page.locator(".chat-assistant",{hasText:"NOTES.md"}).last().waitFor();
  const bot = (await client.call("bots.list",{})).find(b=>b.name==="Guide")!;
  expect(bot.nextRun).toBeGreaterThan(Date.now());
  expect(readFileSync(join(home,"data","agents",bot.id,"NOTES.md"),"utf8")).toContain("Keep track of reviews");
  const next = await client.call("bots.run",{id:bot.id,task:"Check reviews"});
  expect(next.id).toBe(bot.threads[0]);
  await page.reload();
  await tile.locator("button").first().click();
  await page.locator(".chat-user",{hasText:"Check reviews"}).last().waitFor();
  await tile.click({button:"right"});
  await page.getByRole("menuitem",{name:"Edit agent…"}).click();
  expect(await form.getByLabel("Job",{exact:true}).inputValue()).toBe("Keep track of reviews");
  await form.getByLabel("Schedule").selectOption("0");
  await form.getByRole("button",{name:"Save agent"}).click();
  await form.waitFor({state:"detached"});
  expect((await client.call("bots.list",{})).find(b=>b.id===bot.id)?.nextRun).toBeNull();
  await client.call("bots.delete",{id:bot.id});
});

it("applies project skill switches and starts newly discovered skills disabled", async () => {
  const project = (await client.call("projects.list", {})).find(p=>p.name==="demo")!;
  const create = (name:string)=>{
    const dir=join(repo,".agents","skills",name);
    mkdirSync(dir,{recursive:true});
    writeFileSync(join(dir,"SKILL.md"),"---\nname: "+name+"\ndescription: Demo skill\n---\n");
  };
  create("sample-saturn");
  const sample=(await client.call("skills.list",{})).skills.find(s=>s.name==="sample-saturn")!;
  const doc = await client.call("skills.document",{path:sample.path});
  const update = {path:sample.path,revision:doc.revision,text:doc.text+"Updated skill"};
  await client.call("skills.document",update);
  expect(readFileSync(sample.path,"utf8")).toBe(update.text);
  await expect(client.call("skills.document",update)).rejects.toThrow("changed on disk");
  await client.call("skills.list",{paths:[sample.path],enabled:true});
  await page.getByRole("button",{name:"Settings",exact:true}).click();
  await page.getByRole("navigation",{name:"Settings"}).getByRole("button",{name:"Skills"}).click();
  const panel=page.locator(".skills-panel");
  await panel.getByLabel("Skills scope").selectOption(project.id);
  const toggle=panel.getByRole("switch",{name:"sample-saturn"});
  await toggle.waitFor();
  expect(await toggle.isChecked()).toBe(true);
  await toggle.click();
  await eventually("skill off",async()=>!(await client.call("skills.list",{projectId:project.id})).skills.find(s=>s.name==="sample-saturn")?.enabled);
  expect((await client.call("skills.list",{})).skills.find(s=>s.name==="sample-saturn")?.enabled).toBe(true);
  create("another-saturn");
  await panel.getByText("Refresh").click();
  const added=panel.getByRole("switch",{name:"another-saturn"});
  await added.waitFor();
  expect(await added.isChecked()).toBe(false);
});

it("Tasks and Docs follow Saturn themes and recognize the old Planet preference", async () => {
  const previous = await client.call("app.get",{});
  try {
    await client.call("app.set",{patch:{theme_preset:"ocean",appearance:"dark"}});
    await page.getByRole("button",{name:"Tasks",exact:true}).first().click();
    await page.locator('.task-space').waitFor();
    for (const selector of [".task-nav",".task-space"]) {
      expect(await page.locator(selector).evaluate(el=>getComputedStyle(el).getPropertyValue("--space").trim())).toBe("#4cc2ff");
    }
    await page.locator(".task-nav").getByRole("button",{name:"Docs",exact:true}).click();
    expect(await page.locator(".docs").evaluate(el=>getComputedStyle(el).backgroundColor)).toBe("rgb(13, 18, 25)");
    await client.call("app.set",{patch:{theme_preset:"better-t3-planet"}});
    await page.locator('[data-theme-preset="saturn-planet"] .docs').waitFor();
    expect(await page.locator(".docs").evaluate(el=>getComputedStyle(el).backgroundColor)).toBe("rgba(0, 0, 0, 0)");
    expect(await page.locator(".main").evaluate(el=>getComputedStyle(el,"::before").backgroundImage)).toContain("url(");
  } finally {
    await client.call("app.set",{patch:{theme_preset:previous.theme_preset??null,appearance:previous.appearance??null}});
  }
});
