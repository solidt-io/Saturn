#!/usr/bin/env bun
// Speaks enough of Codex's app-server protocol for the chat tests, over stdio or, like the shared daemon, a WebSocket on a unix socket.
// Threads are kept as files under FAKE_CODEX_DIR, so a new server can resume them.
import { existsSync, mkdirSync, readFileSync, unlinkSync, writeFileSync, writeSync } from "node:fs";
import { spawn } from "node:child_process";
import { randomUUID } from "node:crypto";
import { basename, join } from "node:path";
import { createInterface } from "node:readline";

const args = process.argv.slice(2);
const dir = process.env.FAKE_CODEX_DIR;
mkdirSync(dir, { recursive: true });

function server(send, mode) {
  const file = (id) => join(dir, `${id}.json`);
  const load = (id) => JSON.parse(readFileSync(file(id), "utf8"));
  const save = (t) => writeFileSync(file(t.id), JSON.stringify(t));
  const notify = (method, params) => send({ method, params });
  let next = 1000;
  let n = 0;
  const waiting = new Map();

  const reply = (t, turn, text) => {
    const id = randomUUID();
    notify("item/started", { item: { type: "agentMessage", id, text: "" } });
    notify("item/agentMessage/delta", { itemId: id, delta: text.slice(0, 3) });
    notify("item/agentMessage/delta", { itemId: id, delta: text.slice(3) });
    const item = { type: "agentMessage", id, text };
    notify("item/completed", { item });
    t.items.push(item);
    save(t);
    notify("turn/completed", { turn: { id: turn, status: "completed" } });
  };

  const handle = async (m) => {
    const p = m.params ?? {};
    switch (m.method) {
      case "thread/prediction/request": {
        send({ id: m.id, result: {} });
        const emit = (threadId, sourceTurnId, text) => notify("thread/prediction/updated", {threadId, sourceTurnId, result: {type:"completed",text}});
        emit("other", p.sourceTurnId, "wrong thread");
        emit(p.threadId, "old", "wrong turn");
        return emit(p.threadId,p.sourceTurnId,"Run the tests");
      }
      case "initialize":
        return send({ id: m.id, result: { userAgent: `fake-codex ${mode}` } });
      case "initialized":
        return;
      case "thread/start": {
        const t = { id: randomUUID(), cwd: p.cwd, model: p.model ?? null, config: p.config ?? {}, items: [] };
        save(t);
        return send({ id: m.id, result: { thread: { id: t.id } } });
      }
      case "thread/resume": {
        if (!existsSync(file(p.threadId))) return send({ id: m.id, error: { code: -32600, message: `no rollout found for thread id ${p.threadId}` } });
        const t = load(p.threadId);
        return send({ id: m.id, result: { thread: { id: t.id, turns: [{ items: t.items }] }, model: t.model, reasoningEffort: t.effort } });
      }
      case "config/read":
        return send({ id: m.id, result: { config: {} } });
      case "model/list":
        return send({ id: m.id, result: { data: [{ model: "gpt", defaultReasoningEffort: "medium" }] } });
      case "turn/interrupt":
        return send({ id: m.id, result: {} });
      case "turn/start": {
        const t = load(p.threadId);
        const turn = `turn-${n++}`;
        const text = p.input.filter((i) => i.type === "text").map((i) => i.text).join("");
        const images = p.input.filter((i) => i.type === "localImage").map((i) => basename(i.path));
        send({ id: m.id, result: { turn: { id: turn } } });
        notify("turn/started", { turn: { id: turn } });
        const user = { type: "userMessage", id: randomUUID(), content: p.input };
        notify("item/completed", { item: user });
        t.items.push(user);
        t.effort = p.effort ?? t.effort ?? t.config.model_reasoning_effort;
        save(t);
        const via = mode === "ws" ? " via ws" : "";
        if (text.includes("tool")) {
          const rpc = next++;
          const answer = new Promise((r) => waiting.set(rpc, r));
          send({ id: rpc, method: "item/commandExecution/requestApproval", params: { threadId: t.id, turnId: turn, itemId: "c1", command: "/bin/zsh -lc 'touch x'", reason: "needs to write" } });
          const r = await answer;
          return reply(t, turn, r.decision === "decline" ? "declined" : `ran it (${r.decision})`);
        }
        if (text.includes("fail")) return notify("turn/completed", { turn: { id: turn, status: "failed", error: { message: "boom" } } });
        if (text === "describe collaboration") return reply(t,turn,JSON.stringify(p.collaborationMode));
        if (text === "effort") return reply(t, turn, `effort: ${t.effort}`);
        if (text.includes("config")) return reply(t, turn, `config: ${Object.keys(t.config).sort().join(",")} model=${t.model}`);
        return reply(t, turn, `echo: ${text}${images.length ? ` [${images.length} image]` : ""}${via}`);
      }
      default:
        if (m.id !== undefined && m.method) send({ id: m.id, error: { code: -32601, message: `no ${m.method}` } });
    }
  };

  return (line) => {
    let m;
    try {
      m = JSON.parse(line);
    } catch {
      return;
    }
    if (m.method === undefined && waiting.has(m.id)) {
      waiting.get(m.id)(m.result);
      waiting.delete(m.id);
      return;
    }
    void handle(m);
  };
}

async function listening(sock) {
  try {
    await Bun.connect({ unix: sock, socket: { open(s) { s.end(); }, data() {} } });
    return true;
  } catch {
    return false;
  }
}

if (args[0] === "app-server" && args[1] === "daemon" && args[2] === "start") {
  const sock = process.env.FAKE_CODEX_SOCKET;
  if (!sock) {
    console.error("this codex has no daemon");
    process.exit(2);
  }
  if (!(await listening(sock))) {
    if (existsSync(sock)) unlinkSync(sock);
    spawn(process.execPath, [import.meta.path, "serve", sock], { detached: true, stdio: "ignore", env: process.env }).unref();
    let ready = false;
    for (let i = 0; i < 100; i++) {
      if (await listening(sock)) {
        ready = true;
        break;
      }
      await Bun.sleep(50);
    }
    if (!ready) throw new Error("Shared test server did not start");
  }
  // The driver reads a pipe. Finish writing the response before exiting.
  writeSync(1, JSON.stringify({ socketPath: sock }) + "\n");
} else if (args[0] === "serve") {
  const sock = args[1];
  writeFileSync(`${sock}.pid`, String(process.pid));
  // A test that fails half way must not leave this behind.
  setTimeout(() => process.exit(0), 120_000);
  const srv = Bun.serve({
    unix: sock,
    fetch(req, s) {
      if (s.upgrade(req)) return;
      return new Response("websocket only", { status: 400 });
    },
    websocket: {
      open(ws) {
        ws.data = server((m) => ws.send(JSON.stringify(m)), "ws");
      },
      message(ws, msg) {
        ws.data(String(msg));
      },
      close() {
        srv.stop();
        process.exit(0);
      },
    },
  });
} else if (args[0] === "app-server") {
  const onLine = server((m) => process.stdout.write(JSON.stringify(m) + "\n"), "stdio");
  createInterface({ input: process.stdin }).on("line", onLine);
} else {
  console.log(`fake codex cli ${args.join(" ")}`);
}
