import { DatabaseSync } from "node:sqlite";
import { MARK_CLOSE, MARK_OPEN } from "@saturn/protocol";
import type { Project, Session, SessionHit, TestRun } from "@saturn/protocol";

const SCHEMA = `
create table if not exists projects (
  id text primary key,
  name text not null,
  repos text not null,
  wiki text,
  created_at integer not null
);
create table if not exists sessions (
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
);
create table if not exists test_runs (
  id text primary key,
  session_id text not null,
  name text not null,
  command text not null,
  cwd text not null,
  status text not null,
  started_at integer not null,
  ended_at integer,
  passed integer not null default 0,
  failed integer not null default 0,
  skipped integer not null default 0,
  failures text not null default '[]',
  output text not null default ''
);
create index if not exists test_runs_session on test_runs(session_id, started_at);
create table if not exists kv (key text primary key, value text not null);
create virtual table if not exists session_fts using fts5(id unindexed, title, prompt, body, tokenize = 'unicode61 remove_diacritics 2');
`;

const COLUMNS: [string, string][] = [
  ["prompt", "text"],
  ["settled_at", "integer"],
  ["summary_path", "text"],
  ["view", "text not null default 'terminal'"],
  ["driver", "text"],
  ["ref", "text"],
  ["access", "text not null default 'ask'"],
  ["parent_id", "text"],
  ["model_label", "text"],
];

export function ftsQuery(text: string): string | null {
  const words = text.match(/[\p{L}\p{N}_]+/gu);
  return words?.length ? words.map((w) => `"${w}"*`).join(" ") : null;
}

type Row = Record<string, unknown>;

const n = (v: unknown): number => Number(v);
const s = (v: unknown): string => String(v);
const ns = (v: unknown): string | null => (v === null || v === undefined ? null : String(v));

function toProject(r: Row): Project {
  return { id: s(r.id), name: s(r.name), repos: JSON.parse(s(r.repos)), wiki: ns(r.wiki), createdAt: n(r.created_at) };
}

function toSession(r: Row): Session {
  return {
    id: s(r.id),
    projectId: s(r.project_id),
    repo: s(r.repo),
    branch: ns(r.branch),
    cwd: s(r.cwd),
    kind: s(r.kind) as Session["kind"],
    agent: ns(r.agent),
    model: ns(r.model),
    modelLabel: ns(r.model_label),
    command: JSON.parse(s(r.command)),
    title: s(r.title),
    titleLocked: n(r.title_locked) === 1,
    status: s(r.status) as Session["status"],
    exitCode: r.exit_code === null ? null : n(r.exit_code),
    archived: n(r.archived) === 1,
    createdAt: n(r.created_at),
    lastActivity: n(r.last_activity),
    prompt: ns(r.prompt),
    settledAt: r.settled_at === null || r.settled_at === undefined ? null : n(r.settled_at),
    summaryPath: ns(r.summary_path),
    view: r.view === "chat" ? "chat" : "terminal",
    driver: r.driver === "claude" || r.driver === "codex" || r.driver === "acp" ? r.driver : null,
    ref: ns(r.ref),
    access: r.access === "full" || r.access === "auto" ? r.access : "ask",
    parentId: ns(r.parent_id),
  };
}

function toRun(r: Row): TestRun {
  return {
    id: s(r.id),
    sessionId: s(r.session_id),
    name: s(r.name),
    command: s(r.command),
    cwd: s(r.cwd),
    status: s(r.status) as TestRun["status"],
    startedAt: n(r.started_at),
    endedAt: r.ended_at === null ? null : n(r.ended_at),
    passed: n(r.passed),
    failed: n(r.failed),
    skipped: n(r.skipped),
    failures: JSON.parse(s(r.failures)),
    output: s(r.output),
  };
}

export class Store {
  readonly db: DatabaseSync;

  constructor(file: string) {
    this.db = new DatabaseSync(file);
    this.db.exec("pragma journal_mode = wal; pragma busy_timeout = 2000;");
    this.db.exec(SCHEMA);
    const have = new Set((this.db.prepare("pragma table_info(sessions)").all() as Row[]).map((r) => s(r.name)));
    for (const [col, type] of COLUMNS) if (!have.has(col)) this.db.exec(`alter table sessions add column ${col} ${type}`);
    this.db.exec(
      "insert into session_fts (id, title, prompt, body) select id, title, coalesce(prompt, ''), '' from sessions where id not in (select id from session_fts)",
    );
  }

  close(): void {
    this.db.close();
  }

  projects(): Project[] {
    return (this.db.prepare("select * from projects order by created_at").all() as Row[]).map(toProject);
  }

  project(id: string): Project | null {
    const r = this.db.prepare("select * from projects where id = ?").get(id) as Row | undefined;
    return r ? toProject(r) : null;
  }

  saveProject(p: Project): void {
    this.db
      .prepare(
        `insert into projects (id, name, repos, wiki, created_at) values (?, ?, ?, ?, ?)
         on conflict(id) do update set name = excluded.name, repos = excluded.repos, wiki = excluded.wiki`,
      )
      .run(p.id, p.name, JSON.stringify(p.repos), p.wiki, p.createdAt);
  }

  removeProject(id: string): void {
    this.db.prepare("delete from projects where id = ?").run(id);
  }

  sessions(archived = false): Session[] {
    return (
      this.db.prepare("select * from sessions where archived = ? order by created_at").all(archived ? 1 : 0) as Row[]
    ).map(toSession);
  }

  allSessions(): Session[] {
    return (this.db.prepare("select * from sessions order by created_at").all() as Row[]).map(toSession);
  }

  session(id: string): Session | null {
    const r = this.db.prepare("select * from sessions where id = ?").get(id) as Row | undefined;
    return r ? toSession(r) : null;
  }

  saveSession(x: Session): void {
    this.db
      .prepare(
        `insert into sessions (id, project_id, repo, branch, cwd, kind, agent, model, command, title, title_locked,
           status, exit_code, archived, created_at, last_activity, prompt, settled_at, summary_path, view, driver, ref, access, parent_id, model_label)
         values (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
         on conflict(id) do update set title = excluded.title, title_locked = excluded.title_locked,
           status = excluded.status, exit_code = excluded.exit_code, archived = excluded.archived,
           last_activity = excluded.last_activity, command = excluded.command,
           settled_at = excluded.settled_at, summary_path = excluded.summary_path,
           view = excluded.view, driver = excluded.driver, ref = excluded.ref, access = excluded.access,
           kind = excluded.kind, agent = excluded.agent, model_label = excluded.model_label`,
      )
      .run(
        x.id,
        x.projectId,
        x.repo,
        x.branch,
        x.cwd,
        x.kind,
        x.agent,
        x.model,
        JSON.stringify(x.command),
        x.title,
        x.titleLocked ? 1 : 0,
        x.status,
        x.exitCode,
        x.archived ? 1 : 0,
        x.createdAt,
        x.lastActivity,
        x.prompt,
        x.settledAt,
        x.summaryPath,
        x.view,
        x.driver,
        x.ref,
        x.access,
        x.parentId,
        x.modelLabel,
      );
  }

  index(x: Session, body?: string): void {
    const prev = this.db.prepare("select body from session_fts where id = ?").get(x.id) as Row | undefined;
    this.db.prepare("delete from session_fts where id = ?").run(x.id);
    this.db
      .prepare("insert into session_fts (id, title, prompt, body) values (?, ?, ?, ?)")
      .run(x.id, x.title, x.prompt ?? "", body ?? (prev ? s(prev.body) : ""));
  }

  search(query: string, projectId: string | null, limit: number): SessionHit[] {
    const q = ftsQuery(query);
    const where = projectId ? "and s.project_id = ?" : "";
    const args: (string | number)[] = [];
    if (!q) {
      if (projectId) args.push(projectId);
      args.push(limit);
      const rows = this.db.prepare(`select s.* from sessions s where 1 = 1 ${where} order by s.last_activity desc limit ?`).all(...args) as Row[];
      return rows.map((r) => ({ session: toSession(r), snippet: null }));
    }
    args.push(q);
    if (projectId) args.push(projectId);
    args.push(limit);
    const rows = this.db
      .prepare(
        `select s.*, snippet(session_fts, -1, '${MARK_OPEN}', '${MARK_CLOSE}', '…', 12) as snip
         from session_fts f join sessions s on s.id = f.id
         where session_fts match ? ${where}
         order by bm25(session_fts, 0, 10, 4, 1), s.last_activity desc limit ?`,
      )
      .all(...args) as Row[];
    return rows.map((r) => ({ session: toSession(r), snippet: ns(r.snip) }));
  }

  runs(sessionId: string): TestRun[] {
    return (
      this.db.prepare("select * from test_runs where session_id = ? order by started_at desc limit 50").all(sessionId) as Row[]
    ).map(toRun);
  }

  saveRun(r: TestRun): void {
    this.db
      .prepare(
        `insert into test_runs (id, session_id, name, command, cwd, status, started_at, ended_at, passed, failed, skipped, failures, output)
         values (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
         on conflict(id) do update set status = excluded.status, ended_at = excluded.ended_at, passed = excluded.passed,
           failed = excluded.failed, skipped = excluded.skipped, failures = excluded.failures, output = excluded.output`,
      )
      .run(
        r.id,
        r.sessionId,
        r.name,
        r.command,
        r.cwd,
        r.status,
        r.startedAt,
        r.endedAt,
        r.passed,
        r.failed,
        r.skipped,
        JSON.stringify(r.failures),
        r.output,
      );
  }

  get(key: string): string | null {
    const r = this.db.prepare("select value from kv where key = ?").get(key) as Row | undefined;
    return r ? s(r.value) : null;
  }

  entries(prefix: string): [string, string][] {
    const list = this.db.prepare("select key, value from kv where substr(key, 1, ?) = ?").all(prefix.length, prefix) as Row[];
    return list.map((r) => [s(r.key), s(r.value)]);
  }

  del(key: string): void {
    this.db.prepare("delete from kv where key = ?").run(key);
  }

  set(key: string, value: string): void {
    this.db.prepare("insert into kv (key, value) values (?, ?) on conflict(key) do update set value = excluded.value").run(key, value);
  }
}
