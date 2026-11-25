#!/usr/bin/env node
// Speaks enough of Claude Code's stream-json protocol for the chat tests, and writes a transcript like the real CLI.
import { appendFileSync, mkdirSync } from "node:fs";
import { join } from "node:path";
import { createInterface } from "node:readline";

const args = process.argv.slice(2);
const flag = (f) => (args.includes(f) ? args[args.indexOf(f) + 1] : null);
const id = flag("--session-id") ?? flag("--resume");
if (!args.includes("--input-format")) {
  console.log(`fake cli on ${id} resumed=${args.includes("--resume")}`);
  setInterval(() => {}, 1000);
} else {
  const dir = join(process.env.CLAUDE_CONFIG_DIR, "projects", "fake");
  mkdirSync(dir, { recursive: true });
  const file = join(dir, `${id}.jsonl`);
  const out = (m) => process.stdout.write(JSON.stringify(m) + "\n");
  const log = (m) => appendFileSync(file, JSON.stringify(m) + "\n");
  let n = 0;
  const reply = (text) => {
    const mid = `msg${n++}`;
    out({ type: "stream_event", event: { type: "message_start", message: { id: mid } } });
    out({ type: "stream_event", event: { type: "content_block_start", index: 0, content_block: { type: "text", text: "" } } });
    out({ type: "stream_event", event: { type: "content_block_delta", index: 0, delta: { type: "text_delta", text: text.slice(0, 3) } } });
    out({ type: "stream_event", event: { type: "content_block_delta", index: 0, delta: { type: "text_delta", text: text.slice(3) } } });
    const a = { type: "assistant", uuid: `a${n}`, message: { id: mid, role: "assistant", content: [{ type: "text", text }] } };
    out(a);
    log(a);
    out({ type: "result", subtype: "success", is_error: false, result: text });
  };
  createInterface({ input: process.stdin }).on("line", (line) => {
    const m = JSON.parse(line);
    if (m.type === "user") {
      const text = m.message.content;
      log({ type: "user", uuid: `u${n}`, message: { role: "user", content: text } });
      if (text.includes("tool")) out({ type: "control_request", request_id: "r1", request: { subtype: "can_use_tool", tool_name: "Bash", input: { command: "touch x" } } });
      else reply(`echo: ${text}`);
    } else if (m.type === "control_response") {
      reply(m.response.response.behavior === "allow" ? "ran it" : "declined");
    }
  });
}
