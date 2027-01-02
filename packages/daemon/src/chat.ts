import { codexEnv } from "./codex-home.ts";
import { SkillService } from "./skills.ts";
import {
  existsSync,
  mkdirSync,
  readdirSync,
  readFileSync,
  writeFileSync,
} from "node:fs";
import { homedir } from "node:os";
import { isAbsolute, join, resolve } from "node:path";
import type {
  Access,
  ChatApproval,
  ChatItem,
  ChatQuestion,
  ChatState,
  ImageUpload,
  Session,
} from "@saturn/protocol";
import { orchestratorProject, type Project } from "@saturn/protocol";
import type { CatalogService } from "./catalog.ts";
import { saturnPaths, type SaturnPaths } from "./home.ts";
import type { WorktreeService } from "./worktrees.ts";
import { ImageStore, readPicture } from "./images.ts";
import { agentSpec, readConfig } from "./config.ts";
import { PiDriver, PLAN_INSTRUCTION, piHistory, piSessionFile, piSessionsDir } from "./pi.ts";
import {
  agentBinary,
  asJson,
  codexItem,
  codexPolicy,
  codexQuestions,
  innerCommand,
  jsonArr,
  jsonNum,
  jsonObj,
  jsonStr,
  type Json,
} from "./codex.ts";
import { Turns } from "./turns.ts";
import { ChatHistory } from "./chat_history.ts";
import {
  agentArgv,
  asAccess,
  asAttachments,
  asEffort,
  display,
  effortArgs,
  fillTemplate,
  validateEffort,
  type EffortSetting,
} from "./argv.ts";
import { DEFAULT_ACCESS } from "@saturn/protocol";
import {
  displayHandoff,
  handoffPrefix,
  mergeHandoff,
  newHandoff,
  type Handoff,
} from "./handoff.ts";

type Emit = (event: string, data: unknown) => void;

type Prompt = { text: string; images: ImageUpload[] };

type LiveChat = {
  proc: ReturnType<typeof Bun.spawn>;
  stdin: { write(data: string): unknown };
  items: ChatItem[];
  busy: boolean;
  ready: boolean;
  approvals: ChatApproval[];
  assistant: string;
  assistantId: string;
  background: number;
  secrets: string[];
  askInput?: Record<string, unknown>;
  acp?: boolean;
  acpSession?: string;
  acpRpc?: number;
  acpNext?: number;
  acpPending?: Prompt;
  acpModel?: string;
  acpStep?: "init" | "auth" | "load" | "new" | "ready";
  acpTakesImages?: boolean;
  acpReplay?: boolean;
  acpThought?: string;
  acpThoughtId?: string;
  acpConfigRpcs?: Set<number>;
  acpPermissions?: Map<string, { rpc: unknown; options: Array<{ optionId: string; kind?: string }> }>;
  acpElicitations?: Map<string, { rpc: unknown; fields: string[] }>;
  handoffPending?: boolean;
  pi?: PiDriver;
  prefix?: ChatItem[];
  driver?: "claude" | "codex" | "acp" | "pi";
  stopping?: boolean;
  codexNext?: number;
  codexPending?: Map<number, { resolve(value: Json): void; reject(error: Error): void }>;
  codexThread?: string;
  codexTurn?: string;
  codexQueue?: Prompt[];
  codexRequests?: Map<string, { rpc: unknown; ask: boolean }>;
  cwd?: string;
};

const MASK = "••••••";
const SECRET =
  /\b(passwords?|passphrase|passcode|passwd|adgangskode\w*|kodeord\w*|api[ _-]?(key|nøgle)|access[ _-]?token|token|secrets?|private[ _-]?key|credentials?)\b/i;

function modelLabel(model: string, effort: string): string {
  const parts: string[] = [];
  if (model) {
    const match = /^claude-([a-z]+)((?:-\d{1,2})+)(?:-\d{8})?(\[1m\])?$/i.exec(model);
    if (match) {
      const family = match[1]!;
      const version = match[2]!.slice(1).split("-").join(".");
      const wide = match[3] ? " (1M)" : "";
      parts.push(`${family[0]!.toUpperCase()}${family.slice(1)} ${version}${wide}`);
    } else {
      parts.push(model);
    }
  }
  if (effort) parts.push(`${effort} effort`);
  return parts.join(" · ");
}

function newId(): string {
  return Buffer.from(crypto.getRandomValues(new Uint8Array(8))).toString(
    "base64url",
  );
}

function agentRun(
  paths: SaturnPaths,
  name: string,
): { run: string; chat?: string; acp?: string; home?: string; base?: string } {
  return agentSpec(readConfig(paths), name);
}

function agentBin(run: string): string {
  return run.trim().split(/\s+/)[0] ?? "";
}

function argv(run: string, model: string, prompt: string): string[] {
  const withModel = run.replaceAll("{model}", model);
  if (!withModel.includes("{prompt}")) {
    return (
      withModel
        .match(/(?:[^\s"]+|"[^"]*")+/g)
        ?.map((part) => part.replaceAll('"', "")) ?? []
    );
  }
  const [before, after] = withModel.split("{prompt}");
  const head =
    before
      ?.trim()
      .match(/(?:[^\s"]+|"[^"]*")+/g)
      ?.map((part) => part.replaceAll('"', "")) ?? [];
  const tail =
    after
      ?.trim()
      .match(/(?:[^\s"]+|"[^"]*")+/g)
      ?.map((part) => part.replaceAll('"', "")) ?? [];
  return [...head, prompt, ...tail];
}

function asksSecret(text: string): boolean {
  return SECRET.test(text);
}

function maskText(text: string, secrets: string[]): string {
  return secrets.reduce(
    (out, secret) => (secret ? out.replaceAll(secret, MASK) : out),
    text,
  );
}

function maskItem(item: ChatItem, secrets: string[]): ChatItem {
  if (!secrets.length) return item;
  if (item.kind === "tool") {
    return {
      ...item,
      summary: maskText(item.summary, secrets),
      detail: maskText(item.detail, secrets),
      output: item.output == null ? null : maskText(item.output, secrets),
    };
  }
  if ("text" in item) return { ...item, text: maskText(item.text, secrets) };
  return item;
}

function asImages(value: unknown): ImageUpload[] {
  if (!Array.isArray(value)) return [];
  return value.map((item) => {
    const image = item as { mediaType?: string; data?: string };
    return {
      mediaType: String(image.mediaType ?? ""),
      data: String(image.data ?? ""),
    };
  });
}

function claudeHome(override?: string): string {
  return override || process.env.CLAUDE_CONFIG_DIR || join(homedir(), ".claude");
}

function claudeTranscript(ref: string, home?: string): string | null {
  const root = join(claudeHome(home), "projects");
  if (!existsSync(root)) return null;
  for (const dir of readdirSync(root).sort()) {
    const file = join(root, dir, `${ref}.jsonl`);
    if (existsSync(file)) return file;
  }
  return null;
}

function resultText(content: unknown, pictured: boolean): string {
  if (typeof content === "string") return content;
  if (!Array.isArray(content)) return "";
  return content
    .filter((block) => !pictured || (block as { type?: string }).type !== "image")
    .map((block) => {
      const item = block as { type?: string; text?: string };
      if (item.type === "text") return item.text ?? "";
      if (item.type === "image") return "[image]";
      return "";
    })
    .join("\n");
}

// A saved tool cannot still be executing when no driver owns the conversation.
function interruptedTools(items: ChatItem[]): ChatItem[] {
  return items.map(item => item.kind === "tool" && item.status === "running"
    ? { ...item, status: "error", output: item.output || "Interrupted before completion." }
    : item);
}

/** Claude-style stream-json chats for the Bun daemon. */
export class ChatService {
  private readonly catalog: CatalogService;
  private readonly paths: SaturnPaths;
  private readonly emit: Emit;
  private readonly live = new Map<string, LiveChat>();
  private readonly saved = new Map<string, ChatItem[]>();
  private readonly images: ImageStore;
  private readonly resumeTimer: ReturnType<typeof setInterval>;
  finishUpload?: (token: string) => string[];
  onPlanLimits?: (sessionId: string, provider: string, data: unknown) => void;
  onSpend?: (
    sessionId: string,
    agent: string,
    model: string,
    usage: { input: number; output: number; cacheRead: number; cacheWrite: number; cost: number | null },
  ) => void;
  attachUpload?: (sessionId: string, token: string) => string[];
  private pendingUpload: string[] = [];

  private worktrees?: WorktreeService;
  private readonly starting = new Set<string>();
  private readonly suggestions = new Map<string, string | null>();
  private readonly turns: Turns;
  private readonly history: ChatHistory;

  constructor(
    catalog: CatalogService,
    emit: Emit,
    paths = saturnPaths(),
    worktrees?: WorktreeService,
  ) {
    this.catalog = catalog;
    this.emit = emit;
    this.paths = paths;
    this.worktrees = worktrees;
    this.images = new ImageStore(join(paths.data, "images"));
    this.turns = new Turns(catalog);
    this.history = new ChatHistory(catalog);
    this.resumeTimer = setInterval(() => this.resumeLimited(), 250);
  }

  private resumeLimited(): void {
    try {
      this.catalog.limited();
    } catch {
      return;
    }
    for (const id of this.catalog.limited()) {
      const resume = this.catalog.readResume(id);
      if (resume.mode === "off") continue;
      const row = this.catalog.limitReset(id);
      if (row > 0) continue;
      this.catalog.clearLimited(id);
      if (resume.mode === "once") this.catalog.saveResume(id, "off");
      try {
        this.send(id, "Continue the interrupted task");
      } catch {
        // The chat may already have been stopped.
      }
    }
  }

  supports(method: string): boolean {
    return (
      method === "compose.start" ||
      method === "compose.plan" ||
      method === "compose.preview" ||
      method === "chat.send" ||
      method === "chat.savePlan" ||
      method === "chat.rewindFiles" ||
      method === "chat.effort" ||
      method === "chat.switch" ||
      method === "chat.get" ||
      method === "chat.statuses" ||
      method === "chat.approve" ||
      method === "chat.answer" ||
      method === "chat.interrupt" ||
      method === "chat.limited" ||
      method === "chat.resume" ||
      method === "chat.suggestions" ||
      method === "chat.cached" ||
      method === "chat.cacheIndex" ||
      method === "chat.turns" ||
      method === "chat.access" ||
      method === "chat.branch" ||
      method === "chat.plan" ||
      method === "chat.compact" ||
      method === "chat.context" ||
      method === "chat.restoreFile" ||
      method === "images.get" ||
      method === "images.file"
    );
  }

  async handle(method: string, params: Record<string, unknown>): Promise<unknown> {
    switch (method) {
      case "compose.start":
        return this.start(params);
      case "compose.plan":
        return this.start({ ...params, plan: true });
      case "compose.preview":
        return this.preview(params);
      case "chat.savePlan":
        return this.history.savePlan(
          this.catalog.session(String(params.id ?? "")),
          String(params.filename ?? ""),
          String(params.text ?? ""),
        );
      case "chat.rewindFiles":
        return this.rewindFiles(params);
      case "chat.effort":
        return this.setEffort(
          String(params.id ?? ""),
          params.effort === undefined || params.effort === null ? null : asEffort(params.effort),
        );
      case "chat.send":
        this.send(
          String(params.id ?? ""),
          String(params.text ?? ""),
          typeof params.upload === "string" ? params.upload : "",
          asImages(params.images),
        );
        return null;
      case "chat.plan":
        this.send(
          String(params.id ?? ""),
          String(params.text ?? ""),
          typeof params.upload === "string" ? params.upload : "",
          asImages(params.images),
          true,
        );
        return null;
      case "chat.turns":
        this.catalog.session(String(params.id ?? ""));
        return this.turns.history(String(params.id ?? ""));
      case "chat.access": {
        const id = String(params.id ?? "");
        const access = String(params.access ?? "");
        if (access === "readonly" || this.catalog.session(id).access === "readonly") {
          throw new Error("read-only chats cannot change access");
        }
        return this.setAccess(id, access);
      }
      case "chat.branch":
        return this.branch(
          String(params.id ?? ""),
          String(params.message ?? ""),
          params.before === true,
          params.fresh as { expectedTarget?: Record<string, unknown>; title?: string } | undefined,
        );
      case "chat.compact":
        await this.compact(String(params.id ?? ""));
        return true;
      case "chat.context": {
        this.catalog.session(String(params.id ?? ""));
        const raw = this.catalog.kv(`context:${String(params.id ?? "")}`);
        if (!raw) return null;
        try {
          return JSON.parse(raw) as { used?: number | null; limit?: number | null };
        } catch {
          return null;
        }
      }
      case "chat.restoreFile": {
        const id = String(params.id ?? "");
        const session = this.catalog.session(id);
        return this.turns.restore(
          session,
          String(params.message ?? ""),
          String(params.path ?? ""),
          params.redo === true,
          this.isBusy(id),
        );
      }
      case "chat.switch":
        return this.switchChat(
          String(params.id ?? ""),
          String(params.agent ?? ""),
          typeof params.model === "string" ? params.model : undefined,
        );
      case "chat.get":
        return this.get(String(params.id ?? ""));
      case "chat.statuses":
        return this.statuses();
      case "chat.approve":
        this.approve(
          String(params.id ?? ""),
          String(params.approval ?? ""),
          String(params.decision ?? "deny"),
        );
        return null;
      case "chat.answer":
        this.answer(
          String(params.id ?? ""),
          String(params.approval ?? ""),
          (params.answers ?? {}) as Record<string, string[]>,
          Array.isArray(params.secret) ? (params.secret as string[]) : [],
        );
        return null;
      case "chat.interrupt": {
        const live = this.live.get(String(params.id ?? ""));
        if (live?.driver === "codex" && live.codexThread && live.codexTurn) {
          void this.codexCall(String(params.id ?? ""), "turn/interrupt", {
            threadId: live.codexThread,
            turnId: live.codexTurn,
          }).catch(() => undefined);
        } else if (live?.pi) live.pi.interrupt();
        else if (live?.acp && live.acpSession) {
          live.stdin.write(
            JSON.stringify({
              jsonrpc: "2.0",
              method: "session/cancel",
              params: { sessionId: live.acpSession },
            }) + "\n",
          );
        } else live?.proc.kill();
        return null;
      }
      case "chat.limited":
        return this.catalog.limited();
      case "chat.resume":
        return this.resume(params);
      case "chat.suggestions":
        return this.setSuggestions(String(params.id ?? ""), params.enabled === true);
      case "chat.cached":
        return this.cached(String(params.id ?? ""), params.includeSaved === true);
      case "chat.cacheIndex":
        return this.cacheIndex(params.includeSaved === true);
      case "images.get":
        return this.images.read(String(params.id ?? ""));
      case "images.file":
        return this.imageFile(String(params.id ?? ""), String(params.path ?? ""));
      default:
        throw new Error(`Unknown chat method: ${method}`);
    }
  }

  close(): void {
    clearInterval(this.resumeTimer);
    for (const chat of this.live.values()) {
      chat.pi?.stop();
      chat.proc.kill();
    }
    this.live.clear();
  }

  stop(id: string): void {
    const live = this.live.get(id);
    if (!live) return;
    const active = live.busy || live.background || live.approvals.length ||
      live.items.some(item => item.kind === "tool" && item.status === "running");
    if (active) {
      live.busy = false;
      live.background = 0;
      live.approvals = [];
      live.items = interruptedTools(live.items);
      this.emitReset(id);
      this.status(id);
    }
    this.remember(id, live.items);
    live.pi?.stop();
    live.proc.kill();
    this.live.delete(id);
  }

  private async stopAndWait(id: string): Promise<void> {
    const live = this.live.get(id);
    if (!live) return;
    this.remember(id, live.items);
    live.pi?.stop();
    live.proc.kill();
    this.live.delete(id);
    try {
      await live.proc.exited;
    } catch {
      // The process may already have gone.
    }
  }

  private remember(id: string, items: ChatItem[]): void {
    this.saved.set(id, items);
    this.catalog.setKv(`chat-items:${id}`, JSON.stringify(items));
  }

  private readItems(id: string): ChatItem[] | null {
    const raw = this.catalog.kv(`chat-items:${id}`);
    if (!raw) return null;
    try {
      const items = JSON.parse(raw) as ChatItem[];
      return Array.isArray(items) ? items : null;
    } catch {
      return null;
    }
  }

  private readHandoff(id: string): Handoff | null {
    const raw = this.catalog.kv(`handoff:${id}`);
    if (!raw) return null;
    try {
      return JSON.parse(raw) as Handoff;
    } catch {
      return null;
    }
  }

  private pendingHandoff(session: Session): boolean {
    const handoff = this.readHandoff(session.id);
    if (!handoff) return false;
    if (this.catalog.kv(`handoff-pending:${session.id}`) === "0") return false;
    if (this.nativeHasMarker(session, handoff.marker)) {
      this.catalog.setKv(`handoff-pending:${session.id}`, "0");
      return false;
    }
    return true;
  }

  private nativeHasMarker(session: Session, marker: string): boolean {
    if (session.driver === "claude" && session.ref) {
      const spec = agentRun(this.paths, session.agent ?? "claude");
      const file = claudeTranscript(session.ref, spec.home);
      return !!file && readFileSync(file, "utf8").includes(marker);
    }
    if (session.driver === "acp" && session.ref) {
      const file = join(claudeHome(), "acp", `${session.ref}.json`);
      return existsSync(file) && readFileSync(file, "utf8").includes(marker);
    }
    return false;
  }

  private wireText(id: string, text: string): string {
    const live = this.live.get(id);
    const handoff = this.readHandoff(id);
    text = new SkillService(this.catalog,this.paths).context(this.catalog.session(id),text);
    const planned = this.planning(id) ? `${PLAN_INSTRUCTION}${text}` : text;
    if (!live?.handoffPending || !handoff) return planned;
    live.handoffPending = false;
    this.catalog.setKv(`handoff-pending:${id}`, "0");
    return `${handoffPrefix(handoff)}${planned}`;
  }

  private switchChat(id: string, agent: string, model?: string): Session {
    const session = this.catalog.session(id);
    if (session.view !== "chat") throw new Error("this session has no chat to switch");
    if (session.archived) throw new Error("that session is archived");
    if (this.live.get(id)?.busy) {
      throw new Error("wait for the agent to finish before switching");
    }
    const spec = agentRun(this.paths, agent);
    if (!spec.run) throw new Error(`no agent called ${agent}`);
    if (!spec.chat) throw new Error(`${agent} has no chat view`);
    const driver =
      spec.chat === "acp" || spec.chat === "codex" || spec.chat === "pi" || spec.chat === "claude"
        ? spec.chat
        : "claude";
    if (
      session.access === "readonly" &&
      driver !== "claude" &&
      driver !== "codex" &&
      driver !== "pi"
    ) {
      throw new Error("Read-only chat requires Codex, Claude or Pi");
    }
    const nextModel = model?.trim() ? model : null;
    const same = session.agent === agent;
    if (same && nextModel === session.model) return session;
    const items =
      this.live.get(id)?.items ??
      this.saved.get(id) ??
      this.readItems(id) ??
      this.currentItems(session);
    const old = session.agent ?? session.driver ?? "the previous agent";
    if (!same) {
      const history = newHandoff(
        items,
        this.readHandoff(id),
        old,
        agent,
        !!session.refs?.[agent],
      );
      this.catalog.setKv(`handoff:${id}`, JSON.stringify(history));
      this.catalog.setKv(`handoff-pending:${id}`, "1");
    }
    this.remember(id, items);
    this.stop(id);
    this.catalog.delKv(`context:${id}`);
    const refs = { ...(session.refs ?? {}) };
    if (!same && session.ref) refs[old] = session.ref;
    const ref = same ? session.ref : (refs[agent] ?? null);
    if (!same) delete refs[agent];
    const next: Session = {
      ...session,
      agent,
      model: nextModel,
      effort:
        same && driver === "codex" && session.effort ? "default" : null,
      driver,
      modelLabel: null,
      ref,
      refs,
      command: argv(spec.run, nextModel ?? "", session.prompt ?? ""),
    };
    this.catalog.saveSession(next);
    this.emit("session.changed", next);
    return this.catalog.session(id);
  }

  private readAcpHistory(session: Session): ChatItem[] {
    if (!session.ref) return [];
    const file = join(claudeHome(), "acp", `${session.ref}.json`);
    if (!existsSync(file)) return [];
    try {
      const stored = JSON.parse(readFileSync(file, "utf8")) as {
        history?: { sessionUpdate?: string; content?: { type?: string; text?: string } }[];
      };
      const items: ChatItem[] = [];
      let assistant = "";
      for (const update of stored.history ?? []) {
        if (update.sessionUpdate === "user_message_chunk" && update.content?.type === "text") {
          if (assistant) {
            items.push({ kind: "assistant", id: newId(), text: assistant });
            assistant = "";
          }
          items.push({ kind: "user", id: newId(), text: update.content.text ?? "" });
        } else if (update.sessionUpdate === "agent_message_chunk") {
          assistant += update.content?.text ?? "";
        }
      }
      if (assistant) items.push({ kind: "assistant", id: newId(), text: assistant });
      const handoff = this.readHandoff(session.id);
      return handoff ? items.map((item) => displayHandoff(handoff, item)) : items;
    } catch {
      return [];
    }
  }

  onView(id: string, view: Session["view"]): void {
    if (view === "terminal") {
      this.stop(id);
      return;
    }
    this.open(id);
  }

  private storeImages(images: ImageUpload[]): string[] {
    return images.map((image) => this.images.upload(image).id);
  }

  private imageFile(id: string, path: string): ImageUpload {
    const session = this.catalog.session(id);
    const full = isAbsolute(path) ? path : resolve(session.cwd, path);
    return readPicture(full);
  }

  private start(params: Record<string, unknown>): Session {
    const prompt = String(params.prompt ?? "").trim();
    const upload = typeof params.upload === "string" ? params.upload : "";
    const images = asImages(params.images);
    const view = params.view === "chat" ? "chat" : "terminal";
    if (images.length && view !== "chat") {
      throw new Error(
        "images only go with the chat view; a CLI in a terminal takes its prompt as text",
      );
    }
    if (images.length) this.storeImages(images);
    const recordingDraft = params.recordingDraft === true && view === "chat" && !prompt && !upload &&
      !images.length && !params.files && !params.plan;
    if (!recordingDraft && !prompt && !upload && !images.length && !(Array.isArray(params.files) && params.files.length)) {
      throw new Error("write a prompt first");
    }
    const attached = upload && this.finishUpload ? this.finishUpload(upload) : [];
    this.pendingUpload = attached;
    if (Array.isArray(params.files)) {
      for (const file of params.files as { name?: string; data?: string }[]) {
        const name = String(file.name ?? "file");
        const bytes = Buffer.from(String(file.data ?? ""), "base64");
        if (bytes.length > 10 * 1024 * 1024) throw new Error("limit is 10 MB");
        (params as { _pendingFiles?: { name: string; bytes: Buffer }[] })._pendingFiles ??= [];
        (params as { _pendingFiles: { name: string; bytes: Buffer }[] })._pendingFiles.push({
          name,
          bytes,
        });
      }
    }
    const project = this.projectFor(String(params.projectId ?? ""));
    const repo =
      project.repos.find((item) => item.name === params.repo) ?? project.repos[0];
    if (!repo) throw new Error("a project needs at least one folder");
    if (typeof params.title === "string" && params.title.trim()) {
      (params as { _title?: string })._title = params.title.trim();
    }
    const agent = String(params.agent ?? "");
    const model = String(params.model ?? "");
    const spec = agentRun(this.paths, agent);
    if (!spec.run) throw new Error(`Unknown agent: ${agent}`);
    const ref = crypto.randomUUID();
    const now = Date.now();
    let cwd = repo.path;
    let branch = typeof params.branch === "string" ? params.branch : null;
    if (typeof params.cwd === "string" && params.cwd) cwd = params.cwd;
    else if (params.worktree === true && this.worktrees) {
      const fresh = this.worktrees.fresh(
        project.id,
        repo.path,
        prompt,
        typeof params.base === "string" ? params.base : null,
      );
      cwd = fresh.path;
      branch = fresh.branch;
    } else if (branch && this.worktrees) {
      cwd = this.worktrees.forBranch(project.id, repo.path, branch);
    }
    const session: Session = {
      id: typeof params.id === "string" && params.id ? params.id : newId(),
      projectId: project.id,
      repo: repo.name,
      branch,
      cwd,
      kind: "agent",
      agent,
      model,
      modelLabel: null,
      command: fillTemplate(spec.run, { model, prompt }),
      title: (
        (typeof params.title === "string" && params.title.trim()) ||
        prompt ||
        (Array.isArray(params.files) && (params.files[0] as { name?: string })?.name) ||
        (recordingDraft ? "Screen recording" : "recording.mp4")
      ).slice(0, 60),
      titleLocked: false,
      status: "running",
      exitCode: null,
      archived: false,
      createdAt: now,
      lastActivity: now,
      prompt,
      settledAt: null,
      summaryPath: null,
      view,
      driver:
        spec.chat === "acp" || spec.chat === "codex" || spec.chat === "pi" || spec.chat === "claude"
          ? spec.chat
          : "claude",
      // Codex assigns the actual thread ID only after thread/start succeeds.
      ref: view === "chat" && spec.chat === "codex" ? null : ref,
      refs: view === "chat" && spec.chat === "codex" ? {} : { [agent]: ref },
      access: (params.access as Access) ?? "auto",
      parentId: typeof params.parentId === "string" ? params.parentId : null,
      effort: typeof params.effort === "string" ? (params.effort as Session["effort"]) : null,
    };
    const pending = (params as { _pendingFiles?: { name: string; bytes: Buffer }[] })
      ._pendingFiles;
    const dir = join(this.paths.state, "tmp", session.id, "files");
    if (pending?.length || this.pendingUpload.length) {
      mkdirSync(dir, { recursive: true });
      for (const file of pending ?? []) {
        const path = join(dir, file.name);
        writeFileSync(path, file.bytes);
        session.command.push(`- file: ${path}`);
      }
      for (const source of this.pendingUpload) {
        const path = join(dir, source.split("/").at(-1) ?? "file");
        writeFileSync(path, readFileSync(source));
        session.command.push(`- file: ${path}`);
      }
      this.pendingUpload = [];
    }
    if (view === "terminal" && session.driver === "claude") {
      const access =
        session.access === "full"
          ? ["--dangerously-skip-permissions"]
          : session.access === "auto"
            ? ["--permission-mode", "auto"]
            : [];
      session.command = [
        session.command[0] ?? "",
        "--session-id",
        ref,
        ...access,
        ...session.command.slice(1),
      ].filter(Boolean);
    }
    this.catalog.saveSession(session);
    if (recordingDraft) this.catalog.setKv("recording-draft:" + session.id, "1");
    if (params.plan === true) this.catalog.setKv(`planning:${session.id}`, "1");
    this.emit("session.changed", session);
    if (view === "chat" && !recordingDraft) {
      this.starting.add(session.id);
      void this.boot(session, { text: prompt, images });
    }
    return session;
  }

  private async boot(session: Session, prompt: Prompt): Promise<void> {
    try {
      await this.runSetup(session.cwd);
      const current = this.catalog.session(session.id);
      if (current.archived) return;
      this.spawn(current, prompt);
    } catch (error) {
      this.emit("chat.item", {
        sessionId: session.id,
        item: {
          kind: "notice",
          id: newId(),
          text: error instanceof Error ? error.message : String(error),
          tone: "error",
        },
      });
    } finally {
      this.starting.delete(session.id);
    }
  }

  private async runSetup(cwd: string): Promise<void> {
    const steps = this.worktrees?.pendingSetup(cwd) ?? [];
    if (!steps.length) return;
    const proc = Bun.spawn([this.catalog.shellPath(), "-lc", steps.join(" && ")], {
      cwd,
      stdout: "ignore",
      stderr: "ignore",
    });
    await proc.exited;
  }

  startSession(params: Record<string, unknown>): Session {
    return this.start(params);
  }

  private projectFor(id: string): Project {
    if (id === orchestratorProject) {
      const path = join(this.paths.data, "orchestrator");
      mkdirSync(path, { recursive: true });
      return {
        id: orchestratorProject,
        name: "Orchestrator",
        repos: [{ name: "orchestrator", path }],
        wiki: null,
        createdAt: 0,
        hidden: [],
      };
    }
    return this.catalog.project(id);
  }

  startTask(input: {
    projectId: string;
    repo: string;
    cwd: string;
    agent: string;
    model: string;
    prompt: string;
    title: string;
    parentId: string | null;
    access: Session["access"];
  }): Session {
    return this.start({
      projectId: input.projectId,
      repo: input.repo,
      agent: input.agent,
      model: input.model,
      prompt: input.prompt,
      view: "chat",
      access: input.access,
      parentId: input.parentId,
      cwd: input.cwd,
      title: input.title,
    });
  }

  sendText(id: string, text: string): void {
    this.send(id, text);
  }

  sendMedia(id: string, text: string, images: ImageUpload[]): void {
    this.send(id, text, "", images);
  }

  state(id: string): ChatState {
    return this.get(id);
  }

  transcript(id: string): string {
    const items =
      this.live.get(id)?.items ?? this.saved.get(id) ?? this.readItems(id) ?? [];
    return items
      .map((item) => {
        if (item.kind === "user") return `> ${item.text}`;
        if (item.kind === "assistant") return item.text;
        return "";
      })
      .filter(Boolean)
      .join("\n\n");
  }

  private open(id: string, busy = false): void {
    if (this.live.has(id) || this.catalog.kv("recording-draft:" + id)) return;
    const session = this.catalog.session(id);
    if (session.view !== "chat" || session.archived) return;
    const items = interruptedTools(this.currentItems(session));
    this.spawn(session, { text: "", images: [] }, true, items, busy);
  }

  private currentItems(session: Session): ChatItem[] {
    return (
      this.saved.get(session.id) ??
      this.readItems(session.id) ??
      this.loadHistory(session)
    );
  }

  private loadHistory(session: Session): ChatItem[] {
    const native = this.nativeHistory(session);
    const handoff = this.readHandoff(session.id);
    if (!handoff) return native;
    return mergeHandoff(handoff, native);
  }

  private nativeHistory(session: Session): ChatItem[] {
    if (session.driver === "pi" && session.ref) {
      const file = piSessionFile(session.ref, piSessionsDir());
      return file ? piHistory(file, session.cwd, this.images) : [];
    }
    if (session.driver === "acp") return this.readAcpHistory(session);
    const claudeSpec = agentRun(this.paths, session.agent ?? "claude");
    const file = session.ref ? claudeTranscript(session.ref, claudeSpec.home) : null;
    if (!file) return [];
    const items: ChatItem[] = [];
    const tools = new Map<string, Extract<ChatItem, { kind: "tool" }>>();
    for (const line of readFileSync(file, "utf8").split("\n")) {
      if (!line.trim()) continue;
      let msg: Record<string, unknown>;
      try {
        msg = JSON.parse(line) as Record<string, unknown>;
      } catch {
        continue;
      }
      this.applyClaudeMessage(items, tools, msg, []);
    }
    const handoff = this.readHandoff(session.id);
    return handoff ? items.map((item) => displayHandoff(handoff, item)) : items;
  }

  private spawn(
    session: Session,
    prompt: Prompt,
    resume = false,
    history: ChatItem[] = [],
    busy = false,
  ): void {
    if (session.driver === "pi") {
      this.spawnPi(session, prompt, resume, history, busy);
      return;
    }
    if (session.driver === "codex") {
      this.spawnCodex(session, prompt, resume, history);
      return;
    }
    if (session.driver === "acp") {
      this.spawnAcp(session, prompt, resume, history);
      return;
    }
    const spec = agentRun(this.paths, session.agent ?? "");
    const configured = spec.run;
    const base = fillTemplate(configured, { model: session.model, prompt: null });
    const command = [
      ...base,
      "-p",
      "--input-format",
      "stream-json",
      "--output-format",
      "stream-json",
      "--verbose",
      "--include-partial-messages",
      "--permission-prompt-tool",
      "stdio",
      resume ? "--resume" : "--session-id",
      session.ref ?? session.id,
    ];
    if (session.model) command.push("--model", session.model);
    command.push(...effortArgs("claude", session.effort));
    if (this.planning(session.id)) {
      command.push("--tools", "Read,Glob,Grep", "--permission-mode", "plan");
    } else if (session.access === "full") command.push("--dangerously-skip-permissions");
    else if (session.access === "auto") command.push("--permission-mode", "auto");
    if (this.catalog.kv(`suggestions:${session.id}`)) command.push("--prompt-suggestions", "true");
    if (spec.home) mkdirSync(spec.home, { recursive: true });
    const env = spec.home ? { ...process.env, CLAUDE_CONFIG_DIR: spec.home } : process.env;
    const proc = Bun.spawn(command, {
      cwd: session.cwd,
      stdin: "pipe",
      stdout: "pipe",
      stderr: "pipe",
      env,
    });
    if (!proc.stdin || typeof proc.stdin === "number" || !proc.stdout || typeof proc.stdout === "number") {
      throw new Error("Chat agent is missing pipes");
    }
    const live: LiveChat = {
      proc,
      stdin: proc.stdin,
      items: history.map((item) => ({ ...item })),
      busy: busy || !resume,
      ready: true,
      approvals: [],
      assistant: "",
      assistantId: newId(),
      background: 0,
      secrets: [],
      handoffPending: this.pendingHandoff(session),
    };
    this.live.set(session.id, live);
    this.saved.delete(session.id);
    live.stdin.write(
      JSON.stringify({
        type: "control_request",
        request_id: "settings-1",
        request: { subtype: "get_settings" },
      }) + "\n",
    );
    if (!resume) {
      const imageIds = prompt.images.length ? this.storeImages(prompt.images) : [];
      this.turns.begin(session, this.planning(session.id));
      this.push(session.id, {
        kind: "user",
        id: newId(),
        text: prompt.text,
        ...(imageIds.length ? { images: imageIds } : {}),
      });
      this.status(session.id);
      this.writeUser(session.id, { text: this.wireText(session.id, prompt.text), images: prompt.images });
    } else {
      this.status(session.id);
    }
    void this.read(session.id, proc.stdout);
  }

  private savedBranch(id: string): ChatItem[] {
    const file = join(this.paths.data, "chats", `${id}.json`);
    if (!existsSync(file)) return [];
    try {
      const items = JSON.parse(readFileSync(file, "utf8")) as ChatItem[];
      return Array.isArray(items) ? items : [];
    } catch {
      return [];
    }
  }

  private saveBranch(id: string, items: ChatItem[]): void {
    const dir = join(this.paths.data, "chats");
    mkdirSync(dir, { recursive: true });
    writeFileSync(join(dir, `${id}.json`), JSON.stringify(items));
  }

  private planning(id: string): boolean {
    return this.catalog.kv(`planning:${id}`) === "1";
  }

  private spawnPi(
    session: Session,
    prompt: Prompt,
    resume = false,
    history: ChatItem[] = [],
    busy = false,
  ): void {
    const spec = agentRun(this.paths, session.agent ?? "pi");
    const prefix = this.savedBranch(session.id);
    const items = (prefix.length ? prefix : history).map((item) => ({ ...item }));
    const planning = this.planning(session.id);
    const access = planning ? "readonly" : session.access;
    const live: LiveChat = {
      proc: null as unknown as ReturnType<typeof Bun.spawn>,
      stdin: { write() {} },
      items,
      busy: busy || !resume || !!prompt.text,
      ready: false,
      approvals: [],
      assistant: "",
      assistantId: newId(),
      background: 0,
      secrets: [],
      prefix,
      handoffPending: this.pendingHandoff(session),
    };
    const driver = new PiDriver(
      {
        bin: agentBin(spec.run) || "pi",
        cwd: session.cwd,
        model: session.model,
        effort: session.effort,
        ref: session.ref,
        access,
        ...(spec.home ? { env: { PI_CODING_AGENT_DIR: spec.home } } : {}),
        images: this.images,
        paths: this.paths,
        label: session.agent ?? "pi",
        prefix,
      },
      {
        items: () => live.items,
        setItems: (next) => {
          live.items = next.map((item) => ({ ...item }));
          this.remember(session.id, live.items);
          this.emit("chat.reset", {
            sessionId: session.id,
            items: live.items,
            busy: live.busy,
            approvals: live.approvals,
            ready: live.ready,
          });
        },
        upsert: (item) => this.upsertLive(session.id, item),
        append: (id, text) => {
          const item = live.items.find((entry) => entry.id === id);
          if (!item || !("text" in item)) return;
          item.text += text;
          this.emit("chat.item", { sessionId: session.id, item });
          this.emit("chat.delta", { sessionId: session.id, itemId: id, text });
        },
        get: (id) => live.items.find((entry) => entry.id === id),
        notice: (text, tone) =>
          this.upsertLive(session.id, { kind: "notice", id: newId(), text, tone }),
        setBusy: (busy) => {
          live.busy = busy;
          if (!busy) live.approvals = [];
          this.status(session.id);
        },
        setReady: (ready) => {
          live.ready = ready;
          this.status(session.id);
        },
        ask: (approval) => {
          live.approvals = [approval];
          this.status(session.id);
        },
        answered: (id) => {
          live.approvals = live.approvals.filter((approval) => approval.id !== id);
          this.status(session.id);
        },
        context: (used, limit, reset) => this.saveContext(session.id, used, limit, reset),
        ref: (ref) => {
          const current = this.catalog.session(session.id);
          if (current.ref === ref) return;
          current.ref = ref;
          current.refs = { ...(current.refs ?? {}), [current.agent ?? "pi"]: ref };
          this.catalog.saveSession(current);
          this.emit("session.changed", current);
        },
        model: (label) => {
          const current = this.catalog.session(session.id);
          if (current.modelLabel === label) return;
          current.modelLabel = label;
          this.catalog.saveSession(current);
          this.emit("session.changed", current);
        },
        exit: (error) => {
          if (error) this.upsertLive(session.id, { kind: "notice", id: newId(), text: error, tone: "error" });
          live.busy = false;
          this.status(session.id);
        },
      },
    );
    live.proc = driver.proc;
    live.stdin = driver.proc.stdin && typeof driver.proc.stdin !== "number" ? driver.proc.stdin : { write() {} };
    live.pi = driver;
    this.live.set(session.id, live);
    this.saved.delete(session.id);
    if (!resume && (prompt.text || prompt.images.length)) this.turns.begin(session, planning);
    this.status(session.id);
    if (!resume && (prompt.text || prompt.images.length)) {
      const imageIds = prompt.images.length ? this.storeImages(prompt.images) : [];
      const text = planning ? `${PLAN_INSTRUCTION}${prompt.text}` : prompt.text;
      driver.send({
        text: this.wireText(session.id, text),
        images: imageIds.map((id) => ({ id })),
        plan: planning,
      });
    }
  }

  private upsertLive(id: string, item: ChatItem): void {
    const live = this.live.get(id);
    if (!live) return;
    let next = item;
    if (next.kind === "tool") {
      const prev = live.items.find((entry) => entry.id === next.id);
      const prevStart = prev?.kind === "tool" ? prev.startedAt : undefined;
      const prevEnd = prev?.kind === "tool" ? prev.endedAt : undefined;
      const now = Date.now();
      const startedAt = next.startedAt ?? prevStart ?? now;
      const endedAt =
        next.status !== "running"
          ? (next.endedAt ?? prevEnd ?? now)
          : next.endedAt;
      next = {
        ...next,
        startedAt,
        ...(endedAt != null ? { endedAt } : {}),
      };
    }
    const masked = maskItem(next, live.secrets);
    const index = live.items.findIndex((entry) => entry.id === masked.id);
    if (index >= 0) live.items[index] = masked;
    else live.items.push(masked);
    this.turns.observeItem(id, masked);
    this.emit("chat.item", { sessionId: id, item: masked });
    this.remember(id, live.items);
  }

  private append(id: string, itemId: string, text: string, output = false): void {
    const live = this.live.get(id);
    if (!live || !text) return;
    const item = live.items.find((entry) => entry.id === itemId);
    if (!item) return;
    if (output && item.kind === "tool") {
      item.output = `${item.output ?? ""}${text}`;
    } else if ("text" in item) {
      item.text += text;
    }
    this.emit("chat.delta", { sessionId: id, itemId, text });
    this.emit("chat.item", { sessionId: id, item: maskItem(item, live.secrets) });
  }

  private saveContext(
    id: string,
    used: number | null | undefined,
    limit: number | null | undefined,
    reset: boolean,
  ): void {
    let value: { used?: number | null; limit?: number | null } = {};
    const raw = this.catalog.kv(`context:${id}`);
    if (raw) {
      try {
        value = JSON.parse(raw) as { used?: number | null; limit?: number | null };
      } catch {
        value = {};
      }
    }
    if (reset) value.used = null;
    if (used !== undefined) value.used = used;
    if (limit !== undefined) value.limit = limit;
    this.catalog.setKv(`context:${id}`, JSON.stringify(value));
  }

  private spawnAcp(
    session: Session,
    prompt: Prompt,
    resume = false,
    history: ChatItem[] = [],
  ): void {
    const spec = agentRun(this.paths, session.agent ?? "");
    const command = argv(spec.acp ?? spec.run, session.model ?? "", "");
    if (spec.home) {
      mkdirSync(spec.home, { recursive: true });
      const bin = command[0]?.split("/").pop() ?? "";
      if (bin === "agy" && !command.includes("--gemini-dir") && !command.includes("--gemini_dir")) {
        command.push("--gemini-dir", spec.home, "--app-data-dir", "antigravity-acp");
      }
    }
    const proc = Bun.spawn(command, {
      cwd: session.cwd,
      stdin: "pipe",
      stdout: "pipe",
      stderr: "pipe",
      env: process.env,
    });
    if (!proc.stdin || typeof proc.stdin === "number" || !proc.stdout || typeof proc.stdout === "number") {
      throw new Error("ACP agent is missing pipes");
    }
    const live: LiveChat = {
      proc,
      stdin: proc.stdin,
      items: history.map((item) => ({ ...item })),
      busy: !resume,
      ready: false,
      approvals: [],
      assistant: "",
      assistantId: newId(),
      background: 0,
      secrets: [],
      acp: true,
      acpNext: 1,
      acpReplay: resume && history.length === 0,
      handoffPending: this.pendingHandoff(session),
    };
    this.live.set(session.id, live);
    this.saved.delete(session.id);
    if (!resume) {
      const imageIds = prompt.images.length ? this.storeImages(prompt.images) : [];
      this.push(session.id, {
        kind: "user",
        id: newId(),
        text: prompt.text,
        ...(imageIds.length ? { images: imageIds } : {}),
      });
    }
    this.status(session.id);
    void this.read(session.id, proc.stdout);
    live.acpPending = resume ? undefined : {...prompt, text:this.wireText(session.id,prompt.text)};
    live.acpModel = session.model ?? "";
    this.acpSend(session.id, "initialize", {
      protocolVersion: 1,
      clientCapabilities: { elicitation: { form: true } },
    });
  }

  private acpSend(id: string, method: string, params: Record<string, unknown>): void {
    const live = this.live.get(id);
    if (!live) return;
    const rpc = live.acpNext ?? 1;
    live.acpNext = rpc + 1;
    if (method === "session/prompt") live.acpRpc = rpc;
    if (method === "session/set_config_option") {
      if (!live.acpConfigRpcs) live.acpConfigRpcs = new Set();
      live.acpConfigRpcs.add(rpc);
    }
    live.stdin.write(JSON.stringify({ jsonrpc: "2.0", id: rpc, method, params }) + "\n");
  }

  private acpPrompt(id: string, prompt: Prompt): void {
    const live = this.live.get(id);
    if (!live) return;
    if (prompt.images.length && !live.acpTakesImages) {
      const agent = this.catalog.session(id).agent ?? "this agent";
      this.push(id, {
        kind: "notice",
        id: newId(),
        text: `${agent} does not take images, so that message was not sent. Send it again without the image.`,
        tone: "error",
      });
      live.busy = false;
      this.status(id);
      return;
    }
    const blocks: Record<string, unknown>[] = [];
    if (prompt.text) blocks.push({ type: "text", text: prompt.text });
    for (const image of prompt.images) {
      blocks.push({ type: "image", mimeType: image.mediaType, data: image.data });
    }
    this.acpSend(id, "session/prompt", {
      sessionId: live.acpSession ?? "",
      prompt: blocks,
    });
  }

  private spawnCodex(
    session: Session,
    prompt: Prompt,
    resume = false,
    history: ChatItem[] = [],
  ): void {
    const spec = agentRun(this.paths, session.agent ?? "");
    const bin = agentBinary(spec.run) || session.command[0] || "codex";
    if (spec.home) mkdirSync(spec.home, { recursive: true });
    const env = spec.home ? { ...process.env, ...codexEnv(spec.home) } : process.env;
    const proc = Bun.spawn([bin, "app-server"], {
      cwd: session.cwd,
      stdin: "pipe",
      stdout: "pipe",
      stderr: "pipe",
      env,
    });
    if (!proc.stdin || typeof proc.stdin === "number" || !proc.stdout || typeof proc.stdout === "number") {
      throw new Error("Codex is missing pipes");
    }
    const live: LiveChat = {
      proc,
      stdin: proc.stdin,
      items: history.map((item) => ({ ...item })),
      busy: !resume || !!prompt.text,
      ready: false,
      approvals: [],
      assistant: "",
      assistantId: newId(),
      background: 0,
      secrets: [],
      handoffPending: this.pendingHandoff(session),
      driver: "codex",
      cwd: session.cwd,
      codexNext: 1,
      codexPending: new Map(),
      codexQueue: [],
      codexRequests: new Map(),
    };
    this.live.set(session.id, live);
    this.saved.delete(session.id);
    this.status(session.id);
    void this.readCodex(session.id, proc.stdout, live);
    void this.drain(proc.stderr);
    void proc.exited.then((code) => this.codexExit(session.id, code, live));
    if (!resume && (prompt.text || prompt.images.length)) live.codexQueue = [prompt];
    void this.openCodex(session, resume);
  }

  private async openCodex(session: Session, resume: boolean): Promise<void> {
    const id = session.id;
    const owner = this.live.get(id);
    if (!owner) return;
    try {
      await this.codexCall(id, "initialize", {
        clientInfo: { name: "saturn", title: "Saturn", version: "0.1.0" },
        capabilities: { experimentalApi: true },
      });
      if (this.live.get(id) !== owner) return;
      owner.stdin.write(JSON.stringify({ method: "initialized" }) + "\n");
      const config: Json = {
        "features.default_mode_request_user_input": true,
      };
      if (session.effort && session.effort !== "default") {
        config.model_reasoning_effort = session.effort;
      }
      const params: Json = {
        cwd: session.cwd,
        ...codexPolicy(session.access),
        config,
      };
      if (session.model) params.model = session.model;
      const method = resume && session.ref ? "thread/resume" : "thread/start";
      if (method === "thread/resume") params.threadId = session.ref;
      let result: Json;
      try {
        result = await this.codexCall(id, method, params);
      } catch (error) {
        // Older Saturn builds saved a placeholder before the first successful
        // start. A new provider may also have only the previous agent's history.
        const newProvider = owner.handoffPending && this.readHandoff(id)?.from === 0;
        if (method !== "thread/resume" || this.live.get(id) !== owner ||
            !(error instanceof Error && /no rollout found for thread id/i.test(error.message)) ||
            (!newProvider && owner.items.some(item => item.kind !== "notice"))) throw error;
        delete params.threadId;
        result = await this.codexCall(id, "thread/start", params);
        if (session.prompt && !newProvider && owner === this.live.get(id)) {
          this.push(id, { kind:"notice", id:newId(), tone:"error",
            text:"The previous Codex thread never started. Your original prompt was not sent. Send it again to continue." });
        }
      }
      const thread = jsonObj(result, "thread");
      const threadId = jsonStr(thread, "id");
      if (!threadId) throw new Error("Codex did not return a thread ID");
      const live = this.live.get(id);
      if (!live || live !== owner) return;
      live.codexThread = threadId;
      live.ready = true;
      if (threadId && threadId !== session.ref) {
        const next = this.catalog.session(id);
        next.ref = threadId;
        next.refs = { ...(next.refs ?? {}), [next.agent ?? "codex"]: threadId };
        this.catalog.saveSession(next);
        this.emit("session.changed", next);
      }
      if (resume) {
        const items = jsonArr(thread, "turns").flatMap((turn) =>
          jsonArr(turn, "items")
            .map((item) => codexItem(item, session.cwd, this.images))
            .filter((item): item is ChatItem => !!item),
        );
        if (items.length) {
          live.items = items;
          this.remember(id, items);
        }
      }
      const queued = live.codexQueue ?? [];
      live.codexQueue = [];
      this.emitReset(id);
      this.status(id);
      for (const queuedPrompt of queued) this.codexTurn(id, queuedPrompt);
      if (!queued.length && !live.busy) this.status(id);
    } catch (error) {
      if (this.live.get(id) !== owner) return;
      this.push(id, {
        kind: "notice",
        id: newId(),
        text: error instanceof Error ? error.message : String(error),
        tone: "error",
      });
      const live = this.live.get(id);
      if (live) {
        live.busy = false;
        live.ready = true;
        this.emitReset(id);
        this.status(id);
        this.remember(id, live.items);
        this.live.delete(id);
        live.proc.kill();
      }
    }
  }

  private async drain(stream: unknown): Promise<void> {
    if (!stream || typeof stream === "number") return;
    try {
      await new Response(stream as ReadableStream).text();
    } catch {
      // The process ended while stderr was still being read.
    }
  }

  private codexCall(id: string, method: string, params: Json): Promise<Json> {
    const live = this.live.get(id);
    if (!live) return Promise.reject(new Error("codex is not running"));
    const rpc = live.codexNext ?? 1;
    live.codexNext = rpc + 1;
    return new Promise((resolve, reject) => {
      live.codexPending?.set(rpc, { resolve, reject });
      live.stdin.write(JSON.stringify({ id: rpc, method, params }) + "\n");
    });
  }

  private async readCodex(id: string, stdout: ReadableStream<Uint8Array>, owner: LiveChat): Promise<void> {
    const reader = stdout.getReader();
    const decoder = new TextDecoder();
    let buf = "";
    while (true) {
      const { done, value } = await reader.read();
      if (done) break;
      buf += decoder.decode(value, { stream: true });
      let nl = buf.indexOf("\n");
      while (nl >= 0) {
        if (this.live.get(id) !== owner) return;
        this.onCodex(id, buf.slice(0, nl));
        buf = buf.slice(nl + 1);
        nl = buf.indexOf("\n");
      }
    }
  }

  private onCodex(id: string, line: string): void {
    if (!line.trim()) return;
    let msg: Json;
    try {
      msg = asJson(JSON.parse(line));
    } catch {
      return;
    }
    const live = this.live.get(id);
    if (!live) return;
    if (msg.id != null && msg.method == null) {
      const rpc = Number(msg.id);
      const pending = live.codexPending?.get(rpc);
      live.codexPending?.delete(rpc);
      if (!pending) return;
      if (msg.error) {
        pending.reject(new Error(jsonStr(msg.error, "message") || "codex request failed"));
      } else {
        pending.resolve(asJson(msg.result));
      }
      return;
    }
    const method = jsonStr(msg, "method");
    const params = jsonObj(msg, "params");
    if (msg.id != null) {
      this.onCodexRequest(id, msg.id, method, params);
      return;
    }
    if (method === "turn/started") {
      live.codexTurn = jsonStr(jsonObj(params, "turn"), "id");
      live.busy = true;
      this.status(id);
      return;
    }
    if (method === "thread/tokenUsage/updated" && live.codexTurn) {
      const usage = jsonObj(params, "tokenUsage");
      this.saveContext(
        id,
        jsonNum(jsonObj(usage, "last").totalTokens),
        jsonNum(usage.modelContextWindow),
        false,
      );
      return;
    }
    if (method === "turn/completed") {
      const turn = jsonObj(params, "turn");
      const err = jsonStr(jsonObj(turn, "error"), "message");
      if (jsonStr(turn, "status") === "failed" && err) {
        this.push(id, { kind: "notice", id: newId(), text: err, tone: "error" });
      }
      live.codexTurn = undefined;
      live.codexRequests?.clear();
      live.approvals = [];
      live.busy = false;
      this.remember(id, live.items);
      this.status(id);
      return;
    }
    if (method === "item/started" || method === "item/completed") {
      const raw = params.item;
      const mapped = codexItem(raw, live.cwd ?? "", this.images);
      if (!mapped) return;
      if (method === "item/completed" && jsonStr(raw, "type") === "contextCompaction") {
        this.saveContext(id, undefined, undefined, true);
      }
      const prev = live.items.find((item) => item.id === mapped.id);
      if (mapped.kind === "tool" && mapped.output == null && prev?.kind === "tool") {
        mapped.output = prev.output;
      }
      if (
        (mapped.kind === "assistant" || mapped.kind === "reasoning") &&
        !mapped.text &&
        prev &&
        "text" in prev
      ) {
        mapped.text = prev.text;
      }
      this.upsertLive(id, mapped);
      return;
    }
    if (
      method === "item/agentMessage/delta" ||
      method === "item/plan/delta" ||
      method === "item/reasoning/summaryTextDelta" ||
      method === "item/commandExecution/outputDelta"
    ) {
      const itemId = jsonStr(params, "itemId");
      if (!live.items.some((item) => item.id === itemId)) {
        if (method === "item/commandExecution/outputDelta") return;
        this.upsertLive(
          id,
          method === "item/reasoning/summaryTextDelta"
            ? { kind: "reasoning", id: itemId, text: "" }
            : { kind: "assistant", id: itemId, text: "" },
        );
      }
      this.append(id, itemId, jsonStr(params, "delta"), method === "item/commandExecution/outputDelta");
      return;
    }
    if (method === "error") {
      const err = jsonStr(jsonObj(params, "error"), "message");
      if (params.willRetry !== true && err) {
        this.push(id, { kind: "notice", id: newId(), text: err, tone: "error" });
      }
    }
  }

  private onCodexRequest(id: string, rpc: unknown, method: string, params: Json): void {
    const live = this.live.get(id);
    if (!live) return;
    const approvalId = String(rpc);
    if (method === "item/commandExecution/requestApproval") {
      const cmd = innerCommand(jsonStr(params, "command"));
      live.codexRequests?.set(approvalId, { rpc, ask: false });
      live.approvals = [
        {
          id: approvalId,
          title: `Run ${cmd.split("\n")[0]?.slice(0, 100) ?? ""}`,
          detail: [cmd, jsonStr(params, "reason")].filter(Boolean).join("\n\n"),
        },
      ];
      this.status(id);
      return;
    }
    if (method === "item/fileChange/requestApproval") {
      const current = live.items.find((item) => item.id === jsonStr(params, "itemId"));
      const files = current?.kind === "tool" ? current.summary : "files";
      const detail = current?.kind === "tool" ? current.detail : "";
      live.codexRequests?.set(approvalId, { rpc, ask: false });
      live.approvals = [
        {
          id: approvalId,
          title: `Change ${files}`,
          detail: [jsonStr(params, "reason"), detail].filter(Boolean).join("\n\n"),
        },
      ];
      this.status(id);
      return;
    }
    if (method === "item/tool/requestUserInput") {
      live.codexRequests?.set(approvalId, { rpc, ask: true });
      live.approvals = [codexQuestions(approvalId, params)];
      this.status(id);
      return;
    }
    live.stdin.write(
      JSON.stringify({
        id: rpc,
        error: { code: -32601, message: `Saturn does not handle ${method}` },
      }) + "\n",
    );
  }

  private codexTurn(id: string, prompt: Prompt): void {
    const live = this.live.get(id);
    if (!live?.codexThread) {
      live?.codexQueue?.push(prompt);
      if (live) {
        live.busy = true;
        this.status(id);
      }
      return;
    }
    live.busy = true;
    this.status(id);
    const input: Json[] = [];
    const text = this.wireText(id, prompt.text);
    if (text) input.push({ type: "text", text, text_elements: [] });
    for (const image of prompt.images) {
      const stored = this.images.upload(image);
      input.push({ type: "localImage", path: stored.path });
    }
    const session = this.catalog.session(id);
    const params: Json = { threadId: live.codexThread, input };
    if (session.effort && session.effort !== "default") params.effort = session.effort;
    void this.codexCall(id, "turn/start", params).catch((error) => {
      if (this.live.get(id) !== live) return;
      this.push(id, {
        kind: "notice",
        id: newId(),
        text: error instanceof Error ? error.message : String(error),
        tone: "error",
      });
      live.busy = false;
      this.status(id);
    });
  }

  private codexExit(id: string, code: number, live: LiveChat): void {
    if (this.live.get(id) !== live) return;
    for (const pending of live.codexPending?.values() ?? []) {
      pending.reject(new Error("codex stopped"));
    }
    live.codexPending?.clear();
    if (!live.stopping) {
      live.approvals = [];
      live.background = 0;
      live.items = interruptedTools(live.items);
      live.ready = true;
      live.busy = false;
      if (code !== 0) {
        this.push(id, {
          kind: "notice",
          id: newId(),
          text: `codex stopped with code ${code}`,
          tone: "error",
        });
      }
      this.remember(id, live.items);
      this.emitReset(id);
      this.status(id);
      this.live.delete(id);
    }
  }

  private codexApprove(id: string, approval: string, decision: string): void {
    const live = this.live.get(id);
    const request = live?.codexRequests?.get(approval);
    if (!live || !request) return;
    live.codexRequests?.delete(approval);
    const result = request.ask
      ? { answers: {} }
      : {
          decision:
            decision === "allow"
              ? "accept"
              : decision === "always"
                ? "acceptForSession"
                : "decline",
        };
    live.stdin.write(JSON.stringify({ id: request.rpc, result }) + "\n");
    live.approvals = [];
    live.busy = true;
    this.status(id);
  }

  private codexAnswer(
    id: string,
    approval: string,
    answers: Record<string, string[]>,
  ): void {
    const live = this.live.get(id);
    const request = live?.codexRequests?.get(approval);
    if (!live || !request?.ask) {
      this.codexApprove(id, approval, "deny");
      return;
    }
    live.codexRequests?.delete(approval);
    const byId: Record<string, { answers: string[] }> = {};
    for (const [key, values] of Object.entries(answers)) {
      if (values.length) byId[key] = { answers: values };
    }
    live.stdin.write(
      JSON.stringify({ id: request.rpc, result: { answers: byId } }) + "\n",
    );
    live.approvals = [];
    live.busy = true;
    this.status(id);
  }

  private send(
    id: string,
    text: string,
    upload = "",
    images: ImageUpload[] = [],
    plan = false,
  ): void {
    if (!text.trim() && !upload && !images.length) {
      throw new Error("write a message first");
    }
    const session = this.catalog.session(id);
    if (session.view === "terminal") throw new Error("session is a terminal");
    if (plan) {
      if (
        (session.driver !== "claude" && session.driver !== "pi" && session.driver !== "codex") ||
        session.access === "readonly"
      ) {
        throw new Error("Plan mode needs a regular Claude, Pi or Codex chat");
      }
    }
    if (this.planning(id) !== plan) {
      if (this.isBusy(id)) {
        throw new Error("Wait until the current turn finishes before changing plan mode");
      }
      this.stop(id);
      if (plan) this.catalog.setKv(`planning:${id}`, "1");
      else this.catalog.delKv(`planning:${id}`);
    }
    // A recording draft has no provider thread to resume. Its first message
    // starts the provider just like a regular compose.start, including setup.
    if (this.catalog.kv("recording-draft:" + id)) {
      if (session.archived) throw new Error("This chat is archived");
      const paths = upload && this.attachUpload ? this.attachUpload(id, upload) : [];
      const first = [text, ...paths.map(path => "Attached file: " + path)].filter(Boolean).join("\n");
      this.catalog.delKv("recording-draft:" + id);
      this.starting.add(id);
      void this.boot(session, { text: first, images });
      return;
    }
    const fresh = !this.live.get(id)?.busy;
    if (fresh) this.turns.begin(session, plan || this.planning(id));
    if (!this.live.get(id)) this.open(id, true);
    const live = this.live.get(id);
    if (!live) throw new Error("Chat is not running");
    const imageIds = images.length ? this.storeImages(images) : [];
    const files =
      upload && this.attachUpload
        ? this.attachUpload(id, upload)
        : upload && this.finishUpload
          ? this.finishUpload(upload)
          : [];
    let body = files.length
      ? `${text}${text ? "\n" : ""}${files.map((file) => `Attached file: ${file}`).join("\n")}`
      : text;
    const carry = this.catalog.kv(`carry:${id}`);
    if (carry) {
      body = `${body}\n\n(This continues an earlier conversation you do not have. It is in ${carry}; read it first.)`;
      this.catalog.delKv(`carry:${id}`);
    }
    if (this.catalog.limited().includes(id)) {
      this.catalog.clearLimited(id);
      this.emit("chat.limited", { sessionId: id, limited: false });
    }
    if (live.pi) {
      const planning = plan || this.planning(id);
      live.busy = true;
      this.status(id);
      live.pi.send({
        text: this.wireText(id, planning ? `${PLAN_INSTRUCTION}${body}` : body),
        images: imageIds.map((imageId) => ({ id: imageId })),
        plan: planning,
      });
      return;
    }
    if (live.acp) {
      live.busy = true;
      this.push(id, {
        kind: "user",
        id: newId(),
        text,
        ...(imageIds.length ? { images: imageIds } : {}),
      });
      this.status(id);
      const wire = { text: this.wireText(id, body), images };
      if (!live.ready) live.acpPending = wire;
      else this.acpPrompt(id, wire);
      return;
    }
    if (live.driver === "codex") {
      live.busy = true;
      this.suggestions.set(id, null);
      this.status(id);
      this.codexTurn(id, { text: body, images });
      return;
    }
    live.busy = true;
    this.suggestions.set(id, null);
    this.push(id, {
      kind: "user",
      id: newId(),
      text: body,
      ...(imageIds.length ? { images: imageIds } : {}),
    });
    this.status(id);
    this.writeUser(id, { text: this.wireText(id, body), images });
  }

  private writeUser(id: string, prompt: Prompt): void {
    const content =
      prompt.images.length === 0
        ? prompt.text
        : [
            ...prompt.images.map((image) => ({
              type: "image",
              source: {
                type: "base64",
                media_type: image.mediaType,
                data: image.data,
              },
            })),
            ...(prompt.text ? [{ type: "text", text: prompt.text }] : []),
          ];
    this.live.get(id)?.stdin.write(
      JSON.stringify({
        type: "user",
        message: { role: "user", content },
      }) + "\n",
    );
  }

  private async read(id: string, stdout: ReadableStream<Uint8Array>): Promise<void> {
    const current = this.live.get(id);
    const reader = stdout.getReader();
    const decoder = new TextDecoder();
    let buf = "";
    try {
      while (true) {
        const { done, value } = await reader.read();
        if (done) break;
        buf += decoder.decode(value, { stream: true });
        let nl = buf.indexOf("\n");
        while (nl >= 0) {
          this.onLine(id, buf.slice(0, nl));
          buf = buf.slice(nl + 1);
          nl = buf.indexOf("\n");
        }
      }
    } finally {
      if (current && this.live.get(id) === current && (!current.ready || current.busy)) {
        if (current.assistant) {
          this.push(id, { kind: "assistant", id: current.assistantId, text: current.assistant });
          current.assistant = "";
          current.assistantId = newId();
        }
        if (current.acp && !current.acpSession) {
          this.push(id, {
            kind: "notice",
            id: newId(),
            text: "Agent exited before starting the conversation.",
            tone: "error",
          });
        }
        current.ready = true;
        current.busy = false;
        current.approvals = [];
        this.remember(id, current.items);
        this.emitReset(id);
        this.status(id);
      }
    }
  }

  private onLine(id: string, line: string): void {
    if (!line) return;
    let msg: Record<string, unknown>;
    try {
      msg = JSON.parse(line) as Record<string, unknown>;
    } catch {
      return;
    }
    const live = this.live.get(id);
    if (!live) return;
    if (live.acp) {
      this.onAcp(id, msg);
      return;
    }
    if (msg.type === "stream_event") {
      const event = msg.event as {
        type?: string;
        delta?: { text?: string };
      };
      if (event?.type === "message_start") {
        const usage = (msg.event as { message?: { usage?: Record<string, unknown> } }).message?.usage;
        const used = ["input_tokens", "cache_read_input_tokens", "cache_creation_input_tokens"]
          .map((key) => usage?.[key])
          .filter((value): value is number => typeof value === "number")
          .reduce((sum, value) => sum + value, 0);
        if (used > 0) this.saveContext(id, used, undefined, false);
        const mid = (msg.event as { message?: { id?: string } }).message?.id;
        live.assistant = "";
        live.assistantId = typeof mid === "string" && mid ? mid : newId();
        if (!live.busy) {
          live.busy = true;
          this.status(id);
        }
      }
      if (event?.type === "content_block_delta" && event.delta?.text) {
        live.assistant += event.delta.text;
        this.emit("chat.delta", {
          sessionId: id,
          itemId: live.assistantId,
          text: event.delta.text,
        });
      }
    }
    if (msg.type === "assistant" || msg.type === "user") {
      const tools = new Map(
        live.items
          .filter((item): item is Extract<ChatItem, { kind: "tool" }> => item.kind === "tool")
          .map((item) => [item.id, item]),
      );
      this.applyClaudeMessage(live.items, tools, msg, live.secrets, id);
      const content = (msg.message as { content?: { type: string; text?: string }[] })
        ?.content;
      const text = Array.isArray(content)
        ? content.find((block) => block.type === "text")?.text
        : undefined;
      if (msg.type === "assistant" && text) live.assistant = text;
    }
    if (msg.type === "system" && msg.subtype === "compact_boundary") {
      this.saveContext(id, null, undefined, true);
      this.push(id, {
        kind: "notice",
        id: newId(),
        text: "Context compacted",
        tone: "info",
      });
    }
    if (msg.type === "system" && msg.subtype === "background_tasks_changed") {
      live.background = Array.isArray(msg.tasks) ? msg.tasks.length : 0;
      this.status(id);
    }
    if (msg.type === "control_response") {
      const response = msg.response as {
        request_id?: string;
        subtype?: string;
        response?: { applied?: { model?: string; effort?: string } };
      };
      if (String(response?.request_id ?? "").startsWith("settings-") && response?.subtype === "success") {
        const applied = response.response?.applied;
        const label = modelLabel(String(applied?.model ?? ""), String(applied?.effort ?? ""));
        if (label) {
          const current = this.catalog.session(id);
          if (current.modelLabel !== label) {
            current.modelLabel = label;
            this.catalog.saveSession(current);
            this.emit("session.changed", current);
          }
        }
      }
    }
    if (msg.type === "control_request") {
      const request = msg.request as {
        subtype?: string;
        tool_name?: string;
        input?: { command?: string };
      };
      if (request?.subtype === "can_use_tool") {
        const input = (request.input ?? {}) as {
          command?: string;
          questions?: {
            question?: string;
            header?: string;
            options?: { label: string; description: string }[];
            multiSelect?: boolean;
          }[];
        };
        live.askInput = input as Record<string, unknown>;
        const questions: ChatQuestion[] | undefined = input.questions?.map(
          (question, index) => ({
            id: String(index),
            header: question.header ?? "",
            question: question.question ?? "",
            options: question.options ?? [],
            multi: !!question.multiSelect,
            other: true,
            secret: asksSecret(`${question.header ?? ""} ${question.question ?? ""}`),
          }),
        );
        const approval: ChatApproval = {
          id: String(msg.request_id ?? newId()),
          title:
            questions?.[0]?.question ??
            questions?.[0]?.header ??
            request.tool_name ??
            "Tool",
          detail: input.command ?? "",
          ...(questions ? { questions } : {}),
        };
        live.approvals = [approval];
        this.status(id);
      }
    }
    if (msg.type === "result" && (msg as { is_error?: boolean }).is_error) {
      this.catalog.markLimited(id);
      live.busy = false;
      this.status(id);
      this.emit("chat.limited", { sessionId: id, limited: true });
    }
    if (msg.type === "result") {
      const last = live.items.at(-1);
      if (live.assistant && !(last?.kind === "assistant" && last.text === live.assistant)) {
        this.push(id, {
          kind: "assistant",
          id: live.assistantId,
          text: live.assistant,
        });
      }
      const spent = msg.model_usage_since_last_result;
      if (spent && typeof spent === "object" && !Array.isArray(spent)) {
        const session = this.catalog.session(id);
        for (const [model, raw] of Object.entries(spent as Record<string, Record<string, unknown>>)) {
          this.onSpend?.(id, session.agent ?? session.driver ?? "agent", model, {
            input: Number(raw.inputTokens ?? raw.input_tokens ?? 0),
            output: Number(raw.outputTokens ?? raw.output_tokens ?? 0),
            cacheRead: Number(raw.cacheReadInputTokens ?? raw.cache_read_input_tokens ?? 0),
            cacheWrite: Number(raw.cacheCreationInputTokens ?? raw.cache_creation_input_tokens ?? 0),
            cost: typeof raw.costUSD === "number" ? raw.costUSD : typeof raw.cost === "number" ? raw.cost : null,
          });
        }
      }
      const usage = msg.modelUsage;
      if (usage && typeof usage === "object" && !Array.isArray(usage)) {
        const models = Object.values(usage as Record<string, { contextWindow?: unknown }>);
        if (models.length === 1 && typeof models[0]?.contextWindow === "number") {
          this.saveContext(id, undefined, models[0].contextWindow, false);
        }
      }
      live.assistant = "";
      live.assistantId = newId();
      live.busy = false;
      live.approvals = [];
      this.remember(id, live.items);
      this.status(id);
    }
    if (msg.type === "prompt_suggestion" && this.catalog.kv(`suggestions:${id}`)) {
      const text = String(msg.suggestion ?? "").trim();
      if (text && !live.busy && !live.approvals.length) {
        this.suggestions.set(id, text);
        this.emit("chat.suggestion", { sessionId: id, enabled: true, text });
      }
    }
  }

  private applyClaudeMessage(
    items: ChatItem[],
    tools: Map<string, Extract<ChatItem, { kind: "tool" }>>,
    msg: Record<string, unknown>,
    secrets: string[],
    sessionId?: string,
  ): void {
    const message = msg.message as
      | { content?: unknown; id?: string }
      | undefined;
    const content = message?.content;
    if (msg.type === "user") {
      if (typeof content === "string") {
        if (!sessionId && content.trim()) {
          items.push({
            kind: "user",
            id: String(msg.uuid ?? newId()),
            text: content,
          });
        }
        return;
      }
      if (!Array.isArray(content)) return;
      const texts: string[] = [];
      const images: string[] = [];
      for (const raw of content) {
        const block = raw as {
          type?: string;
          text?: string;
          tool_use_id?: string;
          is_error?: boolean;
          content?: unknown;
          source?: { type?: string; media_type?: string; data?: string };
        };
        if (block.type === "tool_result") {
          const tool = tools.get(String(block.tool_use_id ?? ""));
          if (!tool) continue;
          const pictured = Array.isArray(block.content)
            ? block.content
                .map((part) => this.storeInline(part))
                .filter((id): id is string => !!id)
            : [];
          const endedAt =
            tool.endedAt ??
            (typeof msg.timestamp === "string" ? Date.parse(msg.timestamp) || undefined : undefined) ??
            (sessionId ? Date.now() : undefined);
          const next: Extract<ChatItem, { kind: "tool" }> = {
            ...tool,
            output: resultText(block.content, pictured.length > 0),
            status: block.is_error ? "error" : "done",
            ...(endedAt != null ? { endedAt } : {}),
            ...(pictured.length ? { images: pictured } : {}),
          };
          tools.set(tool.id, next);
          const index = items.findIndex((item) => item.id === tool.id);
          const masked = maskItem(next, secrets);
          if (index >= 0) items[index] = masked;
          else items.push(masked);
          if (sessionId) this.emit("chat.item", { sessionId, item: masked });
        } else if (block.type === "text" && block.text) {
          texts.push(block.text);
        } else if (block.type === "image") {
          const stored = this.storeInline(block);
          if (stored) images.push(stored);
        }
      }
      if (!sessionId && (texts.length || images.length)) {
        items.push({
          kind: "user",
          id: String(msg.uuid ?? newId()),
          text: texts.join("\n"),
          ...(images.length ? { images } : {}),
        });
      }
      return;
    }
    if (msg.type !== "assistant" || !Array.isArray(content)) return;
    for (const raw of content) {
      const block = raw as {
        type?: string;
        text?: string;
        id?: string;
        name?: string;
        input?: Record<string, unknown>;
      };
      if (block.type === "tool_use") {
        const existing = tools.get(String(block.id ?? ""));
        const startedAt =
          existing?.startedAt ??
          (typeof msg.timestamp === "string" ? Date.parse(msg.timestamp) || undefined : undefined) ??
          (sessionId ? Date.now() : undefined);
        const item: Extract<ChatItem, { kind: "tool" }> = {
          kind: "tool",
          id: String(block.id ?? newId()),
          name: String(block.name ?? "Tool"),
          summary: String(
            (block.input?.file_path as string | undefined) ??
              (block.input?.command as string | undefined) ??
              "",
          ),
          detail: "",
          output: existing?.output ?? null,
          status: existing?.status ?? "running",
          ...(startedAt != null ? { startedAt } : {}),
          ...(existing?.endedAt != null ? { endedAt: existing.endedAt } : {}),
          ...(existing?.images ? { images: existing.images } : {}),
        };
        tools.set(item.id, item);
        const index = items.findIndex((entry) => entry.id === item.id);
        const masked = maskItem(item, secrets) as Extract<ChatItem, { kind: "tool" }>;
        if (index >= 0) items[index] = masked;
        else items.push(masked);
        if (sessionId) this.emit("chat.item", { sessionId, item: masked });
      } else if (block.type === "text" && block.text) {
        const item: ChatItem = {
          kind: "assistant",
          id: String(message?.id ?? msg.uuid ?? newId()),
          text: maskText(block.text, secrets),
        };
        const index = items.findIndex((entry) => entry.id === item.id);
        if (index >= 0) items[index] = item;
        else items.push(item);
        if (sessionId) {
          this.turns.observeItem(sessionId, item);
          this.emit("chat.item", { sessionId, item });
        }
      }
    }
  }

  private storeInline(block: unknown): string | null {
    const item = block as {
      type?: string;
      source?: { type?: string; media_type?: string; data?: string };
    };
    if (item.type !== "image" || item.source?.type !== "base64") return null;
    return this.images.inline(item.source.media_type ?? "image/png", item.source.data ?? "");
  }

  private onAcp(id: string, msg: Record<string, unknown>): void {
    const live = this.live.get(id);
    if (!live) return;
    if (msg.method === "session/update") {
      const update = (msg.params as { update?: Record<string, unknown> })?.update ?? {};
      if (update.sessionUpdate === "user_message_chunk" && live.acpReplay) {
        if (live.assistant) {
          this.push(id, { kind: "assistant", id: live.assistantId, text: live.assistant });
          live.assistant = "";
          live.assistantId = newId();
        }
        const content = update.content as {
          type?: string;
          text?: string;
          mimeType?: string;
          data?: string;
        };
        if (content?.type === "image") {
          const stored = this.images.inline(content.mimeType ?? "image/png", content.data ?? "");
          const last = [...live.items].reverse().find((item) => item.kind === "user");
          if (last && last.kind === "user" && stored) {
            last.images = [...(last.images ?? []), stored];
            this.emit("chat.item", { sessionId: id, item: last });
          }
        } else if (content?.type === "text") {
          this.push(id, { kind: "user", id: newId(), text: content.text ?? "" });
        }
      }
      if (update.sessionUpdate === "agent_thought_chunk") {
        const text = (update.content as { text?: string })?.text ?? "";
        if (text) {
          if (!live.acpThoughtId) {
            live.acpThoughtId = newId();
            live.acpThought = "";
            this.push(id, { kind: "reasoning", id: live.acpThoughtId, text: "" });
          }
          live.acpThought = (live.acpThought ?? "") + text;
          const item = live.items.find((entry) => entry.id === live.acpThoughtId);
          if (item && item.kind === "reasoning") item.text = live.acpThought;
          this.emit("chat.delta", { sessionId: id, itemId: live.acpThoughtId, text });
        }
      }
      if (update.sessionUpdate === "agent_message_chunk") {
        live.acpThought = undefined;
        live.acpThoughtId = undefined;
        const text = (update.content as { text?: string })?.text ?? "";
        live.assistant += text;
        this.emit("chat.delta", { sessionId: id, itemId: live.assistantId, text });
      }
      if (update.sessionUpdate === "tool_call") {
        live.acpThought = undefined;
        live.acpThoughtId = undefined;
        const callId = String(update.toolCallId ?? newId());
        const kind = String(update.kind ?? "");
        const title = String(update.title ?? "Tool");
        const rawInput = update.rawInput as Record<string, unknown> | undefined;
        const cmd = typeof rawInput?.command === "string" ? rawInput.command : "";
        const name = kind === "execute" ? "Shell" : title || "Tool";
        const summary = cmd || title;
        this.upsertLive(id, {
          kind: "tool",
          id: callId,
          name,
          summary,
          detail: rawInput ? JSON.stringify(rawInput) : "",
          output: null,
          status: update.status === "failed" ? "error" : update.status === "completed" ? "done" : "running",
          startedAt: Date.now(),
        });
      }
      if (update.sessionUpdate === "tool_call_update") {
        const callId = String(update.toolCallId ?? newId());
        const existing = live.items.find((item): item is Extract<ChatItem, { kind: "tool" }> => item.kind === "tool" && item.id === callId);
        const content = update.content as { content?: { text?: string }; text?: string }[] | undefined;
        const outText = content?.[0]?.content?.text ?? content?.[0]?.text ?? null;
        const status =
          update.status === "failed"
            ? "error"
            : update.status === "in_progress" || update.status === "pending"
              ? "running"
              : "done";
        this.upsertLive(id, {
          kind: "tool",
          id: callId,
          name: existing?.name ?? (String(update.kind ?? "") === "execute" ? "Shell" : String(update.title ?? "Shell")),
          summary: existing?.summary ?? String(update.title ?? "Tool"),
          detail: existing?.detail ?? "",
          output: outText ?? existing?.output ?? null,
          status,
          ...(existing?.startedAt ? { startedAt: existing.startedAt } : { startedAt: Date.now() }),
          ...(status !== "running" ? { endedAt: Date.now() } : {}),
        });
      }
    }
    if (msg.method === "session/request_permission") {
      const p = (msg.params ?? {}) as {
        toolCall?: { toolCallId?: string; title?: string; kind?: string; rawInput?: Record<string, unknown> };
        options?: Array<{ optionId?: string; kind?: string }>;
      };
      const callId = String(p.toolCall?.toolCallId ?? "");
      const existing = live.items.find((item): item is Extract<ChatItem, { kind: "tool" }> => item.kind === "tool" && item.id === callId);
      const rawCmd = typeof p.toolCall?.rawInput?.command === "string" ? p.toolCall.rawInput.command : "";
      const summary = existing?.summary || rawCmd || String(p.toolCall?.title ?? "Tool");
      const name = existing?.name || (p.toolCall?.kind === "execute" ? "Shell" : String(p.toolCall?.title ?? "Tool"));
      const title = name === "Shell" ? `Shell: ${summary}` : summary;
      const approvalId = String(msg.id ?? newId());
      if (!live.acpPermissions) live.acpPermissions = new Map();
      live.acpPermissions.set(approvalId, {
        rpc: msg.id,
        options: (p.options ?? [])
          .filter((o): o is { optionId: string; kind?: string } => typeof o.optionId === "string")
          .map((o) => ({ optionId: o.optionId, kind: o.kind })),
      });
      live.approvals = [
        {
          id: approvalId,
          title,
          detail: summary,
        },
      ];
      this.status(id);
    }
    if (msg.method === "elicitation/create") {
      const p = (msg.params ?? {}) as {
        message?: string;
        requestedSchema?: {
          properties?: Record<string, { title?: string; description?: string; enum?: string[]; type?: string }>;
        };
      };
      const props = p.requestedSchema?.properties ?? {};
      const fields = Object.keys(props);
      const questions = (fields.length ? fields : ["answer"]).map((field, index) => {
        const schema = props[field];
        const label = schema?.description || schema?.title || p.message || field;
        const options = Array.isArray(schema?.enum)
          ? schema.enum.map((val) => ({ label: String(val), description: "" }))
          : [];
        return {
          id: String(index),
          question: label,
          header: schema?.title || field,
          options,
          multi: false,
          other: options.length === 0,
          secret: false,
        };
      });
      const approvalId = String(msg.id ?? newId());
      if (!live.acpElicitations) live.acpElicitations = new Map();
      live.acpElicitations.set(approvalId, { rpc: msg.id, fields: fields.length ? fields : ["answer"] });
      live.approvals = [
        {
          id: approvalId,
          title: p.message || "Question",
          detail: "",
          questions,
        },
      ];
      this.status(id);
      return;
    }
    const openAcpSession = () => {
      live.acpStep = "auth";
      const session = this.catalog.session(id);
      if (live.acpReplay && session.ref) {
        live.acpStep = "load";
        this.acpSend(id, "session/load", {
          sessionId: session.ref,
          cwd: session.cwd,
          mcpServers: [{ name: "saturn" }],
        });
      } else {
        this.acpSend(id, "session/new", {
          cwd: session.cwd,
          mcpServers: [{ name: "saturn" }],
        });
      }
    };
    if (msg.error) {
      if (typeof msg.id === "number" && live.acpConfigRpcs?.has(msg.id)) {
        live.acpConfigRpcs.delete(msg.id);
        return;
      }
      if (live.acpStep === "init") {
        openAcpSession();
        return;
      }
      const err = msg.error as { message?: string; code?: number };
      const text = err.message ? `${err.message}` : "ACP agent returned an error";
      if (live.assistant) {
        this.push(id, { kind: "assistant", id: live.assistantId, text: live.assistant });
        live.assistant = "";
        live.assistantId = newId();
      }
      this.push(id, { kind: "notice", id: newId(), text, tone: "error" });
      live.ready = true;
      live.busy = false;
      live.approvals = [];
      live.acpPending = undefined;
      this.remember(id, live.items);
      this.emitReset(id);
      this.status(id);
      return;
    }
    if (msg.result && !live.acpStep) {
      const initResult = msg.result as {
        agentCapabilities?: { promptCapabilities?: { image?: boolean } };
        authMethods?: Array<{ id?: string }>;
      };
      live.acpTakesImages = initResult.agentCapabilities?.promptCapabilities?.image === true;
      const hasCached = Array.isArray(initResult.authMethods) && initResult.authMethods.some((m) => m.id === "cached");
      if (hasCached) {
        live.acpStep = "init";
        this.acpSend(id, "authenticate", { methodId: "cached" });
      } else {
        openAcpSession();
      }
    } else if (msg.result && live.acpStep === "init") {
      openAcpSession();
    }
    if (msg.result && (msg.result as { sessionId?: string }).sessionId) {
      live.acpSession = (msg.result as { sessionId: string }).sessionId;
      live.ready = true;
      live.acpStep = "ready";
      const session = this.catalog.session(id);
      session.ref = live.acpSession;
      this.catalog.saveSession(session);
      this.emitReset(id);
      this.status(id);
      const configOptions = (msg.result as { configOptions?: Array<{ id?: string }> }).configOptions;
      const supportsOption = (optId: string) =>
        Array.isArray(configOptions) && configOptions.some((o) => o.id === optId);
      if (live.acpModel) {
        this.acpSend(id, "session/set_config_option", {
          sessionId: live.acpSession,
          configId: "model",
          value: live.acpModel,
        });
      }
      if (session.effort && session.effort !== "default" && (!configOptions || supportsOption("reasoning_effort"))) {
        this.acpSend(id, "session/set_config_option", {
          sessionId: live.acpSession,
          configId: "reasoning_effort",
          value: session.effort,
        });
      }
      if (
        (this.planning(id) || session.access === "full" || session.access === "auto") &&
        (supportsOption("mode") || this.planning(id) || session.access === "full")
      ) {
        this.acpSend(id, "session/set_config_option", {
          sessionId: live.acpSession,
          configId: "mode",
          value: this.planning(id) ? "plan" : "auto",
        });
      }
      if (live.acpPending) {
        const prompt = live.acpPending;
        live.acpPending = undefined;
        this.acpPrompt(id, prompt);
      }
    } else if (
      live.acpReplay &&
      live.acpStep === "load" &&
      msg.result &&
      !(msg.result as { sessionId?: string }).sessionId
    ) {
      const session = this.catalog.session(id);
      live.acpSession = session.ref ?? live.acpSession;
      if (live.assistant) {
        this.push(id, { kind: "assistant", id: live.assistantId, text: live.assistant });
        live.assistant = "";
        live.assistantId = newId();
      }
      live.ready = true;
      live.busy = false;
      live.acpReplay = false;
      live.acpStep = "ready";
      this.emitReset(id);
      this.status(id);
    }
    if (msg.id === live.acpRpc && msg.result) {
      if (live.assistant) {
        this.push(id, { kind: "assistant", id: live.assistantId, text: live.assistant });
      }
      live.assistant = "";
      live.assistantId = newId();
      live.acpThought = undefined;
      live.acpThoughtId = undefined;
      live.busy = false;
      live.approvals = [];
      this.remember(id, live.items);
      this.status(id);
    }
  }

  private answer(
    id: string,
    approval: string,
    answers: Record<string, string[]>,
    secret: string[],
  ): void {
    const live = this.live.get(id);
    if (!live) throw new Error("Chat is not running");
    if (live.driver === "codex") {
      this.codexAnswer(id, approval, answers);
      return;
    }
    if (live.pi) {
      live.pi.answer(approval, answers);
      live.approvals = [];
      live.busy = true;
      this.status(id);
      return;
    }
    if (live.acp && live.acpElicitations?.has(approval)) {
      const entry = live.acpElicitations.get(approval)!;
      live.acpElicitations.delete(approval);
      const content: Record<string, string> = {};
      for (const [key, values] of Object.entries(answers)) {
        const field = entry.fields[Number(key)] ?? key;
        const value = values[0] ?? "";
        content[field] = value;
        if (secret.includes(key) && value) live.secrets.push(value);
      }
      live.stdin.write(
        JSON.stringify({
          jsonrpc: "2.0",
          id: entry.rpc,
          result: { action: "accept", content },
        }) + "\n",
      );
      live.approvals = [];
      live.busy = true;
      this.status(id);
      return;
    }
    const named: Record<string, string> = {};
    const questions = live.approvals[0]?.questions ?? [];
    for (const [key, values] of Object.entries(answers)) {
      const question = questions[Number(key)]?.question ?? key;
      const value = values[0] ?? "";
      named[question] = value;
      if (secret.includes(key) && value) live.secrets.push(value);
    }
    const updated = { ...(live.askInput ?? {}), answers: named };
    live.stdin.write(
      JSON.stringify({
        type: "control_response",
        response: {
          subtype: "success",
          request_id: approval,
          response: {
            behavior: "allow",
            updatedInput: updated,
          },
        },
      }) + "\n",
    );
    live.approvals = [];
    live.busy = true;
    this.status(id);
  }

  private approve(id: string, approval: string, decision: string): void {
    const live = this.live.get(id);
    if (!live) throw new Error("Chat is not running");
    if (live.driver === "codex") {
      this.codexApprove(id, approval, decision);
      return;
    }
    if (live.pi) {
      live.pi.approve(approval, decision === "deny" ? "deny" : decision === "always" ? "always" : "allow");
      live.approvals = [];
      live.busy = true;
      this.status(id);
      return;
    }
    if (live.acp) {
      if (live.acpElicitations?.has(approval)) {
        const entry = live.acpElicitations.get(approval)!;
        live.acpElicitations.delete(approval);
        live.stdin.write(
          JSON.stringify({
            jsonrpc: "2.0",
            id: entry.rpc,
            result: { action: decision === "deny" ? "decline" : "cancel" },
          }) + "\n",
        );
        live.approvals = [];
        live.busy = true;
        this.status(id);
        return;
      }
      const perm = live.acpPermissions?.get(approval);
      live.acpPermissions?.delete(approval);
      const pick = (wanted: string[], fallback: string) => {
        for (const kind of wanted) {
          const hit = perm?.options.find((o) => o.kind === kind);
          if (hit) return hit.optionId;
        }
        return fallback;
      };
      const optionId =
        decision === "deny"
          ? pick(["reject_once", "reject_always"], "no")
          : decision === "always"
            ? pick(["allow_always", "allow_once"], "always")
            : pick(["allow_once", "allow_always"], "yes");
      live.stdin.write(
        JSON.stringify({
          jsonrpc: "2.0",
          id: perm ? perm.rpc : Number(approval),
          result: {
            outcome: {
              outcome: "selected",
              optionId,
            },
          },
        }) + "\n",
      );
    } else {
      live.stdin.write(
        JSON.stringify({
          type: "control_response",
          response: {
            subtype: "success",
            request_id: approval,
            response: { behavior: decision === "deny" ? "deny" : "allow" },
          },
        }) + "\n",
      );
    }
    live.approvals = [];
    live.busy = true;
    this.status(id);
  }

  private resume(params: Record<string, unknown>) {
    const id = String(params.id ?? "");
    this.catalog.session(id);
    if (typeof params.mode === "string") {
      this.catalog.saveResume(id, params.mode);
    }
    return this.catalog.readResume(id);
  }

  private get(id: string): ChatState {
    const session = this.catalog.session(id);
    if (!this.live.get(id) && !this.starting.has(id) && session.view === "chat" && !session.archived) {
      this.open(id);
    }
    const live = this.live.get(id);
    const items = (
      live?.items ??
      this.saved.get(id) ??
      this.readItems(id) ??
      (this.starting.has(id) ? [] : this.currentItems(session))
    ).map((item) => maskItem(item, live?.secrets ?? []));
    return {
      sessionId: id,
      items,
      busy: live?.busy ?? this.starting.has(id),
      background: live?.background ?? 0,
      approvals: live?.approvals ?? [],
      ready: live?.ready ?? !this.starting.has(id),
      suggestions: !!this.catalog.kv(`suggestions:${id}`),
      suggestion: this.suggestions.get(id) ?? null,
    };
  }

  workerLoad(): number {
    const ids = new Set(this.starting);
    for (const status of this.statuses()) ids.add(status.sessionId);
    return ids.size;
  }

  isBusy(id: string): boolean {
    if (this.starting.has(id)) return true;
    const live = this.live.get(id);
    return !!live && (live.busy || live.approvals.length > 0 || live.background > 0);
  }

  loadedIds(): string[] {
    return [...this.live.keys()];
  }

  private setSuggestions(id: string, enabled: boolean): boolean {
    const session = this.catalog.session(id);
    if (session.archived || session.view !== "chat" || (session.driver !== "claude" && session.driver !== "codex")) {
      throw new Error("Suggestions need Claude Code or Codex chat");
    }
    const on = !!this.catalog.kv(`suggestions:${id}`);
    if (on !== enabled) {
      if (this.isBusy(id)) throw new Error("Wait for this turn to finish");
      this.stop(id);
      if (enabled) this.catalog.setKv(`suggestions:${id}`, "1");
      else this.catalog.delKv(`suggestions:${id}`);
      this.suggestions.set(id, null);
      this.emit("chat.suggestion", { sessionId: id, enabled, text: null });
    }
    return enabled;
  }

  private cacheIndex(includeSaved: boolean): [string[], string[]] {
    const loaded = new Set(this.loadedIds());
    const active: string[] = [];
    const candidates: string[] = [];
    for (const session of this.catalog.allSessions()) {
      if (session.archived) continue;
      active.push(session.id);
      if (session.view !== "chat") continue;
      if (
        loaded.has(session.id) ||
        (includeSaved && session.ref && (session.driver === "claude" || session.driver === "codex" || session.driver === "pi"))
      ) {
        candidates.push(session.id);
      }
    }
    return [active, candidates];
  }

  private cached(id: string, includeSaved: boolean): ChatState | null {
    const session = this.catalog.session(id);
    if (session.archived || session.view !== "chat") throw new Error("No active chat");
    const live = this.live.get(id);
    if (!includeSaved || live) {
      if (!live || !live.ready || live.busy) return null;
      return this.snapshotState(id, live.items, live);
    }
    const items = this.saved.get(id) ?? this.readItems(id) ?? this.nativeHistory(session);
    if (!items.length) return null;
    return this.snapshotState(id, items, null);
  }

  private snapshotState(id: string, items: ChatItem[], live: LiveChat | null): ChatState {
    return {
      sessionId: id,
      items: items
        .filter((item) => item.kind === "user" || item.kind === "assistant")
        .map((item) => (item.kind === "user" ? { ...item, images: undefined } : item)),
      busy: false,
      background: 0,
      approvals: [],
      ready: true,
      suggestions: false,
      suggestion: live ? (this.suggestions.get(id) ?? null) : null,
    };
  }

  private statuses() {
    return [...this.live.entries()]
      .filter(([, chat]) => chat.busy || chat.approvals.length || chat.background)
      .map(([sessionId, chat]) => ({
        sessionId,
        busy: chat.busy,
        background: chat.background,
        approvals: chat.approvals,
      }));
  }

  private push(id: string, item: ChatItem): void {
    const live = this.live.get(id);
    if (!live) return;
    const masked = maskItem(item, live.secrets);
    live.items.push(masked);
    this.turns.observeItem(id, masked);
    this.emit("chat.item", { sessionId: id, item: masked });
  }

  private emitReset(id: string): void {
    const live = this.live.get(id);
    if (!live) return;
    this.emit("chat.reset", {
      sessionId: id,
      items: live.items.map((item) => maskItem(item, live.secrets)),
      busy: live.busy,
      background: live.background,
      approvals: live.approvals,
      ready: live.ready,
      suggestions: !!this.catalog.kv(`suggestions:${id}`),
      suggestion: this.suggestions.get(id) ?? null,
    });
  }

  private status(id: string): void {
    const live = this.live.get(id);
    if (!live) return;
    this.turns.observeStatus(id, live.busy);
    this.emit("chat.status", {
      sessionId: id,
      busy: live.busy,
      background: live.background,
      approvals: live.approvals,
    });
    try {
      const session = this.catalog.session(id);
      const status = live.busy || live.approvals.length ? "running" : "idle";
      const nextStatus = status as Session["status"];
      if (session.status !== nextStatus || !live.busy) {
        const next = { ...session, status: nextStatus, lastActivity: Date.now() };
        this.catalog.saveSession(next);
        this.emit("session.changed", next);
      }
    } catch {
      // The session may already have been removed.
    }
  }

  private async setAccess(id: string, access: string): Promise<Session> {
    const session = this.catalog.session(id);
    if (session.view !== "chat" || !session.driver || session.archived) {
      throw new Error("this session has no active chat");
    }
    if (session.access === "readonly" || access === "readonly") {
      throw new Error("read-only chats cannot change access");
    }
    if (session.driver === "acp" && access === "auto") {
      throw new Error("this provider does not support auto approval");
    }
    if (!["ask", "auto", "full"].includes(access)) throw new Error("Unknown access");
    if (session.access === access) return session;
    if (this.isBusy(id)) throw new Error("wait for the agent to finish before changing access");
    await this.stopAndWait(id);
    const next = { ...session, access: access as Session["access"] };
    this.catalog.saveSession(next);
    this.emit("session.changed", next);
    return this.catalog.session(id);
  }

  private branch(
    id: string,
    message: string,
    before: boolean,
    fresh?: { expectedTarget?: Record<string, unknown>; title?: string },
  ): Session {
    if (fresh) {
      if (!before) throw new Error("A fresh chat starts before the first message");
      const source = this.catalog.session(id);
      const expected = fresh.expectedTarget;
      if (
        !expected ||
        source.archived ||
        source.view !== "chat" ||
        expected.createdAt !== source.createdAt ||
        expected.cwd !== source.cwd ||
        expected.driver !== source.driver ||
        expected.agent !== source.agent ||
        expected.model !== source.model ||
        expected.effort !== (source.effort ?? null) ||
        expected.access !== source.access
      ) {
        throw new Error(
          "Chat settings changed. Check the workspace, model and access, then edit the queued message before sending again.",
        );
      }
      const title = Array.from(String(fresh.title ?? "").trim().split("\n")[0] ?? "")
        .slice(0, 70)
        .join("");
      if (!title) throw new Error("Give the new chat a title");
      const created = this.branch(id, message, true);
      const next = { ...created, title, titleLocked: true };
      this.catalog.saveSession(next);
      this.emit("session.changed", next);
      return next;
    }
    const session = this.catalog.session(id);
    if (
      session.view !== "chat" ||
      !session.driver ||
      session.archived ||
      session.access === "readonly" ||
      session.parentId
    ) {
      throw new Error("Choose an active main chat");
    }
    if (!this.live.get(id)) this.open(id);
    const live = this.live.get(id);
    const items = live?.items ?? this.currentItems(session);
    if (!live?.ready || live.busy || live.approvals.length) {
      throw new Error("Wait for the current turn to finish");
    }
    const index = items.findIndex((item) => item.id === message);
    if (index < 0) throw new Error("The selected message is no longer available");
    const chosen = items[index]!;
    if (!((chosen.kind === "user" && before) || (chosen.kind === "assistant" && !before))) {
      throw new Error("Choose a prompt to rewind or a reply to branch from");
    }
    const kept = items
      .slice(0, index + (before ? 0 : 1))
      .filter((item) => item.kind === "user" || item.kind === "assistant")
      .map((item, n) => ({ ...item, id: `history-${n}` }));
    const talk = kept
      .map((item) => (item.kind === "user" ? `> ${item.text}` : item.kind === "assistant" ? item.text : ""))
      .filter(Boolean)
      .join("\n\n");
    const now = Date.now();
    const next: Session = {
      ...session,
      id: newId(),
      ref: null,
      refs: {},
      command: [],
      prompt: null,
      modelLabel: null,
      title: `${before ? "Rewind" : "Fork"} · ${session.title}`,
      titleLocked: true,
      createdAt: now,
      lastActivity: now,
      status: "idle",
      exitCode: null,
      summaryPath: null,
      settledAt: null,
    };
    if (kept.length) {
      const dir = join(this.paths.data, "branches");
      mkdirSync(dir, { recursive: true });
      const path = join(dir, `${next.id}.md`);
      writeFileSync(path, talk);
      this.saveBranch(next.id, kept);
      this.remember(next.id, kept);
      this.catalog.setKv(`carry:${next.id}`, path);
    }
    this.catalog.saveSession(next);
    this.emit("session.changed", next);
    return next;
  }

  private async compact(id: string): Promise<void> {
    const session = this.catalog.session(id);
    if (session.archived || session.view !== "chat" || this.isBusy(id)) {
      throw new Error("Choose an idle chat");
    }
    if (!this.live.get(id)) this.open(id);
    const live = this.live.get(id);
    if (live?.driver === "codex") {
      if (!live.codexThread) throw new Error("Codex is not ready");
      live.busy = true;
      this.status(id);
      await this.codexCall(id, "thread/compact/start", { threadId: live.codexThread });
      return;
    }
    if (live && !live.pi && !live.acp && session.driver !== "codex") {
      live.busy = true;
      this.status(id);
      this.writeUser(id, { text: "/compact", images: [] });
      return;
    }
    if (!live?.pi) throw new Error("This driver does not support manual compaction");
    await live.pi.ready();
    if (this.isBusy(id)) throw new Error("Wait for this turn to finish");
    live.pi.compact();
  }

  private preview(params: Record<string, unknown>): { argv: string[]; display: string } {
    const agent = String(params.agent ?? "");
    const spec = agentRun(this.paths, agent);
    if (!spec.run) throw new Error(`unknown agent ${agent}`);
    const chat =
      spec.chat === "claude" || spec.chat === "codex" || spec.chat === "pi" || spec.chat === "acp"
        ? spec.chat
        : null;
    const prompt = String(params.prompt ?? "");
    const shown = prompt ? prompt : "…";
    const ref = chat === "claude" || chat === "pi" ? "<id>" : null;
    const argv = agentArgv({
      run: spec.run,
      chat,
      model: String(params.model ?? ""),
      prompt: shown,
      attachments: asAttachments(params.attachments),
      ref,
      access: params.access == null ? DEFAULT_ACCESS : asAccess(params.access),
      effort: params.effort == null ? null : asEffort(params.effort),
      stateDir: this.paths.state,
    });
    return { argv, display: display(argv) };
  }

  private setEffort(id: string, effort: EffortSetting | null): Session {
    const session = this.catalog.session(id);
    if (
      session.view !== "chat" ||
      (session.driver !== "claude" && session.driver !== "codex" && session.driver !== "pi")
    ) {
      throw new Error("this chat has no effort setting");
    }
    if (effort && session.driver) validateEffort(effort, session.driver);
    const nextEffort = effort ?? (session.effort ? "default" : null);
    if (session.effort === nextEffort) return session;
    if (this.isBusy(id)) {
      throw new Error("wait for the agent to finish before changing effort");
    }
    this.stop(id);
    const next = { ...session, effort: nextEffort, modelLabel: null };
    this.catalog.saveSession(next);
    this.emit("session.changed", next);
    return this.catalog.session(id);
  }

  private rewindFiles(params: Record<string, unknown>): number {
    const id = String(params.id ?? "");
    const session = this.catalog.session(id);
    if (typeof params.branchBefore === "string" && params.branchBefore) {
      throw new Error("chat.branch is required to rewind and branch together");
    }
    if (!this.live.get(id) && session.view === "chat" && !session.archived) this.open(id);
    const live = this.live.get(id);
    const chat =
      live && live.ready && !live.busy
        ? { busy: live.busy, approvals: live.approvals, items: live.items }
        : null;
    const messages = Array.isArray(params.messages)
      ? params.messages.map((item) => String(item))
      : [];
    return this.history.rewindFiles(
      session,
      messages,
      params.redo === true,
      chat,
      (request) =>
        this.turns.restore(session, request.message, request.path, request.redo, this.isBusy(id)),
    );
  }
}
