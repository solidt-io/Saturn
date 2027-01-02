import { Database } from "bun:sqlite";
import { existsSync, mkdirSync, readdirSync, readFileSync, renameSync, statSync, unlinkSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import type {
  BoardStatus,
  BoardTask,
  DocEntry,
  DocLibrary,
  DocPage,
  DocRequest,
  DocRevision,
  ForgeState,
  Project,
  Session,
  Subtask,
  TaskPr,
} from "@saturn/protocol";
import type { CatalogService } from "./catalog.ts";
import { readConfig, wikiPath } from "./config.ts";
import type { SaturnPaths } from "./home.ts";
import { slug, slugMax } from "./slug.ts";

type Emit = (event: string, data: unknown) => void;

type Doc = { front: string[]; title: string; body: string };

const CHECK = /^(\s*)([-*+]) \[([ xX])\] (.*)$/;
const MARK = /\s*<!--\s*saturn\b(.*?)-->\s*$/;
const STATUSES: BoardStatus[] = ["backlog", "ready", "doing", "blocked", "review", "ci", "mergeable", "done"];

function oneLine(text: string): string {
  return text.split(/\s+/).filter(Boolean).join(" ");
}

function parseDoc(text: string, fallback: string): Doc {
  const normalized = text.replace(/\r\n/g, "\n");
  let front: string[] = [];
  let rest = normalized;
  if (normalized.startsWith("---\n")) {
    const end = normalized.indexOf("\n---\n", 4);
    if (end >= 0) {
      front = normalized.slice(4, end).split("\n");
      rest = normalized.slice(end + 5);
    }
  }
  rest = rest.replace(/^\n+/, "");
  const nl = rest.indexOf("\n");
  if (rest.startsWith("# ")) {
    return {
      front,
      title: rest.slice(2, nl >= 0 ? nl : undefined).trim(),
      body: (nl >= 0 ? rest.slice(nl + 1) : "").replace(/^\n+/, "").replace(/\n+$/, ""),
    };
  }
  return { front, title: fallback, body: rest.replace(/\n+$/, "") };
}

function boardChanges(before: Doc, after: Doc): string[] {
  const changes: string[] = [];
  if (before.title !== after.title) {
    changes.push(`Renamed ${before.title} → ${after.title}`);
  }
  for (const [key, label] of [
    ["status", "Status"],
    ["module", "Module"],
    ["labels", "Labels"],
    ["priority", "Priority"],
    ["due", "Due"],
    ["work_type", "Type"],
    ["pr", "Pull request"],
    ["blocked_by", "Dependencies"],
  ] as const) {
    const value = (doc: Doc) => get(doc, key) ?? "None";
    if (value(before) !== value(after)) {
      changes.push(`${label} · ${value(before)} → ${value(after)}`);
    }
  }
  if (before.body !== after.body) changes.push("Edited description");
  return changes.length ? changes : ["Updated task"];
}

function renderDoc(doc: Doc): string {
  let out = "";
  if (doc.front.length) out += `---\n${doc.front.join("\n")}\n---\n\n`;
  out += `# ${doc.title}\n`;
  if (doc.body.trim()) out += `\n${doc.body.trimEnd()}\n`;
  return out;
}

function keyIndex(doc: Doc, key: string): number {
  return doc.front.findIndex((line) => {
    const split = line.split(":");
    return split[0]?.trim() === key && !/^[ \t]/.test(line);
  });
}

function get(doc: Doc, key: string): string | null {
  const i = keyIndex(doc, key);
  if (i < 0) return null;
  const value = doc.front[i]!.split(":").slice(1).join(":").trim().replace(/^["']|["']$/g, "");
  return value || null;
}

function set(doc: Doc, key: string, value: string | null): void {
  const i = keyIndex(doc, key);
  if (value === null) {
    if (i >= 0) doc.front.splice(i, 1);
    return;
  }
  const line = `${key}: ${value}`;
  if (i >= 0) doc.front[i] = line;
  else doc.front.push(line);
}

function getList(doc: Doc, key: string): string[] {
  const value = get(doc, key);
  if (!value) return [];
  return value
    .replace(/^\[/, "")
    .replace(/\]$/, "")
    .split(",")
    .map((item) => item.trim().replace(/^["']|["']$/g, ""))
    .filter(Boolean);
}

function setList(doc: Doc, key: string, items: string[]): void {
  const clean = items.map((item) => item.trim()).filter(Boolean);
  set(doc, key, clean.length ? `[${clean.join(", ")}]` : null);
}

function findPr(forge: ForgeState, projectId: string, named: string | null, branches: string[]): TaskPr | null {
  const ours = (forgeId: string, repo: string) =>
    forge.repos.some((item) => item.forge === forgeId && item.name === repo && item.projectId === projectId);
  const key = named?.trim().replace(/^#/, "").replace(/\/$/, "") ?? null;
  const matches = forge.items.filter((item) => item.kind === "pr" || item.kind === "review");
  const found = matches
    .filter((item) => {
      if (key?.includes("://")) return item.url.replace(/\/$/, "") === key;
      if (key) return ours(item.forge, item.repo) && String(item.number) === key;
      return ours(item.forge, item.repo) && !!item.branch && branches.includes(item.branch);
    })
    .sort((a, b) => b.updatedAt - a.updatedAt)[0];
  if (!found) return null;
  return {
    forge: found.forge,
    repo: found.repo,
    number: found.number,
    title: found.title,
    url: found.url,
    draft: found.draft,
    ci: found.ci,
    review: found.review,
  };
}

function prColumn(status: BoardStatus, pr: TaskPr): BoardStatus {
  if (pr.draft || !["doing", "review", "ci", "mergeable"].includes(status)) return status;
  if (pr.ci === "pending" || pr.ci === "failure") return "ci";
  if (pr.review === "changes" || pr.review === "required") return "review";
  return "mergeable";
}

function statusOf(doc: Doc): BoardStatus {
  const value = get(doc, "status") as BoardStatus | null;
  return value && STATUSES.includes(value) ? value : "backlog";
}

type Check = {
  line: number;
  indent: string;
  bullet: string;
  done: boolean;
  text: string;
  session: string | null;
  review: boolean;
};

function checks(doc: Doc): Check[] {
  const out: Check[] = [];
  let fenced = false;
  doc.body.split("\n").forEach((line, i) => {
    if (/^\s*(```|~~~)/.test(line)) {
      fenced = !fenced;
      return;
    }
    if (fenced) return;
    const match = CHECK.exec(line);
    if (!match) return;
    const rest = match[4] ?? "";
    const marked = MARK.exec(rest);
    const text = (marked ? rest.slice(0, marked.index) : rest).trimEnd();
    const attrs = marked?.[1] ?? "";
    let session: string | null = null;
    let review = false;
    for (const attr of attrs.split(/\s+/).filter(Boolean)) {
      if (attr.startsWith("session=")) session = attr.slice(8) || null;
      if (attr === "review") review = true;
    }
    const done = match[3] !== " ";
    out.push({
      line: i,
      indent: match[1] ?? "",
      bullet: match[2] ?? "-",
      done,
      text,
      session,
      review: review && !done,
    });
  });
  return out;
}

function renderCheck(check: Check): string {
  const attrs: string[] = [];
  if (check.session) attrs.push(`session=${check.session}`);
  if (check.review && !check.done) attrs.push("review");
  const mark = attrs.length ? ` <!-- saturn ${attrs.join(" ")} -->` : "";
  return `${check.indent}${check.bullet} [${check.done ? "x" : " "}] ${check.text}${mark}`;
}

function after(lines: string[], check: Check): number {
  let i = check.line + 1;
  while (i < lines.length) {
    const line = lines[i]!;
    const deeper =
      line.trim() &&
      line.length - line.trimStart().length > check.indent.length &&
      !(CHECK.test(line) && (CHECK.exec(line)?.[1]?.length ?? 0) <= check.indent.length);
    if (!deeper) break;
    i += 1;
  }
  return i;
}

function subtasksOf(doc: Doc): Subtask[] {
  const lines = doc.body.split("\n");
  return checks(doc).map((check, index) => ({
    index,
    text: check.text,
    done: check.done,
    review: check.review,
    sessionId: check.session,
    notes: lines
      .slice(check.line + 1, after(lines, check))
      .map((line) => line.trimStart())
      .filter((line) => line.startsWith(">"))
      .map((line) => line.slice(1).trim()),
  }));
}

function addSubtasks(doc: Doc, texts: string[]): void {
  const fresh = texts.map(oneLine).filter(Boolean).map((text) => `- [ ] ${text}`);
  if (!fresh.length) return;
  const found = checks(doc);
  if (!found.length) {
    const head = doc.body.trim() ? `${doc.body.trimEnd()}\n\n` : "";
    doc.body = `${head}## Subtasks\n\n${fresh.join("\n")}`;
    return;
  }
  const lines = doc.body.split("\n");
  const last = found[found.length - 1]!;
  lines.splice(after(lines, last), 0, ...fresh.map((line) => `${last.indent}${line}`));
  doc.body = lines.join("\n");
}

function editSubtask(
  doc: Doc,
  index: number,
  patch: { text?: string; done?: boolean; review?: boolean; session?: string | null },
): void {
  const found = checks(doc);
  const check = found[index];
  if (!check) throw new Error(`no subtask ${index}; the task has ${found.length}`);
  if (patch.text) check.text = oneLine(patch.text);
  if (patch.done !== undefined) {
    check.done = patch.done;
    if (patch.done) check.review = false;
  }
  if (patch.review !== undefined) check.review = patch.review && !check.done;
  if (patch.session !== undefined) check.session = patch.session;
  const lines = doc.body.split("\n");
  lines[check.line] = renderCheck(check);
  doc.body = lines.join("\n");
}

function addNote(doc: Doc, index: number, note: string): void {
  const found = checks(doc);
  const check = found[index];
  if (!check) throw new Error(`no subtask ${index}`);
  const lines = doc.body.split("\n");
  const pad = `${check.indent}  `;
  const quoted = note.split("\n").map((line) => `${pad}> ${line.trimEnd()}`);
  lines.splice(after(lines, check), 0, ...quoted);
  doc.body = lines.join("\n");
}

function taskId(title: string): string {
  const spelled = title
    .replaceAll("æ", "ae")
    .replaceAll("Æ", "Ae")
    .replaceAll("ø", "oe")
    .replaceAll("Ø", "Oe")
    .replaceAll("å", "aa")
    .replaceAll("Å", "Aa");
  const id = slugMax(spelled, 48);
  return id === "session" && !spelled.toLowerCase().includes("session") ? "task" : id;
}

function validId(id: string): boolean {
  return !!id && /^[A-Za-z0-9._-]+$/.test(id) && !id.startsWith(".");
}

function settleDir(project: Project, wiki: string | null, data: string): string {
  if (project.wiki) return project.wiki;
  if (wiki) return project.id === "wiki" ? wiki : join(wiki, "projects", slug(project.name));
  return join(data, "settled", slug(project.name));
}

function validateName(value: string): void {
  if (value.length > 80 || /[\n\r,]/.test(value) || /[\[\]]/.test(value) || /^["']/.test(value)) {
    throw new Error("Use a single name of up to 80 characters without commas or brackets");
  }
}

function openHubDocs(paths: SaturnPaths): Database {
  const dir = join(paths.state, "hub");
  mkdirSync(dir, { recursive: true, mode: 0o700 });
  const db = new Database(join(dir, "issues.db"), { create: true, readwrite: true });
  db.run("pragma busy_timeout = 5000");
  db.run("pragma foreign_keys = ON");
  db.run(`CREATE TABLE IF NOT EXISTS pages (
            id INTEGER PRIMARY KEY AUTOINCREMENT, scope TEXT NOT NULL,
            parent INTEGER REFERENCES pages(id), version INTEGER NOT NULL)`);
  db.run("CREATE INDEX IF NOT EXISTS pages_scope ON pages(scope,parent)");
  db.run(`CREATE TABLE IF NOT EXISTS page_versions (
            page INTEGER NOT NULL REFERENCES pages(id) ON DELETE CASCADE,
            version INTEGER NOT NULL, title TEXT NOT NULL, body TEXT NOT NULL,
            task TEXT, author TEXT, updated INTEGER NOT NULL, PRIMARY KEY(page,version))`);
  return db;
}

function asPage(value: unknown): DocPage {
  const page = (value ?? {}) as Record<string, unknown>;
  return {
    id: Number(page.id ?? 0),
    version: Number(page.version ?? 0),
    parent: page.parent == null ? null : Number(page.parent),
    task: page.task == null ? null : String(page.task),
    title: String(page.title ?? ""),
    body: String(page.body ?? ""),
  };
}

export class BoardService {
  private readonly catalog: CatalogService;
  private readonly paths: SaturnPaths;
  private readonly emit: Emit;
  private readonly startChat: (input: {
    projectId: string;
    agent: string;
    model: string;
    prompt: string;
    title: string;
    access?: Session["access"];
  }) => Session;
  private forgeState: () => ForgeState;
  private readonly docsDb: Database;

  constructor(
    catalog: CatalogService,
    paths: SaturnPaths,
    emit: Emit,
    startChat: (input: {
      projectId: string;
      agent: string;
      model: string;
      prompt: string;
      title: string;
      access?: Session["access"];
    }) => Session,
    forgeState: () => ForgeState = () => ({ accounts: [], repos: [], items: [], fetchedAt: null, loading: false }),
  ) {
    this.catalog = catalog;
    this.paths = paths;
    this.emit = emit;
    this.startChat = startChat;
    this.forgeState = forgeState;
    this.docsDb = openHubDocs(paths);
  }

  supports(method: string): boolean {
    return method.startsWith("board.");
  }

  handle(method: string, params: Record<string, unknown>): unknown {
    switch (method) {
      case "board.list":
        return this.list(typeof params.project === "string" ? params.project : undefined);
      case "board.get":
        return this.getTask(params);
      case "board.history": {
        const task = this.getTask(params);
        return this.history(task.ref);
      }
      case "board.create":
        return this.create(params);
      case "board.update":
        return this.update(params);
      case "board.subtask":
        return this.subtask(params);
      case "board.send":
        return this.send(params);
      case "board.review":
        return this.review(String(params.session ?? ""), String(params.note ?? ""));
      case "board.remove":
        this.remove(String(params.ref ?? ""));
        return null;
      case "board.docs":
        return this.documents(String(params.project ?? ""), params.request);
      default:
        throw new Error(`Unknown board method: ${method}`);
    }
  }

  /** Private project documents, stored in the same hub database as saturnd. */
  documents(project: string, request: unknown): DocLibrary {
    if (!project || project.length > 1024) throw new Error("Invalid project");
    const scope = `private/${project}`;
    const req = (request ?? {}) as Record<string, unknown>;
    const action = String(req.action ?? "");
    const write = action === "save" || action === "remove";
    this.docsDb.run(write ? "BEGIN IMMEDIATE" : "BEGIN");
    try {
      let search = "";
      let selection: { id: number; version: number | null } | null = null;
      if (action === "list") {
        search = String(req.query ?? "").toLowerCase();
        if (search.length > 512) throw new Error("Search too long");
      } else if (action === "read") {
        selection = {
          id: Number(req.id),
          version: req.version == null ? null : Number(req.version),
        };
      } else if (action === "remove") {
        const id = Number(req.id);
        const version = Number(req.version);
        const child = this.docsDb.prepare("SELECT 1 FROM pages WHERE scope=? AND parent=?").get(scope, id);
        if (child) throw new Error("Move child pages first");
        const removed = this.docsDb
          .prepare("DELETE FROM pages WHERE scope=? AND id=? AND version=?")
          .run(scope, id, version);
        if (removed.changes !== 1) throw new Error("Page changed or no longer exists");
      } else if (action === "save") {
        const page = asPage(req.page);
        page.title = page.title.trim();
        if (!page.title || page.title.length > 512 || page.body.length > 256 * 1024) {
          throw new Error("Invalid title or page exceeds 256 KiB");
        }
        if (page.task != null && (page.task.length === 0 || page.task.length > 1024)) {
          throw new Error("Invalid task");
        }
        let ancestor = page.parent;
        while (ancestor != null) {
          if (ancestor === page.id) throw new Error("Cannot nest a page inside itself");
          const row = this.docsDb
            .prepare("SELECT parent FROM pages WHERE scope=? AND id=?")
            .get(scope, ancestor) as { parent: number | null } | null;
          if (!row) throw new Error("Page changed or no longer exists");
          ancestor = row.parent;
        }
        if (page.id === 0 && page.version === 0) {
          const inserted = this.docsDb
            .prepare("INSERT INTO pages(scope,parent,version) VALUES(?,?,1)")
            .run(scope, page.parent);
          page.id = Number(inserted.lastInsertRowid);
        } else {
          const updated = this.docsDb
            .prepare("UPDATE pages SET parent=?,version=version+1 WHERE scope=? AND id=? AND version=?")
            .run(page.parent, scope, page.id, page.version);
          if (updated.changes !== 1) throw new Error("Page changed or no longer exists");
        }
        this.docsDb
          .prepare("INSERT INTO page_versions VALUES(?,?,?,?,?,?,?)")
          .run(page.id, page.version + 1, page.title, page.body, page.task, null, Date.now());
        selection = { id: page.id, version: null };
      } else {
        throw new Error("Unknown document action");
      }

      const pages: DocEntry[] = [];
      for (const row of this.docsDb
        .prepare(
          `SELECT p.id,p.parent,v.task,v.version,v.updated,v.author,v.title,v.body
            FROM pages p JOIN page_versions v ON p.id=v.page AND p.version=v.version WHERE p.scope=? ORDER BY v.title COLLATE NOCASE,p.id`,
        )
        .all(scope) as {
        id: number;
        parent: number | null;
        task: string | null;
        version: number;
        updated: number;
        author: string | null;
        title: string;
        body: string;
      }[]) {
        if (
          search &&
          !row.title.toLowerCase().includes(search) &&
          !row.body.toLowerCase().includes(search)
        ) {
          continue;
        }
        pages.push({
          id: row.id,
          parent: row.parent,
          task: row.task,
          version: row.version,
          updated: row.updated,
          author: row.author,
          title: row.title,
        });
      }

      let page: DocPage | null = null;
      let history: DocRevision[] = [];
      if (selection) {
        const row = this.docsDb
          .prepare(
            `SELECT p.parent,v.task,v.version,v.title,v.body FROM pages p JOIN page_versions v ON p.id=v.page
                 WHERE p.scope=? AND p.id=? AND v.version=coalesce(?,p.version)`,
          )
          .get(scope, selection.id, selection.version) as
          | { parent: number | null; task: string | null; version: number; title: string; body: string }
          | null;
        if (!row) throw new Error("Page changed or no longer exists");
        page = {
          id: selection.id,
          parent: row.parent,
          task: row.task,
          version: row.version,
          title: row.title,
          body: row.body,
        };
        history = this.docsDb
          .prepare("SELECT version,updated,author,title FROM page_versions WHERE page=? ORDER BY version DESC")
          .all(selection.id) as DocRevision[];
      }
      this.docsDb.run("COMMIT");
      return { pages, page, history };
    } catch (error) {
      try {
        this.docsDb.run("ROLLBACK");
      } catch {
        // The transaction may already be closed.
      }
      throw error;
    }
  }

  findProject(key: string): Project {
    const trimmed = key.trim();
    const all = this.catalog.allProjects();
    const found =
      all.find((project) => project.id === trimmed) ??
      all.find((project) => project.name.toLowerCase() === trimmed.toLowerCase()) ??
      all.find((project) => slug(project.name) === slug(trimmed));
    if (!found) throw new Error(`no project ${trimmed}; there are: ${all.map((project) => project.name).join(", ")}`);
    return found;
  }

  private dir(project: Project): string {
    return join(settleDir(project, wikiPath(readConfig(this.paths)), this.paths.data), "tasks");
  }

  private load(project: Project, id: string): { doc: Doc; path: string; modified: number } {
    if (!validId(id)) throw new Error(`${JSON.stringify(id)} is not a task id`);
    const path = join(this.dir(project), `${id}.md`);
    if (!existsSync(path)) throw new Error(`no task ${id}`);
    return {
      doc: parseDoc(readFileSync(path, "utf8"), id),
      path,
      modified: statSync(path).mtimeMs,
    };
  }

  private save(path: string, doc: Doc): void {
    mkdirSync(join(path, ".."), { recursive: true });
    const tmp = `${path}.tmp`;
    writeFileSync(tmp, renderDoc(doc));
    renameSync(tmp, path);
  }

  private doneRefs(): Set<string> {
    const done = new Set<string>();
    for (const project of this.catalog.allProjects()) {
      const dir = this.dir(project);
      if (!existsSync(dir)) continue;
      for (const name of readdirSync(dir)) {
        if (!name.endsWith(".md")) continue;
        const id = name.slice(0, -3);
        if (!validId(id)) continue;
        const loaded = this.load(project, id);
        if (statusOf(loaded.doc) === "done") done.add(`${slug(project.name)}/${id}`);
      }
    }
    return done;
  }

  private toTask(project: Project, id: string): BoardTask {
    const loaded = this.load(project, id);
    const status = statusOf(loaded.doc);
    const blockedBy = getList(loaded.doc, "blocked_by").map((ref) =>
      ref.includes("/") ? ref : `${slug(project.name)}/${ref}`,
    );
    const done = this.doneRefs();
    const waitingOn = blockedBy.filter((ref) => !done.has(ref));
    const branches = subtasksOf(loaded.doc)
      .map((sub) => sub.sessionId)
      .filter((id): id is string => !!id)
      .map((id) => {
        try {
          return this.catalog.session(id).branch;
        } catch {
          return null;
        }
      })
      .filter((branch): branch is string => !!branch);
    const pr = findPr(this.forgeState(), project.id, get(loaded.doc, "pr"), branches);
    const column: BoardStatus =
      status !== "done" && waitingOn.length && ["backlog", "ready", "doing", "blocked"].includes(status)
        ? "blocked"
        : pr
          ? prColumn(status, pr)
          : status;
    return {
      ref: `${slug(project.name)}/${id}`,
      id,
      projectId: project.id,
      title: loaded.doc.title,
      module: get(loaded.doc, "module"),
      labels: getList(loaded.doc, "labels"),
      priority: get(loaded.doc, "priority"),
      due: get(loaded.doc, "due"),
      workType: get(loaded.doc, "work_type"),
      status,
      column,
      blockedBy,
      waitingOn,
      body: loaded.doc.body,
      subtasks: subtasksOf(loaded.doc),
      created: get(loaded.doc, "created"),
      updatedAt: loaded.modified,
      path: loaded.path,
      pr,
    };
  }

  private locate(ref: string, home?: Project | null): { project: Project; id: string } {
    const trimmed = ref.trim().replace(/\.md$/, "");
    const slash = trimmed.lastIndexOf("/");
    if (slash >= 0) {
      return { project: this.findProject(trimmed.slice(0, slash)), id: trimmed.slice(slash + 1) };
    }
    if (!home) throw new Error(`say which project: "<project>/${trimmed}"`);
    return { project: home, id: trimmed };
  }

  list(project?: string): BoardTask[] {
    const only = project?.trim() ? this.findProject(project).id : null;
    const tasks: BoardTask[] = [];
    for (const item of this.catalog.allProjects()) {
      if (only && item.id !== only) continue;
      const dir = this.dir(item);
      if (!existsSync(dir)) continue;
      const ids = readdirSync(dir)
        .filter((name) => name.endsWith(".md"))
        .map((name) => name.slice(0, -3))
        .filter(validId)
        .sort();
      for (const id of ids) tasks.push(this.toTask(item, id));
    }
    return tasks;
  }

  private home(session?: string): Project | null {
    if (!session) return null;
    return this.catalog.project(this.catalog.session(session).projectId);
  }

  private getTask(params: Record<string, unknown>): BoardTask {
    const home = this.home(typeof params.session === "string" ? params.session : undefined);
    const ref = typeof params.ref === "string" ? params.ref.trim() : "";
    if (ref) {
      const loc = this.locate(ref, home);
      return this.toTask(loc.project, loc.id);
    }
    if (typeof params.session === "string") {
      const found = this.forSession(params.session);
      if (!found) throw new Error("this conversation was not sent a task from the board; name one");
      return found.task;
    }
    throw new Error("which task?");
  }

  forSession(sessionId: string): { task: BoardTask; index: number } | null {
    for (const task of this.list()) {
      const index = task.subtasks.findIndex((sub) => sub.sessionId === sessionId);
      if (index >= 0) return { task, index };
    }
    return null;
  }

  private history(ref: string): { at: number; changes: string[] }[] {
    try {
      return JSON.parse(this.catalog.kv(`board.history:${ref}`) ?? "[]") as { at: number; changes: string[] }[];
    } catch {
      return [];
    }
  }

  private record(ref: string, changes: string[], created: boolean): void {
    if (!changes.length) return;
    const history = created ? [] : this.history(ref);
    history.unshift({ at: Date.now(), changes: changes.map((item) => item.slice(0, 400)) });
    this.catalog.setKv(`board.history:${ref}`, JSON.stringify(history.slice(0, 100)));
  }

  private create(params: Record<string, unknown>): BoardTask {
    const title = String(params.title ?? "").trim();
    if (!title) throw new Error("the task needs a title");
    if (params.status === "done") throw new Error("a new task cannot start as done");
    const project =
      typeof params.project === "string" && params.project.trim()
        ? this.findProject(params.project)
        : this.home(typeof params.session === "string" ? params.session : undefined);
    if (!project) throw new Error("which project?");
    const dir = this.dir(project);
    mkdirSync(dir, { recursive: true });
    let id = taskId(title);
    let n = 2;
    while (existsSync(join(dir, `${id}.md`))) {
      id = `${taskId(title)}-${n}`;
      n += 1;
    }
    const doc: Doc = { front: [], title: oneLine(title), body: String(params.body ?? "").trim() };
    this.applyProps(doc, params);
    set(doc, "status", typeof params.status === "string" ? params.status : "backlog");
    if (Array.isArray(params.blockedBy)) {
      setList(
        doc,
        "blocked_by",
        params.blockedBy.map((item) => String(item)),
      );
    }
    set(doc, "created", new Date().toISOString().slice(0, 10));
    if (Array.isArray(params.subtasks)) addSubtasks(doc, params.subtasks.map(String));
    this.save(join(dir, `${id}.md`), doc);
    const task = this.toTask(project, id);
    this.record(task.ref, ["Created task"], true);
    this.emit("board.changed", { projectId: project.id, ref: task.ref });
    return task;
  }

  private applyProps(doc: Doc, params: Record<string, unknown>): void {
    for (const [key, allowed] of [
      ["priority", ["urgent", "high", "medium", "low"]],
      ["workType", ["task", "feature", "bug", "improvement"]],
      ["due", []],
      ["module", []],
    ] as const) {
      if (!(key in params)) continue;
      const value = String(params[key] ?? "").trim();
      const field = key === "workType" ? "work_type" : key;
      if (value) {
        if (allowed.length && !allowed.includes(value as never)) throw new Error(`Invalid ${field === "work_type" ? "work_type" : key}`);
        if (key === "due") {
          if (!/^\d{4}-\d{2}-\d{2}$/.test(value) || Number.isNaN(Date.parse(`${value}T00:00:00Z`))) {
            throw new Error("Use a valid due date in YYYY-MM-DD format");
          }
          const [year, month, day] = value.split("-").map(Number);
          const date = new Date(Date.UTC(year!, month! - 1, day!));
          if (date.getUTCFullYear() !== year || date.getUTCMonth() !== month! - 1 || date.getUTCDate() !== day) {
            throw new Error("Use a valid due date in YYYY-MM-DD format");
          }
        }
        validateName(value);
      }
      set(doc, field, value || null);
    }
    if (Array.isArray(params.labels)) {
      const seen = new Set<string>();
      const labels: string[] = [];
      for (const raw of params.labels) {
        const label = String(raw).trim();
        if (!label) continue;
        validateName(label);
        if (seen.has(label.toLowerCase())) continue;
        seen.add(label.toLowerCase());
        labels.push(label);
      }
      if (labels.length > 24) throw new Error("Use at most 24 labels");
      setList(doc, "labels", labels);
    }
  }

  private update(params: Record<string, unknown>): BoardTask {
    const byAgent = typeof params.session === "string";
    const home = this.home(typeof params.session === "string" ? params.session : undefined);
    let ref = typeof params.ref === "string" ? params.ref.trim() : "";
    if (!ref && typeof params.session === "string") {
      const found = this.forSession(params.session);
      if (!found) throw new Error("this conversation was not sent a task from the board; name one");
      ref = found.task.ref;
    }
    if (!ref) throw new Error("which task?");
    if (byAgent && params.status === "done") {
      throw new Error("only the user moves a task to done; set it to review and say what to check");
    }
    const loc = this.locate(ref, home);
    const loaded = this.load(loc.project, loc.id);
    const beforeDoc: Doc = {
      front: [...loaded.doc.front],
      title: loaded.doc.title,
      body: loaded.doc.body,
    };
    const before = renderDoc(loaded.doc);
    this.applyProps(loaded.doc, params);
    if (typeof params.title === "string" && params.title.trim()) loaded.doc.title = oneLine(params.title);
    if (typeof params.status === "string") set(loaded.doc, "status", params.status);
    if (typeof params.body === "string") loaded.doc.body = params.body.trimEnd();
    if (Array.isArray(params.blockedBy)) setList(loaded.doc, "blocked_by", params.blockedBy.map(String));
    if ("pr" in params) {
      const pr = String(params.pr ?? "").trim().replace(/^#/, "");
      set(loaded.doc, "pr", pr || null);
    }
    if (Array.isArray(params.addSubtasks)) addSubtasks(loaded.doc, params.addSubtasks.map(String));
    this.save(loaded.path, loaded.doc);
    const task = this.toTask(loc.project, loc.id);
    if (before !== renderDoc(loaded.doc)) {
      this.record(task.ref, boardChanges(beforeDoc, loaded.doc), false);
    }
    this.emit("board.changed", { projectId: loc.project.id, ref: task.ref });
    return task;
  }

  private subtask(params: Record<string, unknown>): BoardTask {
    const loc = this.locate(String(params.ref ?? ""), null);
    const loaded = this.load(loc.project, loc.id);
    editSubtask(loaded.doc, Number(params.index ?? -1), {
      text: typeof params.text === "string" ? params.text : undefined,
      done: typeof params.done === "boolean" ? params.done : undefined,
    });
    this.save(loaded.path, loaded.doc);
    const task = this.toTask(loc.project, loc.id);
    this.emit("board.changed", { projectId: loc.project.id, ref: task.ref });
    return task;
  }

  private send(params: Record<string, unknown>): { task: BoardTask; session: Session } {
    const loc = this.locate(String(params.ref ?? ""), null);
    const task = this.toTask(loc.project, loc.id);
    const index = Number(params.index ?? -1);
    const sub = task.subtasks[index];
    if (!sub) throw new Error(`no subtask ${index}`);
    if (sub.done) throw new Error("that subtask is already done");
    if (sub.sessionId) {
      try {
        if (!this.catalog.session(sub.sessionId).archived) {
          throw new Error("an agent already has that subtask; open its session instead");
        }
      } catch (error) {
        if (error instanceof Error && error.message.includes("already has")) throw error;
      }
    }
    const prompt = `You are doing one subtask of "${task.title}", a task on the user's Saturn board (${task.ref}).\n\nSubtask: ${sub.text}\n\nThe whole task, for context:\n\n${task.body.trim() || "(no description)"}\n\nWhen the subtask is finished, call the saturn MCP tool task_review with a short note on what you did and what the user should check; the user ticks it off. task_read shows the task again, and task_update adds subtasks you find along the way. Do only this subtask.`;
    const session = this.startChat({
      projectId: loc.project.id,
      agent: String(params.agent ?? ""),
      model: String(params.model ?? ""),
      prompt,
      title: sub.text.slice(0, 60),
      access: (params.access as Session["access"]) ?? "auto",
    });
    const loaded = this.load(loc.project, loc.id);
    editSubtask(loaded.doc, index, { session: session.id, review: false });
    if (["backlog", "ready"].includes(statusOf(loaded.doc))) set(loaded.doc, "status", "doing");
    this.save(loaded.path, loaded.doc);
    const updated = this.toTask(loc.project, loc.id);
    this.emit("board.changed", { projectId: loc.project.id, ref: updated.ref });
    return { task: updated, session };
  }

  private review(sessionId: string, note: string): BoardTask {
    const found = this.forSession(sessionId);
    if (!found) {
      throw new Error("this conversation was not sent a subtask from the board; use task_update to change a task");
    }
    const loc = this.locate(found.task.ref, null);
    const loaded = this.load(loc.project, loc.id);
    editSubtask(loaded.doc, found.index, { review: true });
    const agent = this.catalog.session(sessionId).agent ?? "agent";
    if (note.trim()) addNote(loaded.doc, found.index, `${agent}: ${note.trim()}`);
    const next = subtasksOf(loaded.doc);
    if (statusOf(loaded.doc) === "doing" && next.every((sub) => sub.done || sub.review)) {
      set(loaded.doc, "status", "review");
    }
    this.save(loaded.path, loaded.doc);
    const task = this.toTask(loc.project, loc.id);
    this.emit("board.changed", { projectId: loc.project.id, ref: task.ref });
    return task;
  }

  private remove(ref: string): void {
    const loc = this.locate(ref, null);
    const task = this.toTask(loc.project, loc.id);
    unlinkSync(join(this.dir(loc.project), `${loc.id}.md`));
    this.catalog.setKv(`board.history:${task.ref}`, "[]");
    this.emit("board.changed", { projectId: loc.project.id, ref: task.ref });
  }
}
