#!/usr/bin/env bun
// Speaks enough of the Agent Client Protocol for the chat tests. Sessions are kept as files so a new process can load them.
import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { randomUUID } from "node:crypto";
import { join } from "node:path";
import { createInterface } from "node:readline";

const args = process.argv.slice(2);
const dir = join(process.env.CLAUDE_CONFIG_DIR, "acp");
mkdirSync(dir, { recursive: true });

if (!args.includes("--acp")) {
  console.log(`fake acp cli ${args.join(" ")}`);
  setInterval(() => {}, 1000);
} else {
  const out = (m) => process.stdout.write(JSON.stringify({ jsonrpc: "2.0", ...m }) + "\n");
  const file = (id) => join(dir, `${id}.json`);
  const load = (id) => JSON.parse(readFileSync(file(id), "utf8"));
  const save = (s) => writeFileSync(file(s.id), JSON.stringify(s));
  const update = (s, u) => {
    out({ method: "session/update", params: { sessionId: s.id, update: u } });
    if (u.sessionUpdate !== "user_message_chunk" || !s.live) s.history.push(u);
  };
  const say = (s, text) => {
    update(s, { sessionUpdate: "agent_message_chunk", content: { type: "text", text: text.slice(0, 3) } });
    update(s, { sessionUpdate: "agent_message_chunk", content: { type: "text", text: text.slice(3) } });
  };
  let authed = false;
  let next = 1000;
  const waiting = new Map();
  let forms = false;
  const prompts = new Map();
  const models = { configOptions: [{ id: "model", name: "Model", category: "model", type: "select", currentValue: "m1", options: [{ value: "m1", name: "M1" }, { value: "m2", name: "M2" }] }] };

  const handle = async (m) => {
    const p = m.params ?? {};
    switch (m.method) {
      case "initialize":
        forms = !!p.clientCapabilities?.elicitation?.form;
        return out({ id: m.id, result: { protocolVersion: 1, agentCapabilities: { loadSession: true, promptCapabilities: { image: args.includes("--images") } }, authMethods: [{ id: "cached", name: "Cached login" }] } });
      case "authenticate":
        authed = p.methodId === "cached";
        return out({ id: m.id, result: {} });
      case "session/new": {
        if (!authed) return out({ id: m.id, error: { code: -32000, message: "Authentication required" } });
        const s = { id: randomUUID(), model: "m1", mcp: p.mcpServers.map((x) => x.name), history: [] };
        save(s);
        return out({ id: m.id, result: { sessionId: s.id, ...models } });
      }
      case "session/load": {
        if (!authed) return out({ id: m.id, error: { code: -32000, message: "Authentication required" } });
        if (!existsSync(file(p.sessionId))) return out({ id: m.id, error: { code: -32002, message: "no such session" } });
        const s = load(p.sessionId);
        for (const u of s.history) out({ method: "session/update", params: { sessionId: s.id, update: u } });
        return out({ id: m.id, result: models });
      }
      case "session/set_config_option": {
        const s = load(p.sessionId);
        s.model = p.value;
        save(s);
        return out({ id: m.id, result: {} });
      }
      case "session/cancel": {
        const id = prompts.get(p.sessionId);
        if (id !== undefined) out({ id, result: { stopReason: "cancelled" } });
        prompts.delete(p.sessionId);
        return;
      }
      case "session/prompt": {
        const s = { ...load(p.sessionId), live: true };
        const text = p.prompt.filter((b) => b.type === "text").map((b) => b.text).join("");
        const images = p.prompt.filter((b) => b.type === "image");
        s.history.push({ sessionUpdate: "user_message_chunk", content: { type: "text", text } });
        for (const b of images) s.history.push({ sessionUpdate: "user_message_chunk", content: b });
        update(s, { sessionUpdate: "user_message_chunk", content: { type: "text", text } });
        if (images.length) say(s, `echo: ${text} [${images.map((b) => `${b.mimeType} ${Buffer.from(b.data, "base64").length}b`).join(", ")}]`);
        else if (text.includes("tool")) {
          update(s, { sessionUpdate: "tool_call", toolCallId: "t1", title: "touch x", kind: "execute", status: "pending", rawInput: { command: "touch x" } });
          const rpc = next++;
          const answer = new Promise((r) => waiting.set(rpc, r));
          out({
            id: rpc,
            method: "session/request_permission",
            params: {
              sessionId: s.id,
              toolCall: { toolCallId: "t1" },
              options: [
                { optionId: "yes", name: "Allow", kind: "allow_once" },
                { optionId: "always", name: "Always", kind: "allow_always" },
                { optionId: "no", name: "Deny", kind: "reject_once" },
              ],
            },
          });
          prompts.set(s.id, m.id);
          const r = await answer;
          if (!prompts.has(s.id)) return;
          prompts.delete(s.id);
          const ok = r.outcome.outcome === "selected" && r.outcome.optionId !== "no";
          update(s, { sessionUpdate: "tool_call_update", toolCallId: "t1", status: ok ? "completed" : "failed", content: [{ type: "content", content: { type: "text", text: ok ? "done" : "denied" } }] });
          say(s, ok ? `ran it (${r.outcome.optionId})` : "declined");
        } else if (text.includes("question")) {
          if (!forms) say(s, "cannot ask");
          else {
            const rpc = next++;
            const answer = new Promise((r) => waiting.set(rpc, r));
            const requestedSchema = { type: "object", properties: { pick: { type: "string", title: "Pick", oneOf: [{ const: "a", title: "Option A" }, { const: "b", title: "Option B" }] }, pick_custom: { type: "string" } }, required: ["pick"] };
            out({ id: rpc, method: "elicitation/create", params: { sessionId: s.id, mode: "form", message: "Which one?", requestedSchema } });
            say(s, `answer: ${JSON.stringify(await answer)}`);
          }
        } else if (text.includes("mcp")) say(s, `mcp: ${s.mcp.join(",")}`);
        else say(s, `echo: ${text} (${s.model})`);
        delete s.live;
        save(s);
        return out({ id: m.id, result: { stopReason: "end_turn" } });
      }
      default:
        if (m.id !== undefined && m.method) out({ id: m.id, error: { code: -32601, message: `no ${m.method}` } });
    }
  };

  createInterface({ input: process.stdin }).on("line", (line) => {
    const m = JSON.parse(line);
    if (m.method === undefined && waiting.has(m.id)) {
      waiting.get(m.id)(m.result);
      waiting.delete(m.id);
      return;
    }
    void handle(m);
  });
}
