/** Pi in RPC mode: one long-lived `pi --mode rpc` per chat, with JSON lines on stdin and stdout. */
import {
  existsSync,
  mkdirSync,
  readdirSync,
  readFileSync,
  statSync,
  writeFileSync,
} from "node:fs";
import { homedir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import type {
  Access,
  ApprovalDecision,
  ChatAnswers,
  ChatApproval,
  ChatItem,
  ChatQuestion,
  Effort,
} from "@saturn/protocol";
import type { ImageStore } from "./images.ts";
import type { SaturnPaths } from "./home.ts";

const MCP_ENV = "SATURN_PI_MCP";
const PLAN_INSTRUCTION =
  "Plan only. Inspect without editing files or running commands. Ask for clarification if needed. Return a proposed Markdown plan with a title, implementation steps and tests. Wait for explicit approval before implementing.\n\n";
const SECRET =
  /\b(passwords?|passphrase|passcode|passwd|adgangskode\w*|kodeord\w*|api[ _-]?(key|nøgle)|access[ _-]?token|token|secrets?|private[ _-]?key|credentials?)\b/i;
const MARKERS =
  /^(CLAUDECODE|CLAUDE_CODE_(ENTRYPOINT|SESSION_ID|SESSION_ATTENDED|CHILD_.*|MESSAGING_.*|EXECPATH)|CLAUDE_PID|CLAUDE_AGENT_SDK_VERSION|CODEX_THREAD_ID|CODEX_SANDBOX.*)$/;

const EXTENSION = readFileSync(
  join(dirname(fileURLToPath(import.meta.url)), "../../../crates/saturn-chat/src/pi-extension.js"),
  "utf8",
);

export type PiPrompt = { text: string; images: { id: string }[]; plan?: boolean };

export type PiHooks = {
  items(): ChatItem[];
  setItems(items: ChatItem[]): void;
  upsert(item: ChatItem): void;
  append(id: string, text: string): void;
  get(id: string): ChatItem | undefined;
  notice(text: string, tone: "info" | "error"): void;
  setBusy(busy: boolean): void;
  setReady(ready: boolean): void;
  ask(approval: ChatApproval): void;
  answered(id: string): void;
  context(used: number | null | undefined, limit: number | null | undefined, reset: boolean): void;
  ref(id: string): void;
  model(label: string): void;
  exit(error: string | null): void;
};

export type PiOpts = {
  bin: string;
  cwd: string;
  model?: string | null;
  effort?: Effort | "default" | null;
  ref?: string | null;
  access: Access;
  env?: Record<string, string>;
  mcp?: { name: string; command: string; args: string[]; env: Record<string, string> } | null;
  images: ImageStore;
  paths: SaturnPaths;
  label?: string;
  prefix?: ChatItem[];
};

type Json = Record<string, unknown>;
type Ask = { kind: "confirm" } | { kind: "select"; options: string[] } | { kind: "text" };

function obj(value: unknown): Json {
  return value && typeof value === "object" && !Array.isArray(value) ? (value as Json) : {};
}

function str(value: unknown, key: string): string {
  const field = obj(value)[key];
  return typeof field === "string" ? field : "";
}

function arr(value: unknown, key: string): unknown[] {
  const field = obj(value)[key];
  return Array.isArray(field) ? field : [];
}

function truthy(value: unknown): boolean {
  if (value == null || value === false || value === 0 || value === "") return false;
  return true;
}

function truncate(text: string, n: number): string {
  return text.length <= n ? text : text.slice(0, n);
}

function firstLine(text: string, n: number): string {
  return truncate(text.trim().split("\n")[0] ?? "", n);
}

function rel(path: string, cwd: string): string {
  return path.startsWith(`${cwd}/`) ? path.slice(cwd.length + 1) : path;
}

function visiblePrompt(text: string): string {
  return text.startsWith(PLAN_INSTRUCTION) ? text.slice(PLAN_INSTRUCTION.length) : text;
}

export function piThinking(effort: Effort | "default" | null | undefined): string | null {
  if (!effort || effort === "default" || effort === "ultra" || effort === "persistent") return null;
  return effort;
}

export function piAccessArgs(paths: SaturnPaths, access: Access): string[] {
  mkdirSync(paths.state, { recursive: true });
  const file = join(paths.state, "pi-saturn.js");
  const current = existsSync(file) ? readFileSync(file, "utf8") : "";
  if (current !== EXTENSION) writeFileSync(file, EXTENSION);
  return ["-e", file, "--saturn-access", access];
}

function inheritedEnv(): Record<string, string> {
  const env: Record<string, string> = {};
  for (const [key, value] of Object.entries(process.env)) {
    if (value != null && !MARKERS.test(key)) env[key] = value;
  }
  return env;
}

function toolSummary(name: string, args: Json, cwd: string): string {
  const path = rel(str(args, "path"), cwd);
  switch (name) {
    case "bash":
      return firstLine(str(args, "command"), 120);
    case "read":
    case "write":
    case "edit":
      return path;
    case "ls":
      return path || ".";
    case "grep":
    case "find":
      return path ? `${str(args, "pattern")} in ${path}` : str(args, "pattern");
    default: {
      const first = Object.values(args).find((value) => typeof value === "string");
      return typeof first === "string" ? firstLine(first, 120) : "";
    }
  }
}

function toolDetail(name: string, args: Json): string {
  switch (name) {
    case "bash":
      return str(args, "command");
    case "write":
      return `${str(args, "path")}\n${str(args, "content")}`;
    case "edit":
      return [
        str(args, "path"),
        ...arr(args, "edits").map((edit) => {
          const item = obj(edit);
          return `--- old\n${str(item, "oldText")}\n+++ new\n${str(item, "newText")}`;
        }),
      ].join("\n");
    default:
      return JSON.stringify(args, null, 2);
  }
}

function resultText(value: unknown): string {
  if (typeof value === "string") return value;
  const content = obj(value).content ?? value;
  if (typeof content === "string") return content;
  if (!Array.isArray(content)) return "";
  return content
    .map((block) => {
      const item = obj(block);
      return str(item, "type") === "text" ? str(item, "text") : `[${str(item, "type")}]`;
    })
    .join("\n");
}

function resultImages(value: unknown, images: ImageStore): string[] {
  return arr(value, "content")
    .map(obj)
    .filter((block) => str(block, "type") === "image")
    .map((block) => images.inline(str(block, "mimeType"), str(block, "data")))
    .filter((id): id is string => !!id);
}

function toolItem(id: string, name: string, args: Json, cwd: string): ChatItem {
  return {
    kind: "tool",
    id,
    name,
    summary: toolSummary(name, args, cwd),
    detail: toolDetail(name, args),
    output: null,
    status: "running",
  };
}

function finishTool(
  items: ChatItem[],
  id: string,
  result: unknown,
  failed: boolean,
  images: ImageStore,
): ChatItem[] {
  const out = resultText(result);
  return items.map((item) => {
    if (item.kind !== "tool" || item.id !== id) return item;
    const pictured = resultImages(result, images);
    return {
      ...item,
      output: out || null,
      status: failed ? "error" : "done",
      ...(pictured.length ? { images: pictured } : {}),
    };
  });
}

function userText(content: unknown, images: ImageStore): { text: string; ids: string[] } {
  if (typeof content === "string") return { text: visiblePrompt(content), ids: [] };
  if (!Array.isArray(content)) return { text: "", ids: [] };
  const text: string[] = [];
  const ids: string[] = [];
  for (const raw of content) {
    const block = obj(raw);
    if (str(block, "type") === "text") text.push(str(block, "text"));
    else if (str(block, "type") === "image") {
      const id = images.inline(str(block, "mimeType"), str(block, "data"));
      if (id) ids.push(id);
      else text.push("[image]");
    }
  }
  return { text: visiblePrompt(text.join("\n")), ids };
}

/** Pi messages as chat items. Live events and replay share an assistant ordinal. */
export function piItems(messages: unknown[], cwd: string, images: ImageStore): ChatItem[] {
  const items: ChatItem[] = [];
  const upsert = (item: ChatItem) => {
    const index = items.findIndex((entry) => entry.id === item.id);
    if (index >= 0) items[index] = item;
    else items.push(item);
  };
  let ordinal = 0;
  messages.forEach((raw, i) => {
    const message = obj(raw);
    switch (str(message, "role")) {
      case "user": {
        const { text, ids } = userText(message.content, images);
        upsert({
          kind: "user",
          id: `m${i}`,
          text,
          ...(ids.length ? { images: ids } : {}),
        });
        break;
      }
      case "assistant": {
        ordinal += 1;
        const key = `pi-${ordinal}`;
        arr(message, "content").forEach((rawBlock, j) => {
          const block = obj(rawBlock);
          const id = `${key}-${j}`;
          if (str(block, "type") === "text" && str(block, "text").trim()) {
            upsert({ kind: "assistant", id, text: str(block, "text") });
          } else if (str(block, "type") === "thinking" && str(block, "thinking").trim()) {
            upsert({ kind: "reasoning", id, text: str(block, "thinking") });
          } else if (str(block, "type") === "toolCall") {
            upsert(toolItem(str(block, "id"), str(block, "name"), obj(block.arguments), cwd));
          }
        });
        if (str(message, "stopReason") === "error" && str(message, "errorMessage")) {
          upsert({
            kind: "notice",
            id: `m${i}-error`,
            text: str(message, "errorMessage"),
            tone: "error",
          });
        }
        break;
      }
      case "toolResult": {
        const next = finishTool(
          items,
          str(message, "toolCallId"),
          message,
          truthy(message.isError),
          images,
        );
        items.splice(0, items.length, ...next);
        break;
      }
      case "bashExecution": {
        const code = typeof message.exitCode === "number" ? message.exitCode : null;
        upsert({
          kind: "tool",
          id: `m${i}`,
          name: "bash",
          summary: firstLine(str(message, "command"), 120),
          detail: str(message, "command"),
          output: str(message, "output") || null,
          status: code === 0 ? "done" : "error",
        });
        break;
      }
      case "compactionSummary":
        upsert({ kind: "notice", id: `m${i}`, text: "Context compacted", tone: "info" });
        break;
    }
  });
  return items.map((item) =>
    item.kind === "tool" && item.status === "running" ? { ...item, status: "error" } : item,
  );
}

export function piSessionsDir(): string {
  if (process.env.PI_CODING_AGENT_SESSION_DIR) return process.env.PI_CODING_AGENT_SESSION_DIR;
  const agent = process.env.PI_CODING_AGENT_DIR || join(homedir(), ".pi/agent");
  return join(agent, "sessions");
}

export function piSessionFile(ref: string, dir: string): string | null {
  if (!existsSync(dir)) return null;
  const suffix = `_${ref}.jsonl`;
  for (const folder of readdirSync(dir)) {
    const path = join(dir, folder);
    try {
      if (!statSync(path).isDirectory()) continue;
    } catch {
      continue;
    }
    for (const file of readdirSync(path)) {
      if (file.endsWith(suffix)) return join(path, file);
    }
  }
  return null;
}

export function piHistory(file: string, cwd: string, images: ImageStore): ChatItem[] {
  const entries = readFileSync(file, "utf8")
    .split("\n")
    .map((line) => {
      try {
        return JSON.parse(line) as Json;
      } catch {
        return null;
      }
    })
    .filter((entry): entry is Json => !!entry && str(entry, "type") !== "session");
  const byId = new Map(entries.map((entry) => [str(entry, "id"), entry]));
  const chain: Json[] = [];
  let current: Json | undefined = entries.at(-1);
  while (current) {
    chain.push(current);
    const parent = current.parentId;
    current = typeof parent === "string" ? byId.get(parent) : undefined;
    if (chain.length > entries.length) break;
  }
  const messages = chain
    .reverse()
    .filter((entry) => str(entry, "type") === "message")
    .map((entry) => entry.message);
  return piItems(messages, cwd, images);
}

function modelLabel(model: string, effort: string): string {
  const parts: string[] = [];
  if (model) parts.push(model);
  if (effort) parts.push(`${effort} effort`);
  return parts.join(" · ");
}

function exitMessage(name: string, stopping: boolean, code: number | null, stderr: string): string | null {
  if (stopping || code === 0) return null;
  const tail = stderr
    .split("\n")
    .filter((line) => line.trim())
    .slice(-3)
    .join(" ")
    .slice(0, 400);
  return `${name} stopped${code == null ? "" : ` with code ${code}`}${tail ? `: ${tail}` : ""}`;
}

function asksSecret(text: string): boolean {
  return SECRET.test(text);
}

export class PiDriver {
  readonly proc: ReturnType<typeof Bun.spawn>;
  private readonly hooks: PiHooks;
  private readonly opts: PiOpts;
  private readonly pending = new Map<string, (result: { ok: true; data: unknown } | { ok: false; error: string }) => void>();
  private readonly asks = new Map<string, Ask>();
  private readonly queue: PiPrompt[] = [];
  private readonly early: ChatItem[] = [];
  private next = 1;
  private msg = 0;
  private open = false;
  private stopping = false;
  private running = true;
  private stderr = "";
  private label = "";
  private readyWait: Promise<void>;
  private resolveReady: (() => void) | null = null;
  private rejectReady: ((error: Error) => void) | null = null;

  constructor(opts: PiOpts, hooks: PiHooks) {
    this.opts = opts;
    this.hooks = hooks;
    const args = ["--mode", "rpc"];
    if (opts.model) args.push("--model", opts.model);
    const thinking = piThinking(opts.effort);
    if (thinking) args.push("--thinking", thinking);
    if (opts.ref) args.push("--session-id", opts.ref);
    args.push(...piAccessArgs(opts.paths, opts.access));
    const env = { ...inheritedEnv(), ...(opts.env ?? {}) };
    if (opts.mcp) env[MCP_ENV] = JSON.stringify(opts.mcp);
    this.proc = Bun.spawn([opts.bin, ...args], {
      cwd: opts.cwd,
      stdin: "pipe",
      stdout: "pipe",
      stderr: "pipe",
      env,
    });
    this.readyWait = new Promise((resolve, reject) => {
      this.resolveReady = resolve;
      this.rejectReady = reject;
    });
    void this.readStdout();
    void this.readStderr();
    void this.watchExit();
    void this.start();
  }

  ready(): Promise<void> {
    return this.readyWait;
  }

  alive(): boolean {
    return this.running;
  }

  send(prompt: PiPrompt): void {
    const seq = this.next++;
    const item: ChatItem = {
      kind: "user",
      id: `local-${Date.now()}-${seq}`,
      text: visiblePrompt(prompt.text),
      ...(prompt.images.length ? { images: prompt.images.map((image) => image.id) } : {}),
    };
    if (!this.open) {
      this.early.push(item);
      this.queue.push(prompt);
    }
    this.hooks.upsert(item);
    this.hooks.setBusy(true);
    if (this.open) this.prompt(prompt);
  }

  compact(): void {
    this.hooks.setBusy(true);
    void this.call({ type: "compact" }).then(
      () => this.hooks.setBusy(false),
      (error: Error) => {
        this.hooks.notice(error.message, "error");
        this.hooks.setBusy(false);
      },
    );
  }

  interrupt(): void {
    this.queue.length = 0;
    for (const id of [...this.asks.keys()]) this.reply(id, { cancelled: true });
    this.write({ type: "clear_queue" });
    this.write({ type: "abort" });
  }

  approve(id: string, decision: ApprovalDecision): void {
    const ask = this.asks.get(id);
    if (!ask) return;
    const allow = decision !== "deny";
    if (ask.kind === "confirm") this.reply(id, { confirmed: allow });
    else if (ask.kind === "select" && allow && ask.options[0]) this.reply(id, { value: ask.options[0] });
    else this.reply(id, { cancelled: true });
  }

  answer(id: string, answers: ChatAnswers): void {
    const ask = this.asks.get(id);
    if (!ask) return;
    if (ask.kind === "confirm") {
      this.approve(id, "allow");
      return;
    }
    const value = answers.value?.[0];
    this.reply(id, value ? { value } : { cancelled: true });
  }

  stop(): void {
    this.stopping = true;
    try {
      this.proc.stdin && typeof this.proc.stdin !== "number" && this.proc.stdin.end();
    } catch {
      // The process may already have closed stdin.
    }
    this.proc.kill();
  }

  private async start(): Promise<void> {
    try {
      const state = obj(await this.call({ type: "get_state" }));
      const sid = str(state, "sessionId");
      if (sid && this.opts.ref !== sid) this.hooks.ref(sid);
      const model = obj(state.model);
      const limit = typeof model.contextWindow === "number" ? model.contextWindow : undefined;
      this.hooks.context(undefined, limit ?? null, false);
      const name = str(model, "name") || str(model, "id");
      this.reportModel(name, str(state, "thinkingLevel"));
      let history: ChatItem[] | null = null;
      if (this.opts.ref) {
        const result = obj(await this.call({ type: "get_messages" }));
        const messages = arr(result, "messages");
        this.msg = messages.filter((message) => str(message, "role") === "assistant").length;
        history = piItems(messages, this.opts.cwd, this.opts.images);
      }
      const queue = this.queue.splice(0);
      const early = this.early.splice(0);
      this.open = true;
      const prefix = this.opts.prefix ?? [];
      let items = history ?? (this.hooks.items().length ? this.hooks.items() : []);
      if (prefix.length) {
        const native = items.filter((item) => !prefix.some((saved) => saved.id === item.id));
        items = [...prefix, ...native];
      }
      for (const item of early) {
        if (!items.some((entry) => entry.id === item.id)) items.push(item);
      }
      this.hooks.setItems(items);
      this.hooks.setReady(true);
      if (queue.length) this.hooks.setBusy(true);
      this.resolveReady?.();
      for (const prompt of queue) this.prompt(prompt);
    } catch (error) {
      const message = error instanceof Error ? error.message : String(error);
      this.hooks.notice(message, "error");
      this.hooks.setBusy(false);
      this.hooks.setReady(true);
      this.rejectReady?.(error instanceof Error ? error : new Error(message));
      this.stop();
    }
  }

  private prompt(prompt: PiPrompt): void {
    const images = prompt.images
      .map((image) => {
        try {
          const stored = this.opts.images.read(image.id);
          return { type: "image", data: stored.data, mimeType: stored.mediaType };
        } catch {
          return null;
        }
      })
      .filter((image): image is { type: string; data: string; mimeType: string } => !!image);
    const command: Json = {
      type: "prompt",
      message: prompt.text,
      streamingBehavior: "steer",
    };
    if (images.length) command.images = images;
    void this.request(command).then((result) => {
      if (!result.ok) {
        this.hooks.notice(result.error, "error");
        this.hooks.setBusy(false);
        return;
      }
      if (str(result.data, "disposition") === "handled") this.hooks.setBusy(false);
    });
  }

  private reportModel(model: string, thinking: string): void {
    const effort = thinking === "off" ? "" : thinking;
    const label = modelLabel(model, effort);
    if (!label || this.label === label) return;
    this.label = label;
    this.hooks.model(label);
  }

  private write(command: Json): void {
    if (!this.proc.stdin || typeof this.proc.stdin === "number") return;
    this.proc.stdin.write(`${JSON.stringify(command)}\n`);
  }

  private request(command: Json): Promise<{ ok: true; data: unknown } | { ok: false; error: string }> {
    const id = `s${this.next++}`;
    if (!this.running) return Promise.resolve({ ok: false, error: this.gone() });
    return new Promise((resolve) => {
      this.pending.set(id, resolve);
      this.write({ ...command, id });
    });
  }

  private async call(command: Json): Promise<unknown> {
    const result = await this.request(command);
    if (!result.ok) throw new Error(result.error);
    return result.data;
  }

  private gone(): string {
    return exitMessage(this.opts.label ?? "pi", false, null, this.stderr) ?? `${this.opts.label ?? "pi"} stopped`;
  }

  private async readStdout(): Promise<void> {
    if (!this.proc.stdout || typeof this.proc.stdout === "number") return;
    const reader = this.proc.stdout.getReader();
    const decoder = new TextDecoder();
    let buf = "";
    while (true) {
      const { done, value } = await reader.read();
      if (done) break;
      buf += decoder.decode(value, { stream: true });
      let nl = buf.indexOf("\n");
      while (nl >= 0) {
        this.onLine(buf.slice(0, nl));
        buf = buf.slice(nl + 1);
        nl = buf.indexOf("\n");
      }
    }
  }

  private async readStderr(): Promise<void> {
    if (!this.proc.stderr || typeof this.proc.stderr === "number") return;
    const reader = this.proc.stderr.getReader();
    const decoder = new TextDecoder();
    while (true) {
      const { done, value } = await reader.read();
      if (done) break;
      this.stderr = `${this.stderr}${decoder.decode(value, { stream: true })}`.slice(-4000);
    }
  }

  private async watchExit(): Promise<void> {
    const code = await this.proc.exited;
    this.onExit(code);
  }

  private onLine(line: string): void {
    if (!line.trim()) return;
    let message: Json;
    try {
      message = JSON.parse(line) as Json;
    } catch {
      return;
    }
    if (str(message, "type") === "response") {
      const reply = this.pending.get(str(message, "id"));
      if (!reply) return;
      this.pending.delete(str(message, "id"));
      if (message.success === true) reply({ ok: true, data: message.data });
      else {
        reply({
          ok: false,
          error: str(message, "error") || `${this.opts.label ?? "pi"} refused ${str(message, "command")}`,
        });
      }
      return;
    }
    if (str(message, "type") === "extension_ui_request") {
      this.onUi(message);
      return;
    }
    this.onEvent(message);
  }

  private onEvent(message: Json): void {
    const key = `pi-${this.msg}`;
    switch (str(message, "type")) {
      case "agent_start":
        this.hooks.setBusy(true);
        break;
      case "agent_settled":
        this.hooks.setBusy(false);
        break;
      case "message_start":
        if (str(obj(message.message), "role") === "assistant") this.msg += 1;
        break;
      case "message_update": {
        const event = obj(message.assistantMessageEvent);
        const id = `${key}-${String(event.contentIndex ?? "")}`;
        const kind = str(event, "type");
        const delta = kind === "text_delta" || kind === "thinking_delta";
        const end = kind === "text_end" || kind === "thinking_end";
        const thinking = kind === "thinking_delta" || kind === "thinking_end";
        if (!delta && !end) return;
        const text = delta ? str(event, "delta") : str(event, "content");
        const item = (value: string): ChatItem =>
          thinking ? { kind: "reasoning", id, text: value } : { kind: "assistant", id, text: value };
        if (end) {
          if (text.trim()) this.hooks.upsert(item(text));
        } else if (text) {
          if (!this.hooks.get(id)) this.hooks.upsert(item(""));
          this.hooks.append(id, text);
        }
        break;
      }
      case "message_end": {
        const body = obj(message.message);
        if (str(body, "role") !== "assistant") return;
        arr(body, "content").forEach((raw, j) => {
          const block = obj(raw);
          const id = `${key}-${j}`;
          if (str(block, "type") === "text" && str(block, "text").trim()) {
            this.hooks.upsert({ kind: "assistant", id, text: str(block, "text") });
          } else if (str(block, "type") === "thinking" && str(block, "thinking").trim()) {
            this.hooks.upsert({ kind: "reasoning", id, text: str(block, "thinking") });
          }
        });
        if (str(body, "stopReason") === "error" && str(body, "errorMessage")) {
          this.hooks.notice(str(body, "errorMessage"), "error");
        }
        const usage = obj(body.usage);
        const n = (field: string) => {
          const value = usage[field];
          return typeof value === "number" ? Math.max(0, Math.floor(value)) : 0;
        };
        const used = n("input") + n("output") + n("cacheRead") + n("cacheWrite");
        if (used > 0) this.hooks.context(used, undefined, false);
        this.reportModel(str(body, "model"), str(body, "thinkingLevel"));
        break;
      }
      case "tool_execution_start":
        this.hooks.upsert(
          toolItem(str(message, "toolCallId"), str(message, "toolName"), obj(message.args), this.opts.cwd),
        );
        break;
      case "tool_execution_update": {
        const current = this.hooks.get(str(message, "toolCallId"));
        if (current?.kind !== "tool") return;
        const out = resultText(message.partialResult);
        this.hooks.upsert({ ...current, output: out || null, status: "running" });
        break;
      }
      case "tool_execution_end": {
        const id = str(message, "toolCallId");
        if (!this.hooks.get(id)) {
          this.hooks.upsert(toolItem(id, str(message, "toolName"), obj(message.args), this.opts.cwd));
        }
        const items = finishTool(
          this.hooks.items(),
          id,
          message.result,
          truthy(message.isError),
          this.opts.images,
        );
        const updated = items.find((item) => item.id === id);
        if (updated) this.hooks.upsert(updated);
        break;
      }
      case "auto_retry_end":
        if (message.success === false) this.hooks.notice(str(message, "finalError"), "error");
        break;
      case "compaction_end":
        if (truthy(message.result)) {
          this.hooks.context(null, undefined, true);
          this.hooks.notice("Context compacted", "info");
        } else if (str(message, "errorMessage")) {
          this.hooks.notice(str(message, "errorMessage"), "error");
        }
        break;
      case "extension_error":
        this.hooks.notice(`${str(message, "extensionPath")}: ${str(message, "error")}`, "error");
        break;
    }
  }

  private onUi(message: Json): void {
    const id = str(message, "id");
    const full = str(message, "title");
    const split = full.indexOf("\n");
    const title = split >= 0 ? full.slice(0, split) : full;
    const rest = split >= 0 ? full.slice(split + 1) : "";
    const detail = [rest, str(message, "message")].filter(Boolean).join("\n\n");
    const question = (options: { label: string; description: string }[]): ChatQuestion => ({
      id: "value",
      header: "",
      question: title,
      other: options.length === 0,
      secret: options.length === 0 && asksSecret(full),
      options,
      multi: false,
    });
    const method = str(message, "method");
    if (method === "notify") {
      this.hooks.notice(str(message, "message"), str(message, "notifyType") === "error" ? "error" : "info");
      return;
    }
    let ask: Ask;
    let questions: ChatQuestion[] = [];
    if (method === "confirm") ask = { kind: "confirm" };
    else if (method === "select") {
      const options = arr(message, "options").filter((option): option is string => typeof option === "string");
      ask = { kind: "select", options };
      questions = [question(options.map((label) => ({ label, description: "" })))];
    } else if (method === "input" || method === "editor") {
      ask = { kind: "text" };
      questions = [question([])];
    } else return;
    this.asks.set(id, ask);
    this.hooks.ask({ id, title, detail, ...(questions.length ? { questions } : {}) });
    const timeout = typeof message.timeout === "number" ? message.timeout : 0;
    if (timeout > 0) {
      setTimeout(() => {
        if (this.asks.delete(id)) this.hooks.answered(id);
      }, timeout);
    }
  }

  private reply(id: string, body: Json): void {
    if (!this.asks.delete(id)) return;
    this.write({ ...body, type: "extension_ui_response", id });
    this.hooks.answered(id);
  }

  private onExit(code: number | null): void {
    if (!this.running) return;
    this.running = false;
    const why = exitMessage(this.opts.label ?? "pi", this.stopping, code, this.stderr) ?? `${this.opts.label ?? "pi"} stopped`;
    for (const reply of this.pending.values()) reply({ ok: false, error: why });
    this.pending.clear();
    if (!this.stopping) {
      for (const id of this.asks.keys()) this.hooks.answered(id);
      this.asks.clear();
      this.hooks.setBusy(false);
    }
    this.hooks.exit(exitMessage(this.opts.label ?? "pi", this.stopping, code, this.stderr));
    if (!this.open) this.rejectReady?.(new Error(why));
  }
}

export { PLAN_INSTRUCTION };
