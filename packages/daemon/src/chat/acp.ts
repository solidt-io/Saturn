import { TASK_STARTED } from "@saturn/protocol";
import type { ApprovalDecision, ChatItem } from "@saturn/protocol";
import { jsonProcess, lastLine, obj, str, write } from "./driver.ts";
import { userItem } from "./driver.ts";
import type { Driver, DriverHooks, DriverOpts, Json, Prompt } from "./driver.ts";
import type { ImageStore } from "../images.ts";
import { ChatLog } from "./log.ts";

const VERSION = "0.1.0";

type Pending = { resolve(v: Json): void; reject(e: Error): void };

class RpcError extends Error {
  code: number;
  constructor(code: number, message: string) {
    super(message);
    this.code = code;
  }
}

const TOOL_NAMES: Record<string, string> = {
  read: "Read",
  edit: "Edit",
  delete: "Delete",
  move: "Move",
  search: "Search",
  execute: "Shell",
  think: "Think",
  fetch: "Fetch",
  switch_mode: "Mode",
};

function stringify(v: unknown): string {
  if (v === null || v === undefined) return "";
  if (typeof v === "string") return v;
  return JSON.stringify(v, null, 2);
}

/** The text of a content block; other kinds show as a placeholder. */
export function blockText(raw: unknown): string {
  const b = obj(raw);
  if (b.type === "text") return str(b.text);
  if (b.type === "resource_link") return `[${str(b.name) || str(b.uri)}]`;
  if (b.type === "resource") return str(obj(b.resource).text) || `[${str(obj(b.resource).uri)}]`;
  return b.type ? `[${str(b.type)}]` : "";
}

function toolStatus(v: unknown): "running" | "done" | "error" {
  return v === "completed" ? "done" : v === "failed" ? "error" : "running";
}

/** Merges a tool_call or tool_call_update into the chat item it describes; an update only carries what changed. */
export function acpTool(u: Json, prev: ChatItem | undefined, cwd: string): ChatItem {
  const p = prev?.kind === "tool" ? prev : null;
  const rel = (t: string): string => t.replaceAll(cwd + "/", "");
  const content = Array.isArray(u.content) ? u.content.map(obj) : null;
  const diffs = (content ?? [])
    .filter((c) => c.type === "diff")
    .map((c) => `${rel(str(c.path))}\n${str(c.oldText) ? `--- before\n${str(c.oldText)}\n+++ after\n` : ""}${str(c.newText)}`);
  const texts = (content ?? []).filter((c) => c.type === "content").map((c) => blockText(c.content));
  const raw = obj(u.rawOutput);
  const rawOut = u.rawOutput === undefined ? "" : typeof raw.output === "string" ? raw.output : stringify(u.rawOutput);
  const output = texts.length ? texts.join("\n") : rawOut || (p?.output ?? null);
  const title = rel(str(u.title)) || (p?.summary ?? "");
  let name = u.kind !== undefined ? (TOOL_NAMES[str(u.kind)] ?? (str(u.name) || "Tool")) : (p?.name ?? "Tool");
  // Agents name MCP tools their own way; the chat card for a task needs to know this one.
  if (output && TASK_STARTED.test(output) && /delegate/i.test(`${title} ${str(u.name)} ${p?.name ?? ""}`)) name = "saturn.delegate";
  const input = u.rawInput !== undefined ? stringify(u.rawInput) : "";
  return {
    kind: "tool",
    id: str(u.toolCallId),
    name,
    summary: title.split("\n")[0].slice(0, 200),
    detail: [diffs.join("\n\n"), input].filter(Boolean).join("\n\n") || (p?.detail ?? ""),
    output,
    status: u.status !== undefined ? toolStatus(u.status) : (p?.status ?? "running"),
  };
}

function choose(options: Json[], decision: ApprovalDecision): string | null {
  const order = decision === "deny" ? ["reject_once", "reject_always"] : decision === "always" ? ["allow_always", "allow_once"] : ["allow_once", "allow_always"];
  for (const kind of order) {
    const o = options.find((x) => x.kind === kind);
    if (o) return str(o.optionId);
  }
  return null;
}

/** The model choices a session offers: the config option of category model, or the older models list. */
function modelChoice(r: Json): { config: string | null; values: string[] } {
  const opts = (Array.isArray(r.configOptions) ? r.configOptions : []).map(obj);
  const opt = opts.find((o) => o.category === "model") ?? opts.find((o) => o.id === "model");
  if (opt) {
    const flat = (Array.isArray(opt.options) ? opt.options : []).map(obj).flatMap((o) => (Array.isArray(o.options) ? o.options.map(obj) : [o]));
    return { config: str(opt.id), values: flat.map((o) => str(o.value)) };
  }
  const models = obj(r.models);
  return { config: null, values: (Array.isArray(models.availableModels) ? models.availableModels : []).map((m) => str(obj(m).modelId)) };
}

/**
 * Talks the Agent Client Protocol (JSON-RPC over stdio), which Antigravity, Gemini CLI, opencode, Vibe and others serve.
 * The agent's session id is the ref; an agent that can load sessions replays the conversation when it is reopened.
 */
export class AcpDriver implements Driver {
  ready: Promise<void>;
  done: Promise<void>;
  private finish!: () => void;
  private proc: ReturnType<typeof jsonProcess>;
  private hooks: DriverHooks;
  private cwd: string;
  private name: string;
  private full: boolean;
  private next = 1;
  private pending = new Map<number, Pending>();
  private requests = new Map<string, { rpc: number | string; options: Json[] }>();
  private session = "";
  private queue: Prompt[] = [];
  private prompting = false;
  private images: ImageStore;
  /** From the agent's promptCapabilities; ACP agents only take text unless they say otherwise. */
  private takesImages = false;
  /** Where updates go: a scratch log while a session is replayed, so the chat is swapped in whole. */
  private target: ChatLog;
  private open: { kind: "user" | "assistant" | "reasoning"; id: string } | null = null;
  /** An agent sends its whole plan again on each change, so one item per turn is updated. */
  private planId: string | null = null;
  /** Messages sent before the session was open, which a replayed history must not wipe out. */
  private early: ChatItem[] = [];
  private seq = 0;
  private stopping = false;
  private running = true;

  constructor(o: DriverOpts, hooks: DriverHooks) {
    this.hooks = hooks;
    this.target = hooks.log;
    this.cwd = o.cwd;
    this.images = o.images;
    this.name = o.label ?? o.bin;
    this.full = o.access === "full";
    this.done = new Promise((r) => (this.finish = r));
    if (!o.ref) hooks.log.reset(hooks.log.ready ? hooks.log.items() : []);
    this.proc = jsonProcess(o, o.args ?? [], (m) => this.onMessage(m), (code, stderr) => this.onExit(code, stderr));
    this.ready = this.start(o);
  }

  private async start(o: DriverOpts): Promise<void> {
    const init = await this.call("initialize", {
      protocolVersion: 1,
      clientCapabilities: { fs: { readTextFile: false, writeTextFile: false }, terminal: false },
      clientInfo: { name: "saturn", title: "Saturn", version: VERSION },
    });
    this.takesImages = obj(obj(init.agentCapabilities).promptCapabilities).image === true;
    const methods = (Array.isArray(init.authMethods) ? init.authMethods : []).map((m) => str(obj(m).id)).filter(Boolean);
    const mcpServers = o.mcp ? [{ name: o.mcp.name, command: o.mcp.command, args: o.mcp.args, env: Object.entries(o.mcp.env).map(([name, value]) => ({ name, value })) }] : [];
    const base = { cwd: o.cwd, mcpServers };
    let signedIn = false;
    // Agents that sign in through their own CLI answer "authentication required" until told which of their methods to use.
    const authed = async (method: string, params: Json): Promise<Json> => {
      try {
        return await this.call(method, params);
      } catch (e) {
        if (signedIn || !(e instanceof RpcError) || (e.code !== -32000 && !/auth/i.test(e.message)) || !methods.length) throw e;
        signedIn = true;
        await this.call("authenticate", { methodId: methods[0] }).catch((err: Error) => {
          throw new Error(`${this.name} needs you to sign in: run it once in a terminal and log in (${err.message})`);
        });
        return this.call(method, params);
      }
    };

    let r: Json | null = null;
    if (o.ref && obj(init.agentCapabilities).loadSession === true) {
      this.target = new ChatLog(this.hooks.log.sessionId, { reset() {}, item() {}, delta() {}, status() {} });
      this.target.reset([]);
      try {
        r = await authed("session/load", { sessionId: o.ref, ...base });
        this.session = o.ref;
        this.hooks.log.reset([...this.target.items(), ...this.early]);
      } catch (e) {
        if (!(e instanceof RpcError)) throw e;
      } finally {
        this.target = this.hooks.log;
        this.open = null;
      }
    }
    if (!r) {
      r = await authed("session/new", base);
      this.session = str(r.sessionId);
      if (!this.session) throw new Error(`${this.name} did not start a session`);
      this.hooks.ref(this.session);
      if (o.ref) this.hooks.log.reset(this.hooks.log.ready ? this.hooks.log.items() : this.early);
      if (o.ref) this.hooks.log.notice(`${this.name} could not reopen its earlier conversation, so this goes on in a new one that does not know what came before.`, "info");
    }
    this.early = [];
    if (o.model) await this.setModel(r, o.model);
    this.drain();
  }

  private async setModel(r: Json, model: string): Promise<void> {
    const { config, values } = modelChoice(r);
    if (!values.includes(model)) {
      if (values.length) this.hooks.log.notice(`${this.name} does not offer ${model}, so it uses its default model. It offers: ${values.join(", ")}.`, "info");
      return;
    }
    try {
      if (config) await this.call("session/set_config_option", { sessionId: this.session, configId: config, value: model });
      else await this.call("session/set_model", { sessionId: this.session, modelId: model });
    } catch (e) {
      this.hooks.log.notice(`Could not switch to ${model}: ${(e as Error).message}`, "info");
    }
  }

  private call(method: string, params: Json): Promise<Json> {
    const id = this.next++;
    return new Promise((resolve, reject) => {
      if (!this.running) return reject(new Error(`${this.name} is not running`));
      this.pending.set(id, { resolve, reject });
      write(this.proc, { jsonrpc: "2.0", id, method, params });
    });
  }

  private onMessage(m: Json): void {
    if (m.id !== undefined && m.method === undefined) {
      const p = this.pending.get(Number(m.id));
      this.pending.delete(Number(m.id));
      const err = obj(m.error);
      if (m.error) p?.reject(new RpcError(Number(err.code), str(err.message) || `${this.name} request failed`));
      else p?.resolve(obj(m.result));
      return;
    }
    const params = obj(m.params);
    if (m.id !== undefined) return this.onRequest(m.id as number | string, str(m.method), params);
    if (m.method === "session/update") this.update(obj(params.update));
  }

  private chunk(kind: "user" | "assistant" | "reasoning", content: unknown): void {
    const b = obj(content);
    if (kind === "user" && b.type === "image") {
      const img = this.images.inline(str(b.mimeType), str(b.data));
      if (!img) return;
      const cur = this.open?.kind === "user" ? this.target.get(this.open.id) : undefined;
      const id = cur?.kind === "user" ? cur.id : `acp-user-${Date.now()}-${this.seq++}`;
      this.target.upsert(cur?.kind === "user" ? { ...cur, images: [...(cur.images ?? []), img] } : { kind: "user", id, text: "", images: [img] });
      this.open = { kind, id };
      return;
    }
    const text = blockText(content);
    if (!text) return;
    if (this.open?.kind === kind && this.target.get(this.open.id)) {
      this.target.append(this.open.id, text);
      return;
    }
    const id = `acp-${kind}-${Date.now()}-${this.seq++}`;
    this.target.upsert({ kind, id, text });
    this.open = { kind, id };
  }

  private update(u: Json): void {
    switch (u.sessionUpdate) {
      case "user_message_chunk":
        // Some agents echo the prompt back; the chat already shows what was sent, so only a replay adds user messages.
        if (this.target !== this.hooks.log) this.chunk("user", u.content);
        return;
      case "agent_message_chunk":
        this.chunk("assistant", u.content);
        return;
      case "agent_thought_chunk":
        this.chunk("reasoning", u.content);
        return;
      case "tool_call":
      case "tool_call_update": {
        const id = str(u.toolCallId);
        if (!id) return;
        this.open = null;
        this.target.upsert(acpTool(u, this.target.get(id), this.cwd));
        return;
      }
      case "plan": {
        const marks: Record<string, string> = { completed: "x", in_progress: "~" };
        const entries = (Array.isArray(u.entries) ? u.entries : []).map(obj);
        const text = entries.map((e) => `- [${marks[str(e.status)] ?? " "}] ${str(e.content)}`).join("\n");
        this.planId ??= `acp-plan-${this.seq++}`;
        this.target.upsert({ kind: "reasoning", id: this.planId, text: `Plan\n\n${text}` });
        return;
      }
    }
  }

  private onRequest(rpc: number | string, method: string, params: Json): void {
    if (method !== "session/request_permission") {
      write(this.proc, { jsonrpc: "2.0", id: rpc, error: { code: -32601, message: `Saturn does not handle ${method}` } });
      return;
    }
    const options = (Array.isArray(params.options) ? params.options : []).map(obj);
    const call = obj(params.toolCall);
    const callId = str(call.toolCallId);
    if (callId) this.target.upsert(acpTool(call, this.target.get(callId), this.cwd));
    const id = `${rpc}`;
    this.requests.set(id, { rpc, options });
    if (this.full) return this.approve(id, "always");
    const item = callId ? this.target.get(callId) : undefined;
    const tool = item?.kind === "tool" ? item : null;
    this.hooks.log.ask({
      id,
      title: tool ? `${tool.name}: ${tool.summary}` : "Use a tool",
      detail: tool?.detail ?? "",
    });
  }

  private onExit(code: number | null, stderr: string): void {
    if (!this.running) return;
    this.running = false;
    this.finish();
    for (const p of this.pending.values()) p.reject(new Error(`${this.name} stopped`));
    this.pending.clear();
    if (!this.stopping) this.hooks.log.setBusy(false);
    this.hooks.exit(this.stopping || code === 0 ? null : `${this.name} stopped${code === null ? "" : ` with code ${code}`}${stderr ? `: ${lastLine(stderr)}` : ""}`);
  }

  /** One prompt runs at a time; messages sent meanwhile wait their turn. */
  private drain(): void {
    if (this.prompting || !this.session || !this.queue.length) return;
    const p = this.queue.shift()!;
    if (p.images.length && !this.takesImages) {
      this.hooks.log.notice(`${this.name} does not take images, so that message was not sent. Send it again without the image.`);
      if (this.queue.length) this.drain();
      else this.hooks.log.setBusy(false);
      return;
    }
    const prompt = [...(p.text ? [{ type: "text", text: p.text }] : []), ...p.images.map((i) => ({ type: "image", mimeType: i.mediaType, data: this.images.read(i.id).data }))];
    this.prompting = true;
    this.open = null;
    this.planId = null;
    this.hooks.log.setBusy(true);
    this.call("session/prompt", { sessionId: this.session, prompt })
      .then((r) => {
        if (r.stopReason === "refusal") this.hooks.log.notice(`${this.name} refused to go on.`);
        else if (r.stopReason === "max_tokens" || r.stopReason === "max_turn_requests") this.hooks.log.notice(`${this.name} stopped: ${str(r.stopReason).replaceAll("_", " ")}.`, "info");
      })
      .catch((e: Error) => {
        if (this.running) this.hooks.log.notice(e.message);
      })
      .finally(() => {
        this.prompting = false;
        this.open = null;
        this.requests.clear();
        if (this.queue.length) this.drain();
        else if (this.running) this.hooks.log.setBusy(false);
      });
  }

  send(p: Prompt): void {
    const item = userItem(`local-${Date.now()}-${this.seq++}`, p);
    this.hooks.log.upsert(item);
    if (!this.session) this.early.push(item);
    this.hooks.log.setBusy(true);
    this.queue.push(p);
    this.drain();
  }

  interrupt(): void {
    this.queue = [];
    for (const id of [...this.requests.keys()]) {
      const req = this.requests.get(id)!;
      write(this.proc, { jsonrpc: "2.0", id: req.rpc, result: { outcome: { outcome: "cancelled" } } });
      this.hooks.log.answered(id);
    }
    this.requests.clear();
    if (this.session) write(this.proc, { jsonrpc: "2.0", method: "session/cancel", params: { sessionId: this.session } });
  }

  approve(id: string, decision: ApprovalDecision): void {
    const req = this.requests.get(id);
    if (!req) return;
    this.requests.delete(id);
    const option = choose(req.options, decision);
    const outcome = option ? { outcome: "selected", optionId: option } : { outcome: "cancelled" };
    write(this.proc, { jsonrpc: "2.0", id: req.rpc, result: { outcome } });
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
