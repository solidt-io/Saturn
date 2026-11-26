import { randomBytes, randomUUID } from "node:crypto";
import { spawn } from "node:child_process";
import { existsSync, mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { homedir } from "node:os";
import { basename, dirname, isAbsolute, join, resolve } from "node:path";
import { DEFAULT_ACCESS, PROTOCOL_VERSION } from "@saturn/protocol";
import type {
  Access,
  Attachment,
  EventName,
  Events,
  ForgeOpened,
  ForgeState,
  Method,
  Params,
  Project,
  RepoConfig,
  Result,
  Session,
  ServiceAction,
  ServicesState,
  SessionKind,
  SessionView,
  SettleResult,
  Task,
  TaskStatus,
  TestRun,
  Usage,
  WikiStatus,
  ImageUpload,
} from "@saturn/protocol";
import { display, fillTemplate, quote } from "./argv.ts";
import { agentBinary, withInstalled } from "./agents.ts";
import { detectAgent, procs } from "./chat/detect.ts";
import { claudeAccessArgs } from "./chat/claude.ts";
import { codexAccessArgs } from "./chat/codex.ts";
import type { McpServer } from "./chat/driver.ts";
import { ChatHub, resumeArgv } from "./chat/hub.ts";
import { loadConfig, subTable, updateConfig } from "./config.ts";
import type { Config } from "./config.ts";
import { Store } from "./db.ts";
import { branches, currentBranch, isRepo, remoteUrl, remoteUrls, tryGit, worktreeFor } from "./git.ts";
import { expandHome } from "./paths.ts";
import type { Paths } from "./paths.ts";
import { PtyManager } from "./pty.ts";
import { loadKeys, saveKeys } from "./keys.ts";
import { loadRepoConfig, suggestRepoConfig } from "./repo-config.ts";
import { runTest } from "./tests.ts";
import { machine, plans } from "./usage.ts";
import { dueAt, initWiki, syncWiki } from "./wiki.ts";
import { PENDING, fillSummary, searchBody, gitFacts, runSummarizer, settleDir, settleFile, settleMarkdown, stripAnsi, summaryPrompt } from "./settle.ts";
import type { SettleFacts } from "./settle.ts";
import { ForgejoApi, cloneRun, fastForward, fetchForgejo, fetchGithub, forgeToken, mergeRepos, repoKey, run, urlPath } from "./forge.ts";
import { slug } from "./settle.ts";
import { actionArgs, compose, composeArgs, composeFiles, composeProject, errorCounts, mergeServices, parsePs, parseStats, PORT_STEP, portEnv, slotOverride } from "./services.ts";
import type { ComposeTarget } from "./services.ts";
import { ImageStore } from "./images.ts";
import type { StoredImage } from "./images.ts";
import type { Prompt } from "./chat/driver.ts";

export const VERSION = "0.1.0";
const WIKI_PROJECT = "wiki";
const MAX_IMAGES = 10;

export type Emit = <E extends EventName>(event: E, data: Events[E]) => void;

type Handlers = { [M in Method]: (p: Params<M>) => Result<M> | Promise<Result<M>> };

const rustOnly = (): never => {
  throw new Error("the board needs the Rust saturnd");
};

function id(): string {
  return randomBytes(6).toString("base64url");
}

function titleFrom(text: string, max = 60): string {
  const line = text.split("\n").find((l) => l.trim())?.trim() ?? "";
  return line.length > max ? line.slice(0, max - 1).trimEnd() + "…" : line;
}

export function locate(file: string, cwd: string): string {
  const abs = isAbsolute(file) ? file : resolve(cwd, file);
  if (existsSync(abs) || !existsSync(cwd)) return abs;
  const parts = file.split("/").filter(Boolean);
  for (let i = isAbsolute(file) ? 0 : 1; i < parts.length; i++) {
    const candidate = join(cwd, ...parts.slice(i));
    if (existsSync(candidate)) return candidate;
  }
  return abs;
}

export class Core {
  readonly store: Store;
  readonly pty: PtyManager;
  readonly chat: ChatHub;
  readonly images: ImageStore;
  private paths: Paths;
  private emit: Emit;
  private usageCache: Usage | null = null;
  private usageAt = 0;
  private timer: ReturnType<typeof setInterval>;
  private watch: ReturnType<typeof setInterval>;
  private closed = false;
  /** Where agents' MCP servers reach saturnd; set once it listens. */
  private url = "";
  private forge: ForgeState = { accounts: [], repos: [], items: [], fetchedAt: null, loading: false };
  private svcBusy = new Map<string, string>();
  private svcError = new Map<string, string>();
  private stopped = new Set<string>();
  readonly handlers: Handlers;

  constructor(paths: Paths, emit: Emit) {
    this.paths = paths;
    this.emit = emit;
    this.store = new Store(join(paths.state, "saturn.db"));
    this.pty = new PtyManager(join(paths.state, "scrollback"), {
      data: (sid, data) => this.emit("pty.data", { id: sid, data }),
      exit: (sid, code) => this.onExit(sid, code),
      activity: (sid, busy) => this.patch(sid, { status: busy ? "running" : "idle", lastActivity: Date.now() }),
      firstCommand: (sid, line) => {
        const s = this.store.session(sid);
        if (s && s.kind === "shell" && !s.titleLocked) this.patch(sid, { title: titleFrom(line) });
      },
    });
    this.images = new ImageStore(join(paths.data, "images"));
    this.chat = new ChatHub({
      images: this.images,
      reset: (state) => this.emit("chat.reset", state),
      item: (sessionId, item) => this.emit("chat.item", { sessionId, item }),
      delta: (sessionId, itemId, text) => this.emit("chat.delta", { sessionId, itemId, text }),
      status: (sessionId, busy, approvals) => {
        this.emit("chat.status", { sessionId, busy, approvals });
        this.patch(sessionId, { status: busy ? "running" : "idle", lastActivity: Date.now() });
      },
      ref: (sid, ref) => this.patch(sid, { ref }),
      model: (sid, modelLabel) => {
        if (this.store.session(sid)?.modelLabel !== modelLabel) this.patch(sid, { modelLabel });
      },
      opts: (s) => ({ ...this.chatCommand(s), label: s.agent ?? s.driver ?? "agent", cwd: s.cwd, model: s.model, access: s.access, env: this.sessionEnv(s), mcp: this.mcpFor(s) }),
    });
    for (const s of this.store.allSessions()) {
      const status = s.view === "chat" ? "idle" : "exited";
      if (s.status !== status && s.status !== "exited") this.store.saveSession({ ...s, status, exitCode: null });
    }
    try {
      const saved = this.store.get("forge.state");
      if (saved) this.forge = { ...(JSON.parse(saved) as ForgeState), loading: false };
    } catch {}
    this.timer = setInterval(() => this.schedule(), 30_000);
    this.timer.unref();
    this.watch = setInterval(() => this.detect(), 3000);
    this.watch.unref();
    this.handlers = this.makeHandlers();
  }

  config(): Config {
    return loadConfig(this.paths.config);
  }

  listening(host: string, port: number): void {
    this.url = `ws://${host === "0.0.0.0" || host === "::" ? "127.0.0.1" : host.includes(":") ? `[${host}]` : host}:${port}`;
  }

  shutdown(): void {
    this.closed = true;
    clearInterval(this.timer);
    clearInterval(this.watch);
    this.chat.shutdown();
    this.pty.shutdown();
    this.store.close();
  }

  private project(pid: string): Project {
    const p = this.store.project(pid);
    if (!p) throw new Error(`unknown project ${pid}`);
    return p;
  }

  private session(sid: string): Session {
    const s = this.store.session(sid);
    if (!s) throw new Error(`unknown session ${sid}`);
    return s;
  }

  private repoPath(p: Project, repo?: string): { name: string; path: string } {
    const r = repo ? p.repos.find((x) => x.name === repo) : p.repos[0];
    if (!r) throw new Error(`project ${p.name} has no repo ${repo ?? ""}`.trim());
    return r;
  }

  private patch(sid: string, patch: Partial<Session>): Session | null {
    if (this.closed) return null;
    const s = this.store.session(sid);
    if (!s) return null;
    const next = { ...s, ...patch };
    if (s.status === "exited" && patch.status && patch.status !== "exited" && next.view === "terminal" && !this.pty.has(sid)) return s;
    this.store.saveSession(next);
    if (patch.title !== undefined && patch.title !== s.title) this.store.index(next);
    this.emit("session.changed", next);
    return next;
  }

  private onExit(sid: string, code: number | null): void {
    if (this.closed) return;
    if (this.store.session(sid)?.view === "chat") return void this.emit("pty.exit", { id: sid, code });
    this.patch(sid, { status: "exited", exitCode: code, lastActivity: Date.now() });
    this.emit("pty.exit", { id: sid, code });
    if (this.store.get("wiki.maint.lastSession") === sid) {
      const wiki = this.config().wiki.path;
      if (wiki) this.runSync(wiki, "wiki: maintenance");
    }
  }

  private resolveCwd(p: Project, repo?: string, branch?: string): { repo: string; cwd: string; branch: string | null; fresh: boolean } {
    const r = this.repoPath(p, repo);
    if (!existsSync(r.path)) throw new Error(`${r.path} does not exist`);
    const current = isRepo(r.path) ? currentBranch(r.path) : null;
    if (!branch || branch === current || !isRepo(r.path)) return { repo: r.name, cwd: r.path, branch: current, fresh: false };
    const wt = worktreeFor(r.path, branch, join(this.paths.data, "worktrees", p.id));
    if (wt.created) this.store.set(`setup:${wt.path}`, "1");
    return { repo: r.name, cwd: wt.path, branch, fresh: wt.created };
  }

  private wrap(kind: SessionKind, inner: string[] | null, setup: string[]): string[] {
    const shell = this.config().shell;
    const parts: string[] = [];
    if (setup.length) parts.push(`(${setup.join(" && ")}) || echo "saturn: setup failed"`);
    if (inner) parts.push(display(inner));
    if (kind === "editor") return [shell, "-lc", parts.join("; ")];
    if (!parts.length) return [shell, "-l"];
    parts.push(`exec ${quote(shell)} -l`);
    return [shell, "-lc", parts.join("; ")];
  }

  private start(input: {
    project: Project;
    repo?: string;
    branch?: string;
    kind: SessionKind;
    inner: string[] | null;
    raw?: string[];
    title: string;
    agent?: string | null;
    model?: string | null;
    prompt?: string | null;
    cwd?: string;
    env?: Record<string, string>;
    view?: SessionView;
    ref?: string | null;
    access?: Access;
    parentId?: string | null;
  }): Session {
    const loc = input.cwd
      ? { repo: this.repoPath(input.project, input.repo).name, cwd: input.cwd, branch: isRepo(input.cwd) ? currentBranch(input.cwd) : null, fresh: false }
      : this.resolveCwd(input.project, input.repo, input.branch);
    const view = input.view ?? "terminal";
    const pending = !!this.store.get(`setup:${loc.cwd}`) && input.kind !== "editor" && view === "terminal";
    if (pending) this.store.del(`setup:${loc.cwd}`);
    const setup = pending ? loadRepoConfig(loc.cwd).setup : [];
    const now = Date.now();
    const s: Session = {
      id: id(),
      projectId: input.project.id,
      repo: loc.repo,
      branch: loc.branch,
      cwd: loc.cwd,
      kind: input.kind,
      agent: input.agent ?? null,
      model: input.model ?? null,
      command: input.raw ?? this.wrap(input.kind, input.inner, setup),
      title: input.title,
      titleLocked: false,
      status: "running",
      exitCode: null,
      archived: false,
      createdAt: now,
      lastActivity: now,
      prompt: input.prompt ?? null,
      settledAt: null,
      summaryPath: null,
      view,
      driver: input.agent ? (this.config().agents.find((a) => a.name === input.agent)?.chat ?? null) : null,
      ref: input.ref ?? null,
      access: input.access ?? DEFAULT_ACCESS,
      parentId: input.parentId ?? null,
      modelLabel: null,
    };
    this.store.saveSession(s);
    this.store.index(s);
    if (view === "terminal") this.spawn(s, input.env);
    this.emit("session.changed", s);
    return s;
  }

  private slotEnv(s: Session): Record<string, string> {
    const ports = existsSync(s.cwd) ? loadRepoConfig(s.cwd).services.ports : {};
    const p = this.store.project(s.projectId);
    return Object.keys(ports).length && p ? portEnv(ports, this.slotFor(s.cwd, p.repos.find((r) => r.name === s.repo)?.path)) : {};
  }

  private sessionEnv(s: Session, env: Record<string, string> = {}): Record<string, string> {
    return { ...this.slotEnv(s), ...env, SATURN_SESSION: s.id, SATURN_PROJECT: s.projectId };
  }

  private spawn(s: Session, env: Record<string, string> = {}): void {
    this.pty.spawn({ id: s.id, argv: s.command, cwd: s.cwd, env: this.sessionEnv(s, env) });
  }

  /** Every chat gets Saturn's MCP server, so its agent can delegate to other agents. The token stays in its file. */
  private mcpFor(s: Session): McpServer | null {
    if (!this.url) return null;
    const env: Record<string, string> = { SATURN_URL: this.url };
    if (process.env.SATURN_HOME) env.SATURN_HOME = process.env.SATURN_HOME;
    return { name: "saturn", command: process.execPath, args: [join(import.meta.dirname, "cli.ts"), "mcp", "--parent", s.id], env };
  }

  /** Starts a chat session and sends its first message once a fresh worktree's setup has run. */
  private startChat(input: Parameters<Core["start"]>[0], prompt: Prompt | string): Session {
    const s = this.start({ ...input, inner: null, raw: [], view: "chat" });
    void this.chatSetup(s).then(() => {
      const cur = this.store.session(s.id);
      if (cur && !this.closed) this.chat.send(cur, prompt);
    });
    return s;
  }

  private task(s: Session): Task {
    const base = { id: s.id, agent: s.agent ?? s.driver ?? "agent", model: s.model || null, title: s.title };
    const stopped = { ...base, status: "stopped" as const, result: null, waitingFor: [] };
    if (s.archived) return stopped;
    const c = this.chat.state(s);
    if (this.stopped.has(s.id) && !c.busy) return stopped;
    const last = c.items[c.items.length - 1];
    const answer = c.items.findLast((i) => i.kind === "assistant");
    const failed = last?.kind === "notice" && last.tone === "error";
    const status: TaskStatus = c.approvals.length ? "waiting" : c.busy || !c.ready || !last ? "running" : failed ? "failed" : "done";
    const result = failed ? last.text : answer && "text" in answer ? answer.text : null;
    return { ...base, status, result, waitingFor: c.approvals.map((a) => a.title) };
  }

  private async waitTask(sid: string, secs: number): Promise<Task> {
    const end = Date.now() + secs * 1000;
    let t = this.task(this.session(sid));
    while (t.status === "running" && Date.now() < end && !this.closed) {
      await new Promise((r) => setTimeout(r, 500));
      t = this.task(this.session(sid));
    }
    return t;
  }

  /** A session's tasks go with it when it is archived or settled. */
  private archiveTasks(parent: string): void {
    for (const s of this.store.allSessions()) {
      if (s.parentId !== parent || s.archived) continue;
      this.chat.forget(s.id);
      this.patch(s.id, { archived: true });
      this.archiveTasks(s.id);
    }
  }

  private chatBinary(s: Session): string {
    const def = this.config().agents.find((a) => a.name === s.agent);
    return (def && agentBinary(def.run)) || s.driver || "";
  }

  /** Claude and Codex are run with their own flags; an ACP agent's server command is configured whole. */
  private chatCommand(s: Session): { bin: string; args?: string[] } {
    const def = this.config().agents.find((a) => a.name === s.agent);
    if (s.driver !== "acp") return { bin: this.chatBinary(s) };
    const argv = def?.acp ? fillTemplate(def.acp, { model: s.model }) : [];
    if (!argv.length) throw new Error(`${s.agent ?? "this agent"} has no acp command in config.toml`);
    return { bin: argv[0], args: argv.slice(1) };
  }

  /** Stores what a client sent, all or nothing, so a bad image does not leave half a message. */
  private upload(images: ImageUpload[]): StoredImage[] {
    if (images.length > MAX_IMAGES) throw new Error(`send at most ${MAX_IMAGES} images at a time`);
    return images.map((u) => this.images.upload(u));
  }

  private fullPrompt(prompt: string, attachments: Attachment[] = []): string {
    const full = prompt.trim();
    return attachments.length ? full + "\n\nContext:\n" + attachments.map((a) => `- ${a.kind}: ${a.value}`).join("\n") : full;
  }

  /** For agents Saturn can chat with, the CLI also gets a known session id and the access level, so the session can switch view later. */
  private agentArgv(agent: string, model: string, prompt: string, attachments: Attachment[] = [], ref: string | null = null, access: Access = DEFAULT_ACCESS): string[] {
    const def = this.config().agents.find((a) => a.name === agent);
    if (!def) throw new Error(`unknown agent ${agent}`);
    const argv = fillTemplate(def.run, { model, prompt: this.fullPrompt(prompt, attachments) });
    const extra =
      def.chat === "claude" ? [...(ref ? ["--session-id", ref] : []), ...claudeAccessArgs(access)] : def.chat === "codex" ? codexAccessArgs(access) : [];
    const i = argv.indexOf(agentBinary(def.run) ?? "");
    return i < 0 || !extra.length ? argv : [...argv.slice(0, i + 1), ...extra, ...argv.slice(i + 1)];
  }

  /** A chat has no shell to run a fresh worktree's setup in, so it runs here before the first message. */
  private chatSetup(s: Session): Promise<void> {
    if (!this.store.get(`setup:${s.cwd}`)) return Promise.resolve();
    this.store.del(`setup:${s.cwd}`);
    const steps = loadRepoConfig(s.cwd).setup;
    if (!steps.length) return Promise.resolve();
    this.chat.notice(s, `Running setup: ${steps.join(" && ")}`, "info");
    return new Promise((done) => {
      const child = spawn(this.config().shell, ["-lc", steps.join(" && ")], { cwd: s.cwd, env: { ...process.env, ...this.sessionEnv(s) }, stdio: "ignore" });
      child.on("error", (e) => {
        this.chat.notice(s, `Setup failed: ${e.message}`);
        done();
      });
      child.on("exit", (code) => {
        if (code) this.chat.notice(s, `Setup failed with code ${code}`);
        done();
      });
    });
  }

  /**
   * Notices Claude Code or Codex running in a terminal, also one typed into a plain shell, and which of its sessions it is on.
   * That is what lets a terminal switch to chat and settle from the agent's own history instead of the screen.
   */
  private detect(only?: string): void {
    const ids = only ? [only] : this.pty.ids();
    if (!ids.length) return;
    const all = procs();
    let cfg: Config | null = null;
    for (const sid of ids) {
      const s = this.store.session(sid);
      const pid = this.pty.pid(sid);
      if (!s || s.view !== "terminal" || pid === null) continue;
      const f = detectAgent(pid, all);
      if (!f) continue;
      const access = f.access;
      if (f.driver === s.driver && f.ref === s.ref && access === s.access) continue;
      cfg ??= this.config();
      const def = cfg.agents.find((a) => a.name === f.driver);
      if (def && def.chat !== f.driver) continue;
      this.patch(sid, { driver: f.driver, ref: f.ref, access });
    }
  }

  /** Both views resume the same agent session, and the agents refuse two writers, so one must be gone before the other starts. */
  private async ptyGone(sid: string): Promise<void> {
    for (let i = 0; i < 50 && this.pty.has(sid); i++) await new Promise((r) => setTimeout(r, 100));
    if (this.pty.has(sid)) throw new Error("the terminal is still closing; try again in a moment");
  }

  private async switchView(sid: string, view: SessionView): Promise<Session> {
    if (view === "chat") this.detect(sid);
    const s = this.session(sid);
    if (s.view === view) return s;
    if (!s.driver) throw new Error("no Claude Code or Codex conversation was found in this terminal");
    if (!s.ref) throw new Error("the agent has not started a conversation Saturn can find yet; send it a message first");
    if (view === "chat") {
      this.pty.kill(sid);
      await this.ptyGone(sid);
      this.chat.forget(sid);
      return this.patch(sid, { view: "chat", kind: "agent", agent: s.agent ?? s.driver, status: "idle", exitCode: null })!;
    }
    if (this.chat.busy(sid)) throw new Error("the agent is still working; stop it or wait before switching to the terminal");
    await this.chat.stop(sid);
    await this.ptyGone(sid);
    if (!existsSync(s.cwd)) throw new Error(`${s.cwd} no longer exists`);
    const next = this.patch(sid, { view: "terminal", command: this.wrap("agent", resumeArgv(s, this.chatBinary(s), this.config().agents.find((a) => a.name === s.agent)?.resume), []), status: "running", exitCode: null, lastActivity: Date.now() })!;
    this.spawn(next);
    return next;
  }

  usage(refresh = false): Promise<Usage> | Usage {
    const live = this.store.sessions().filter((s) => s.status !== "exited");
    const m = machine(this.config().machine, live.filter((s) => s.kind === "agent").length, live.length);
    if (!refresh && this.usageCache && Date.now() - this.usageAt < 60_000) {
      return { plans: this.usageCache.plans, machine: m };
    }
    return plans().then((p) => {
      this.usageCache = { plans: p, machine: m };
      this.usageAt = Date.now();
      this.emit("usage.changed", this.usageCache);
      return this.usageCache;
    });
  }

  wikiStatus(): WikiStatus {
    const w = this.config().wiki;
    const num = (k: string): number | null => {
      const v = this.store.get(k);
      return v ? Number(v) : null;
    };
    const exists = !!w.path && existsSync(w.path);
    return {
      path: w.path,
      exists,
      isGit: exists && isRepo(w.path!),
      remote: exists ? remoteUrl(w.path!) : null,
      projectId: this.store.project(WIKI_PROJECT) ? WIKI_PROJECT : null,
      sync: { at: w.syncAt, lastRun: num("wiki.sync.lastRun"), lastResult: this.store.get("wiki.sync.lastResult") },
      maintainer: { run: w.maintainer.run, at: w.maintainer.at, lastRun: num("wiki.maint.lastRun"), lastSession: this.store.get("wiki.maint.lastSession") },
    };
  }

  private runSync(path: string, message: string): void {
    let result: string;
    try {
      result = syncWiki(path, message);
    } catch (e) {
      result = `failed: ${(e as Error).message.split("\n")[0]}`;
    }
    this.store.set("wiki.sync.lastRun", String(Date.now()));
    this.store.set("wiki.sync.lastResult", result);
    this.emit("wiki.changed", this.wikiStatus());
  }

  private maintain(): Session {
    const w = this.config().wiki;
    if (!w.path || !existsSync(w.path)) throw new Error("set up the wiki first");
    if (!w.maintainer.run) throw new Error("no maintainer command set ([wiki.maintainer] run)");
    const prev = this.store.get("wiki.maint.lastSession");
    if (prev && this.pty.has(prev)) throw new Error("the wiki maintainer is already running");
    const project = this.ensureWikiProject(w.path);
    const inner = fillTemplate(w.maintainer.run, { prompt: w.maintainer.prompt });
    const s = this.start({
      project,
      kind: "agent",
      inner: null,
      raw: [this.config().shell, "-lc", display(inner)],
      title: `Wiki maintenance ${new Date().toISOString().slice(0, 10)}`,
      agent: inner[0] ?? null,
      cwd: w.path,
    });
    this.store.set("wiki.maint.lastSession", s.id);
    this.store.set("wiki.maint.lastRun", String(Date.now()));
    this.emit("wiki.changed", this.wikiStatus());
    return s;
  }

  private ensureWikiProject(path: string): Project {
    const existing = this.store.project(WIKI_PROJECT);
    const p: Project = existing
      ? { ...existing, repos: [{ name: "wiki", path }], wiki: path }
      : { id: WIKI_PROJECT, name: "wiki", repos: [{ name: "wiki", path }], wiki: path, createdAt: Date.now() };
    this.store.saveProject(p);
    this.emit("project.changed", p);
    return p;
  }

  private settle(sid: string, notes: string, dryRun: boolean): SettleResult {
    const s = this.session(sid);
    const project = this.project(s.projectId);
    const cfg = this.config();
    const dir = settleDir(project, cfg.wiki.path, this.paths.data);
    const at = Date.now();
    const path = settleFile(dir, s, at);
    const summarizer = cfg.settle.run;
    if (dryRun) return { session: s, path, summarizer };

    const summary = [notes.trim(), summarizer ? PENDING : ""].filter(Boolean).join("\n\n") ||
      "_No summary. Write notes when you settle, or set `[settle] run` in config.toml to have an agent write one._";
    const facts: SettleFacts = {
      session: s,
      project,
      settledAt: at,
      runs: this.store.runs(sid),
      git: gitFacts(s.cwd, s.createdAt),
      transcript: (s.ref && this.chat.text(s)) || stripAnsi(this.pty.scrollback(sid)),
      summary,
    };
    mkdirSync(dirname(path), { recursive: true });
    const md = settleMarkdown(facts);
    writeFileSync(path, md);
    this.pty.kill(sid);
    this.chat.forget(sid);
    this.archiveTasks(sid);
    const next = this.patch(sid, { archived: true, settledAt: at, summaryPath: path })!;
    this.store.index(next, searchBody(md));

    if (summarizer) {
      const cwd = existsSync(s.cwd) ? s.cwd : dirname(path);
      runSummarizer(summarizer, summaryPrompt(facts), cfg.shell, cwd)
        .then((text) => {
          fillSummary(path, text);
          return null;
        })
        .catch((e: Error) => {
          fillSummary(path, `_Summarizer failed: ${e.message}_`);
          return e.message;
        })
        .then((error) => {
          if (this.closed) return;
          const cur = this.store.session(sid);
          if (cur && existsSync(path)) this.store.index(cur, searchBody(readFileSync(path, "utf8")));
          this.emit("session.settled", { id: sid, path, summarized: !error, error });
        });
    } else {
      this.emit("session.settled", { id: sid, path, summarized: false, error: null });
    }
    return { session: next, path, summarizer };
  }

  private hostOf(forge: string): string {
    return (this.config().forge.accounts.find((a) => a.id === forge)?.host ?? "github.com").replace(/:\d+$/, "");
  }

  private localRepos(): Map<string, string> {
    const m = new Map<string, string>();
    for (const p of this.store.projects()) {
      for (const r of p.repos) {
        if (!existsSync(r.path)) continue;
        for (const url of remoteUrls(r.path)) {
          const k = repoKey(url);
          if (k && !m.has(k)) m.set(k, p.id);
        }
      }
    }
    return m;
  }

  private forgeGet(refresh: boolean): ForgeState {
    const stale = !this.forge.fetchedAt || Date.now() - this.forge.fetchedAt > 180_000;
    if ((refresh || stale) && !this.forge.loading) void this.refreshForge();
    return this.forge;
  }

  private async refreshForge(): Promise<void> {
    this.forge = { ...this.forge, loading: true };
    this.emit("forge.changed", this.forge);
    const accounts = this.config().forge.accounts;
    const results = await Promise.all(accounts.map((a) => (a.kind === "github" ? fetchGithub(a) : fetchForgejo(a))));
    if (this.closed) return;
    const items = results.flatMap((r) => r.items);
    const repos = mergeRepos(
      results.flatMap((r) => r.repos),
      items,
      this.localRepos(),
      (id) => this.hostOf(id),
    );
    this.forge = { accounts: results.map((r) => r.account), repos, items, fetchedAt: Date.now(), loading: false };
    this.store.set("forge.state", JSON.stringify(this.forge));
    this.emit("forge.changed", this.forge);
  }

  private relinkForge(): void {
    const local = this.localRepos();
    this.forge = {
      ...this.forge,
      repos: this.forge.repos.map((r) => ({ ...r, projectId: local.get(`${this.hostOf(r.forge)}/${r.name}`.toLowerCase()) ?? null })),
    };
    this.store.set("forge.state", JSON.stringify(this.forge));
    this.emit("forge.changed", this.forge);
  }

  private localRepo(forge: string, repo: string): { project: Project; name: string; path: string } {
    const key = `${this.hostOf(forge)}/${repo}`.toLowerCase();
    for (const p of this.store.projects()) {
      for (const r of p.repos) {
        if (existsSync(r.path) && remoteUrls(r.path).some((u) => repoKey(u) === key)) return { project: p, name: r.name, path: r.path };
      }
    }
    throw new Error(`${repo} is not a project yet. Clone it from Forge first, or add your checkout as a project.`);
  }

  private slotFor(cwd: string, main: string | undefined): number {
    if (!main || resolve(cwd) === resolve(main)) return 0;
    const saved = this.store.get(`slot:${cwd}`);
    if (saved) return Number(saved);
    const used = new Set<number>();
    for (const [key, value] of this.store.entries("slot:")) {
      if (existsSync(key.slice(5))) used.add(Number(value));
      else this.store.del(key);
    }
    let n = 1;
    while (used.has(n)) n++;
    this.store.set(`slot:${cwd}`, String(n));
    return n;
  }

  private composeTarget(sid: string): { target: ComposeTarget | null; slot: number; project: string; cwd: string; env: Record<string, string> } {
    const s = this.session(sid);
    if (!existsSync(s.cwd)) throw new Error(`${s.cwd} no longer exists`);
    const p = this.project(s.projectId);
    const cfg = loadRepoConfig(s.cwd);
    const slot = this.slotFor(s.cwd, p.repos.find((r) => r.name === s.repo)?.path);
    const branch = isRepo(s.cwd) ? currentBranch(s.cwd) : null;
    const project = composeProject(p.repos.length > 1 ? `${p.name}-${s.repo}` : p.name, branch, slot);
    const env = portEnv(cfg.services.ports, slot);
    const files = composeFiles(s.cwd, cfg);
    const moved = this.slotFile(project);
    if (files.length && slot && existsSync(moved)) files.push(moved);
    return { target: files.length ? { cwd: s.cwd, files, project, env } : null, slot, project, cwd: s.cwd, env };
  }

  private slotFile(project: string): string {
    return join(this.paths.state, "compose", `${project}.yml`);
  }

  private async prepareSlot(t: ComposeTarget, slot: number): Promise<ComposeTarget> {
    const file = this.slotFile(t.project);
    const base = { ...t, files: t.files.filter((f) => f !== file) };
    if (!slot) return base;
    const unmoved = Object.fromEntries(Object.entries(t.env).map(([k, v]) => [k, k === "SATURN_SLOT" ? "0" : String(Number(v) - slot * PORT_STEP)]));
    const text = slotOverride(await compose({ ...base, env: unmoved }, ["config", "--format", "json"]), slot);
    if (!text) {
      rmSync(file, { force: true });
      return base;
    }
    mkdirSync(dirname(file), { recursive: true });
    writeFileSync(file, text);
    return { ...base, files: [...base.files, file] };
  }

  private async servicesGet(sid: string): Promise<ServicesState> {
    const t = this.composeTarget(sid);
    const state: ServicesState = {
      sessionId: sid,
      cwd: t.cwd,
      compose: t.target?.files[0] ?? null,
      project: t.project,
      slot: t.slot,
      env: t.env,
      services: [],
      busy: this.svcBusy.get(t.cwd) ?? null,
      error: this.svcError.get(t.cwd) ?? null,
    };
    if (!t.target) return state;
    if (!existsSync(t.target.files[0])) return { ...state, error: `${t.target.files[0]} does not exist` };
    try {
      const [names, ps, logs] = await Promise.all([
        compose(t.target, ["config", "--services"]),
        compose(t.target, ["ps", "-a", "--format", "json"]),
        compose(t.target, ["logs", "--since", "10m", "--timestamps", "--no-color", "--tail", "2000"]).catch(() => ""),
      ]);
      const rows = parsePs(ps);
      const running = rows.filter((r) => r.info.state === "running").map((r) => r.container);
      const stats = running.length ? await run("docker", ["stats", "--no-stream", "--format", "json", ...running]).catch(() => "") : "";
      state.services = mergeServices(names.split("\n").filter(Boolean), rows, parseStats(stats), errorCounts(logs));
    } catch (e) {
      state.error = (e as Error).message;
    }
    return state;
  }

  private async servicesAction(sid: string, action: ServiceAction, service?: string): Promise<ServicesState> {
    const t = this.composeTarget(sid);
    if (!t.target) throw new Error("no compose file found in this checkout");
    const busy = this.svcBusy.get(t.cwd);
    if (busy) throw new Error(`still busy: ${busy}`);
    const label = `${action === "build" ? "rebuild" : action}${service ? ` ${service}` : ""}`;
    this.svcBusy.set(t.cwd, label);
    this.svcError.delete(t.cwd);
    const target = t.target;
    const slot = t.slot;
    void (action === "down" ? Promise.resolve(target) : this.prepareSlot(target, slot))
      .then((ready) => compose(ready, actionArgs(action, service), action === "up" || action === "build" ? 900_000 : 120_000))
      .catch((e: Error) => void this.svcError.set(t.cwd, `${label}: ${e.message}`))
      .then(() => {
        this.svcBusy.delete(t.cwd);
        return this.closed ? null : this.servicesGet(sid);
      })
      .then((state) => state && this.emit("services.changed", state))
      .catch(() => {});
    const state = await this.servicesGet(sid);
    this.emit("services.changed", state);
    return state;
  }

  private async servicesLogs(sid: string, service: string, since: string | null, tail: number): Promise<{ lines: string[] }> {
    const t = this.composeTarget(sid).target;
    if (!t) throw new Error("no compose file in this checkout");
    const window = since ? ["--since", since, "--tail", "5000"] : ["--tail", String(Math.min(Math.max(tail, 1), 5000))];
    const out = await compose(t, ["logs", "--timestamps", "--no-color", "--no-log-prefix", ...window, service]);
    return { lines: out.split("\n").filter(Boolean) };
  }

  private servicesShell(sid: string, service: string): Session {
    const s = this.session(sid);
    const t = this.composeTarget(sid).target;
    if (!t) throw new Error("no compose file in this checkout");
    const inner = ["docker", ...composeArgs(t, ["exec", service, "sh", "-c", "command -v bash >/dev/null && exec bash || exec sh"])];
    return this.start({ project: this.project(s.projectId), repo: s.repo, kind: "shell", inner, title: `${service} shell`, cwd: s.cwd, env: t.env });
  }

  private async forgeOpen(forge: string, repo: string, number: number, mode: "shell" | "diff" | "review"): Promise<ForgeOpened> {
    const it = this.forge.items.find((x) => x.forge === forge && x.repo === repo && x.number === number && x.kind !== "issue");
    if (!it?.branch) throw new Error(`#${number} is not in the Forge cache. Refresh Forge and try again.`);
    const local = this.localRepo(forge, repo);
    const fetch = (...args: string[]) => run("git", ["-C", local.path, "fetch", "-q", "origin", ...args]);
    const branch = it.fork ? `pr/${number}` : it.branch;
    await fetch(it.fork ? `refs/pull/${number}/head` : it.branch);
    const head = tryGit(local.path, ["rev-parse", "FETCH_HEAD"]);
    if (it.fork && head && !tryGit(local.path, ["rev-parse", "--verify", "--quiet", `refs/heads/${branch}`])) {
      await run("git", ["-C", local.path, "branch", branch, head]);
    }
    if (it.base) await fetch(it.base).catch(() => {});
    const loc = this.resolveCwd(local.project, local.name, branch);
    const note = head ? await fastForward(loc.cwd, head, branch) : null;
    let diffFile: string | null = null;
    if (mode !== "shell") {
      const base = it.base ? `origin/${it.base}` : "HEAD~1";
      const diff = await run("git", ["-C", loc.cwd, "diff", `${base}...HEAD`]);
      diffFile = join(this.paths.data, "diffs", `${forge}-${slug(repo)}-${number}.diff`);
      mkdirSync(dirname(diffFile), { recursive: true });
      writeFileSync(diffFile, diff);
    }
    const title = `#${number} ${it.title}`;
    const session =
      mode === "diff"
        ? this.start({
            project: local.project,
            repo: local.name,
            kind: "editor",
            inner: fillTemplate(this.config().editor, { file: diffFile!, line: "1" }),
            title: `diff ${title}`.slice(0, 60),
            cwd: loc.cwd,
          })
        : this.start({ project: local.project, repo: local.name, kind: "shell", inner: null, title: title.slice(0, 60), cwd: loc.cwd });
    return { session, projectId: local.project.id, branch, diffFile, note };
  }

  private async forgeApprove(forge: string, repo: string, number: number): Promise<null> {
    const acc = this.config().forge.accounts.find((a) => a.id === forge);
    if (!acc) throw new Error(`unknown forge ${forge}`);
    if (acc.kind === "github") {
      await run("gh", ["pr", "review", String(number), "--approve", "-R", acc.host === "github.com" ? repo : `${acc.host}/${repo}`]);
    } else {
      await new ForgejoApi(acc.url, forgeToken(acc)).call(`/repos/${repo}/pulls/${number}/reviews`, { method: "POST", body: { event: "APPROVED", body: "" } });
    }
    void this.refreshForge();
    return null;
  }

  private async forgeClone(forge: string, repo: string, dir?: string): Promise<Project> {
    const acc = this.config().forge.accounts.find((a) => a.id === forge);
    if (!acc) throw new Error(`unknown forge ${forge}`);
    return this.cloneInto(`${this.hostOf(forge)}/${repo}`, dir, () => {
      if (acc.kind === "github") return ["gh", ["repo", "clone", acc.host === "github.com" ? repo : `${acc.host}/${repo}`]];
      const r = this.forge.repos.find((x) => x.forge === forge && x.name === repo);
      return ["git", ["clone", r?.cloneUrl || `${acc.url}/${repo}.git`]];
    });
  }

  /**
   * Any git URL, or owner/name for GitHub. A GitHub repo goes through gh when a GitHub account is set up, so
   * private repos clone with its login; anything else is a plain git clone, which uses your SSH keys and git's credentials.
   */
  private async projectClone(url: string, dir?: string): Promise<Project> {
    const u = url.trim();
    const short = /^[\w.-]+\/[\w.-]+$/.test(u) ? `github.com/${u.replace(/\.git$/, "")}` : null;
    let path = short ?? urlPath(u);
    if (!path || path.split("/").length < 3) throw new Error(`"${u}" is not a git URL. Paste one like https://github.com/owner/repo or git@host:owner/repo.git`);
    const [host, ...rest] = path.split("/");
    // A link to a page inside a GitHub repo (…/tree/main/src) still means the repo.
    const page = host === "github.com" && rest.length > 2;
    if (page) path = `${host}/${rest.slice(0, 2).join("/")}`;
    const name = path.split("/").slice(1).join("/");
    const gh = host === "github.com" ? this.config().forge.accounts.find((a) => a.kind === "github" && this.hostOf(a.id) === host) : undefined;
    if (gh) return this.forgeClone(gh.id, name, dir);
    return this.cloneInto(path, dir, () => ["git", ["clone", short || page ? `https://${path}.git` : u]]);
  }

  /** Clones into dir (default: forge.clone_dir/<name>) unless a clone of the same repo is already there, then adds it as a project. */
  private async cloneInto(path: string, dir: string | undefined, how: () => [string, string[]]): Promise<Project> {
    const name = basename(path);
    const target = expandHome(dir?.trim() || join(this.config().forge.cloneDir, name));
    const key = path.toLowerCase();
    if (existsSync(target)) {
      if (!isRepo(target) || !remoteUrls(target).some((u) => repoKey(u) === key)) throw new Error(`${target} already exists and is not a clone of ${path}`);
    } else {
      mkdirSync(dirname(target), { recursive: true });
      const [cmd, args] = how();
      await cloneRun(cmd, [...args, target]);
    }
    const existing = this.store.projects().find((p) => p.repos.some((r) => r.path === target));
    const p: Project = existing ?? { id: id(), name, repos: [{ name: basename(target), path: target }], wiki: null, createdAt: Date.now() };
    if (!existing) {
      this.store.saveProject(p);
      this.emit("project.changed", p);
    }
    this.relinkForge();
    return p;
  }

  private schedule(): void {
    const w = this.config().wiki;
    if (!w.path || !existsSync(w.path)) return;
    const st = this.wikiStatus();
    if (dueAt(w.maintainer.at, st.maintainer.lastRun) && w.maintainer.run) {
      try {
        this.maintain();
      } catch {}
      return;
    }
    if (dueAt(w.syncAt, st.sync.lastRun)) this.runSync(w.path, `wiki: sync ${new Date().toISOString().slice(0, 16)}`);
  }

  private makeHandlers(): Handlers {
    return {
      hello: () => ({ protocol: PROTOCOL_VERSION, version: VERSION, machine: this.config().machine, home: homedir(), editor: this.config().editor }),

      "projects.list": () => this.store.projects(),
      "projects.add": ({ name, paths }) => {
        if (!paths.length) throw new Error("a project needs at least one folder");
        const repos = paths.map((raw) => {
          const path = expandHome(raw);
          if (!existsSync(path)) throw new Error(`${path} does not exist`);
          return { name: basename(path), path };
        });
        const p: Project = { id: id(), name: name?.trim() || repos[0].name, repos, wiki: null, createdAt: Date.now() };
        this.store.saveProject(p);
        this.emit("project.changed", p);
        if (this.forge.fetchedAt) this.relinkForge();
        return p;
      },
      "projects.update": ({ id: pid, name, wiki, paths }) => {
        const p = this.project(pid);
        if (name !== undefined) p.name = name.trim() || p.name;
        if (wiki !== undefined) p.wiki = wiki ? expandHome(wiki) : null;
        if (paths) p.repos = paths.map((raw) => ({ name: basename(expandHome(raw)), path: expandHome(raw) }));
        this.store.saveProject(p);
        this.emit("project.changed", p);
        return p;
      },
      "projects.remove": ({ id: pid }) => {
        for (const s of this.store.allSessions().filter((x) => x.projectId === pid)) {
          this.pty.kill(s.id);
          this.chat.forget(s.id);
          this.store.saveSession({ ...s, archived: true });
        }
        this.store.removeProject(pid);
        this.emit("project.removed", { id: pid });
        return null;
      },
      "projects.branches": ({ id: pid, repo }) => {
        const r = this.repoPath(this.project(pid), repo);
        return { current: currentBranch(r.path), branches: branches(r.path) };
      },

      "sessions.list": ({ archived }) => this.store.sessions(!!archived),
      "sessions.create": ({ projectId, repo, branch, kind, command, title }) => {
        const project = this.project(projectId);
        if (kind === "agent") throw new Error("use compose.start for agent sessions");
        const inner = command ? [this.config().shell, "-lc", command] : null;
        return this.start({ project, repo, branch, kind, inner, title: title ?? (command ? titleFrom(command) : "shell") });
      },
      "sessions.rename": ({ id: sid, title }) => {
        const t = title.trim();
        return this.patch(sid, { title: t || this.session(sid).title, titleLocked: !!t })!;
      },
      "sessions.archive": ({ id: sid, archived }) => {
        if (archived) {
          this.pty.kill(sid);
          this.chat.forget(sid);
          this.archiveTasks(sid);
        }
        return this.patch(sid, { archived })!;
      },
      "sessions.kill": ({ id: sid }) => {
        this.pty.kill(sid);
        void this.chat.stop(sid);
        return null;
      },
      "sessions.restart": ({ id: sid }) => {
        const s = this.session(sid);
        if (s.view === "chat") return this.patch(sid, { archived: false })!;
        if (this.pty.has(sid)) throw new Error("session is still running");
        if (!existsSync(s.cwd)) throw new Error(`${s.cwd} no longer exists`);
        this.spawn(s);
        return this.patch(sid, { status: "running", exitCode: null, lastActivity: Date.now(), archived: false })!;
      },
      "sessions.view": ({ id: sid, view }) => this.switchView(sid, view),
      "sessions.search": ({ query, projectId, limit }) => this.store.search(query, projectId ?? null, Math.min(Math.max(limit ?? 100, 1), 500)),
      "sessions.settle": ({ id: sid, notes, dryRun }) => this.settle(sid, notes ?? "", !!dryRun),

      "pty.attach": ({ id: sid, cols, rows }) => {
        this.session(sid);
        this.pty.resize(sid, cols, rows);
        return { scrollback: this.pty.scrollback(sid) };
      },
      "pty.detach": () => null,

      "chat.get": ({ id: sid }) => this.chat.state(this.session(sid)),
      "chat.send": ({ id: sid, text, images = [] }) => {
        if (!text.trim() && !images.length) throw new Error("write a message first");
        const s = this.session(sid);
        if (s.view !== "chat") throw new Error("this session is shown as a terminal");
        const prompt = { text: text.trim(), images: this.upload(images) };
        if (s.archived) this.patch(sid, { archived: false });
        this.chat.send(s, prompt);
        return null;
      },
      "images.get": ({ id }) => this.images.read(id),
      "chat.approve": ({ id: sid, approval, decision }) => {
        this.chat.approve(sid, approval, decision);
        return null;
      },
      "tasks.start": ({ parent, agent, prompt, model, title, branch }) => {
        const p = this.session(parent);
        if (!prompt.trim()) throw new Error("the task needs a prompt");
        const agents = this.config().agents.filter((a) => a.chat);
        const def = agents.find((a) => a.name === agent);
        if (!def) throw new Error(`${agent} cannot run as a task; these can: ${agents.map((a) => a.name).join(", ")}`);
        let depth = 0;
        for (let up = p.parentId; up; up = this.store.session(up)?.parentId ?? null) depth++;
        if (depth >= 2) throw new Error("a task cannot start tasks more than two levels down");
        const s = this.startChat(
          {
            project: this.project(p.projectId),
            repo: p.repo,
            ...(branch ? { branch } : { cwd: p.cwd }),
            kind: "agent",
            inner: null,
            title: title?.trim() || titleFrom(prompt),
            agent,
            model: model || null,
            prompt: prompt.trim(),
            access: p.access,
            parentId: p.id,
          },
          prompt.trim(),
        );
        return this.task(s);
      },
      "tasks.get": ({ id: sid, wait }) => (wait ? this.waitTask(sid, Math.min(wait, 3600)) : this.task(this.session(sid))),
      "tasks.list": ({ parent }) =>
        this.store
          .allSessions()
          .filter((s) => s.parentId === parent)
          .sort((a, b) => a.createdAt - b.createdAt)
          .map((s) => this.task(s)),
      "tasks.send": ({ id: sid, text }) => {
        const s = this.session(sid);
        if (!s.parentId) throw new Error("that session is not a task");
        if (s.archived) throw new Error("that task was archived");
        this.stopped.delete(s.id);
        this.chat.send(s, text);
        return this.task(s);
      },
      "tasks.stop": ({ id: sid }) => {
        this.stopped.add(sid);
        this.chat.interrupt(sid);
        void this.chat.stop(sid);
        return this.task(this.session(sid));
      },
      "chat.interrupt": ({ id: sid }) => {
        this.chat.interrupt(sid);
        return null;
      },
      "pty.input": ({ id: sid, data }) => {
        this.pty.write(sid, data);
        return null;
      },
      "pty.resize": ({ id: sid, cols, rows }) => {
        this.pty.resize(sid, cols, rows);
        return null;
      },

      "config.repo": ({ projectId, repo, branch }) => {
        const p = this.project(projectId);
        let path = this.repoPath(p, repo).path;
        if (branch) {
          const s = this.store.sessions().find((x) => x.projectId === projectId && x.branch === branch && (!repo || x.repo === repo));
          if (s) path = s.cwd;
        }
        return loadRepoConfig(path);
      },
      "config.suggest": ({ projectId, repo }) => {
        const r = this.repoPath(this.project(projectId), repo);
        const file = join(r.path, "saturn.toml");
        return { path: file, content: existsSync(file) ? readFileSync(file, "utf8") : suggestRepoConfig(r.path) };
      },
      "config.write": ({ projectId, repo, content }): RepoConfig => {
        const r = this.repoPath(this.project(projectId), repo);
        writeFileSync(join(r.path, "saturn.toml"), content.endsWith("\n") ? content : content + "\n");
        return loadRepoConfig(r.path);
      },

      "agents.list": () => withInstalled(this.config().agents),
      "compose.preview": ({ agent, model, prompt, attachments, access }) => {
        const chat = this.config().agents.find((a) => a.name === agent)?.chat;
        const argv = this.agentArgv(agent, model, prompt || "…", attachments, chat === "claude" ? "<id>" : null, access);
        return { argv, display: display(argv) };
      },
      "compose.start": ({ projectId, repo, branch, agent, model, prompt, attachments, images = [], view, access = DEFAULT_ACCESS }) => {
        if (!prompt.trim() && !images.length) throw new Error("write a prompt first");
        const def = this.config().agents.find((a) => a.name === agent);
        if (!def) throw new Error(`unknown agent ${agent}`);
        const project = this.project(projectId);
        const base = { project, repo, branch, kind: "agent" as const, title: prompt.trim() ? titleFrom(prompt) : "image", agent, model, prompt: prompt.trim(), access };
        if ((view ?? (def.chat ? "chat" : "terminal")) === "chat") {
          if (!def.chat) throw new Error(`${agent} has no chat view yet; start it in a terminal`);
          const stored = this.upload(images);
          return this.startChat({ ...base, inner: null }, { text: prompt.trim() ? this.fullPrompt(prompt, attachments) : "", images: stored });
        }
        if (images.length) throw new Error("images only go with the chat view; a CLI in a terminal takes its prompt as text");
        const ref = def.chat === "claude" ? randomUUID() : null;
        return this.start({ ...base, inner: this.agentArgv(agent, model, prompt, attachments, ref, access), ref });
      },

      "editor.open": ({ sessionId, file, line }) => {
        const s = this.session(sessionId);
        const abs = locate(file.replace(/^file:\/\//, ""), s.cwd);
        const inner = fillTemplate(this.config().editor, { file: abs, line: String(line ?? 1) });
        return this.start({
          project: this.project(s.projectId),
          repo: s.repo,
          kind: "editor",
          inner,
          title: `${basename(abs)}${line ? `:${line}` : ""}`,
          cwd: existsSync(s.cwd) ? s.cwd : dirname(abs),
        });
      },

      "tests.list": ({ sessionId }) => this.store.runs(sessionId),
      "tests.run": ({ sessionId, name }) => {
        const s = this.session(sessionId);
        const cfg = loadRepoConfig(s.cwd);
        const def = cfg.tests.find((t) => t.name === name);
        if (!def) throw new Error(cfg.errors.length ? cfg.errors.join("\n") : `no test called ${name}`);
        const runId = id();
        const reportFile = def.report ?? (def.reporter ? join(this.paths.state, "reports", `${runId}.xml`) : null);
        const fill = (v: string): string => v.replaceAll("{report}", reportFile ?? "");
        const command = def.reporter ? `${def.run} ${def.reporter.args.map((a) => quote(fill(a))).join(" ")}` : def.run;
        const env = Object.fromEntries(Object.entries(def.reporter?.env ?? {}).map(([k, v]) => [k, fill(v)]));
        const run: TestRun = {
          id: runId,
          sessionId,
          name,
          command,
          cwd: def.dir ? join(s.cwd, def.dir) : s.cwd,
          status: "running",
          startedAt: Date.now(),
          endedAt: null,
          passed: 0,
          failed: 0,
          skipped: 0,
          failures: [],
          output: "",
        };
        this.store.saveRun(run);
        this.emit("test.changed", run);
        void runTest({
          run: { ...run },
          shell: this.config().shell,
          report: reportFile,
          env: { ...this.slotEnv(s), ...env },
          update: (r) => {
            const failures = def.dir ? r.failures.map((f) => ({ ...f, file: f.file && join(def.dir!, f.file) })) : r.failures;
            const done = { ...r, failures };
            this.store.saveRun(done);
            this.emit("test.changed", done);
            if (r.status !== "running" && reportFile && !def.report) rmSync(reportFile, { force: true });
          },
        });
        return run;
      },
      "commands.run": ({ sessionId, name }) => {
        const s = this.session(sessionId);
        const cmd = loadRepoConfig(s.cwd).commands.find((c) => c.name === name);
        if (!cmd) throw new Error(`no command called ${name}`);
        return this.start({
          project: this.project(s.projectId),
          repo: s.repo,
          kind: "command",
          inner: [this.config().shell, "-lc", cmd.dir ? `cd ${quote(cmd.dir)} && ${cmd.run}` : cmd.run],
          title: name,
          cwd: s.cwd,
        });
      },

      "usage.get": ({ refresh }) => this.usage(!!refresh),
      "keys.get": () => loadKeys(this.paths.config),
      "keys.set": ({ bindings, custom }) => {
        const k = saveKeys(this.paths.config, bindings, custom);
        this.emit("keys.changed", k);
        return k;
      },

      "wiki.status": () => this.wikiStatus(),
      "wiki.setup": ({ path, remote, syncAt, maintainerRun, maintainerAt }) => {
        const abs = expandHome(path);
        initWiki(abs, remote ?? null);
        updateConfig(this.paths.config, (raw) => {
          const w = subTable(raw, "wiki");
          w.path = abs.startsWith(homedir() + "/") ? "~" + abs.slice(homedir().length) : abs;
          if (syncAt !== undefined) {
            const sync = subTable(raw, "wiki", "sync");
            if (syncAt) sync.at = syncAt;
            else delete sync.at;
          }
          if (maintainerRun !== undefined || maintainerAt !== undefined) {
            const m = subTable(raw, "wiki", "maintainer");
            if (maintainerRun !== undefined) {
              if (maintainerRun) m.run = maintainerRun;
              else delete m.run;
            }
            if (maintainerAt !== undefined) {
              if (maintainerAt) m.at = maintainerAt;
              else delete m.at;
            }
          }
        });
        this.ensureWikiProject(abs);
        const st = this.wikiStatus();
        this.emit("wiki.changed", st);
        return st;
      },
      "wiki.sync": () => {
        const w = this.config().wiki;
        if (!w.path) throw new Error("set up the wiki first");
        this.runSync(w.path, `wiki: sync ${new Date().toISOString().slice(0, 16)}`);
        return this.wikiStatus();
      },
      "wiki.maintain": () => this.maintain(),

      "services.get": ({ sessionId }) => this.servicesGet(sessionId),
      "services.action": ({ sessionId, action, service }) => this.servicesAction(sessionId, action, service),
      "services.logs": ({ sessionId, service, since, tail }) => this.servicesLogs(sessionId, service, since ?? null, tail ?? 500),
      "services.shell": ({ sessionId, service }) => this.servicesShell(sessionId, service),

      "forge.get": ({ refresh }) => this.forgeGet(!!refresh),
      "forge.open": ({ forge, repo, number, mode }) => this.forgeOpen(forge, repo, number, mode),
      "forge.approve": ({ forge, repo, number }) => this.forgeApprove(forge, repo, number),
      "forge.clone": ({ forge, repo, dir }) => this.forgeClone(forge, repo, dir),
      "board.list": rustOnly,
      "board.get": rustOnly,
      "board.create": rustOnly,
      "board.update": rustOnly,
      "board.subtask": rustOnly,
      "board.send": rustOnly,
      "board.review": rustOnly,
      "board.remove": rustOnly,
      "projects.clone": ({ url, dir }) => this.projectClone(url, dir),
    };
  }
}
