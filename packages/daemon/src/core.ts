import { randomBytes } from "node:crypto";
import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { homedir } from "node:os";
import { basename, dirname, isAbsolute, join, resolve } from "node:path";
import { PROTOCOL_VERSION } from "@saturn/protocol";
import type {
  Attachment,
  EventName,
  Events,
  Method,
  Params,
  Project,
  RepoConfig,
  Result,
  Session,
  SessionKind,
  SettleResult,
  TestRun,
  Usage,
  WikiStatus,
} from "@saturn/protocol";
import { display, fillTemplate, quote } from "./argv.ts";
import { loadConfig, subTable, updateConfig } from "./config.ts";
import type { Config } from "./config.ts";
import { Store } from "./db.ts";
import { branches, currentBranch, isRepo, remoteUrl, worktreeFor } from "./git.ts";
import { expandHome } from "./paths.ts";
import type { Paths } from "./paths.ts";
import { PtyManager } from "./pty.ts";
import { loadRepoConfig, suggestRepoConfig } from "./repo-config.ts";
import { runTest } from "./tests.ts";
import { machine, plans } from "./usage.ts";
import { dueAt, initWiki, syncWiki } from "./wiki.ts";
import { PENDING, fillSummary, searchBody, gitFacts, runSummarizer, settleDir, settleFile, settleMarkdown, stripAnsi, summaryPrompt } from "./settle.ts";
import type { SettleFacts } from "./settle.ts";

export const VERSION = "0.1.0";
const WIKI_PROJECT = "wiki";

export type Emit = <E extends EventName>(event: E, data: Events[E]) => void;

type Handlers = { [M in Method]: (p: Params<M>) => Result<M> | Promise<Result<M>> };

function id(): string {
  return randomBytes(6).toString("base64url");
}

function titleFrom(text: string, max = 60): string {
  const line = text.split("\n").find((l) => l.trim())?.trim() ?? "";
  return line.length > max ? line.slice(0, max - 1).trimEnd() + "…" : line;
}

export class Core {
  readonly store: Store;
  readonly pty: PtyManager;
  private paths: Paths;
  private emit: Emit;
  private usageCache: Usage | null = null;
  private usageAt = 0;
  private timer: ReturnType<typeof setInterval>;
  private closed = false;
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
    for (const s of this.store.allSessions()) {
      if (s.status !== "exited") this.store.saveSession({ ...s, status: "exited", exitCode: null });
    }
    this.timer = setInterval(() => this.schedule(), 30_000);
    this.timer.unref();
    this.handlers = this.makeHandlers();
  }

  config(): Config {
    return loadConfig(this.paths.config);
  }

  shutdown(): void {
    this.closed = true;
    clearInterval(this.timer);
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
    if (s.status === "exited" && patch.status && patch.status !== "exited" && !this.pty.has(sid)) return s;
    this.store.saveSession(next);
    if (patch.title !== undefined && patch.title !== s.title) this.store.index(next);
    this.emit("session.changed", next);
    return next;
  }

  private onExit(sid: string, code: number | null): void {
    if (this.closed) return;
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
  }): Session {
    const loc = input.cwd
      ? { repo: this.repoPath(input.project, input.repo).name, cwd: input.cwd, branch: isRepo(input.cwd) ? currentBranch(input.cwd) : null, fresh: false }
      : this.resolveCwd(input.project, input.repo, input.branch);
    const setup = loc.fresh ? loadRepoConfig(loc.cwd).setup : [];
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
    };
    this.store.saveSession(s);
    this.store.index(s);
    this.spawn(s);
    this.emit("session.changed", s);
    return s;
  }

  private spawn(s: Session): void {
    this.pty.spawn({ id: s.id, argv: s.command, cwd: s.cwd, env: { SATURN_SESSION: s.id, SATURN_PROJECT: s.projectId } });
  }

  private agentArgv(agent: string, model: string, prompt: string, attachments: Attachment[] = []): string[] {
    const def = this.config().agents.find((a) => a.name === agent);
    if (!def) throw new Error(`unknown agent ${agent}`);
    let full = prompt.trim();
    if (attachments.length) {
      full += "\n\nContext:\n" + attachments.map((a) => `- ${a.kind}: ${a.value}`).join("\n");
    }
    return fillTemplate(def.run, { model, prompt: full });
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
      transcript: stripAnsi(this.pty.scrollback(sid)),
      summary,
    };
    mkdirSync(dirname(path), { recursive: true });
    const md = settleMarkdown(facts);
    writeFileSync(path, md);
    this.pty.kill(sid);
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
        if (archived) this.pty.kill(sid);
        return this.patch(sid, { archived })!;
      },
      "sessions.kill": ({ id: sid }) => {
        this.pty.kill(sid);
        return null;
      },
      "sessions.restart": ({ id: sid }) => {
        const s = this.session(sid);
        if (this.pty.has(sid)) throw new Error("session is still running");
        if (!existsSync(s.cwd)) throw new Error(`${s.cwd} no longer exists`);
        this.spawn(s);
        return this.patch(sid, { status: "running", exitCode: null, lastActivity: Date.now(), archived: false })!;
      },
      "sessions.search": ({ query, projectId, limit }) => this.store.search(query, projectId ?? null, Math.min(Math.max(limit ?? 100, 1), 500)),
      "sessions.settle": ({ id: sid, notes, dryRun }) => this.settle(sid, notes ?? "", !!dryRun),

      "pty.attach": ({ id: sid, cols, rows }) => {
        this.session(sid);
        this.pty.resize(sid, cols, rows);
        return { scrollback: this.pty.scrollback(sid) };
      },
      "pty.detach": () => null,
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
        return { path: join(r.path, "saturn.toml"), content: suggestRepoConfig(r.path) };
      },
      "config.write": ({ projectId, repo, content }): RepoConfig => {
        const r = this.repoPath(this.project(projectId), repo);
        writeFileSync(join(r.path, "saturn.toml"), content.endsWith("\n") ? content : content + "\n");
        return loadRepoConfig(r.path);
      },

      "agents.list": () => this.config().agents,
      "compose.preview": ({ agent, model, prompt, attachments }) => {
        const argv = this.agentArgv(agent, model, prompt || "…", attachments);
        return { argv, display: display(argv) };
      },
      "compose.start": ({ projectId, repo, branch, agent, model, prompt, attachments }) => {
        if (!prompt.trim()) throw new Error("write a prompt first");
        const inner = this.agentArgv(agent, model, prompt, attachments);
        return this.start({ project: this.project(projectId), repo, branch, kind: "agent", inner, title: titleFrom(prompt), agent, model, prompt: prompt.trim() });
      },

      "editor.open": ({ sessionId, file, line }) => {
        const s = this.session(sessionId);
        const abs = isAbsolute(file) ? file : resolve(s.cwd, file);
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
        if (!def) throw new Error(cfg.errors.length ? cfg.errors.join("\n") : `no test called ${name} in saturn.toml`);
        const run: TestRun = {
          id: id(),
          sessionId,
          name,
          command: def.run,
          cwd: s.cwd,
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
          report: def.report,
          update: (r) => {
            this.store.saveRun(r);
            this.emit("test.changed", r);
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
          inner: [this.config().shell, "-lc", cmd.run],
          title: name,
          cwd: s.cwd,
        });
      },

      "usage.get": ({ refresh }) => this.usage(!!refresh),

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
    };
  }
}
