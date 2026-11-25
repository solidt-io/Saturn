import { describe, expect, it } from "vitest";
import { mkdtempSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { ClaudeReader, claudeHistory, toolSummary } from "../src/chat/claude.ts";
import { codexItem, innerCommand } from "../src/chat/codex.ts";
import { ItemBuffer } from "../src/chat/log.ts";
import { parseConfig } from "../src/config.ts";

const ev = (event: object) => ({ type: "stream_event", event, parent_tool_use_id: null });

describe("claude chat", () => {
  it("replaces streamed text with the finished message under the same id", () => {
    const buf = new ItemBuffer();
    const r = new ClaudeReader(buf, "/repo");
    r.stream(ev({ type: "message_start", message: { id: "m1" } }));
    r.stream(ev({ type: "content_block_start", index: 0, content_block: { type: "thinking" } }));
    r.stream(ev({ type: "content_block_delta", index: 0, delta: { type: "thinking_delta", thinking: "hm" } }));
    r.stream(ev({ type: "content_block_start", index: 1, content_block: { type: "text" } }));
    r.stream(ev({ type: "content_block_delta", index: 1, delta: { type: "text_delta", text: "Hel" } }));
    expect(buf.items().map((i) => i.kind)).toEqual(["reasoning", "assistant"]);
    expect(buf.items()[1]).toMatchObject({ text: "Hel" });
    r.message({ type: "assistant", message: { id: "m1", content: [{ type: "thinking", thinking: "hmm" }, { type: "text", text: "Hello" }] } });
    expect(buf.items()).toEqual([
      { kind: "reasoning", id: "m1:think:0", text: "hmm" },
      { kind: "assistant", id: "m1:text:0", text: "Hello" },
    ]);
  });

  it("pairs tool calls with their results and hides what the user did not write", () => {
    const buf = new ItemBuffer();
    const r = new ClaudeReader(buf, "/repo");
    r.message({ type: "user", uuid: "u1", message: { content: "<command-name>/clear</command-name>" } });
    r.message({ type: "user", uuid: "u2", message: { content: "Fix it" } });
    r.message({ type: "assistant", message: { id: "m1", content: [{ type: "tool_use", id: "t1", name: "Edit", input: { file_path: "/repo/src/a.ts", old_string: "a", new_string: "b" } }] } });
    expect(buf.get("t1")).toMatchObject({ kind: "tool", summary: "src/a.ts", status: "running", output: null });
    r.message({ type: "user", message: { content: [{ type: "tool_result", tool_use_id: "t1", content: [{ type: "text", text: "ok" }] }] } });
    r.message({ type: "assistant", isSidechain: true, message: { id: "m2", content: [{ type: "text", text: "subagent" }] } });
    r.message({ type: "assistant", parent_tool_use_id: "t9", message: { id: "m3", content: [{ type: "text", text: "nested" }] } });
    expect(buf.items().map((i) => i.kind)).toEqual(["user", "tool"]);
    expect(buf.get("t1")).toMatchObject({ output: "ok", status: "done" });
  });

  it("reads a transcript file and skips lines it does not know", () => {
    const f = join(mkdtempSync(join(tmpdir(), "saturn-chat-")), "s.jsonl");
    const lines = [
      { type: "summary", summary: "x" },
      { type: "user", uuid: "u1", message: { role: "user", content: "hi" } },
      { type: "assistant", uuid: "a1", message: { id: "m1", content: [{ type: "thinking", thinking: "" }, { type: "text", text: "hello" }] } },
    ];
    writeFileSync(f, lines.map((l) => JSON.stringify(l)).join("\n") + "\nnot json\n");
    expect(claudeHistory(f, "/repo")).toEqual([
      { kind: "user", id: "u1", text: "hi" },
      { kind: "assistant", id: "m1:text:0", text: "hello" },
    ]);
  });

  it("summarises tools by what they touch", () => {
    expect(toolSummary("Bash", { command: "pnpm test\nmore" }, "/r")).toBe("pnpm test");
    expect(toolSummary("Grep", { pattern: "foo", path: "/r/src" }, "/r")).toBe("foo in src");
    expect(toolSummary("mcp__x__y", { q: "find me" }, "/r")).toBe("find me");
  });
});

describe("codex chat", () => {
  it("unwraps the shell codex runs commands in", () => {
    expect(innerCommand(`/bin/zsh -lc 'echo '\\''hi'\\'' > a'`)).toBe(`echo 'hi' > a`);
    expect(innerCommand("ls -la")).toBe("ls -la");
  });

  it("maps thread items to chat items", () => {
    expect(
      codexItem(
        { type: "commandExecution", id: "c1", command: "bash -lc 'cat a.txt'", commandActions: [{ command: "cat a.txt" }], aggregatedOutput: "hi", exitCode: 0, status: "completed" },
        "/r",
      ),
    ).toEqual({ kind: "tool", id: "c1", name: "Shell", summary: "cat a.txt", detail: "cat a.txt", output: "hi", status: "done" });
    expect(codexItem({ type: "commandExecution", id: "c2", command: "false", exitCode: 1, status: "failed" }, "/r")).toMatchObject({ status: "error" });
    expect(codexItem({ type: "fileChange", id: "f1", changes: [{ path: "/r/src/a.ts", kind: "update", diff: "@@ -1 +1 @@" }], status: "inProgress" }, "/r")).toMatchObject({
      name: "Edit",
      summary: "src/a.ts",
      status: "running",
    });
    expect(codexItem({ type: "reasoning", id: "r1", summary: ["a", "b"], content: [] }, "/r")).toEqual({ kind: "reasoning", id: "r1", text: "a\n\nb" });
    expect(codexItem({ type: "userMessage", id: "u1", content: [{ type: "text", text: "go" }] }, "/r")).toEqual({ kind: "user", id: "u1", text: "go" });
    expect(codexItem({ type: "mcpToolCall", id: "m1", server: "notes", tool: "search", arguments: { q: "x" }, result: { content: [{ type: "text", text: "found" }] }, status: "completed" }, "/r")).toMatchObject({
      name: "notes.search",
      output: "found",
      status: "done",
    });
    expect(codexItem({ type: "somethingNew", id: "x" }, "/r")).toBeNull();
  });
});

describe("chat config", () => {
  it("knows which agents can chat and lets config change it", () => {
    const c = parseConfig({ agents: { claude: { chat: false }, mine: { run: "mycodex {prompt}", chat: "codex" } } });
    expect(c.agents.find((a) => a.name === "claude")?.chat).toBeUndefined();
    expect(c.agents.find((a) => a.name === "codex")?.chat).toBe("codex");
    expect(c.agents.find((a) => a.name === "mine")?.chat).toBe("codex");
  });
});
