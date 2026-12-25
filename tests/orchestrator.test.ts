import { expect, test } from "bun:test";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { createInterface } from "node:readline";
import { Readable } from "node:stream";
import { newBot, orchestratorProject } from "@saturn/protocol";
import { SaturnClient } from "@saturn/protocol/client";
import { readToken, saturn, spawnDaemon } from "./saturnd.ts";
import { useTestSockets } from "./sockets.ts";

useTestSockets();

async function until<T>(get: () => Promise<T | undefined | false>): Promise<T> {
  for (let i = 0; i < 200; i++) {
    const v = await get();
    if (v) return v;
    await Bun.sleep(25);
  }
  throw new Error("timed out");
}

test("an orchestrator bot steers chats on every machine, but only after the user replies", async () => {
  const root = mkdtempSync(join(tmpdir(), "saturn-orchestrator-"));
  const old = { SATURN_HOME: process.env.SATURN_HOME, CLAUDE_CONFIG_DIR: process.env.CLAUDE_CONFIG_DIR };
  process.env.CLAUDE_CONFIG_DIR = join(root, "claude");
  const cleanup: (() => unknown)[] = [];
  async function start(name: string) {
    const home = join(root, name);
    process.env.SATURN_HOME = home;
    mkdirSync(join(home, "config"), { recursive: true });
    const fake = join(import.meta.dirname, "fake-claude.mjs");
    writeFileSync(
      join(home, "config", "config.toml"),
      `[agents.fake]\nrun = "${fake} --model {model} {prompt}"\nchat = "claude"\n`,
    );
    const daemon = await spawnDaemon();
    const url = "ws://127.0.0.1:" + daemon.port;
    const client = new SaturnClient(url, readToken(home), false);
    cleanup.push(async () => {
      client.close();
      await daemon.close();
    });
    await client.connect();
    const repo = join(root, name + "-repo");
    mkdirSync(repo);
    const project = await client.call("projects.add", { paths: [repo], name: name + " demo" });
    return { client, url, home, project };
  }
  function mcp(hub: { url: string; home: string }, parent: string) {
    const proc = Bun.spawn([saturn, "mcp", "--parent", parent], {
      env: { ...process.env, SATURN_URL: hub.url, SATURN_HOME: hub.home },
      stdin: "pipe",
      stdout: "pipe",
      stderr: "inherit",
    });
    cleanup.push(() => proc.kill());
    const lines = createInterface({ input: Readable.fromWeb(proc.stdout as never) })[Symbol.asyncIterator]();
    let id = 0;
    const rpc = async (method: string, params: unknown = {}) => {
      proc.stdin.write(JSON.stringify({ jsonrpc: "2.0", id: ++id, method, params }) + "\n");
      proc.stdin.flush();
      return JSON.parse((await lines.next()).value!).result;
    };
    return {
      names: async () => (await rpc("tools/list")).tools.map((t: { name: string }) => t.name) as string[],
      tool: async (name: string, args: unknown = {}) => {
        const r = await rpc("tools/call", { name, arguments: args });
        if (r.isError) throw new Error(r.content[0].text);
        return JSON.parse(r.content[0].text);
      },
    };
  }
  try {
    const hub = await start("hub");
    const desk = await start("desk");
    await hub.client.call("hub.configure", { enabled: true, organization: "Example" });
    await hub.client.call("machines.add", { name: "desk", url: desk.url, token: readToken(desk.home) });
    await until(async () => (await hub.client.call("hub.environments", {}))[0]?.online);

    const profile = { ...newBot("", "fake"), name: "Boss", model: "m", task: "Hi" };
    expect(profile.orchestrator).toBe(true);
    await expect(hub.client.call("bots.save", { ...profile, orchestrator: false })).rejects.toThrow("instructions");
    await expect(hub.client.call("bots.save", { ...profile, orchestrator: false, instructions: "Help" })).rejects.toThrow("Select a project");
    const bot = await hub.client.call("bots.save", { ...profile, projectId: hub.project.id });
    expect(bot.projectId).toBe("");
    const thread = await hub.client.call("bots.run", { id: bot.id });
    expect(thread).toMatchObject({ projectId: orchestratorProject, cwd: join(hub.home, "data", "orchestrator") });
    expect((await hub.client.call("projects.list", {})).map((p) => p.id)).toEqual([hub.project.id]);
    const plain = await hub.client.call("compose.start", { projectId: hub.project.id, agent: "fake", model: "m", prompt: "hello", view: "chat" });
    expect(await mcp(hub, plain.id).names()).not.toContain("sessions_overview");
    await expect(hub.client.call("orchestrator.overview" as never, { parent: plain.id } as never)).rejects.toThrow("Only an orchestrator");

    const boss = mcp(hub, thread.id);
    expect(await boss.names()).toContain("action_confirm");
    const reply = (text: string) => hub.client.call("chat.send", { id: thread.id, text });

    const chat = await desk.client.call("compose.start", { projectId: desk.project.id, agent: "fake", model: "m", prompt: "use a tool", view: "chat" });
    const waiting = await until(async () => (await desk.client.call("chat.get", { id: chat.id })).approvals[0]);
    const { machine: here } = await hub.client.call("hello", {});
    const seen = await boss.tool("sessions_overview");
    expect(seen.unreachable).toEqual([]);
    expect(seen.machines.map((m: { machine: string }) => m.machine)).toEqual([here, "desk"]);
    expect(seen.machines[0].sessions.map((s: { session: string }) => s.session)).toEqual([plain.id]);
    expect(seen.machines[1].sessions[0]).toMatchObject({ session: chat.id, status: "waiting for the user", project: "desk demo" });
    const at = { machine: "desk", session: chat.id };
    expect((await boss.tool("session_read", at)).waitsFor[0]).toEqual(waiting);

    const allow = await boss.tool("session_approve", { ...at, approval: waiting.id, decision: "allow" });
    expect(allow.will).toMatchObject({ machine: "desk", detail: waiting.detail });
    await expect(boss.tool("action_confirm", { action: allow.action })).rejects.toThrow("not replied");
    expect((await desk.client.call("chat.get", { id: chat.id })).approvals).toHaveLength(1);
    await expect(boss.tool("session_approve", { ...at, approval: waiting.id, decision: "always" })).rejects.toThrow("once");
    await reply("yes");
    await boss.tool("action_confirm", { action: allow.action });
    await until(async () => {
      const s = await desk.client.call("chat.get", { id: chat.id });
      return !s.busy && s.items.some((i) => i.kind === "assistant" && i.text === "ran it");
    });
    await expect(boss.tool("action_confirm", { action: allow.action })).rejects.toThrow("already used");

    const send = await boss.tool("session_send", { ...at, text: "a question" });
    await reply("yes");
    await boss.tool("action_confirm", { action: send.action });
    const asked = await until(async () => (await desk.client.call("chat.get", { id: chat.id })).approvals[0]);
    const secret = { ...at, approval: asked.id, answers: { [asked.questions![0].id]: ["Red"] } };
    if (asked.questions!.some((q) => q.secret)) await expect(boss.tool("session_answer", secret)).rejects.toThrow("secret");
    else {
      const answer = await boss.tool("session_answer", secret);
      await reply("yes");
      await boss.tool("action_confirm", { action: answer.action });
      await until(async () => !(await desk.client.call("chat.get", { id: chat.id })).approvals.length);
    }

    const stale = await boss.tool("session_start", { machine: "desk", project: "Desk demo", agent: "fake", prompt: "build it", worktree: false });
    await reply("yes");
    const started = await boss.tool("action_confirm", { action: stale.action });
    const made = (await desk.client.call("sessions.list", {})).find((s) => s.id === started.started);
    expect(made).toMatchObject({ access: "ask", agent: "fake", view: "chat" });

    await expect(boss.tool("session_send", { machine: here, session: thread.id, text: "yes" })).rejects.toThrow("orchestrator");
    await hub.client.call("bots.save", { ...bot, instructions: "Help", orchestrator: false, projectId: hub.project.id });
    await expect(boss.tool("sessions_overview")).rejects.toThrow();
  } finally {
    for (const stop of cleanup.reverse()) await stop();
    for (const [k, v] of Object.entries(old))
      if (v === undefined) delete process.env[k];
      else process.env[k] = v;
    rmSync(root, { recursive: true, force: true });
  }
}, 60000);
