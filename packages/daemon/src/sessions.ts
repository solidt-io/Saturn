import { existsSync, mkdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import type { Session, SessionKind } from "@saturn/protocol";
import type { CatalogService } from "./catalog.ts";
import { detectAgent } from "./detect.ts";
import { saturnPaths, type SaturnPaths } from "./home.ts";
import { currentBranch, git } from "./git.ts";
import { loadRepoConfig } from "./repo_config.ts";
import { slotEnv } from "./services.ts";
import type { WorktreeService } from "./worktrees.ts";

type Emit = (event: string, data: unknown) => void;

type Live = {
  proc: ReturnType<typeof Bun.spawn>;
  stdin: { write(data: string): unknown };
  stdout: ReadableStream<Uint8Array>;
  scrollback: string;
  cols: number;
  rows: number;
};

function pipes(proc: ReturnType<typeof Bun.spawn>): {
  stdin: { write(data: string): unknown };
  stdout: ReadableStream<Uint8Array>;
} {
  if (!proc.stdin || typeof proc.stdin === "number" || !proc.stdout || typeof proc.stdout === "number") {
    throw new Error("PTY helper is missing pipes");
  }
  return { stdin: proc.stdin, stdout: proc.stdout };
}

const MAX_SCROLLBACK = 200_000;

function newId(): string {
  return Buffer.from(crypto.getRandomValues(new Uint8Array(8))).toString(
    "base64url",
  );
}

function helperPath(): string {
  return join(import.meta.dirname, "pty_host.py");
}

/** Shell sessions and PTY attach/input for the Bun daemon. */
export class SessionService {
  private readonly catalog: CatalogService;
  private readonly emit: Emit;
  private readonly paths: SaturnPaths;
  private readonly live = new Map<string, Live>();
  private readonly history = new Map<string, string>();

  private worktrees?: WorktreeService;
  onArchive?: (id: string) => void;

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
    this.revive();
  }

  scrollback(id: string): string {
    return this.live.get(id)?.scrollback ?? this.history.get(id) ?? "";
  }

  detect(only?: string): void {
    const ids = only ? [only] : [...this.live.keys()];
    for (const id of ids) {
      const live = this.live.get(id);
      if (!live?.proc.pid) continue;
      let session: Session;
      try {
        session = this.catalog.session(id);
      } catch {
        continue;
      }
      if (session.view !== "terminal") continue;
      const found = detectAgent(live.proc.pid);
      if (!found) continue;
      if (
        session.driver === found.driver &&
        session.ref === found.ref &&
        session.access === found.access
      ) {
        continue;
      }
      session.driver = found.driver;
      session.ref = found.ref;
      session.access = found.access;
      this.catalog.saveSession(session);
      this.emit("session.changed", session);
    }
  }

  supports(method: string): boolean {
    return (
      method === "sessions.create" ||
      method === "sessions.shellHere" ||
      method === "sessions.kill" ||
      method === "sessions.rename" ||
      method === "sessions.archive" ||
      method === "sessions.restart" ||
      method === "sessions.view" ||
      method === "commands.run" ||
      method === "editor.open" ||
      method === "pty.attach" ||
      method === "pty.detach" ||
      method === "pty.input" ||
      method === "pty.resize"
    );
  }

  handle(method: string, params: Record<string, unknown>): unknown {
    switch (method) {
      case "sessions.create":
        return this.create(params);
      case "sessions.shellHere":
        return this.shellHere(String(params.id ?? ""));
      case "sessions.kill":
        this.kill(String(params.id ?? ""));
        return null;
      case "sessions.rename":
        return this.rename(String(params.id ?? ""), String(params.title ?? ""));
      case "sessions.archive":
        return this.archive(String(params.id ?? ""), params.archived === true);
      case "sessions.restart":
        return this.restart(String(params.id ?? ""));
      case "commands.run":
        return this.runCommand(
          String(params.sessionId ?? ""),
          String(params.name ?? ""),
        );
      case "editor.open":
        return this.openEditor(params);
      case "sessions.view":
        return this.view(
          String(params.id ?? ""),
          params.view === "chat" ? "chat" : "terminal",
        );
      case "pty.attach":
        return this.attach(
          String(params.id ?? ""),
          Number(params.cols ?? 80),
          Number(params.rows ?? 24),
        );
      case "pty.detach":
        return null;
      case "pty.input":
        this.input(String(params.id ?? ""), String(params.data ?? ""));
        return null;
      case "pty.resize":
        this.resize(
          String(params.id ?? ""),
          Number(params.cols ?? 80),
          Number(params.rows ?? 24),
        );
        return null;
      default:
        throw new Error(`Unknown session method: ${method}`);
    }
  }

  spawnExisting(session: Session): void {
    this.spawn(session);
  }

  isLive(id: string): boolean {
    return this.live.has(id);
  }

  startSession(input: {
    projectId: string;
    repo: string;
    branch: string | null;
    cwd: string;
    kind: SessionKind;
    command: string[];
    title: string;
    agent?: string | null;
    model?: string | null;
    prompt?: string | null;
  }): Session {
    return this.start(input);
  }

  private revive(): void {
    for (const session of this.catalog.allSessions()) {
      if (session.status === "exited") continue;
      if (session.view === "chat") {
        if (session.status !== "idle") {
          session.status = "idle";
          session.exitCode = null;
          this.catalog.saveSession(session);
        }
        continue;
      }
      if (session.archived) {
        session.status = "exited";
        session.exitCode = null;
        this.catalog.saveSession(session);
        continue;
      }
      const command = this.reviveCommand(session);
      if (!command || !existsSync(session.cwd)) {
        session.status = "exited";
        session.exitCode = null;
        this.catalog.saveSession(session);
        continue;
      }
      session.command = command;
      session.status = "running";
      session.exitCode = null;
      this.catalog.saveSession(session);
      this.history.set(session.id, "\r\n\x1b[2m── restarted ──\x1b[0m\r\n");
      this.spawn(session, true);
    }
  }

  private reviveCommand(session: Session): string[] | null {
    if (session.driver && session.ref) {
      const bin = session.command[0] || this.agentBin(session.agent);
      if (!bin) return null;
      if (session.driver === "acp") {
        const resume = this.agentField(session.agent, "resume");
        if (resume) {
          return resume
            .replaceAll("{ref}", session.ref)
            .replaceAll("{model}", session.model ?? "")
            .match(/(?:[^\s"]+|"[^"]*")+/g)
            ?.map((part) => part.replaceAll('"', "")) ?? [bin, "--resume", session.ref];
        }
      }
      const command = [bin, "--resume", session.ref];
      if (session.model) command.push("--model", session.model);
      if (session.access === "full") command.push("--dangerously-skip-permissions");
      else if (session.access === "auto") command.push("--permission-mode", "auto");
      return command;
    }
    if (session.kind === "shell") return [this.catalog.shellPath()];
    return null;
  }

  private agentBin(name: string | null): string {
    const run = this.agentField(name, "run");
    return run.split(/\s+/)[0] ?? "";
  }

  private agentField(name: string | null, key: string): string {
    if (!name) return "";
    const path = join(this.paths.config, "config.toml");
    const config = existsSync(path) ? readFileSync(path, "utf8") : "";
    const block =
      config.split(/\n(?=\[)/).find((part) => part.startsWith(`[agents.${name}]`)) ?? "";
    return new RegExp(`^\\s*${key}\\s*=\\s*"([^"]*)"`, "m").exec(block)?.[1] ?? "";
  }

  close(): void {
    for (const id of [...this.live.keys()]) this.kill(id);
  }

  private create(params: Record<string, unknown>): Session {
    const kind = (params.kind as SessionKind) ?? "shell";
    if (kind === "agent") throw new Error("use compose.start for agent sessions");
    const project = this.catalog.project(String(params.projectId ?? ""));
    const repo =
      project.repos.find((item) => item.name === params.repo) ?? project.repos[0];
    if (!repo) throw new Error("a project needs at least one folder");
    const command =
      typeof params.command === "string" && params.command
        ? [this.catalog.shellPath(), "-lc", params.command]
        : [this.catalog.shellPath()];
    const title =
      (typeof params.title === "string" && params.title.trim()) ||
      (typeof params.command === "string" && params.command
        ? params.command.slice(0, 60)
        : "shell");
    const branch = typeof params.branch === "string" ? params.branch : null;
    const cwd = this.cwdFor(project.id, repo.path, branch);
    return this.start({
      projectId: project.id,
      repo: repo.name,
      branch,
      cwd,
      kind,
      command: this.worktrees ? this.worktrees.wrapSetup(cwd, command) : command,
      title,
    });
  }

  private cwdFor(projectId: string, repoPath: string, branch: string | null): string {
    if (!branch) return repoPath;
    const current = currentBranch(repoPath);
    if (!current) return repoPath;
    if (!branch || branch === current) return repoPath;
    if (this.worktrees) return this.worktrees.forBranch(projectId, repoPath, branch);
    const root = join(this.paths.data, "worktrees", projectId);
    mkdirSync(root, { recursive: true });
    const path = join(root, branch.replaceAll("/", "-"));
    if (!existsSync(path)) {
      try {
        git(repoPath, ["worktree", "add", "-b", branch, path]);
      } catch {
        git(repoPath, ["worktree", "add", path, branch]);
      }
    }
    return path;
  }

  private runCommand(sessionId: string, name: string): Session {
    const source = this.catalog.session(sessionId);
    const command = loadRepoConfig(source.cwd).commands.find((item) => item.name === name);
    if (!command) throw new Error(`no command called ${name}`);
    const line = command.dir ? `cd ${JSON.stringify(command.dir)} && ${command.run}` : command.run;
    return this.start({
      projectId: source.projectId,
      repo: source.repo,
      branch: source.branch,
      cwd: source.cwd,
      kind: "command",
      command: [this.catalog.shellPath(), "-lc", line],
      title: name,
    });
  }

  private openEditor(params: Record<string, unknown>): Session {
    const source = this.catalog.session(String(params.sessionId ?? ""));
    const file = String(params.file ?? "");
    return this.start({
      projectId: source.projectId,
      repo: source.repo,
      branch: source.branch,
      cwd: source.cwd,
      kind: "editor",
      command: [this.catalog.shellPath(), "-lc", `nvim ${JSON.stringify(file)}`],
      title: file.split("/").at(-1) ?? file,
    });
  }

  private shellHere(id: string): Session {
    const source = this.catalog.session(id);
    if (source.archived) throw new Error("Session is archived");
    return this.start({
      projectId: source.projectId,
      repo: source.repo,
      branch: source.branch,
      cwd: source.cwd,
      kind: "shell",
      command: [this.catalog.shellPath()],
      title: `Shell · ${source.title}`,
    });
  }

  private start(input: {
    projectId: string;
    repo: string;
    branch: string | null;
    cwd: string;
    kind: SessionKind;
    command: string[];
    title: string;
    agent?: string | null;
    model?: string | null;
    prompt?: string | null;
  }): Session {
    const now = Date.now();
    const session: Session = {
      id: newId(),
      projectId: input.projectId,
      repo: input.repo,
      branch: input.branch,
      cwd: input.cwd,
      kind: input.kind,
      agent: input.agent ?? null,
      model: input.model ?? null,
      modelLabel: null,
      command: input.command,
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
      view: "terminal",
      driver: null,
      ref: null,
      refs: {},
      access: "auto",
      parentId: null,
    };
    this.catalog.saveSession(session);
    this.spawn(session);
    this.emit("session.changed", session);
    return session;
  }

  private spawn(session: Session, restarted = false): void {
    const proc = Bun.spawn(
      ["python3", helperPath(), session.cwd, "80", "24", ...session.command],
      {
        stdin: "pipe",
        stdout: "pipe",
        stderr: "pipe",
        env: { ...process.env, ...slotEnv(this.catalog, session), SATURN_SESSION: session.id },
      },
    );
    const io = pipes(proc);
    const live: Live = {
      proc,
      stdin: io.stdin,
      stdout: io.stdout,
      scrollback: restarted ? (this.history.get(session.id) ?? "") : "",
      cols: 80,
      rows: 24,
    };
    this.live.set(session.id, live);
    void this.read(session.id, proc, io.stdout);
  }

  private async read(
    id: string,
    proc: ReturnType<typeof Bun.spawn>,
    stdout: ReadableStream<Uint8Array>,
  ): Promise<void> {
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
          const line = buf.slice(0, nl);
          buf = buf.slice(nl + 1);
          this.onHelper(id, line);
          nl = buf.indexOf("\n");
        }
      }
    } catch {
      // The helper closed; treat it as process exit below.
    }
    if (this.live.get(id)?.proc === proc) {
      this.live.delete(id);
      this.finish(id, null);
    }
  }

  private onHelper(id: string, line: string): void {
    if (!line) return;
    let msg: { t?: string; d?: string; code?: number };
    try {
      msg = JSON.parse(line) as typeof msg;
    } catch {
      return;
    }
    if (msg.t === "o" && msg.d) {
      const data = Buffer.from(msg.d, "base64").toString("utf8");
      const live = this.live.get(id);
      if (live) {
        live.scrollback = (live.scrollback + data).slice(-MAX_SCROLLBACK);
        this.history.set(id, live.scrollback);
      } else {
        this.history.set(
          id,
          ((this.history.get(id) ?? "") + data).slice(-MAX_SCROLLBACK),
        );
      }
      this.emit("pty.data", { id, data });
    }
    if (msg.t === "x") {
      this.live.delete(id);
      this.finish(id, typeof msg.code === "number" ? msg.code : null);
    }
  }

  private finish(id: string, code: number | null): void {
    try {
      const session = this.catalog.session(id);
      session.status = "exited";
      session.exitCode = code;
      session.lastActivity = Date.now();
      this.catalog.saveSession(session);
      this.emit("session.changed", session);
      this.emit("pty.exit", { id, code });
    } catch {
      this.emit("pty.exit", { id, code });
    }
  }

  private attach(id: string, cols: number, rows: number): { scrollback: string } {
    this.catalog.session(id);
    this.resize(id, cols, rows);
    return {
      scrollback: this.live.get(id)?.scrollback ?? this.history.get(id) ?? "",
    };
  }

  private input(id: string, data: string): void {
    const live = this.live.get(id);
    if (!live) throw new Error("Session is not running");
    live.stdin.write(
      JSON.stringify({
        t: "i",
        d: Buffer.from(data, "utf8").toString("base64"),
      }) + "\n",
    );
    const session = this.catalog.session(id);
    session.lastActivity = Date.now();
    this.catalog.saveSession(session);
  }

  private resize(id: string, cols: number, rows: number): void {
    const live = this.live.get(id);
    if (!live) return;
    live.cols = cols;
    live.rows = rows;
    live.stdin.write(JSON.stringify({ t: "r", cols, rows }) + "\n");
  }

  private kill(id: string): void {
    const live = this.live.get(id);
    if (!live) return;
    try {
      live.stdin.write(JSON.stringify({ t: "k" }) + "\n");
    } catch {
      live.proc.kill();
    }
  }

  private rename(id: string, title: string): Session {
    const session = this.catalog.session(id);
    const next = title.trim();
    session.titleLocked = next.length > 0;
    if (next) session.title = next;
    this.catalog.saveSession(session);
    this.emit("session.changed", session);
    return session;
  }

  private archive(id: string, archived: boolean): Session {
    if (archived) this.kill(id);
    else this.worktrees?.restore(this.catalog.session(id));
    const session = this.catalog.session(id);
    session.archived = archived;
    this.catalog.saveSession(session);
    this.emit("session.changed", session);
    if (archived) {
      this.onArchive?.(id);
      this.worktrees?.clean(false);
    }
    return session;
  }

  private view(id: string, view: Session["view"]): Session {
    if (view === "chat") this.detect(id);
    const session = this.catalog.session(id);
    if (session.view === view) return session;
    if (!session.driver || !session.ref) {
      throw new Error("no Claude Code or Codex conversation was found in this terminal");
    }
    if (view === "chat") {
      this.kill(id);
      session.view = "chat";
      session.kind = "agent";
      session.agent = session.agent ?? session.driver;
      session.status = "idle";
      session.exitCode = null;
    } else {
      const resume = session.command.includes("--resume")
        ? session.command
        : [...session.command, "--resume", session.ref];
      session.view = "terminal";
      session.command = resume;
      session.status = "running";
      session.exitCode = null;
      session.lastActivity = Date.now();
      this.catalog.saveSession(session);
      this.spawn(session);
      this.emit("session.changed", session);
      return session;
    }
    this.catalog.saveSession(session);
    this.emit("session.changed", session);
    return session;
  }

  private restart(id: string): Session {
    if (this.live.has(id)) throw new Error("session is still running");
    const session = this.catalog.session(id);
    this.worktrees?.restore(session);
    if (session.view === "chat") {
      session.archived = false;
      this.catalog.saveSession(session);
      this.emit("session.changed", session);
      return session;
    }
    session.command = this.worktrees
      ? this.worktrees.wrapSetup(session.cwd, session.command)
      : session.command;
    session.status = "running";
    session.exitCode = null;
    session.archived = false;
    session.lastActivity = Date.now();
    this.catalog.saveSession(session);
    this.spawn(session);
    this.emit("session.changed", session);
    return session;
  }
}
