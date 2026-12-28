import { expect, test } from "bun:test";
import { mkdirSync, writeFileSync, mkdtempSync, rmSync } from "node:fs";
import { join } from "node:path";
import { tmpdir } from "node:os";
import { SaturnClient } from "@saturn/protocol/client";
import { readToken, spawnDaemon } from "./saturnd.ts";

test("one Android socket receives only Hub alerts and catches up after reconnecting", async () => {
  const root = mkdtempSync(join(tmpdir(), "saturn-notes-"));
  const old = process.env.SATURN_HOME;
  const previous = process.env.CLAUDE_CONFIG_DIR;
  process.env.CLAUDE_CONFIG_DIR = join(root, "fake-claude");
  const cleanup: (() => Promise<void>)[] = [];
  async function machine(name: string) {
    const home = join(root, name);
    process.env.SATURN_HOME = home;
    mkdirSync(join(home, "config"), { recursive: true });
    writeFileSync(
      join(home, "config", "config.toml"),
      '[agents.fake]\nrun = "' + join(import.meta.dirname, "fake-claude.mjs") + ' --model {model} {prompt}"\nchat = "claude"\n',
    );
    const daemon = await spawnDaemon();
    const url = "ws://127.0.0.1:" + daemon.port;
    const token = readToken(home);
    const client = new SaturnClient(url, token, false);
    cleanup.unshift(async () => {
      client.close();
      await daemon.close();
    });
    await client.connect();
    return { client, url, token };
  }
  try {
    const hub = await machine("hub");
    const worker = await machine("worker");
    await hub.client.call("hub.configure", { enabled: true, organization: "Example" });
    await hub.client.call("machines.add", { name: "desk", url: worker.url, token: worker.token });
    for (let i = 0; i < 100 && !(await hub.client.call("hub.environments", {}))[0]?.online; i++) await Bun.sleep(20);
    const base = hub.url + "?notifications=1";
    const PhoneSocket: new (url: string, opts: { headers: Record<string, string> }) => WebSocket = require("test-websocket");
    const rejected = new PhoneSocket(base, { headers: { Authorization: "Bearer invalid" } });
    await new Promise<void>((resolve, reject) => {
      rejected.onerror = () => resolve();
      rejected.onopen = () => reject(new Error("unauthorized"));
    });

    function connect(query = "") {
      const ws = new PhoneSocket(base + query, { headers: { Authorization: "Bearer " + hub.token } });
      cleanup.unshift(async () => ws.close());
      const packets: string[] = [];
      ws.onmessage = (e) => packets.push(String(e.data));
      async function next() {
        for (let i = 0; i < 200 && !packets.length; i++) await Bun.sleep(10);
        return JSON.parse(packets.shift() ?? "null");
      }
      return { ws, next };
    }
    const phone = connect();
    expect((await phone.next()).notes).toEqual([]);
    phone.ws.send("test");
    expect(await phone.next()).toEqual({ test: true });
    const repo = join(root, "repo");
    mkdirSync(repo);
    const project = await worker.client.call("projects.add", { paths: [repo], name: "Demo" });
    const chat = await worker.client.call("compose.start", {
      projectId: project.id,
      agent: "fake",
      model: "m",
      prompt: "use a tool",
      view: "chat",
    });
    const approval = await phone.next();
    expect(approval.notes).toEqual([
      { kind: "approval", environment: "desk", session: chat.id, title: "Saturn", body: "A chat is waiting for you." },
    ]);
    const preview = connect("&previews=1");
    expect((await preview.next()).notes).toEqual(approval.notes);
    phone.ws.close();
    const status = await worker.client.call("chat.statuses", {});
    await worker.client.call("chat.approve", { id: chat.id, approval: status[0].approvals[0].id, decision: "allow" });
    expect((await preview.next()).notes[0].kind).toBe("dismiss");
    expect((await preview.next()).notes[0]).toMatchObject({ kind: "done", body: "ran it" });
    const { epoch, seq } = approval.cursor;
    const back = connect("&epoch=" + epoch + "&seq=" + seq);
    const snapshot = await back.next();
    expect(snapshot.notes).toEqual([
      { kind: "done", environment: "desk", session: chat.id, title: "Saturn", body: "A chat finished a turn." },
    ]);
    expect((await connect("&epoch=" + epoch + "&seq=" + snapshot.cursor.seq).next()).notes).toEqual([]);
    expect((await connect().next()).notes).toEqual([]);
    const local = await hub.client.call("projects.add", { paths: [repo], name: "Local" });
    await hub.client.call("compose.start", { projectId: local.id, agent: "fake", model: "m", prompt: "hello", view: "chat" });
    const localNote = (await back.next()).notes[0];
    expect(localNote).toMatchObject({ kind: "done", body: "A chat finished a turn." });
    expect(localNote.environment).toBeUndefined();
  } finally {
    for (const stop of cleanup) await stop();
    if (old === undefined) delete process.env.SATURN_HOME;
    else process.env.SATURN_HOME = old;
    if (previous === undefined) delete process.env.CLAUDE_CONFIG_DIR;
    else process.env.CLAUDE_CONFIG_DIR = previous;
    rmSync(root, { recursive: true, force: true });
  }
}, 20000);
