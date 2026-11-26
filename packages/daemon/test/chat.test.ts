import { describe, expect, it } from "bun:test";
import { mkdirSync, mkdtempSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { delegations } from "@saturn/protocol";
import type { ChatItem } from "@saturn/protocol";
import { acpTool } from "../src/chat/acp.ts";
import { ClaudeReader, claudeHistory, toolSummary } from "../src/chat/claude.ts";
import { codexHistory, codexItem, innerCommand } from "../src/chat/codex.ts";
import { accessOf, claudeSessionOf, codexRollout, codexThreadOf, descendants, parseStat } from "../src/chat/detect.ts";
import { modelLabel, modelName } from "../src/chat/driver.ts";
import { ItemBuffer } from "../src/chat/log.ts";
import { ImageStore } from "../src/images.ts";
import { inheritedEnv } from "../src/env.ts";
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

  it("names models the way people say them, with their effort", () => {
    expect(modelLabel("claude-opus-5-5", "medium")).toBe("Opus 5.5 · medium effort");
    expect(modelName("claude-haiku-4-5-20251001")).toBe("Haiku 4.5");
    expect(modelName("claude-sonnet-5")).toBe("Sonnet 5");
    expect(modelName("claude-opus-5-5[1m]")).toBe("Opus 5.5 (1M)");
    expect(modelLabel("gpt-6.2-sol", "")).toBe("gpt-6.2-sol");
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

  it("gives ACP agents a server command, and a resume command only when one is known", () => {
    const c = parseConfig({ agents: { gemini: { chat: false }, other: { run: "other --model {model} {prompt}", chat: "acp" } } });
    expect(c.agents.find((a) => a.name === "antigravity")).toMatchObject({ chat: "acp", acp: "agy acp", resume: "agy --conversation {ref} --model {model}" });
    expect(c.agents.find((a) => a.name === "gemini")).not.toHaveProperty("acp");
    expect(c.agents.find((a) => a.name === "other")).toEqual({ name: "other", run: "other --model {model} {prompt}", models: [], chat: "acp", acp: "other acp" });
  });
});

describe("acp chat", () => {
  it("merges tool call updates and recognizes a delegated task", () => {
    const first = acpTool({ toolCallId: "c1", title: "Edit /r/src/a.ts", kind: "edit", status: "pending", content: [{ type: "diff", path: "/r/src/a.ts", oldText: "a", newText: "b" }] }, undefined, "/r");
    expect(first).toMatchObject({ kind: "tool", name: "Edit", summary: "Edit src/a.ts", status: "running", output: null });
    expect(first.kind === "tool" && first.detail).toContain("src/a.ts\n--- before\na\n+++ after\nb");
    const done = acpTool({ toolCallId: "c1", status: "completed", rawOutput: { output: "ok" } }, first, "/r");
    expect(done).toMatchObject({ name: "Edit", summary: "Edit src/a.ts", status: "done", output: "ok" });

    const task = acpTool({ toolCallId: "c2", title: "delegate (saturn MCP Server)", kind: "other", status: "completed", content: [{ type: "content", content: { type: "text", text: "Started task Ab_12 with codex." } }] }, undefined, "/r");
    expect(task).toMatchObject({ name: "saturn.delegate", output: "Started task Ab_12 with codex." });
  });

  it("matches delegate calls without output to the chat's tasks in order", () => {
    const call = (id: string, name: string, output: string | null, status: "done" | "error" = "done"): ChatItem => ({ kind: "tool", id, name, summary: "", detail: "", output, status });
    const items = [call("a", "mcp_saturn_delegate", null), call("b", "mcp_saturn_delegate", null, "error"), call("c", "mcp__saturn__delegate", "Started task T1 with codex."), call("d", "mcp_saturn_delegate", null), call("e", "Shell", null)];
    expect([...delegations(items, ["T0", "T1", "T2"])]).toEqual([["c", "T1"], ["a", "T0"], ["d", "T2"]]);
  });
});

describe("finding agents in a terminal", () => {
  it("parses /proc stat lines whose name has spaces and parentheses", () => {
    const line = "42 (we (ird) name) S 7 42 42 0 -1 4194560 100 0 0 0 1 2 0 0 20 0 1 0 98765 1000 10";
    expect(parseStat(42, line)).toEqual({ pid: 42, ppid: 7, comm: "we (ird) name", ticks: 98765 });
  });

  it("reads the access level from an agent's flags", () => {
    expect(accessOf(["claude", "--permission-mode", "auto"])).toBe("auto");
    expect(accessOf(["claude", "--permission-mode=bypassPermissions"])).toBe("full");
    expect(accessOf(["codex", "--approve-for-me"])).toBe("auto");
    expect(accessOf(["codex", "--yolo"])).toBe("full");
    expect(accessOf(["claude", "--permission-mode", "acceptEdits"])).toBe("ask");
  });

  it("walks a process tree newest first", () => {
    const all = new Map(
      [
        { pid: 1, ppid: 0, comm: "init", ticks: 1 },
        { pid: 10, ppid: 1, comm: "zsh", ticks: 10 },
        { pid: 11, ppid: 10, comm: "claude", ticks: 20 },
        { pid: 12, ppid: 10, comm: "codex", ticks: 30 },
        { pid: 13, ppid: 1, comm: "other", ticks: 40 },
      ].map((p) => [p.pid, p] as const),
    );
    expect(descendants(all, 10).map((p) => p.pid)).toEqual([12, 11, 10]);
    expect(descendants(all, 99)).toEqual([]);
  });

  it("reads Claude's session registry and ignores a reused pid", () => {
    const home = mkdtempSync(join(tmpdir(), "saturn-claude-"));
    mkdirSync(join(home, "sessions"));
    writeFileSync(join(home, "sessions", "77.json"), JSON.stringify({ pid: 77, sessionId: "s-1", procStart: "500" }));
    expect(claudeSessionOf({ pid: 77, ppid: 1, comm: "claude", ticks: 500 }, home)).toBe("s-1");
    expect(claudeSessionOf({ pid: 77, ppid: 1, comm: "claude", ticks: 501 }, home)).toBeNull();
    expect(claudeSessionOf({ pid: 78, ppid: 1, comm: "claude", ticks: 500 }, home)).toBeNull();
  });

  it("finds a Codex thread by folder and time, and reads its messages", () => {
    const home = mkdtempSync(join(tmpdir(), "saturn-codex-"));
    const day = join(home, "sessions", "2026", "11", "25");
    mkdirSync(day, { recursive: true });
    const id = "01a2125f-0ee5-7e82-bf7d-a2baeed4a54b";
    const meta = (tid: string, cwd: string) => JSON.stringify({ type: "session_meta", payload: { id: tid, cwd, base_instructions: { text: "x".repeat(100_000) } } });
    const done = (item: object) => JSON.stringify({ type: "event_msg", payload: { type: "item_completed", item } });
    const file = join(day, `rollout-2026-11-25T12-02-29-${id}.jsonl`);
    writeFileSync(
      file,
      [
        meta(id, "/repo"),
        done({ type: "UserMessage", id: "u1", content: [{ type: "text", text: "go" }] }),
        done({ type: "Reasoning", id: "r1" }),
        done({ type: "AgentMessage", id: "a1", content: [{ type: "Text", text: "done" }] }),
      ].join("\n") + "\n",
    );
    writeFileSync(join(day, "rollout-2026-11-25T12-03-00-other.jsonl"), meta("other", "/elsewhere") + "\n");
    expect(codexThreadOf("/repo", 0, home)).toBe(id);
    expect(codexThreadOf("/repo", Date.now() + 60_000, home)).toBeNull();
    expect(codexThreadOf("/nope", 0, home)).toBeNull();
    expect(codexRollout(id, home)).toBe(file);
    expect(codexHistory(file)).toEqual([
      { kind: "user", id: "u1", text: "go" },
      { kind: "assistant", id: "a1", text: "done" },
    ]);
  });
});

describe("inherited environment", () => {
  it("drops what marks a process as a child of an agent session and keeps settings", () => {
    const keep = { ...process.env };
    Object.assign(process.env, { CLAUDECODE: "1", CLAUDE_CODE_SESSION_ID: "x", CLAUDE_CODE_CHILD_SESSION: "1", CLAUDE_PID: "9", CLAUDE_CODE_USE_BEDROCK: "1", CLAUDE_CONFIG_DIR: "/c" });
    try {
      const env = inheritedEnv();
      for (const k of ["CLAUDECODE", "CLAUDE_CODE_SESSION_ID", "CLAUDE_CODE_CHILD_SESSION", "CLAUDE_PID"]) expect(env[k]).toBeUndefined();
      expect(env).toMatchObject({ CLAUDE_CODE_USE_BEDROCK: "1", CLAUDE_CONFIG_DIR: "/c" });
    } finally {
      process.env = keep;
    }
  });
});

describe("images", () => {
  const PNG = Buffer.from("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==", "base64");
  const store = () => new ImageStore(join(mkdtempSync(join(tmpdir(), "saturn-img-")), "images"));

  it("stores one file per content and only hands out its own ids", () => {
    const s = store();
    const a = s.put("image/png", PNG);
    expect(s.put("image/png", PNG)).toEqual(a);
    expect(a.id).toMatch(/^[0-9a-f]{32}\.png$/);
    expect(s.read(a.id)).toEqual({ mediaType: "image/png", data: PNG.toString("base64") });
    for (const bad of ["../x.png", `${a.id}/..`, a.id.replace(".png", ".svg")]) expect(s.get(bad)).toBeNull();
    expect(() => s.put("image/svg+xml", PNG)).toThrow(/PNG, JPEG/);
    expect(() => s.put("image/png", new Uint8Array(5 * 1024 * 1024 + 1))).toThrow(/5 MB/);
  });

  it("takes images from data URLs and from files an agent points at", () => {
    const s = store();
    const id = s.inline("", `data:image/png;base64,${PNG.toString("base64")}`)!;
    expect(s.get(id)?.mediaType).toBe("image/png");
    expect(s.file(join(s.dir, id))).toBe(id);
    const outside = join(mkdtempSync(join(tmpdir(), "saturn-img-")), "shot.PNG");
    writeFileSync(outside, PNG);
    expect(s.file(outside)).toBe(id);
    expect(s.file("/nope/missing.png")).toBeNull();
  });

  it("shows the images in Codex and Claude user messages", () => {
    const s = store();
    const { id, path } = s.put("image/png", PNG);
    const item = { type: "userMessage", id: "u1", content: [{ type: "text", text: "see" }, { type: "localImage", path }] };
    expect(codexItem(item, "/r", s)).toEqual({ kind: "user", id: "u1", text: "see", images: [id] });
    expect(codexItem(item, "/r")).toEqual({ kind: "user", id: "u1", text: `see\n[image ${path}]` });

    const buf = new ItemBuffer();
    new ClaudeReader(buf, "/r", s).message({
      type: "user",
      uuid: "c1",
      message: { role: "user", content: [{ type: "image", source: { type: "base64", media_type: "image/png", data: PNG.toString("base64") } }] },
    });
    expect(buf.items()).toEqual([{ kind: "user", id: "c1", text: "", images: [id] }]);
  });
});
