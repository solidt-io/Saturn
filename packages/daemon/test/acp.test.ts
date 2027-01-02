import { describe, expect, test } from "bun:test";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { SaturnClient } from "@saturn/protocol/client";
import { openSaturnDatabase, saturnPaths } from "../src/home.ts";
import { startDesignServer } from "../src/server.ts";

const FAKE_ACP_PARITY = `
import { createInterface } from "node:readline";
const out = (m) => process.stdout.write(JSON.stringify({ jsonrpc: "2.0", ...m }) + "\\n");
let nextId = 100;
const waiting = new Map();
const seen = { config: [], cancelled: false };

const rl = createInterface({ input: process.stdin });
rl.on("line", async (line) => {
  if (!line.trim()) return;
  const m = JSON.parse(line);
  if (m.id && waiting.has(m.id)) {
    const fn = waiting.get(m.id);
    waiting.delete(m.id);
    fn(m.result);
    return;
  }
  if (m.method === "session/cancel") {
    seen.cancelled = true;
    out({ method: "session/update", params: { sessionId: "s1", update: { sessionUpdate: "agent_message_chunk", content: { type: "text", text: "cancelled-cleanly" } } } });
    if (waiting.has("prompt")) {
      const id = waiting.get("prompt");
      waiting.delete("prompt");
      out({ id, result: { stopReason: "cancelled" } });
    }
    return;
  }
  if (m.method === "initialize") {
    return out({
      id: m.id,
      result: {
        protocolVersion: 1,
        agentCapabilities: { loadSession: true, promptCapabilities: { image: true } },
        authMethods: [{ id: "oauth-personal", name: "Google" }],
      },
    });
  }
  if (m.method === "session/new") {
    return out({ id: m.id, result: { sessionId: "s1", configOptions: [{ id: "model" }, { id: "reasoning_effort" }, { id: "mode" }] } });
  }
  if (m.method === "session/set_config_option") {
    seen.config.push({ configId: m.params.configId, value: m.params.value });
    if (m.params.configId === "model") {
      return out({ id: m.id, error: { code: -32602, message: "Unsupported model option" } });
    }
    return out({ id: m.id, result: {} });
  }
  if (m.method === "session/prompt") {
    const text = m.params.prompt.map((b) => b.text || "").join("");
    if (text === "think and ask") {
      out({ method: "session/update", params: { sessionId: "s1", update: { sessionUpdate: "agent_thought_chunk", content: { type: "text", text: "step 1 " } } } });
      out({ method: "session/update", params: { sessionId: "s1", update: { sessionUpdate: "agent_thought_chunk", content: { type: "text", text: "step 2" } } } });
      const reqId = nextId++;
      const ans = await new Promise((resolve) => {
        waiting.set(reqId, resolve);
        out({
          id: reqId,
          method: "elicitation/create",
          params: {
            message: "Pick a target",
            requestedSchema: {
              type: "object",
              properties: {
                choice: { title: "Target", description: "Which target?", enum: ["Option A", "Option B"] },
              },
            },
          },
        });
      });
      const permId = nextId++;
      out({ method: "session/update", params: { sessionId: "s1", update: { sessionUpdate: "tool_call", toolCallId: "tc1", title: "Run build", kind: "execute", status: "pending", rawInput: { command: "bun run build" } } } });
      const perm = await new Promise((resolve) => {
        waiting.set(permId, resolve);
        out({
          id: permId,
          method: "session/request_permission",
          params: {
            sessionId: "s1",
            toolCall: { toolCallId: "tc1" },
            options: [
              { optionId: "permit_once_v2", name: "Allow once", kind: "allow_once" },
              { optionId: "deny_v2", name: "Deny", kind: "reject_once" },
            ],
          },
        });
      });
      out({ method: "session/update", params: { sessionId: "s1", update: { sessionUpdate: "tool_call_update", toolCallId: "tc1", status: "completed", content: [{ content: { text: "ok" } }] } } });
      const cfg = seen.config.map((c) => c.configId + "=" + c.value).join(",");
      out({
        method: "session/update",
        params: {
          sessionId: "s1",
          update: {
            sessionUpdate: "agent_message_chunk",
            content: { type: "text", text: "picked=" + ans.content.choice + " perm=" + perm.outcome.optionId + " cfg=" + cfg },
          },
        },
      });
      return out({ id: m.id, result: { stopReason: "end_turn" } });
    }
    if (text === "hang until cancel") {
      waiting.set("prompt", m.id);
      return;
    }
    return out({ id: m.id, result: { stopReason: "end_turn" } });
  }
});
`;

describe("ACP driver parity", () => {
  test("streams thoughts, ignores non-fatal config errors, handles elicitation, dynamic permissions, and session/cancel", async () => {
    const root = mkdtempSync(join(tmpdir(), "saturn-acp-parity-"));
    const repo = join(root, "repo");
    const fake = join(root, "fake-acp-parity.mjs");
    mkdirSync(repo, { recursive: true });
    writeFileSync(fake, FAKE_ACP_PARITY);

    const paths = saturnPaths(join(root, "home"));
    mkdirSync(paths.config, { recursive: true });
    mkdirSync(paths.state, { recursive: true });
    mkdirSync(paths.data, { recursive: true });
    writeFileSync(
      join(paths.config, "config.toml"),
      `[agents.parity]\nrun = "bun ${fake}"\nchat = "acp"\nacp = "bun ${fake}"\n`,
    );

    const db = openSaturnDatabase(join(paths.state, "saturn.db"));
    const token = "acp-parity-token";
    const srv = startDesignServer({ token, port: 0, database: db, paths });
    const client = new SaturnClient(`ws://127.0.0.1:${srv.server.port}`, token);

    try {
      await client.connect();
      const project = await client.call("projects.add", { paths: [repo], name: "parity" });

      const waitApproval = (sid: string) =>
        new Promise<{ id: string; title: string; questions?: unknown[] }>((resolve) => {
          const off = client.on("chat.status", (e) => {
            if (e.sessionId === sid && e.approvals[0]) {
              off();
              resolve(e.approvals[0]);
            }
          });
        });

      const waitIdle = (sid: string) =>
        new Promise<void>((resolve) => {
          const off = client.on("chat.status", (e) => {
            if (e.sessionId === sid && !e.busy && !e.approvals.length) {
              off();
              resolve();
            }
          });
        });

      let sid = "";
      const firstApproval = new Promise<{ id: string; title: string; questions?: unknown[] }>((resolve) => {
        const off = client.on("chat.status", (e) => {
          if (e.approvals[0]) {
            off();
            resolve(e.approvals[0]);
          }
        });
      });

      const session = await client.call("compose.start", {
        projectId: project.id,
        agent: "parity",
        model: "test-model",
        effort: "high",
        access: "auto",
        prompt: "think and ask",
        view: "chat",
      });
      sid = session.id;

      // 1. Elicitation question arrives
      const q = await firstApproval;
      expect(q.title).toBe("Pick a target");
      expect(q.questions?.length).toBe(1);

      const permPromise = waitApproval(sid);
      await client.call("chat.answer", { id: sid, approval: q.id, answers: { "0": ["Option B"] } });

      // 2. Dynamic permission optionId arrives
      const perm = await permPromise;
      expect(perm.title).toBe("Shell: bun run build");

      const done = waitIdle(sid);
      await client.call("chat.approve", { id: sid, approval: perm.id, decision: "allow" });
      await done;

      const state = await client.call("chat.get", { id: sid });
      expect(state.ready).toBe(true);
      const reasoning = state.items.find((i) => i.kind === "reasoning");
      expect(reasoning && reasoning.kind === "reasoning" ? reasoning.text : "").toBe("step 1 step 2");
      const assistant = state.items.find((i) => i.kind === "assistant");
      expect(assistant && assistant.kind === "assistant" ? assistant.text : "").toContain("picked=Option B");
      expect(assistant && assistant.kind === "assistant" ? assistant.text : "").toContain("perm=permit_once_v2");
      expect(assistant && assistant.kind === "assistant" ? assistant.text : "").toContain("reasoning_effort=high");
      expect(assistant && assistant.kind === "assistant" ? assistant.text : "").toContain("mode=auto");

      // 3. session/cancel on chat.interrupt
      const cancelDone = waitIdle(sid);
      await client.call("chat.send", { id: sid, text: "hang until cancel" });
      await new Promise((r) => setTimeout(r, 150));
      await client.call("chat.interrupt", { id: sid });
      await cancelDone;

      const afterCancel = await client.call("chat.get", { id: sid });
      expect(afterCancel.items.some((i) => i.kind === "assistant" && i.text.includes("cancelled-cleanly"))).toBe(true);
    } finally {
      client.close();
      srv.close();
      rmSync(root, { recursive: true, force: true });
    }
  });
});
