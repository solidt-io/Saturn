import { Database } from "bun:sqlite";
import { expect, test } from "bun:test";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { SaturnClient } from "@saturn/protocol/client";
import { readToken, spawnDaemon } from "./saturnd.ts";
import { useTestSockets } from "./sockets.ts";

useTestSockets();

const PNG = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";

interface Fixture {
  id: string;
  driver: string;
  ref?: string;
  settled?: boolean;
  parent?: string;
  worktree?: string;
}

function t3(file: string, root: string, threads: Fixture[]): void {
  const db = new Database(file);
  db.run("create table projection_projects (project_id text, title text, workspace_root text)");
  db.run("create table orchestration_v2_projection_threads (thread_id text, created_at text, payload_json text)");
  db.run("create table orchestration_v2_projection_provider_threads (provider_thread_id text, payload_json text)");
  db.run("create table orchestration_v2_projection_messages (message_id text, thread_id text, created_at text, payload_json text)");
  db.run("insert into projection_projects values ('p', 'Shop', ?)", [root]);
  const at = "2026-11-10T10:00:00.000Z";
  for (const t of threads) {
    const payload = {
      id: t.id,
      projectId: "p",
      title: `Thread ${t.id}`,
      modelSelection: { instanceId: t.driver, model: "m", options: [{ id: "effort", value: "high" }] },
      runtimeMode: "full-access",
      branch: "main",
      worktreePath: t.worktree ?? null,
      activeProviderThreadId: `run-${t.id}`,
      lineage: { parentThreadId: t.parent ?? null, relationshipToParent: t.parent ? "subagent" : null },
      createdAt: at,
      updatedAt: at,
      settledOverride: t.settled ? "settled" : null,
      settledAt: t.settled ? at : null,
      unsettledAt: null,
      archivedAt: null,
      deletedAt: null,
    };
    db.run("insert into orchestration_v2_projection_threads values (?, ?, ?)", [t.id, at, JSON.stringify(payload)]);
    db.run("insert into orchestration_v2_projection_provider_threads values (?, ?)", [
      `run-${t.id}`,
      JSON.stringify({ driver: t.driver, nativeThreadRef: { nativeId: t.ref ?? `gone-${t.id}` } }),
    ]);
    for (const [role, text] of [["user", `ask ${t.id}`], ["assistant", `papaya ${t.id}`]]) {
      const m = { id: `${t.id}-${role}`, role, text, attachments: role === "user" && t.id === "other" ? [{ type: "image", id: "pic1", name: "a.png" }, { type: "image", id: "lost1", name: "b.png" }] : [] };
      db.run("insert into orchestration_v2_projection_messages values (?, ?, ?, ?)", [m.id, t.id, at, JSON.stringify(m)]);
    }
  }
  db.close();
}

test("T3 threads come over once, with their history, and T3's data is left alone", async () => {
  const root = mkdtempSync(join(tmpdir(), "saturn-import-"));
  const old = { SATURN_HOME: process.env.SATURN_HOME, CLAUDE_CONFIG_DIR: process.env.CLAUDE_CONFIG_DIR };
  process.env.SATURN_HOME = join(root, "home");
  process.env.CLAUDE_CONFIG_DIR = join(root, "claude");
  const repo = join(root, "shop");
  const log = join(root, "claude", "projects", "x");
  for (const d of [repo, log, join(root, "home", "config")]) mkdirSync(d, { recursive: true });
  writeFileSync(join(log, "ref-1.jsonl"), JSON.stringify({ type: "user", uuid: "u1", message: { role: "user", content: "from claude's own file" } }) + "\n");
  const fake = join(import.meta.dirname, "fake-claude.mjs");
  writeFileSync(join(root, "home", "config", "config.toml"), `[agents.claude]\nrun = "${fake} --model {model} {prompt}"\nchat = "claude"\n`);
  const path = join(root, "statev2.sqlite");
  t3(path, repo, [
    { id: "live", driver: "claudeAgent", ref: "ref-1" },
    { id: "done", driver: "claudeAgent", settled: true, worktree: join(root, "removed") },
    { id: "lost", driver: "claudeAgent" },
    { id: "other", driver: "antigravity", settled: true },
    { id: "child", driver: "claudeAgent", parent: "live" },
  ]);
  mkdirSync(join(root, "attachments"));
  writeFileSync(join(root, "attachments", "pic1.png"), Buffer.from(PNG, "base64"));
  const before = readFileSync(path);
  const daemon = await spawnDaemon();
  const client = new SaturnClient("ws://127.0.0.1:" + daemon.port, readToken(join(root, "home")), false);
  try {
    await client.connect();
    const plan = await client.call("import.t3", { path, dryRun: true });
    expect(plan.threads.map((t) => [t.id, t.settled, t.resumes])).toEqual([
      ["t3-live", false, true],
      ["t3-done", true, false],
      ["t3-lost", false, false],
      ["t3-other", true, false],
    ]);
    expect(await client.call("projects.list", {})).toEqual([]);

    const done = await client.call("import.t3", { path });
    expect(done.projects.map((p) => p.name)).toEqual(["Shop"]);
    const [project] = await client.call("projects.list", {});
    const open = await client.call("sessions.list", {});
    expect(open.map((s) => s.id).sort()).toEqual(["t3-live", "t3-lost"]);
    expect(open.find((s) => s.id === "t3-live")).toMatchObject({
      projectId: project.id,
      cwd: repo,
      ref: "ref-1",
      agent: "claude",
      driver: "claude",
      effort: "high",
      access: "full",
      view: "chat",
      title: "Thread live",
      createdAt: Date.parse("2026-11-10T10:00:00.000Z"),
    });
    const texts = async (id: string) =>
      (await client.call("chat.get", { id })).items.flatMap((i) => (i.kind === "user" || i.kind === "assistant" ? [i.text] : []));
    expect(await texts("t3-live")).toEqual(["from claude's own file"]);
    expect(await texts("t3-other")).toEqual(["ask other\n\n[attached: b.png]", "papaya other"]);
    const asked = (await client.call("chat.get", { id: "t3-other" })).items.find((i) => i.kind === "user")!;
    expect(asked.images).toHaveLength(1);
    expect(await client.call("images.get", { id: asked.images![0] })).toEqual({ mediaType: "image/png", data: PNG });

    const hits = await client.call("sessions.search", { query: "papaya", settledOnly: true });
    expect(hits.map((h) => h.session.id).sort()).toEqual(["t3-done", "t3-other"]);
    const settled = hits.find((h) => h.session.id === "t3-done")!.session;
    expect(settled.cwd).toBe(repo);
    expect(readFileSync(settled.summaryPath!, "utf8")).toContain("papaya done");

    await client.call("chat.send", { id: "t3-lost", text: "go on" });
    await client.call("chat.send", { id: "t3-lost", text: "and more" });
    const sent = await texts("t3-lost");
    expect(sent.slice(0, 2)).toEqual(["ask lost", "papaya lost"]);
    expect(sent.filter((t) => t.startsWith("go on") || t.startsWith("and more"))).toEqual([expect.stringContaining("read it first"), "and more"]);
    expect(sent.find((t) => t.startsWith("go on"))).toContain(join(root, "home", "data", "imported", "t3"));

    const moved = await client.call("sessions.archive", { id: "t3-other", archived: false });
    expect(moved.driver).toBeNull();
    await client.call("chat.switch", { id: "t3-other", agent: "claude" });
    expect((await texts("t3-other")).some((t) => t.includes("papaya other"))).toBe(true);

    const again = await client.call("import.t3", { path });
    expect(again).toMatchObject({ projects: [], threads: [], existing: 4 });
    expect(readFileSync(path).equals(before)).toBe(true);
    await expect(client.call("import.t3", { path: join(root, "nope") })).rejects.toThrow("cannot open");
  } finally {
    client.close();
    await daemon.close();
    for (const [k, v] of Object.entries(old))
      if (v === undefined) delete process.env[k];
      else process.env[k] = v;
    rmSync(root, { recursive: true, force: true });
  }
}, 60000);
