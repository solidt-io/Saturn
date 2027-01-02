#!/usr/bin/env bun
// Speaks enough of Claude Code's stream-json protocol for the chat tests, and writes a transcript like the real CLI.
import { appendFileSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { createInterface } from "node:readline";

const args = process.argv.slice(2);
const flag = (f) => (args.includes(f) ? args[args.indexOf(f) + 1] : null);
const home = process.env.CLAUDE_CONFIG_DIR;
const id = flag("--session-id") ?? flag("--resume") ?? "00000000-0000-4000-8000-00000000c11";
if (!args.includes("--input-format")) {
  // Registers like the real CLI, and a session started without an id gets a short conversation, as if typed in a shell.
  const stat = readFileSync("/proc/self/stat", "utf8");
  const ticks = stat.slice(stat.lastIndexOf(")") + 2).split(" ")[19];
  mkdirSync(join(home, "sessions"), { recursive: true });
  writeFileSync(join(home, "sessions", `${process.pid}.json`), JSON.stringify({ pid: process.pid, sessionId: id, procStart: ticks }));
  if (!flag("--session-id") && !flag("--resume")) {
    mkdirSync(join(home, "projects", "fake"), { recursive: true });
    const lines = [
      { type: "user", uuid: "cu1", message: { role: "user", content: "hello from the cli" } },
      { type: "assistant", uuid: "ca1", message: { id: "cm1", role: "assistant", content: [{ type: "text", text: "hi there" }] } },
    ];
    writeFileSync(join(home, "projects", "fake", `${id}.jsonl`), lines.map((l) => JSON.stringify(l)).join("\n") + "\n");
  }
  console.log(`fake cli on ${id} resumed=${args.includes("--resume")}`);
  setInterval(() => {}, 1000);
} else {
  const dir = join(home, "projects", "fake");
  mkdirSync(dir, { recursive: true });
  const file = join(dir, `${id}.jsonl`);
  const out = (m) => process.stdout.write(JSON.stringify(m) + "\n");
  const log = (m) => appendFileSync(file, JSON.stringify(m) + "\n");
  let n = 0;
  const reply = (text) => {
    const mid = `msg${process.pid}-${n++}`;
    out({ type: "stream_event", event: { type: "message_start", message: { id: mid, usage:{input_tokens:900} } } });
    out({ type: "stream_event", event: { type: "content_block_start", index: 0, content_block: { type: "text", text: "" } } });
    out({ type: "stream_event", event: { type: "content_block_delta", index: 0, delta: { type: "text_delta", text: text.slice(0, 3) } } });
    out({ type: "stream_event", event: { type: "content_block_delta", index: 0, delta: { type: "text_delta", text: text.slice(3) } } });
    const a = { type: "assistant", uuid: `a${process.pid}-${n}`, message: { id: mid, role: "assistant", content: [{ type: "text", text }] } };
    out(a);
    log(a);
    const used = { inputTokens: 40, outputTokens: text.length, cacheReadInputTokens: 1200, cacheCreationInputTokens: 0, costUSD: 0.01 };
    out({ type: "result", subtype: "success", is_error: false, result: text, modelUsage:{fake:{contextWindow:1000}}, model_usage_since_last_result: { [flag("--model") || "fake-model"]: used } });
    if (args.includes("--prompt-suggestions")) out({ type: "prompt_suggestion", suggestion: "Run the tests" });
  };
  // Three tool calls, the second failing, with a message after them; the last call takes a while.
  const steps = async () => {
    for (const [i, command] of ["ls src", "cat missing", "sleep 1"].entries()) {
      const tid = `tool${process.pid}-${n}-${i}`;
      const say = (m) => (out(m), log({ ...m, timestamp: new Date().toISOString() }));
      say({ type: "assistant", uuid: `${tid}-a`, message: { id: `${tid}-m`, role: "assistant", content: [{ type: "tool_use", id: tid, name: "Bash", input: { command } }] } });
      await new Promise((r) => setTimeout(r, i === 2 ? 1500 : 50));
      say({ type: "user", uuid: `${tid}-r`, message: { role: "user", content: [{ type: "tool_result", tool_use_id: tid, is_error: i === 1, content: `output of ${command}` }] } });
    }
    reply("all steps done");
  };
  createInterface({ input: process.stdin }).on("line", (line) => {
    const m = JSON.parse(line);
    if (m.type === "user") {
      const content = m.message.content;
      const blocks = Array.isArray(content) ? content : [{ type: "text", text: content }];
      const wireText = blocks.filter((b) => b.type === "text").map((b) => b.text).join("\n");
      // Skill discovery adds a machine-specific preamble. Match fake prompts
      // against the user text while retaining the original wire transcript.
      const text = wireText.replace(/^(?:Do not load these disabled skill files: |Saturn skills available for this turn\.)[\s\S]*?\n\n/, "");
      // Reports what arrived, so a test sees the image made it through whole.
      const images = blocks.filter((b) => b.type === "image").map((b) => `${b.source.media_type} ${Buffer.from(b.source.data, "base64").length}b`);
      log({ type: "user", uuid: `u${process.pid}-${n}`, message: { role: "user", content } });
      if (images.length) reply(`echo: ${text} [${images.join(", ")}]`);
      else if (text === "/compact") {
        reply("compacted");
        out({ type: "system", subtype: "compact_boundary" });
      }
      else if (text === "do the steps") void steps();
      else if (text.startsWith("Plan only.") && text.endsWith("Draft a release checklist")) {
        if (flag("--permission-mode") !== "plan" || flag("--tools") !== "Read,Glob,Grep") reply("Missing plan policy");
        else reply("# Release checklist\n\n1. Read notes\n2. Test the build");
      } else if (text.startsWith("PLEASE IMPLEMENT THIS PLAN:\n# Release checklist")) {
        if (flag("--permission-mode")==="plan") reply("Still in plan mode");
        else {
          writeFileSync("turn-example.txt","existing draft\nrelease ready\n");
          reply("Checklist implemented.");
        }
      }
      else if (text === "Scroll history fixture") {
        for(let i=0;i<240;i++) {
          const event={type:"assistant",uuid:"history-"+i,message:{id:"history-"+i,role:"assistant",content:[{type:"text",text:"History row #"+i+"."}]}};
          out(event);
          log(event);
        }
        reply("Reached the end of history.");
      }
      else if (text === "Stream a long answer") {
        let i = 0;
        const timer = setInterval(() => {
          const event = { type: "assistant", uuid: "stream-" + i, message: { id: "stream-" + i, role: "assistant", content: [{ type: "text", text: "Streamed row #" + i + "." }] } };
          out(event);
          log(event);
          if (++i < 160) return;
          clearInterval(timer);
          reply("Reached the end of the stream.");
        }, 50);
      }
      else if (text === "Review the release notes") {
        const events = [
          { type:"assistant", uuid:"progress", message:{ id:"progress", role:"assistant", content:[{type:"text",text:"Checking the changelog."}] } },
          { type:"assistant", uuid:"inspect", message:{ id:"inspect", role:"assistant", content:[{type:"tool_use",id:"notes",name:"Read",input:{file_path:"CHANGELOG.md"}}] } },
          { type:"user", uuid:"notes-result", message:{ role:"user",content:[{type:"tool_result",tool_use_id:"notes",content:"Release notes"}] } }
        ];
        for (const event of events) { out(event); log(event); }
        reply("The release notes are up to date.");
      } else if (text.startsWith("picture")) {
        // Reads an image, links to a file, and leaves a command running.
        const data = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";
        const call = { type: "assistant", uuid: `p${process.pid}-${n}`, message: { id: `pm${process.pid}-${n}`, role: "assistant", content: [{ type: "tool_use", id: `tu-pic${n}`, name: "Read", input: { file_path: "shot.png" } }] } };
        const result = { type: "user", uuid: `r${process.pid}-${n}`, message: { role: "user", content: [{ type: "tool_result", tool_use_id: `tu-pic${n}`, content: [{ type: "image", source: { type: "base64", media_type: "image/png", data } }] }] } };
        for (const m of [call, result]) {
          out(m);
          log(m);
        }
        out({ type: "system", subtype: "background_tasks_changed", tasks: [{ id: "b1" }] });
        reply("Here it is: ![the shot](shot.png)");
      } else if (text === "simulate quota") {
        out({ type:"result", subtype:"error_during_execution", is_error:true, result:"You have hit your usage limit" });
      } else if (text === "keep working") {
        out({ type: "stream_event", event: { type: "message_start", message: { id: `busy${process.pid}` } } });
      } else if (text === "wake up") {
        // What the real CLI does when a background command ends after the turn.
        reply("on it");
        setTimeout(() => {
          out({ type: "system", subtype: "background_tasks_changed", tasks: [] });
          out({ type: "stream_event", event: { type: "message_start", message: { id: `own${process.pid}` } } });
          setTimeout(() => reply("the command ended"), 300);
        }, 300);
      } else if (text.includes("question")) {
        const input = {
          questions: [
            { question: "Which color?", header: "Color", multiSelect: false, options: [{ label: "Red", description: "warm" }, { label: "Blue", description: "cold" }] },
            { question: "Your GitHub token?", header: "Token", multiSelect: false, options: [] },
          ],
        };
        out({ type: "assistant", message: { id: "ask", role: "assistant", content: [{ type: "tool_use", id: "tu-ask", name: "AskUserQuestion", input }] } });
        out({ type: "control_request", request_id: "q1", request: { subtype: "can_use_tool", tool_name: "AskUserQuestion", input, requires_user_interaction: true } });
      } else if (text.includes("tool")) out({ type: "control_request", request_id: "r1", request: { subtype: "can_use_tool", tool_name: "Bash", input: { command: "touch x" } } });
      else reply(`echo: ${text}`);
    } else if (m.type === "control_request" && m.request.subtype === "get_settings") {
      out({ type: "control_response", response: { subtype: "success", request_id: m.request_id, response: { applied: { model: "claude-opus-5-5", effort: flag("--effort") ?? "medium" } } } });
    } else if (m.type === "control_response" && m.response.request_id === "q1") {
      const r = m.response.response;
      if (r.behavior !== "allow") return reply("skipped");
      const said = Object.entries(r.updatedInput.answers).map(([q, a]) => `"${q}"="${a}"`).join(", ");
      out({ type: "user", message: { role: "user", content: [{ type: "tool_result", tool_use_id: "tu-ask", content: `Your questions have been answered: ${said}.` }] } });
      reply(`answered ${said}`);
    } else if (m.type === "control_response") {
      reply(m.response.response.behavior === "allow" ? "ran it" : "declined");
    }
  });
}
