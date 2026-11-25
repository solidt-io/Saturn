import { afterAll, beforeAll, describe, expect, it } from "vitest";
import { execFileSync } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { SaturnClient } from "@saturn/protocol/client";
import type { Project, TestRun } from "@saturn/protocol";
import { paths } from "../src/paths.ts";
import { startDaemon } from "../src/server.ts";
import type { Daemon } from "../src/server.ts";
import { readToken } from "../src/token.ts";

const root = mkdtempSync(join(tmpdir(), "saturn-it-"));
const repo = join(root, "demo");
let daemon: Daemon;
let client: SaturnClient;
let project: Project;

function sh(cwd: string, ...args: string[]): void {
  execFileSync("git", args, { cwd, stdio: "ignore" });
}

beforeAll(async () => {
  process.env.SATURN_HOME = join(root, "home");
  const p = paths();
  for (const d of [p.config, p.state, p.data]) mkdirSync(d, { recursive: true });
  writeFileSync(join(p.config, "config.toml"), `[daemon]\nshell = "/bin/sh"\nname = "it"\n\n[agents.echo]\nrun = "echo agent: {prompt}"\n\n[settle]\nrun = "head -c 33"\n`);

  mkdirSync(join(repo, "src"), { recursive: true });
  writeFileSync(join(repo, "src/a.js"), "export const x = 1;\n");
  writeFileSync(
    join(repo, "saturn.toml"),
    `setup = ["touch .setup-ran"]\n\n[commands]\nhello = "echo hello"\n\n[tests.unit]\nrun = "echo 'src/a.js:1: boom'; echo 'Tests:       1 failed, 2 passed, 3 total'; exit 1"\n`,
  );
  sh(repo, "init", "-q", "-b", "main");
  sh(repo, "add", "-A");
  sh(repo, "-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm", "init");

  daemon = await startDaemon(p, "127.0.0.1", 0);
  client = new SaturnClient(`ws://127.0.0.1:${daemon.port}`, readToken(p), false);
  await client.connect();
  project = await client.call("projects.add", { paths: [repo], name: "demo" });
});

afterAll(async () => {
  client?.close();
  await daemon?.close();
  rmSync(root, { recursive: true, force: true });
});

describe("saturnd", () => {
  it("rejects a wrong token", async () => {
    const bad = new SaturnClient(`ws://127.0.0.1:${daemon.port}`, "nope", false);
    await expect(bad.connect()).rejects.toThrow();
    bad.close();
  });

  it("answers hello", async () => {
    const h = await client.call("hello", {});
    expect(h.machine).toBe("it");
  });

  it("runs a shell and streams output to attached clients", async () => {
    const s = await client.call("sessions.create", { projectId: project.id, kind: "shell" });
    expect(s.cwd).toBe(repo);
    let out = "";
    const seen = new Promise<void>((resolve) => {
      client.on("pty.data", ({ id, data }) => {
        if (id !== s.id) return;
        out += data;
        if (out.includes("sum=42")) resolve();
      });
    });
    await client.call("pty.attach", { id: s.id, cols: 80, rows: 24 });
    await client.call("pty.input", { id: s.id, data: "echo sum=$((40+2))\n" });
    await seen;
    await client.call("sessions.kill", { id: s.id });
  });

  it("starts an agent with the prompt as one argument", async () => {
    const s = await client.call("compose.start", { projectId: project.id, agent: "echo", model: "", prompt: `fix "it"; now` });
    expect(s.kind).toBe("agent");
    expect(s.title).toContain("fix");
    await new Promise((r) => setTimeout(r, 400));
    const { scrollback } = await client.call("pty.attach", { id: s.id, cols: 80, rows: 24 });
    expect(scrollback).toContain(`agent: fix "it"; now`);
  });

  it("runs tests and reports file:line", async () => {
    const s = await client.call("sessions.create", { projectId: project.id, kind: "shell" });
    const done = new Promise<TestRun>((resolve) => {
      client.on("test.changed", (r) => {
        if (r.sessionId === s.id && r.status !== "running") resolve(r);
      });
    });
    const started = await client.call("tests.run", { sessionId: s.id, name: "unit" });
    expect(started.status).toBe("running");
    const r = await done;
    expect(r).toMatchObject({ status: "failed", passed: 2, failed: 1 });
    expect(r.failures[0]).toMatchObject({ file: "src/a.js", line: 1 });
    const list = await client.call("tests.list", { sessionId: s.id });
    expect(list[0].id).toBe(r.id);
  });

  it("puts a new branch in a hidden worktree and runs setup there", async () => {
    const s = await client.call("sessions.create", { projectId: project.id, kind: "shell", branch: "feat/x" });
    expect(s.branch).toBe("feat/x");
    expect(s.cwd.startsWith(join(root, "home", "data", "worktrees"))).toBe(true);
    expect(readFileSync(join(s.cwd, ".git"), "utf8")).toContain("gitdir:");
    for (let i = 0; i < 40 && !existsSync(join(s.cwd, ".setup-ran")); i++) await new Promise((r) => setTimeout(r, 100));
    expect(existsSync(join(s.cwd, ".setup-ran"))).toBe(true);
    const again = await client.call("sessions.create", { projectId: project.id, kind: "shell", branch: "feat/x" });
    expect(again.cwd).toBe(s.cwd);
  });

  it("renames, archives and lists sessions", async () => {
    const s = await client.call("sessions.create", { projectId: project.id, kind: "shell" });
    await client.call("sessions.rename", { id: s.id, title: "mine" });
    await client.call("sessions.archive", { id: s.id, archived: true });
    const live = await client.call("sessions.list", {});
    const archived = await client.call("sessions.list", { archived: true });
    expect(live.some((x) => x.id === s.id)).toBe(false);
    expect(archived.find((x) => x.id === s.id)?.title).toBe("mine");
  });

  it("sets up a wiki as a git repo and commits on sync", async () => {
    const dir = join(root, "wiki");
    const w = await client.call("wiki.setup", { path: dir, syncAt: "03:30", maintainerRun: "echo {prompt}", maintainerAt: "03:00" });
    expect(w).toMatchObject({ path: dir, exists: true, sync: { at: "03:30" }, maintainer: { run: "echo {prompt}", at: "03:00" } });
    expect(existsSync(join(dir, ".git"))).toBe(true);
    const synced = await client.call("wiki.sync", {});
    expect(synced.sync.lastResult).toBe("committed");
    const projects = await client.call("projects.list", {});
    expect(projects.some((p) => p.id === "wiki")).toBe(true);
    const cfg = readFileSync(join(paths().config, "config.toml"), "utf8");
    expect(cfg).toContain("03:30");
    expect(cfg).toContain("[agents.echo]");
  });

  it("settles a session into the project wiki and finds it again", async () => {
    const s = await client.call("compose.start", { projectId: project.id, agent: "echo", model: "", prompt: "tune the zebra cache" });
    await new Promise((r) => setTimeout(r, 300));
    const dry = await client.call("sessions.settle", { id: s.id, dryRun: true });
    expect(dry.path).toBe(join(root, "wiki", "projects", "demo", "sessions", `${new Date().toISOString().slice(0, 10)}-tune-the-zebra-cache.md`));
    expect(dry.summarizer).toBe("head -c 33");
    expect(existsSync(dry.path)).toBe(false);
    const done = new Promise<{ summarized: boolean }>((resolve) => {
      client.on("session.settled", (e) => {
        if (e.id === s.id) resolve(e);
      });
    });
    const r = await client.call("sessions.settle", { id: s.id, notes: "Picked LRU." });
    expect(r.session).toMatchObject({ archived: true, summaryPath: dry.path });
    expect(r.session.settledAt).toBeGreaterThan(0);
    expect((await done).summarized).toBe(true);
    const md = readFileSync(dry.path, "utf8");
    expect(md).toContain("Picked LRU.\n\nYou are closing a finished coding");
    expect(md).toContain("agent: tune the zebra cache");
    const hits = await client.call("sessions.search", { query: "zebra" });
    expect(hits.map((h) => h.session.id)).toEqual([s.id]);
    const byBody = await client.call("sessions.search", { query: "closing finished" });
    expect(byBody.map((h) => h.session.id)).toContain(s.id);
  });
});
