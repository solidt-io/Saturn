import { Database } from "bun:sqlite";
import { existsSync, mkdirSync, readFileSync, statSync } from "node:fs";
import { homedir, hostname } from "node:os";
import { basename, join } from "node:path";
import {
  PROTOCOL_VERSION,
  type Hello,
  type Project,
  type Repo,
  type Session,
  type WikiStatus,
} from "@saturn/protocol";
import { remoteUrl } from "./git.ts";
import { saturnPaths, type SaturnPaths } from "./home.ts";
import { slug } from "./slug.ts";
import { gitBranches } from "./workspace.ts";

const VERSION = "0.1.0";

type Row = Record<string, unknown>;

function json<T>(value: unknown, fallback: T): T {
  if (typeof value !== "string" || !value) return fallback;
  try {
    return JSON.parse(value) as T;
  } catch {
    return fallback;
  }
}

function text(value: unknown, fallback = ""): string {
  return typeof value === "string" ? value : fallback;
}

function num(value: unknown, fallback = 0): number {
  return typeof value === "number" ? value : fallback;
}

function flag(value: unknown): boolean {
  return value === 1 || value === true;
}

function tableColumns(db: Database, table: string): Set<string> {
  try {
    return new Set(
      db
        .prepare(`pragma table_info(${table})`)
        .all()
        .map((row) => String((row as { name: string }).name)),
    );
  } catch {
    return new Set();
  }
}

function daemonField(config: string, key: string): string | undefined {
  const block = /\[daemon\]([\s\S]*?)(?:\n\[|$)/.exec(config)?.[1] ?? "";
  const match = new RegExp(`^\\s*${key}\\s*=\\s*"([^"]*)"`, "m").exec(block);
  return match?.[1];
}

function readConfig(paths: SaturnPaths): string {
  const path = join(paths.config, "config.toml");
  return existsSync(path) ? readFileSync(path, "utf8") : "";
}

function toProject(row: Row): Project {
  return {
    id: text(row.id),
    name: text(row.name, text(row.id)),
    repos: json(row.repos, []),
    wiki: typeof row.wiki === "string" ? row.wiki : null,
    createdAt: num(row.created_at),
    hidden: json(row.hidden, []),
  };
}

function toSession(row: Row): Session {
  const view = text(row.view) === "chat" ? "chat" : "terminal";
  const driver = text(row.driver);
  return {
    id: text(row.id),
    projectId: text(row.project_id),
    repo: text(row.repo),
    branch: typeof row.branch === "string" ? row.branch : null,
    cwd: text(row.cwd),
    kind: (["shell", "agent", "editor", "command"] as const).includes(
      text(row.kind) as Session["kind"],
    )
      ? (text(row.kind) as Session["kind"])
      : "shell",
    agent: typeof row.agent === "string" ? row.agent : null,
    model: typeof row.model === "string" ? row.model : null,
    effort: (typeof row.effort === "string"
      ? row.effort
      : null) as Session["effort"],
    modelLabel: typeof row.model_label === "string" ? row.model_label : null,
    command: json(row.command, []),
    title: text(row.title, text(row.id)),
    titleLocked: flag(row.title_locked),
    status: (["running", "idle", "exited"] as const).includes(
      text(row.status) as Session["status"],
    )
      ? (text(row.status) as Session["status"])
      : "exited",
    exitCode: typeof row.exit_code === "number" ? row.exit_code : null,
    archived: flag(row.archived),
    createdAt: num(row.created_at),
    lastActivity: num(row.last_activity),
    prompt: typeof row.prompt === "string" ? row.prompt : null,
    settledAt: typeof row.settled_at === "number" ? row.settled_at : null,
    summaryPath: typeof row.summary_path === "string" ? row.summary_path : null,
    view,
    driver:
      driver === "claude" ||
      driver === "codex" ||
      driver === "pi" ||
      driver === "acp"
        ? driver
        : null,
    ref: typeof row.ref === "string" ? row.ref : null,
    refs: json(row.refs, {}),
    access: (["readonly", "ask", "auto", "full"] as const).includes(
      text(row.access) as Session["access"],
    )
      ? (text(row.access) as Session["access"])
      : "ask",
    parentId: typeof row.parent_id === "string" ? row.parent_id : null,
  };
}

function expandHome(path: string): string {
  if (path === "~") return homedir();
  if (path.startsWith("~/")) return join(homedir(), path.slice(2));
  return path;
}

function repoAt(path: string): Repo {
  const remote = remoteUrl(path, "origin") ?? undefined;
  return { name: basename(path), path, ...(remote ? { remote } : {}) };
}

function newId(): string {
  return Buffer.from(crypto.getRandomValues(new Uint8Array(8))).toString(
    "base64url",
  );
}

function ensureCatalogSchema(db: Database): void {
  db.run(`create table if not exists projects (
    id text primary key,
    name text not null,
    repos text not null,
    wiki text,
    created_at integer not null,
    hidden text not null default '[]'
  )`);
  db.run(`create table if not exists sessions (
    id text primary key,
    project_id text not null,
    repo text not null,
    branch text,
    cwd text not null,
    kind text not null,
    agent text,
    model text,
    command text not null,
    title text not null,
    title_locked integer not null default 0,
    status text not null,
    exit_code integer,
    archived integer not null default 0,
    created_at integer not null,
    last_activity integer not null
  )`);
  const have = tableColumns(db, "sessions");
  for (const [col, ty] of [
    ["prompt", "text"],
    ["settled_at", "integer"],
    ["summary_path", "text"],
    ["view", "text not null default 'terminal'"],
    ["driver", "text"],
    ["ref", "text"],
    ["access", "text not null default 'ask'"],
    ["parent_id", "text"],
    ["model_label", "text"],
    ["refs", "text not null default '{}'"],
    ["effort", "text"],
  ] as const) {
    if (!have.has(col)) db.run(`alter table sessions add column ${col} ${ty}`);
  }
  // Chats used to be saved as "Opus 5.5" whatever their model; ACP agents never report a label of their own.
  db.run(`update sessions set model_label = null
    where model_label like 'Opus 5.5 · %'
      and (driver = 'acp' or coalesce(model, '') not in ('', 'opus', 'claude-opus-5-5'))`);
  db.run(
    "create table if not exists kv (key text primary key, value text not null)",
  );
}

function wikiStatus(db: Database, paths: SaturnPaths): WikiStatus {
  const config = readConfig(paths);
  const wikiBlock = /\[wiki\]([\s\S]*?)(?:\n\[|$)/.exec(config)?.[1] ?? "";
  const path =
    /^\s*path\s*=\s*"([^"]*)"/m.exec(wikiBlock)?.[1] ??
    /^\s*wiki\s*=\s*"([^"]*)"/m.exec(config)?.[1] ??
    null;
  const exists = !!path && existsSync(path);
  const lastRun = db
    .prepare("select value from kv where key=?")
    .get("wiki.sync.lastRun") as { value: string } | undefined;
  const lastResult = db
    .prepare("select value from kv where key=?")
    .get("wiki.sync.lastResult") as { value: string } | undefined;
  return {
    path,
    exists,
    isGit: exists && existsSync(join(path!, ".git")),
    remote: null,
    projectId: null,
    commits: null,
    sync: {
      at: null,
      lastRun: lastRun ? Number(lastRun.value) || null : null,
      lastResult: lastResult?.value ?? null,
    },
    maintainer: {
      model: null,
      prAuto: false,
      run: null,
      at: null,
      lastRun: null,
      lastSession: null,
    },
  };
}

/** Hello, project listing and adding, and session listing from the saturnd database. */
export class CatalogService {
  private readonly db: Database;
  private readonly paths: SaturnPaths;

  constructor(db: Database, paths = saturnPaths()) {
    this.db = db;
    this.paths = paths;
    ensureCatalogSchema(db);
  }

  handle(method: string, params: Record<string, unknown>): unknown {
    switch (method) {
      case "hello":
        return this.hello();
      case "projects.list":
        return this.projects();
      case "projects.add":
        return this.add(params);
      case "projects.create":
        return this.create(params);
      case "projects.update":
        return this.update(params);
      case "projects.remove":
        return this.remove(String(params.id ?? ""));
      case "projects.branches":
        return this.branches(params);
      case "sessions.list":
        return this.sessions(params.archived === true);
      default:
        throw new Error(`Unknown catalog method: ${method}`);
    }
  }

  supports(method: string): boolean {
    return (
      method === "hello" ||
      method === "projects.list" ||
      method === "projects.add" ||
      method === "projects.create" ||
      method === "projects.update" ||
      method === "projects.remove" ||
      method === "projects.branches" ||
      method === "sessions.list"
    );
  }

  private hello(): Hello {
    const config = readConfig(this.paths);
    return {
      protocol: PROTOCOL_VERSION,
      version: VERSION,
      machine: daemonField(config, "name") ?? hostname(),
      home: process.env.HOME ?? "",
      editor: daemonField(config, "editor") ?? "",
    };
  }

  kv(key: string): string | null {
    const row = this.db.prepare("select value from kv where key=?").get(key) as
      | { value: string }
      | undefined;
    return row?.value ?? null;
  }

  setKv(key: string, value: string): void {
    this.db
      .prepare(
        "insert into kv(key,value) values(?,?) on conflict(key) do update set value=excluded.value",
      )
      .run(key, value);
  }

  delKv(key: string): void {
    this.db.prepare("delete from kv where key=?").run(key);
  }

  kvPrefix(prefix: string): Array<[string, string]> {
    return (
      this.db
        .prepare("select key, value from kv where key like ?")
        .all(`${prefix}%`) as Array<{ key: string; value: string }>
    ).map((row) => [row.key, row.value]);
  }

  hasProject(id: string): boolean {
    return !!this.db.prepare("select id from projects where id=?").get(id);
  }

  allProjects(): Project[] {
    return this.projects();
  }

  allSessions(): Session[] {
    const columns = tableColumns(this.db, "sessions");
    if (!columns.has("id")) return [];
    return this.db
      .prepare("select * from sessions order by created_at")
      .all()
      .map((row) => toSession(row as Row));
  }

  saveProject(project: Project): void {
    this.db
      .prepare(
        `insert into projects (id, name, repos, wiki, created_at, hidden)
         values (?, ?, ?, ?, ?, ?)
         on conflict(id) do update set
           name=excluded.name, repos=excluded.repos, wiki=excluded.wiki, hidden=excluded.hidden`,
      )
      .run(
        project.id,
        project.name,
        JSON.stringify(project.repos),
        project.wiki,
        project.createdAt,
        JSON.stringify(project.hidden),
      );
  }

  project(id: string): Project {
    const row = this.db.prepare("select * from projects where id=?").get(id) as
      | Row
      | undefined;
    if (!row) throw new Error("Project unavailable");
    return toProject(row);
  }

  sessionsOf(projectId: string): Session[] {
    return this.db
      .prepare("select * from sessions where project_id=?")
      .all(projectId)
      .map((row) => toSession(row as Row));
  }

  session(id: string): Session {
    const row = this.db.prepare("select * from sessions where id=?").get(id) as
      | Row
      | undefined;
    if (!row) throw new Error("Session unavailable");
    return toSession(row);
  }

  saveSession(session: Session): void {
    this.db
      .prepare(
        `insert into sessions (
          id, project_id, repo, branch, cwd, kind, agent, model, command, title,
          title_locked, status, exit_code, archived, created_at, last_activity,
          prompt, view, driver, ref, access, parent_id, model_label, refs, effort,
          settled_at, summary_path
        ) values (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
        on conflict(id) do update set
          repo=excluded.repo, branch=excluded.branch, cwd=excluded.cwd,
          kind=excluded.kind, agent=excluded.agent, model=excluded.model,
          command=excluded.command, title=excluded.title,
          title_locked=excluded.title_locked, status=excluded.status,
          exit_code=excluded.exit_code, archived=excluded.archived,
          last_activity=excluded.last_activity, prompt=excluded.prompt,
          view=excluded.view, driver=excluded.driver, ref=excluded.ref,
          access=excluded.access, parent_id=excluded.parent_id,
          model_label=excluded.model_label, refs=excluded.refs, effort=excluded.effort,
          settled_at=excluded.settled_at, summary_path=excluded.summary_path`,
      )
      .run(
        session.id,
        session.projectId,
        session.repo,
        session.branch,
        session.cwd,
        session.kind,
        session.agent,
        session.model,
        JSON.stringify(session.command),
        session.title,
        session.titleLocked ? 1 : 0,
        session.status,
        session.exitCode,
        session.archived ? 1 : 0,
        session.createdAt,
        session.lastActivity,
        session.prompt,
        session.view,
        session.driver,
        session.ref,
        session.access,
        session.parentId,
        session.modelLabel,
        JSON.stringify(session.refs),
        session.effort ?? null,
        session.settledAt,
        session.summaryPath,
      );
  }

  markLimited(id: string): void {
    this.db
      .prepare(
        "insert into kv(key,value) values(?,?) on conflict(key) do update set value=excluded.value",
      )
      .run(`limited:${id}`, JSON.stringify({ reset: Date.now() + 60_000 }));
  }

  limitReset(id: string): number {
    const row = this.db
      .prepare("select value from kv where key=?")
      .get(`limited:${id}`) as { value: string } | undefined;
    if (!row) return 0;
    try {
      return Number((JSON.parse(row.value) as { reset?: number }).reset ?? 0);
    } catch {
      return 0;
    }
  }

  clearLimited(id: string): void {
    this.db.prepare("delete from kv where key=?").run(`limited:${id}`);
  }

  limited(): string[] {
    return this.db
      .prepare("select key from kv where key like 'limited:%'")
      .all()
      .map((row) => String((row as { key: string }).key).slice("limited:".length));
  }

  saveResume(id: string, mode: string): void {
    this.db
      .prepare(
        "insert into kv(key,value) values(?,?) on conflict(key) do update set value=excluded.value",
      )
      .run(`resume:${id}`, JSON.stringify({ mode, retryAt: null }));
  }

  readResume(id: string): { mode: "off" | "once" | "night"; retryAt: number | null } {
    const row = this.db
      .prepare("select value from kv where key=?")
      .get(`resume:${id}`) as { value: string } | undefined;
    if (!row) return { mode: "off", retryAt: null };
    try {
      const parsed = JSON.parse(row.value) as {
        mode?: "off" | "once" | "night";
        retryAt?: number | null;
      };
      const limited = this.limitReset(id);
      return {
        mode: parsed.mode ?? "off",
        retryAt: limited > Date.now() ? limited : parsed.retryAt ?? null,
      };
    } catch {
      return { mode: "off", retryAt: null };
    }
  }

  shellPath(): string {
    const config = readConfig(this.paths);
    return daemonField(config, "shell") ?? process.env.SHELL ?? "/bin/sh";
  }

  private projects(): Project[] {
    if (!tableColumns(this.db, "projects").has("id")) return [];
    const order = tableColumns(this.db, "projects").has("created_at")
      ? "created_at"
      : "id";
    return this.db
      .prepare(`select * from projects order by ${order}`)
      .all()
      .map((row) => toProject(row as Row));
  }

  private add(params: Record<string, unknown>): Project {
    const paths = Array.isArray(params.paths)
      ? params.paths.filter((path): path is string => typeof path === "string")
      : [];
    if (!paths.length) throw new Error("a project needs at least one folder");
    return this.insert(params, paths, false);
  }

  private create(params: Record<string, unknown>): Project {
    const name = typeof params.name === "string" ? params.name.trim() : "";
    if (
      ![...name].some((char) => /\p{L}|\p{N}/u.test(char)) ||
      [...name].length > 80 ||
      [...name].some((char) => char.charCodeAt(0) < 32)
    ) {
      throw new Error(
        "Enter a project name of up to 80 characters with a letter or number",
      );
    }
    const key = slug(name);
    const other = this.projects().find((project) => slug(project.name) === key);
    if (other) {
      throw new Error(
        `This board name is already used by ${other.name}. Choose another name.`,
      );
    }
    const paths = Array.isArray(params.paths)
      ? params.paths.filter((path): path is string => typeof path === "string")
      : [];
    if (!paths.length) {
      const root = join(this.paths.data, "workspaces");
      mkdirSync(root, { recursive: true });
      const path = join(root, key);
      if (existsSync(path)) {
        throw new Error(`${path} already exists. Choose the folder to reopen it.`);
      }
      mkdirSync(path);
      paths.push(path);
    }
    return this.insert({ ...params, name }, paths, true);
  }

  private insert(
    params: Record<string, unknown>,
    paths: string[],
    creating: boolean,
  ): Project {
    const repos = paths.map((raw) => {
      const path = expandHome(raw);
      if (!existsSync(path)) throw new Error(`${path} does not exist`);
      if (creating && !statSync(path).isDirectory()) {
        throw new Error(`${path} is not a folder`);
      }
      if (!creating && !statSync(path).isDirectory()) {
        throw new Error(`${path} does not exist`);
      }
      return repoAt(path);
    });
    const name =
      (typeof params.name === "string" ? params.name.trim() : "") ||
      repos[0]!.name;
    const project: Project = {
      id: newId(),
      name,
      repos,
      wiki: null,
      createdAt: Date.now(),
      hidden: [],
    };
    this.saveProject(project);
    return project;
  }

  private update(params: Record<string, unknown>): Project {
    const project = this.project(String(params.id ?? ""));
    if (typeof params.name === "string" && params.name.trim()) {
      project.name = params.name.trim();
    }
    if (params.wiki === null || typeof params.wiki === "string") {
      project.wiki = params.wiki ? expandHome(params.wiki) : null;
    }
    if (Array.isArray(params.paths)) {
      project.repos = params.paths
        .filter((path): path is string => typeof path === "string")
        .map((raw) => repoAt(expandHome(raw)));
    }
    if (Array.isArray(params.hidden)) {
      project.hidden = params.hidden.filter(
        (item): item is string => typeof item === "string",
      );
    }
    this.db
      .prepare(
        "update projects set name=?, repos=?, wiki=?, hidden=? where id=?",
      )
      .run(
        project.name,
        JSON.stringify(project.repos),
        project.wiki,
        JSON.stringify(project.hidden),
        project.id,
      );
    return project;
  }

  private remove(id: string): null {
    this.db.prepare("update sessions set archived=1 where project_id=?").run(id);
    this.db.prepare("delete from projects where id=?").run(id);
    return null;
  }

  private branches(params: Record<string, unknown>) {
    const project = this.project(String(params.id ?? ""));
    const repo =
      project.repos.find((item) => item.name === params.repo) ?? project.repos[0];
    if (!repo) throw new Error("a project needs at least one folder");
    return gitBranches(repo.path);
  }

  private sessions(archived: boolean): Session[] {
    const columns = tableColumns(this.db, "sessions");
    if (!columns.has("id")) return [];
    const rows = columns.has("archived")
      ? this.db
          .prepare("select * from sessions where archived = ? order by created_at")
          .all(archived ? 1 : 0)
      : this.db.prepare("select * from sessions order by created_at").all();
    return rows.map((row) => toSession(row as Row));
  }
}
