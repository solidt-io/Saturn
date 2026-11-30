// A fake `pi --mode rpc`: enough of its JSON-lines protocol for the chat driver's tests.
// Sessions are kept as message lists in FAKE_PI_DIR, so a later run can resume them.
import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";

const argv = process.argv.slice(2);
const arg = (name) => {
  const i = argv.indexOf(name);
  return i >= 0 ? argv[i + 1] : undefined;
};
const dir = process.env.FAKE_PI_DIR ?? "/tmp/fake-pi";
mkdirSync(dir, { recursive: true });
const id = arg("--session-id") ?? `pi-${process.pid}-${Date.now()}`;
const file = join(dir, `${id}.json`);
const messages = existsSync(file) ? JSON.parse(readFileSync(file, "utf8")) : [];
const save = () => writeFileSync(file, JSON.stringify(messages));
const model = arg("--model") ?? "local/qwen";
const thinking = arg("--thinking") ?? "medium";
const mcp = argv.includes("-e") && process.env.SATURN_PI_MCP ? JSON.parse(process.env.SATURN_PI_MCP).name : "";

const out = (m) => process.stdout.write(`${JSON.stringify(m)}\n`);
const waiting = new Map();
let n = 0;

function ask(method, extra) {
  const rid = `ui-${++n}`;
  out({ type: "extension_ui_request", id: rid, method, ...extra });
  return new Promise((resolve) => waiting.set(rid, resolve));
}

async function run(text) {
  const user = { role: "user", content: [{ type: "text", text }], timestamp: Date.now() };
  messages.push(user);
  out({ type: "agent_start" });
  out({ type: "message_start", message: user });
  out({ type: "message_end", message: user });
  let reply = `echo: ${text}`;
  if (text === "ask") {
    const r = await ask("select", { title: "Allow bash?\nrm -rf build", options: ["Approve", "Deny"] });
    reply = r.cancelled ? "cancelled" : `chose ${r.value}`;
  }
  if (text === "mcp") reply = `mcp: ${mcp}`;
  if (text === "model") reply = `model: ${model} ${thinking}`;
  const call = { type: "toolCall", id: `call-${++n}`, name: "bash", arguments: { command: "ls -la\npwd" } };
  const first = {
    role: "assistant",
    content: [{ type: "thinking", thinking: "hmm" }, call],
    model,
    provider: "local",
    usage: { input: 10, output: 2, cacheRead: 5, cacheWrite: 0, totalTokens: 17, cost: { total: 0 } },
    stopReason: "toolUse",
    timestamp: Date.now(),
  };
  out({ type: "message_start", message: { role: "assistant", content: [], stopReason: "pending" } });
  out({ type: "message_update", assistantMessageEvent: { type: "thinking_delta", contentIndex: 0, delta: "hm" } });
  out({ type: "message_update", assistantMessageEvent: { type: "thinking_delta", contentIndex: 0, delta: "m" } });
  out({ type: "message_end", message: first });
  messages.push(first);
  out({ type: "tool_execution_start", toolCallId: call.id, toolName: "bash", args: call.arguments });
  out({ type: "tool_execution_update", toolCallId: call.id, toolName: "bash", args: call.arguments, partialResult: { content: [{ type: "text", text: "total" }] } });
  const result = { content: [{ type: "text", text: "total 0" }], details: {} };
  out({ type: "tool_execution_end", toolCallId: call.id, toolName: "bash", result, isError: false });
  messages.push({ role: "toolResult", toolCallId: call.id, toolName: "bash", ...result, isError: false, timestamp: Date.now() });
  const last = {
    role: "assistant",
    content: [{ type: "text", text: reply }],
    model,
    provider: "local",
    usage: { input: 20, output: 4, cacheRead: 0, cacheWrite: 0, totalTokens: 24, cost: { total: 0.5 } },
    stopReason: "stop",
    timestamp: Date.now(),
  };
  out({ type: "message_start", message: { role: "assistant", content: [], stopReason: "pending" } });
  const half = Math.floor(reply.length / 2);
  out({ type: "message_update", assistantMessageEvent: { type: "text_delta", contentIndex: 0, delta: reply.slice(0, half) } });
  out({ type: "message_update", assistantMessageEvent: { type: "text_delta", contentIndex: 0, delta: reply.slice(half) } });
  out({ type: "message_update", assistantMessageEvent: { type: "text_end", contentIndex: 0, content: reply } });
  out({ type: "message_end", message: last });
  messages.push(last);
  save();
  out({ type: "agent_end", messages: [], willRetry: false });
  out({ type: "agent_settled", aborted: false });
}

let buf = "";
process.stdin.on("data", (chunk) => {
  buf += chunk;
  let i;
  while ((i = buf.indexOf("\n")) >= 0) {
    const line = buf.slice(0, i);
    buf = buf.slice(i + 1);
    if (!line.trim()) continue;
    const m = JSON.parse(line);
    const ok = (data) => out({ id: m.id, type: "response", command: m.type, success: true, data });
    switch (m.type) {
      case "get_state":
        ok({ model: { id: model, name: model.split("/").pop() }, thinkingLevel: thinking, sessionId: id, isStreaming: false });
        break;
      case "get_messages":
        ok({ messages });
        break;
      case "prompt":
        if (m.message === "fail") {
          out({ id: m.id, type: "response", command: "prompt", success: false, error: "no model" });
          break;
        }
        ok({ disposition: "started" });
        void run(m.message);
        break;
      case "extension_ui_response":
        waiting.get(m.id)?.(m);
        waiting.delete(m.id);
        break;
      default:
        ok(null);
    }
  }
});
process.stdin.on("end", () => process.exit(0));
