import { execFile } from "node:child_process";
import { readFileSync } from "node:fs";
import { relative } from "node:path";
import { WebSocket } from "ws";
import type { Access, ApprovalDecision, ChatItem } from "@saturn/protocol";
import { jsonProcess, lastLine, modelLabel, obj, str, write } from "./driver.ts";
import type { Driver, DriverHooks, DriverOpts, Json, McpServer, Prompt } from "./driver.ts";
import type { ImageStore } from "../images.ts";

const VERSION = "0.1.0";

/** Codex wraps commands as `zsh -lc '…'`; the inner command is what the agent wrote. */
export function innerCommand(cmd: string): string {
  const m = /^\S*(?:sh|zsh|bash) -l?c '([\s\S]*)'$/.exec(cmd.trim());
  return m ? m[1].replaceAll("'\\''", "'") : cmd;
}

function stringify(v: unknown): string {
  if (v === null || v === undefined) return "";
  if (typeof v === "string") return v;
  return JSON.stringify(v, null, 2);
}

function mcpOutput(it: Json): string | null {
  if (it.error) return str(obj(it.error).message) || stringify(it.error);
  const r = obj(it.result);
  if (Array.isArray(r.content)) return r.content.map((c) => (obj(c).type === "text" ? str(obj(c).text) : `[${str(obj(c).type)}]`)).join("\n");
  return it.result ? stringify(it.result) : null;
}

function toolStatus(status: unknown, ok = true): "running" | "done" | "error" {
  if (status === "inProgress") return "running";
  return status === "completed" && ok ? "done" : "error";
}

/** Maps a codex thread item to a chat item, or null for items the chat does not show. */
export function codexItem(raw: unknown, cwd: string, images: ImageStore | null = null): ChatItem | null {
  const it = obj(raw);
  const id = str(it.id);
  const rel = (p: string): string => (p.startsWith(cwd + "/") ? relative(cwd, p) : p);
  switch (it.type) {
    case "userMessage": {
      const content = (Array.isArray(it.content) ? it.content : []).map(obj);
      const text = content
        .map((c) => (c.type === "text" ? str(c.text) : !images && c.type === "localImage" ? `[image ${str(c.path)}]` : ""))
        .filter(Boolean)
        .join("\n");
      const ids = images
        ? content
            .map((c) => (c.type === "localImage" ? images.file(str(c.path)) : c.type === "image" && str(c.url).startsWith("data:") ? images.inline("", str(c.url)) : null))
            .filter((x): x is string => !!x)
        : [];
      return ids.length ? { kind: "user", id, text, images: ids } : { kind: "user", id, text };
    }
    case "agentMessage":
      return { kind: "assistant", id, text: str(it.text) };
    case "plan":
      return { kind: "assistant", id, text: str(it.text) };
    case "reasoning": {
      const parts = (Array.isArray(it.summary) && it.summary.length ? it.summary : Array.isArray(it.content) ? it.content : []).map(String);
      return { kind: "reasoning", id, text: parts.join("\n\n") };
    }
    case "commandExecution": {
      const actions = Array.isArray(it.commandActions) ? it.commandActions.map((a) => str(obj(a).command)).filter(Boolean) : [];
      const cmd = innerCommand(str(it.command));
      return {
        kind: "tool",
        id,
        name: "Shell",
        summary: (actions.join(" && ") || cmd).split("\n")[0],
        detail: cmd,
        output: typeof it.aggregatedOutput === "string" ? it.aggregatedOutput : null,
        status: toolStatus(it.status, it.exitCode === 0 || it.exitCode === null || it.exitCode === undefined),
      };
    }
    case "fileChange": {
      const changes = (Array.isArray(it.changes) ? it.changes : []).map(obj);
      return {
        kind: "tool",
        id,
        name: "Edit",
        summary: changes.map((c) => rel(str(c.path))).join(", "),
        detail: changes.map((c) => `${rel(str(c.path))}\n${str(c.diff)}`).join("\n\n"),
        output: null,
        status: toolStatus(it.status),
      };
    }
    case "mcpToolCall":
      return {
        kind: "tool",
        id,
        name: `${str(it.server)}.${str(it.tool)}`,
        summary: stringify(it.arguments).replace(/\s+/g, " ").slice(0, 120),
        detail: stringify(it.arguments),
        output: mcpOutput(it),
        status: toolStatus(it.status, !it.error),
      };
    case "dynamicToolCall":
      return { kind: "tool", id, name: str(it.tool), summary: "", detail: stringify(it.arguments), output: null, status: toolStatus(it.status, it.success !== false) };
    case "webSearch":
      return { kind: "tool", id, name: "Web search", summary: str(it.query), detail: str(it.query), output: null, status: "done" };
    case "contextCompaction":
      return { kind: "notice", id, text: "Context compacted", tone: "info" };
  }
  return null;
}

/** The messages of a thread from its rollout file, without asking Codex. The rollout's tool items differ from the app-server's, so only messages are read. */
export function codexHistory(file: string): ChatItem[] {
  const out: ChatItem[] = [];
  for (const line of readFileSync(file, "utf8").split("\n")) {
    if (!line.includes('"item_completed"')) continue;
    let it: Json;
    try {
      it = obj(obj(obj(JSON.parse(line)).payload).item);
    } catch {
      continue;
    }
    const text = (Array.isArray(it.content) ? it.content : [])
      .map((c) => str(obj(c).text))
      .filter(Boolean)
      .join("\n");
    if (it.type === "UserMessage") out.push({ kind: "user", id: str(it.id), text });
    else if (it.type === "AgentMessage") out.push({ kind: "assistant", id: str(it.id), text });
  }
  return out;
}

/** Codex takes config overrides per thread, which is how a thread gets an MCP server the shared daemon does not have. */
export function codexMcpConfig(mcp: McpServer | null | undefined): Record<string, unknown> {
  if (!mcp) return {};
  const k = `mcp_servers.${mcp.name}`;
  return { [`${k}.command`]: mcp.command, [`${k}.args`]: mcp.args, [`${k}.env`]: mcp.env, [`${k}.tool_timeout_sec`]: 3600, [`${k}.default_tools_approval_mode`]: "approve" };
}

export function codexAccessArgs(access: Access): string[] {
  return access === "full" ? ["--dangerously-bypass-approvals-and-sandbox"] : access === "auto" ? ["--approve-for-me"] : [];
}

export function codexResumeArgv(bin: string, ref: string, model: string | null, access: Access): string[] {
  return [bin, "resume", ref, ...(model ? ["-m", model] : []), ...codexAccessArgs(access)];
}

/** Auto keeps the workspace sandbox but routes what would be asked to Codex's own reviewer instead of the user. */
function codexPolicy(access: Access): Record<string, string> {
  if (access === "full") return { approvalPolicy: "never", sandbox: "danger-full-access" };
  return { approvalPolicy: "on-request", sandbox: "workspace-write", ...(access === "auto" ? { approvalsReviewer: "auto_review" } : {}) };
}

type Pending = { resolve(v: Json): void; reject(e: Error): void };

interface Wire {
  send(m: unknown): void;
  close(): void;
}

/** The socket of Codex's shared app-server, which its CLI also uses. Null when this Codex has none. */
function daemonSocket(o: DriverOpts): Promise<string | null> {
  return new Promise((done) => {
    execFile(o.bin, ["app-server", "daemon", "start"], { cwd: o.cwd, timeout: 30_000 }, (err, stdout) => {
      if (err) return done(null);
      const line = stdout.trim().split("\n").pop() ?? "";
      try {
        done(str(obj(JSON.parse(line)).socketPath) || null);
      } catch {
        done(null);
      }
    });
  });
}

/**
 * Codex lets one process write a thread at a time, and its CLI runs threads in a shared app-server that keeps them after the CLI exits.
 * Talking to that same server lets the chat and the terminal take turns on a thread; older Codex without it gets a private app-server.
 */
async function connect(o: DriverOpts, onMessage: (m: Json) => void, onClose: (code: number | null, stderr: string) => void): Promise<Wire> {
  const sock = await daemonSocket(o);
  if (sock) {
    const ws = new WebSocket(`ws+unix://${sock}:/`);
    const opened = await new Promise<boolean>((done) => {
      ws.once("open", () => done(true));
      ws.once("error", () => done(false));
    });
    if (opened) {
      ws.on("message", (d: Buffer) => {
        try {
          onMessage(obj(JSON.parse(d.toString())));
        } catch {}
      });
      ws.on("error", () => {});
      ws.on("close", () => onClose(null, "lost the connection to the Codex app-server"));
      return { send: (m) => ws.readyState === WebSocket.OPEN && ws.send(JSON.stringify(m)), close: () => ws.close() };
    }
  }
  const p = jsonProcess(o, ["app-server"], onMessage, onClose);
  return {
    send: (m) => write(p, m),
    close: () => {
      p.stdin.end();
      p.kill("SIGTERM");
    },
  };
}

export class CodexDriver implements Driver {
  ready: Promise<void>;
  done: Promise<void>;
  private finish!: () => void;
  private wire: Wire | null = null;
  private hooks: DriverHooks;
  private cwd: string;
  private images: ImageStore;
  private next = 1;
  private pending = new Map<number, Pending>();
  private requests = new Map<string, { rpc: number | string; kind: string }>();
  private thread = "";
  private turn: string | null = null;
  private queue: Prompt[] = [];
  private stopping = false;
  private running = true;

  constructor(o: DriverOpts, hooks: DriverHooks) {
    this.hooks = hooks;
    this.done = new Promise((r) => (this.finish = r));
    this.cwd = o.cwd;
    this.images = o.images;
    this.ready = this.open(o);
  }

  private post(m: unknown): void {
    this.wire?.send(m);
  }

  private async open(o: DriverOpts): Promise<void> {
    this.wire = await connect(o, (m) => this.onMessage(m), (code, stderr) => this.onExit(code, stderr));
    if (this.stopping) return this.wire.close();
    await this.call("initialize", { clientInfo: { name: "saturn", title: "Saturn", version: VERSION } });
    this.post({ method: "initialized" });
    const policy = codexPolicy(o.access);
    const env = Object.fromEntries(Object.entries(o.env).map(([k, v]) => [`shell_environment_policy.set.${k}`, v]));
    const base = { cwd: o.cwd, ...policy, ...(o.model ? { model: o.model } : {}), config: { ...env, ...codexMcpConfig(o.mcp) } };
    const report = (r: Json): void => {
      const label = modelLabel(str(r.model), str(r.reasoningEffort));
      if (label) this.hooks.model(label);
    };
    if (o.ref) {
      const r = await this.call("thread/resume", { threadId: o.ref, ...base });
      report(r);
      const thread = obj(r.thread);
      this.thread = str(thread.id) || o.ref;
      const items = (Array.isArray(thread.turns) ? thread.turns : []).flatMap((t) => (Array.isArray(obj(t).items) ? (obj(t).items as unknown[]) : []));
      this.hooks.log.reset(items.map((it) => codexItem(it, this.cwd, this.images)).filter((x): x is ChatItem => !!x && (x.kind !== "reasoning" || !!x.text)));
    } else {
      const r = await this.call("thread/start", base);
      report(r);
      this.thread = str(obj(r.thread).id);
      this.hooks.ref(this.thread);
      this.hooks.log.reset(this.hooks.log.ready ? this.hooks.log.items() : []);
    }
    for (const p of this.queue.splice(0)) void this.startTurn(p);
  }

  private call(method: string, params: Json): Promise<Json> {
    const id = this.next++;
    return new Promise((resolve, reject) => {
      if (!this.running) return reject(new Error("codex is not running"));
      this.pending.set(id, { resolve, reject });
      this.post({ id, method, params });
    });
  }

  private onMessage(m: Json): void {
    const log = this.hooks.log;
    if (m.id !== undefined && m.method === undefined) {
      const p = this.pending.get(Number(m.id));
      this.pending.delete(Number(m.id));
      if (m.error) p?.reject(new Error(str(obj(m.error).message) || "codex request failed"));
      else p?.resolve(obj(m.result));
      return;
    }
    const params = obj(m.params);
    if (m.id !== undefined) return this.onRequest(m.id as number | string, str(m.method), params);
    switch (m.method) {
      case "turn/started":
        this.turn = str(obj(params.turn).id);
        log.setBusy(true);
        return;
      case "turn/completed": {
        const turn = obj(params.turn);
        const err = obj(turn.error);
        if (turn.status === "failed" && str(err.message)) log.notice(str(err.message));
        this.turn = null;
        this.requests.clear();
        log.setBusy(false);
        return;
      }
      case "item/started":
      case "item/completed": {
        const it = codexItem(params.item, this.cwd, this.images);
        if (!it) return;
        const prev = log.get(it.id);
        if (it.kind === "tool" && it.output === null && prev?.kind === "tool") it.output = prev.output;
        if ((it.kind === "assistant" || it.kind === "reasoning") && !it.text && prev && "text" in prev) it.text = prev.text;
        log.upsert(it);
        return;
      }
      case "item/agentMessage/delta":
      case "item/plan/delta":
      case "item/reasoning/summaryTextDelta":
      case "item/commandExecution/outputDelta": {
        const id = str(params.itemId);
        if (!log.get(id)) {
          const kind = m.method === "item/reasoning/summaryTextDelta" ? "reasoning" : "assistant";
          if (m.method === "item/commandExecution/outputDelta") return;
          log.upsert({ kind, id, text: "" });
        }
        log.append(id, str(params.delta));
        return;
      }
      case "error": {
        const err = obj(params.error);
        if (params.willRetry !== true && str(err.message)) log.notice(str(err.message));
        return;
      }
    }
  }

  private onRequest(rpc: number | string, method: string, params: Json): void {
    const log = this.hooks.log;
    const id = `${rpc}`;
    if (method === "item/commandExecution/requestApproval") {
      this.requests.set(id, { rpc, kind: "command" });
      const cmd = innerCommand(str(params.command));
      log.ask({ id, title: `Run ${cmd.split("\n")[0].slice(0, 100)}`, detail: [cmd, str(params.reason)].filter(Boolean).join("\n\n") });
      return;
    }
    if (method === "item/fileChange/requestApproval") {
      this.requests.set(id, { rpc, kind: "file" });
      const item = log.get(str(params.itemId));
      const files = item?.kind === "tool" ? item.summary : "files";
      log.ask({ id, title: `Change ${files}`, detail: [str(params.reason), item?.kind === "tool" ? item.detail : ""].filter(Boolean).join("\n\n") });
      return;
    }
    this.post({ id: rpc, error: { code: -32601, message: `Saturn does not handle ${method}` } });
  }

  private onExit(code: number | null, stderr: string): void {
    if (!this.running) return;
    this.running = false;
    this.finish();
    for (const p of this.pending.values()) p.reject(new Error("codex stopped"));
    this.pending.clear();
    // A stopped driver may already have a successor writing to the same log.
    if (!this.stopping) this.hooks.log.setBusy(false);
    this.hooks.exit(this.stopping || code === 0 ? null : `codex stopped${code === null ? "" : ` with code ${code}`}${stderr ? `: ${lastLine(stderr)}` : ""}`);
  }

  private async startTurn(p: Prompt): Promise<void> {
    this.hooks.log.setBusy(true);
    const input = [...(p.text ? [{ type: "text", text: p.text, text_elements: [] }] : []), ...p.images.map((i) => ({ type: "localImage", path: i.path }))];
    try {
      await this.call("turn/start", { threadId: this.thread, input });
    } catch (e) {
      this.hooks.log.notice((e as Error).message);
      this.hooks.log.setBusy(false);
    }
  }

  send(p: Prompt): void {
    if (!this.thread) {
      this.queue.push(p);
      this.hooks.log.setBusy(true);
      return;
    }
    void this.startTurn(p);
  }

  interrupt(): void {
    if (this.thread && this.turn) void this.call("turn/interrupt", { threadId: this.thread, turnId: this.turn }).catch(() => {});
  }

  approve(id: string, decision: ApprovalDecision): void {
    const req = this.requests.get(id);
    if (!req) return;
    this.requests.delete(id);
    const value = decision === "allow" ? "accept" : decision === "always" ? "acceptForSession" : "decline";
    this.post({ id: req.rpc, result: { decision: value } });
    this.hooks.log.answered(id);
  }

  stop(): void {
    this.stopping = true;
    this.wire?.close();
  }

  alive(): boolean {
    return this.running;
  }
}
