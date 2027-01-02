import { afterEach, describe, expect, it } from "bun:test";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import type { Session } from "@saturn/protocol";
import { ClaudeReader, claudeHistory, claudeTranscript } from "../src/drivers/claude.ts";
import { codexHistory, codexItem, innerCommand } from "../src/drivers/codex.ts";
import { ItemBuffer } from "../src/drivers/items.ts";
import { ImageStore } from "../src/images.ts";
import {
  agentsFromConfig,
  codexModels,
  defaultAgents,
  mergeClaude,
  parseAgyModels,
  parseClaudeModels,
} from "../src/drivers/models.ts";
import {
  accessOf,
  claudeSessionOf,
  codexRollout,
  codexThreadOf,
  descendants,
  parseStat,
  type Proc,
} from "../src/drivers/detect.ts";
import { parsePiModels, piHistory, piSessionFile } from "../src/drivers/pi.ts";
import { resumeArgv } from "../src/drivers/resume.ts";

const homes: string[] = [];

afterEach(() => {
  while (homes.length) rmSync(homes.pop()!, { recursive: true, force: true });
});

function temp(): string {
  const home = mkdtempSync(join(tmpdir(), "saturn-drivers-"));
  homes.push(home);
  return home;
}

function proc(pid: number, ppid: number, comm: string, ticks: number): Proc {
  return { pid, ppid, comm, ticks };
}

function session(partial: Partial<Session> & Pick<Session, "driver" | "ref">): Session {
  return {
    id: "s1",
    projectId: "p1",
    repo: "app",
    branch: null,
    cwd: "/repo",
    kind: "agent",
    agent: partial.driver,
    model: "opus",
    modelLabel: null,
    command: [],
    title: "chat",
    titleLocked: false,
    status: "idle",
    exitCode: null,
    archived: false,
    createdAt: 0,
    lastActivity: 0,
    prompt: null,
    settledAt: null,
    summaryPath: null,
    view: "chat",
    refs: {},
    access: "auto",
    parentId: null,
    ...partial,
  };
}

describe("chat driver helpers", () => {
  it("lists each agy model once, without its thinking level", () => {
    const out = [
      "Fetching available models...",
      "gemini-4-neon-high\tGemini Neon (High)",
      "gemini-4-neon-xhigh\tGemini Neon (XHigh)",
      "gemini-pro-orchestrator\tOrchestrator (Carbon)",
      "claude-opus-5-5-low\tClaude Opus 5.5 (Low)",
      "",
    ].join("\n");
    expect(parseAgyModels(out)).toEqual(["gemini-4-neon", "gemini-pro-orchestrator", "claude-opus-5-5"]);
  });

  it("parses proc stat lines whose name has spaces and parentheses", () => {
    const line = "42 (we (ird) name) S 7 42 42 0 -1 4194560 100 0 0 0 1 2 0 0 20 0 1 0 98765 1000 10";
    expect(parseStat(42, line)).toEqual(proc(42, 7, "we (ird) name", 98765));
  });

  it("reads the access level from an agent's flags", () => {
    expect(accessOf(["claude", "--permission-mode", "auto"])).toBe("auto");
    expect(accessOf(["claude", "--permission-mode=bypassPermissions"])).toBe("full");
    expect(accessOf(["codex", "--approve-for-me"])).toBe("auto");
    expect(accessOf(["codex", "--yolo"])).toBe("full");
    expect(accessOf(["claude", "--permission-mode", "acceptEdits"])).toBe("ask");
  });

  it("walks a process tree newest first", () => {
    const all = new Map<number, Proc>(
      [
        proc(1, 0, "init", 1),
        proc(10, 1, "zsh", 10),
        proc(11, 10, "claude", 20),
        proc(12, 10, "codex", 30),
        proc(13, 1, "other", 40),
      ].map((item) => [item.pid, item]),
    );
    expect(descendants(all, 10).map((item) => item.pid)).toEqual([12, 11, 10]);
    expect(descendants(all, 99)).toEqual([]);
  });

  it("reads Claude's session registry and ignores a reused pid", () => {
    const home = temp();
    mkdirSync(join(home, "sessions"));
    writeFileSync(
      join(home, "sessions", "77.json"),
      JSON.stringify({ pid: 77, sessionId: "s-1", procStart: "500" }),
    );
    expect(claudeSessionOf(proc(77, 1, "claude", 500), home)).toBe("s-1");
    expect(claudeSessionOf(proc(77, 1, "claude", 501), home)).toBeNull();
    expect(claudeSessionOf(proc(78, 1, "claude", 500), home)).toBeNull();
  });

  it("finds a Codex thread by folder and time and reads its messages", () => {
    const home = temp();
    const day = join(home, "sessions", "2026", "11", "25");
    mkdirSync(day, { recursive: true });
    const id = "01a2125f-0ee5-7e82-bf7d-a2baeed4a54b";
    const meta = (tid: string, cwd: string) =>
      JSON.stringify({
        type: "session_meta",
        payload: { id: tid, cwd, base_instructions: { text: "x".repeat(100_000) } },
      });
    const done = (item: unknown) =>
      JSON.stringify({ type: "event_msg", payload: { type: "item_completed", item } });
    const file = join(day, `rollout-2026-11-25T12-02-29-${id}.jsonl`);
    writeFileSync(
      file,
      [
        meta(id, "/repo"),
        done({ type: "UserMessage", id: "u1", content: [{ type: "text", text: "go" }] }),
        done({ type: "Reasoning", id: "r1" }),
        done({
          type: "AgentMessage",
          id: "a1",
          content: [{ type: "Text", text: "done" }],
        }),
      ].join("\n") + "\n",
    );
    writeFileSync(
      join(day, "rollout-2026-11-25T12-03-00-other.jsonl"),
      `${meta("other", "/elsewhere")}\n`,
    );
    expect(codexThreadOf("/repo", 0, home)).toBe(id);
    expect(codexThreadOf("/repo", Date.now() + 60_000, home)).toBeNull();
    expect(codexThreadOf("/nope", 0, home)).toBeNull();
    expect(codexRollout(id, home)).toBe(file);
    expect(codexHistory(file)).toEqual([
      { kind: "user", id: "u1", text: "go" },
      { kind: "assistant", id: "a1", text: "done" },
    ]);
  });

  it("reads a Claude transcript into chat items", () => {
    const home = temp();
    const dir = join(home, "projects", "repo");
    mkdirSync(dir, { recursive: true });
    writeFileSync(
      join(dir, "abc.jsonl"),
      [
        JSON.stringify({
          type: "user",
          uuid: "u1",
          message: { role: "user", content: "hello" },
        }),
        JSON.stringify({
          type: "assistant",
          uuid: "a1",
          message: {
            id: "msg",
            role: "assistant",
            content: [{ type: "text", text: "hi" }],
          },
        }),
      ].join("\n"),
    );
    expect(claudeTranscript("abc", join(home, "projects"))).toBe(join(dir, "abc.jsonl"));
    expect(claudeHistory(join(dir, "abc.jsonl"), "/repo")).toEqual([
      { kind: "user", id: "u1", text: "hello" },
      { kind: "assistant", id: "msg:text:0", text: "hi" },
    ]);
  });

  it("reads the active Pi session branch", () => {
    const home = temp();
    const dir = join(home, "--repo--");
    mkdirSync(dir, { recursive: true });
    const file = join(dir, "2026_sess.jsonl");
    writeFileSync(
      file,
      [
        JSON.stringify({ type: "session", id: "sess" }),
        JSON.stringify({
          type: "message",
          id: "1",
          parentId: null,
          message: { role: "user", content: "one" },
        }),
        JSON.stringify({
          type: "message",
          id: "2",
          parentId: "1",
          message: { role: "assistant", content: [{ type: "text", text: "two" }] },
        }),
      ].join("\n"),
    );
    expect(piSessionFile("sess", home)).toBe(file);
    expect(piHistory(file, "/repo")).toEqual([
      { kind: "user", id: "m0", text: "one" },
      { kind: "assistant", id: "pi-1-0", text: "two" },
    ]);
  });

  it("builds driver-specific resume argv", () => {
    expect(resumeArgv(session({ driver: "claude", ref: "abc" }), "claude", null)).toEqual([
      "claude",
      "--resume",
      "abc",
      "--model",
      "opus",
      "--permission-mode",
      "auto",
    ]);
    expect(resumeArgv(session({ driver: "codex", ref: "tid" }), "codex", null)).toEqual([
      "codex",
      "resume",
      "tid",
      "-m",
      "opus",
      "--approve-for-me",
    ]);
    const pi = resumeArgv(session({ driver: "pi", ref: "sess" }), "pi", null, temp());
    expect(pi.slice(0, 4)).toEqual(["pi", "--session", "sess", "--model"]);
    expect(pi).toContain("--saturn-access");
    expect(innerCommand("zsh -lc 'echo hi'")).toBe("echo hi");
    expect(parsePiModels("provider model\nanthropic opus\n")).toEqual(["anthropic/opus"]);
  });

  it("shows the images in Codex and Claude user messages", () => {
    const home = temp();
    const store = new ImageStore(join(home, "images"));
    const png = Buffer.from(
      "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==",
      "base64",
    );
    const img = store.put("image/png", png);
    const item = {
      type: "userMessage",
      id: "u1",
      content: [
        { type: "text", text: "see" },
        { type: "localImage", path: img.path },
      ],
    };
    expect(codexItem(item, "/r", store)).toEqual({
      kind: "user",
      id: "u1",
      text: "see",
      images: [img.id],
    });
    expect(codexItem(item, "/r", null)).toEqual({
      kind: "user",
      id: "u1",
      text: `see\n[image ${img.path}]`,
    });
    const buf = new ItemBuffer();
    new ClaudeReader("/r", store).message(buf, {
      type: "user",
      uuid: "c1",
      message: {
        role: "user",
        content: [
          {
            type: "image",
            source: { type: "base64", media_type: "image/png", data: png.toString("base64") },
          },
        ],
      },
    });
    expect(buf.items()).toEqual([
      { kind: "user", id: "c1", text: "", images: [img.id] },
    ]);
  });

  it("reads the models Claude and Codex report", () => {
    const answer = {
      type: "control_response",
      response: {
        response: {
          models: [
            { value: "default", resolvedModel: "claude-opus-5-5" },
            { value: "opus", resolvedModel: "claude-opus-5-5" },
            { value: "sonnet", resolvedModel: "claude-sonnet-6" },
            { value: "claude-opus-4-8", resolvedModel: "claude-opus-4-8", overflow: true },
          ],
        },
      },
    };
    expect(
      mergeClaude(
        ["claude-opus-5-6", "claude-sonnet-5-5", "claude-haiku-5-5"],
        parseClaudeModels(answer),
      ),
    ).toEqual([
      "claude-opus-5-6",
      "claude-opus-5-5",
      "claude-sonnet-6",
      "claude-sonnet-5-5",
      "claude-haiku-5-5",
    ]);
    const home = temp();
    const file = join(home, "models_cache.json");
    expect(codexModels(file).models).toEqual([]);
    writeFileSync(
      file,
      JSON.stringify({
        models: [
          { slug: "b", priority: 2, visibility: "list" },
          { slug: "hidden", priority: 0, visibility: "hide" },
          {
            slug: "a",
            priority: 1,
            visibility: "list",
            supported_reasoning_levels: [
              { effort: "high" },
              { effort: "persistent" },
              { effort: "unknown" },
            ],
          },
        ],
      }),
    );
    const listed = codexModels(file);
    expect(listed.models).toEqual(["a", "b"]);
    expect(listed.efforts.a).toEqual(["high", "persistent"]);
  });

  it("keeps a model list written in config.toml", () => {
    const agents = agentsFromConfig(
      '[agents.claude]\nmodels = ["claude-opus-5-5"]\n',
    );
    const claude = agents.find((agent) => agent.name === "claude");
    expect(claude?.models).toEqual(["claude-opus-5-5"]);
    expect(defaultAgents().find((agent) => agent.name === "pi")?.models).toEqual([]);
  });
});
