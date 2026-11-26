import { randomUUID } from "node:crypto";
import { existsSync, readdirSync, readFileSync } from "node:fs";
import { join, relative } from "node:path";
import type { Access, ApprovalDecision, ChatItem } from "@saturn/protocol";
import { claudeHome } from "./detect.ts";
import { ItemBuffer } from "./log.ts";
import type { Items } from "./log.ts";
import { jsonProcess, lastLine, modelLabel, obj, str, write } from "./driver.ts";
import { userItem } from "./driver.ts";
import type { Driver, DriverHooks, DriverOpts, Json, McpServer, Prompt } from "./driver.ts";
import type { ImageStore } from "../images.ts";

function projectsDir(): string {
  return join(claudeHome(), "projects");
}

/** Claude Code keeps one JSONL transcript per session under a folder named after the cwd; the session id is unique, so search for it. */
export function claudeTranscript(ref: string, root = projectsDir()): string | null {
  if (!existsSync(root)) return null;
  for (const d of readdirSync(root)) {
    const f = join(root, d, `${ref}.jsonl`);
    if (existsSync(f)) return f;
  }
  return null;
}

function short(text: string, max = 120): string {
  const line = text.split("\n").find((l) => l.trim())?.trim() ?? "";
  return line.length > max ? line.slice(0, max - 1) + "…" : line;
}

export function toolSummary(name: string, input: Json, cwd: string): string {
  const path = str(input.file_path) || str(input.notebook_path) || str(input.path);
  const rel = (p: string): string => (p.startsWith(cwd + "/") ? relative(cwd, p) : p);
  switch (name) {
    case "Bash":
      return short(str(input.command));
    case "Read":
    case "Write":
    case "Edit":
    case "MultiEdit":
    case "NotebookEdit":
      return rel(path);
    case "Grep":
    case "Glob":
      return str(input.pattern) + (path ? ` in ${rel(path)}` : "");
    case "WebFetch":
      return str(input.url);
    case "WebSearch":
      return str(input.query);
    case "Task":
    case "Agent":
      return str(input.description);
    case "TodoWrite":
      return "Update the plan";
  }
  const first = Object.values(input).find((v) => typeof v === "string");
  return typeof first === "string" ? short(first) : "";
}

function toolDetail(name: string, input: Json): string {
  if (name === "Bash") return str(input.command);
  if (name === "Edit") return `${str(input.file_path)}\n--- old\n${str(input.old_string)}\n+++ new\n${str(input.new_string)}`;
  if (name === "Write") return `${str(input.file_path)}\n${str(input.content)}`;
  return JSON.stringify(input, null, 2);
}

function resultText(content: unknown): string {
  if (typeof content === "string") return content;
  if (Array.isArray(content)) return content.map((c) => (obj(c).type === "text" ? str(obj(c).text) : obj(c).type === "image" ? "[image]" : "")).join("\n");
  return "";
}

/** Commands and their output in a CLI transcript are wrapped in tags; they are not something the user said. */
function hiddenUserText(text: string): boolean {
  return /^\s*<(command-|local-command-|system-reminder|task-notification)/.test(text) || text.startsWith("Caveat: ");
}

/** Turns Claude Code messages (live stream-json, or lines of a transcript file) into chat items. */
export class ClaudeReader {
  private items: Items;
  private cwd: string;
  private images: ImageStore | null;
  private done = new Map<string, number>();
  private streamed = new Map<string, number>();
  private blocks = new Map<number, string>();
  private msgId = "";
  private seq = 0;

  constructor(items: Items, cwd: string, images: ImageStore | null = null) {
    this.items = items;
    this.cwd = cwd;
    this.images = images;
  }

  private next(counts: Map<string, number>, key: string): string {
    const n = counts.get(key) ?? 0;
    counts.set(key, n + 1);
    return `${key}:${n}`;
  }

  message(m: Json): void {
    if (m.isSidechain === true || m.isMeta === true || m.parent_tool_use_id) return;
    const msg = obj(m.message);
    const content = msg.content;
    if (m.type === "user") {
      if (typeof content === "string") {
        if (!hiddenUserText(content)) this.items.upsert({ kind: "user", id: str(m.uuid) || `u${this.seq++}`, text: content });
        return;
      }
      if (!Array.isArray(content)) return;
      const texts: string[] = [];
      const images: string[] = [];
      for (const raw of content) {
        const c = obj(raw);
        if (c.type === "tool_result") {
          const cur = this.items.get(str(c.tool_use_id));
          if (cur?.kind === "tool") this.items.upsert({ ...cur, output: resultText(c.content), status: c.is_error === true ? "error" : "done" });
        } else if (c.type === "text" && !hiddenUserText(str(c.text))) texts.push(str(c.text));
        else if (c.type === "image" && this.images) {
          const src = obj(c.source);
          const id = src.type === "base64" ? this.images.inline(str(src.media_type), str(src.data)) : null;
          if (id) images.push(id);
        }
      }
      if (!texts.length && !images.length) return;
      const id = str(m.uuid) || `u${this.seq++}`;
      this.items.upsert(images.length ? { kind: "user", id, text: texts.join("\n"), images } : { kind: "user", id, text: texts.join("\n") });
      return;
    }
    if (m.type !== "assistant" || !Array.isArray(content)) return;
    const id = str(msg.id) || str(m.uuid);
    for (const raw of content) {
      const c = obj(raw);
      if (c.type === "text" && str(c.text)) this.items.upsert({ kind: "assistant", id: this.next(this.done, `${id}:text`), text: str(c.text) });
      else if (c.type === "thinking" && str(c.thinking)) this.items.upsert({ kind: "reasoning", id: this.next(this.done, `${id}:think`), text: str(c.thinking) });
      else if (c.type === "tool_use") {
        const name = str(c.name);
        const input = obj(c.input);
        const prev = this.items.get(str(c.id));
        this.items.upsert({
          kind: "tool",
          id: str(c.id),
          name,
          summary: toolSummary(name, input, this.cwd),
          detail: toolDetail(name, input),
          output: prev?.kind === "tool" ? prev.output : null,
          status: prev?.kind === "tool" ? prev.status : "running",
        });
      }
    }
  }

  /** Partial message events, so text appears while it is written. The finished message replaces it under the same id. */
  stream(m: Json): void {
    if (m.parent_tool_use_id) return;
    const ev = obj(m.event);
    if (ev.type === "message_start") {
      this.msgId = str(obj(ev.message).id);
      this.blocks.clear();
    } else if (ev.type === "content_block_start") {
      const b = obj(ev.content_block);
      const index = Number(ev.index);
      if (b.type === "text") {
        const id = this.next(this.streamed, `${this.msgId}:text`);
        this.blocks.set(index, id);
        if (!this.items.get(id)) this.items.upsert({ kind: "assistant", id, text: "" });
      } else if (b.type === "thinking") {
        const id = this.next(this.streamed, `${this.msgId}:think`);
        this.blocks.set(index, id);
        if (!this.items.get(id)) this.items.upsert({ kind: "reasoning", id, text: "" });
      }
    } else if (ev.type === "content_block_delta") {
      const id = this.blocks.get(Number(ev.index));
      const d = obj(ev.delta);
      if (id) this.items.append(id, d.type === "text_delta" ? str(d.text) : d.type === "thinking_delta" ? str(d.thinking) : "");
    }
  }
}

export function claudeHistory(file: string, cwd: string, images: ImageStore | null = null): ChatItem[] {
  const buf = new ItemBuffer();
  const reader = new ClaudeReader(buf, cwd, images);
  for (const line of readFileSync(file, "utf8").split("\n")) {
    if (!line.trim()) continue;
    try {
      reader.message(obj(JSON.parse(line)));
    } catch {}
  }
  return buf.items().filter((it) => it.kind !== "reasoning" || it.text);
}

export function claudeMcpArgs(mcp: McpServer | null | undefined): string[] {
  if (!mcp) return [];
  const config = { mcpServers: { [mcp.name]: { type: "stdio", command: mcp.command, args: mcp.args, env: mcp.env } } };
  return ["--mcp-config", JSON.stringify(config), `--allowedTools=mcp__${mcp.name}`];
}

export function claudeAccessArgs(access: Access): string[] {
  return access === "full" ? ["--dangerously-skip-permissions"] : access === "auto" ? ["--permission-mode", "auto"] : [];
}

export function claudeResumeArgv(bin: string, ref: string, model: string | null, access: Access): string[] {
  return [bin, "--resume", ref, ...(model ? ["--model", model] : []), ...claudeAccessArgs(access)];
}

export class ClaudeDriver implements Driver {
  ready: Promise<void>;
  done: Promise<void>;
  private finish!: () => void;
  private proc: ReturnType<typeof jsonProcess>;
  private hooks: DriverHooks;
  private reader: ClaudeReader;
  private images: ImageStore;
  private requests = new Map<string, Json>();
  private stopping = false;
  private running = true;
  private seq = 0;

  constructor(o: DriverOpts, hooks: DriverHooks) {
    this.hooks = hooks;
    this.done = new Promise((r) => (this.finish = r));
    this.reader = new ClaudeReader(hooks.log, o.cwd, o.images);
    this.images = o.images;
    const transcript = o.ref ? claudeTranscript(o.ref) : null;
    const ref = o.ref ?? randomUUID();
    if (!o.ref) hooks.ref(ref);
    hooks.log.reset(transcript ? claudeHistory(transcript, o.cwd, o.images) : hooks.log.ready ? hooks.log.items() : []);
    const args = [
      "-p",
      "--input-format",
      "stream-json",
      "--output-format",
      "stream-json",
      "--verbose",
      "--include-partial-messages",
      "--permission-prompt-tool",
      "stdio",
      ...(transcript ? ["--resume", ref] : ["--session-id", ref]),
      ...(o.model ? ["--model", o.model] : []),
      ...claudeAccessArgs(o.access),
      ...claudeMcpArgs(o.mcp),
    ];
    // A task can take long; without this Claude gives up on an MCP call that waits for one.
    const env = o.mcp ? { MCP_TOOL_TIMEOUT: String(3600_000), ...o.env } : o.env;
    this.proc = jsonProcess({ ...o, env }, args, (m) => this.onMessage(m), (code, stderr) => this.onExit(code, stderr));
    this.ready = Promise.resolve();
    this.askSettings();
  }

  /** The applied settings name the model an alias resolved to and the effort from flags, env or settings files. */
  private askSettings(): void {
    write(this.proc, { type: "control_request", request_id: `settings-${this.seq++}`, request: { subtype: "get_settings" } });
  }

  private onSettings(res: Json): void {
    const applied = obj(obj(res.response).applied);
    const label = modelLabel(str(applied.model), str(applied.effort));
    if (label) this.hooks.model(label);
  }

  private onMessage(m: Json): void {
    const log = this.hooks.log;
    switch (m.type) {
      case "stream_event":
        this.reader.stream(m);
        return;
      case "user":
      case "assistant":
        this.reader.message(m);
        return;
      case "result":
        if (m.is_error === true || (m.subtype !== "success" && m.subtype !== undefined)) {
          const why = str(m.result) || (Array.isArray(m.errors) ? m.errors.map(String).join("\n") : "") || str(m.subtype);
          if (why && !/interrupt/i.test(why)) log.notice(why);
        }
        this.requests.clear();
        log.setBusy(false);
        // /model or /effort may have changed them during the turn.
        this.askSettings();
        return;
      case "control_response": {
        const res = obj(m.response);
        if (str(res.request_id).startsWith("settings-") && res.subtype === "success") this.onSettings(res);
        return;
      }
      case "control_request": {
        const req = obj(m.request);
        const id = str(m.request_id);
        if (req.subtype === "can_use_tool") {
          this.requests.set(id, req);
          const name = str(req.display_name) || str(req.tool_name);
          const input = obj(req.input);
          log.ask({ id, title: str(req.title) || `${name}: ${toolSummary(str(req.tool_name), input, "")}`, detail: str(req.description) || toolDetail(str(req.tool_name), input) });
        } else {
          write(this.proc, { type: "control_response", response: { subtype: "error", request_id: id, error: `Saturn does not handle ${str(req.subtype)}` } });
        }
        return;
      }
    }
  }

  private onExit(code: number | null, stderr: string): void {
    this.running = false;
    this.finish();
    // A stopped driver may already have a successor writing to the same log.
    if (!this.stopping) this.hooks.log.setBusy(false);
    this.hooks.exit(this.stopping || code === 0 ? null : `claude stopped${code === null ? "" : ` with code ${code}`}${stderr ? `: ${lastLine(stderr)}` : ""}`);
  }

  send(p: Prompt): void {
    this.hooks.log.upsert(userItem(`local-${Date.now()}-${this.seq++}`, p));
    this.hooks.log.setBusy(true);
    const images = p.images.map((i) => ({ type: "image", source: { type: "base64", media_type: i.mediaType, data: this.images.read(i.id).data } }));
    const content = images.length ? [...images, ...(p.text ? [{ type: "text", text: p.text }] : [])] : p.text;
    write(this.proc, { type: "user", message: { role: "user", content } });
  }

  interrupt(): void {
    write(this.proc, { type: "control_request", request_id: `int-${this.seq++}`, request: { subtype: "interrupt" } });
  }

  approve(id: string, decision: ApprovalDecision): void {
    const req = this.requests.get(id);
    if (!req) return;
    this.requests.delete(id);
    const response =
      decision === "deny"
        ? { behavior: "deny", message: "The user declined this. Ask how to proceed instead of retrying." }
        : {
            behavior: "allow",
            updatedInput: obj(req.input),
            ...(decision === "always" && Array.isArray(req.permission_suggestions) ? { updatedPermissions: req.permission_suggestions } : {}),
          };
    write(this.proc, { type: "control_response", response: { subtype: "success", request_id: id, response } });
    this.hooks.log.answered(id);
  }

  stop(): void {
    this.stopping = true;
    this.proc.stdin.end();
    this.proc.kill("SIGTERM");
  }

  alive(): boolean {
    return this.running;
  }
}
