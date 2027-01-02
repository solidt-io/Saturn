import { Database } from "bun:sqlite";
import { createHash, randomBytes } from "node:crypto";
import { mkdirSync } from "node:fs";
import { join } from "node:path";
import type {
  DocEntry,
  DocLibrary,
  DocPage,
  DocRequest,
  DocRevision,
  HubActivity,
  HubBoard,
  HubComment,
  HubIssue,
  HubSettings,
} from "@saturn/protocol";
import type { SaturnPaths } from "./home.ts";

type IssueRequest =
  | { action: "list" }
  | { action: "poll"; revision: string }
  | { action: "save"; issue: HubIssue }
  | { action: "thread"; issue: number }
  | { action: "comment"; issue: number; body: string };

function digest(token: string): Buffer {
  return createHash("sha256").update(token).digest();
}

function now(): number {
  return Date.now();
}

function stageLabel(value: unknown): string {
  if (value === "doing") return "In progress";
  if (value === "ready") return "Ready";
  if (value === "done") return "Done";
  if (value === "review") return "Review";
  return "Backlog";
}

export function openHubDatabase(paths: SaturnPaths): Database {
  const dir = join(paths.state, "hub");
  mkdirSync(dir, { recursive: true, mode: 0o700 });
  const db = new Database(join(dir, "issues.db"), { create: true, readwrite: true });
  db.run("pragma busy_timeout = 5000");
  db.run("pragma foreign_keys = ON");
  db.run(`CREATE TABLE IF NOT EXISTS settings (singleton INTEGER PRIMARY KEY CHECK(singleton=1), enabled INTEGER NOT NULL, organization TEXT NOT NULL);
    INSERT OR IGNORE INTO settings VALUES(1,0,'Personal');
    CREATE TABLE IF NOT EXISTS joined(singleton INTEGER PRIMARY KEY CHECK(singleton=1), url TEXT NOT NULL, token TEXT NOT NULL);
    CREATE TABLE IF NOT EXISTS members(name TEXT PRIMARY KEY COLLATE NOCASE, digest BLOB NOT NULL UNIQUE);
    CREATE TABLE IF NOT EXISTS issues(id INTEGER PRIMARY KEY, version INTEGER NOT NULL, data TEXT NOT NULL);
    CREATE TABLE IF NOT EXISTS issue_activity(issue INTEGER NOT NULL REFERENCES issues(id), version INTEGER NOT NULL, author TEXT, created INTEGER NOT NULL, summary TEXT NOT NULL, PRIMARY KEY(issue,version));
    CREATE TABLE IF NOT EXISTS comments(id INTEGER PRIMARY KEY, issue INTEGER NOT NULL REFERENCES issues(id), author TEXT, created INTEGER NOT NULL, body TEXT NOT NULL);
    CREATE INDEX IF NOT EXISTS comments_by_issue ON comments(issue,id);
    CREATE TABLE IF NOT EXISTS pages (
      id INTEGER PRIMARY KEY AUTOINCREMENT, scope TEXT NOT NULL,
      parent INTEGER REFERENCES pages(id), version INTEGER NOT NULL);
    CREATE INDEX IF NOT EXISTS pages_scope ON pages(scope,parent);
    CREATE TABLE IF NOT EXISTS page_versions (
      page INTEGER NOT NULL REFERENCES pages(id) ON DELETE CASCADE,
      version INTEGER NOT NULL, title TEXT NOT NULL, body TEXT NOT NULL,
      task TEXT, author TEXT, updated INTEGER NOT NULL, PRIMARY KEY(page,version));`);
  return db;
}

export class HubStore {
  readonly db: Database;
  private readonly instance = randomBytes(8).toString("hex");

  constructor(db: Database) {
    this.db = db;
  }

  joined(): { url: string; token: string } | null {
    const row = this.db.prepare("SELECT url, token FROM joined").get() as
      | { url: string; token: string }
      | undefined;
    return row ?? null;
  }

  join(url: string, token: string): HubSettings {
    if (this.settings().enabled) throw new Error("Disable hosting before joining another Hub");
    this.db.prepare("INSERT OR REPLACE INTO joined VALUES(1,?,?)").run(url, token);
    return this.settings();
  }

  leave(): HubSettings {
    this.db.run("DELETE FROM joined");
    return this.settings();
  }

  settings(): HubSettings {
    const row = this.db.prepare("SELECT enabled, organization FROM settings").get() as {
      enabled: number;
      organization: string;
    };
    const members = (
      this.db.prepare("SELECT name FROM members ORDER BY name").all() as { name: string }[]
    ).map((item) => item.name);
    return {
      joined: this.joined()?.url ?? null,
      enabled: row.enabled === 1,
      organization: row.organization,
      members,
    };
  }

  configure(enabled: boolean, name: string): HubSettings {
    if (this.joined()) throw new Error("Disconnect from the joined Hub first");
    const organization = name.trim();
    if (!organization || organization.length > 128) throw new Error("Enter an organization name");
    this.db.prepare("UPDATE settings SET enabled=?, organization=?").run(enabled ? 1 : 0, organization);
    return this.settings();
  }

  invite(name: string): string {
    if (!this.settings().enabled) throw new Error("Hub disabled");
    const member = name.trim();
    if (!member || member.length > 80) throw new Error("Enter a member name");
    const token = `sat_${randomBytes(16).toString("hex")}${randomBytes(16).toString("hex")}`;
    this.db.prepare("INSERT INTO members VALUES(?,?)").run(member, digest(token));
    return token;
  }

  revoke(name: string): HubSettings {
    this.db.run("BEGIN");
    try {
      this.db
        .prepare(
          `INSERT INTO issue_activity(issue,version,created,summary)
           SELECT id,version+1,?,'Removed assignee when membership ended' FROM issues
           WHERE json_extract(data,'$.assignee')=? COLLATE NOCASE`,
        )
        .run(now(), name);
      this.db
        .prepare(
          `UPDATE issues SET data=json_set(data,'$.assignee',''), version=version+1
           WHERE json_extract(data,'$.assignee')=? COLLATE NOCASE`,
        )
        .run(name);
      this.db.prepare("DELETE FROM members WHERE name=?").run(name);
      this.db.run("COMMIT");
    } catch (error) {
      this.db.run("ROLLBACK");
      throw error;
    }
    return this.settings();
  }

  member(token: string): string | null {
    const row = this.db
      .prepare("SELECT name FROM members, settings WHERE enabled=1 AND digest=?")
      .get(digest(token)) as { name: string } | undefined;
    return row?.name ?? null;
  }

  board(req: IssueRequest, actor: string | null): HubBoard {
    const settings = this.settings();
    if (!settings.enabled) throw new Error("Hub disabled");
    const revision = () =>
      `${this.instance}-${this.db.prepare("PRAGMA data_version").get() ? JSON.stringify(this.db.prepare("SELECT total_changes() as n").get()) : "0"}-${Date.now()}`;
    const current = `${this.instance}-${(this.db.prepare("SELECT COUNT(*) as n FROM issues").get() as { n: number }).n}-${(this.db.prepare("SELECT COUNT(*) as n FROM comments").get() as { n: number }).n}-${(this.db.prepare("SELECT COUNT(*) as n FROM issue_activity").get() as { n: number }).n}-${(this.db.prepare("SELECT COALESCE(SUM(version),0) as n FROM issues").get() as { n: number }).n}`;
    void revision;
    if (req.action === "poll" && req.revision === current) {
      return {
        revision: req.revision,
        unchanged: true,
        organization: settings.organization,
        members: settings.members,
        issues: [],
        comments: [],
        activity: [],
      };
    }
    let activity: HubActivity[] = [];
    let comments: HubComment[] = [];
    if (req.action === "thread" || req.action === "comment") {
      const exists = this.db.prepare("SELECT EXISTS(SELECT 1 FROM issues WHERE id=?) as n").get(req.issue) as {
        n: number;
      };
      if (!exists.n) throw new Error("Unknown issue");
      if (req.action === "comment") {
        const body = req.body.trim();
        if (!body || body.length > 8192) throw new Error("Invalid comment");
        this.db
          .prepare("INSERT INTO comments(issue,author,created,body) VALUES(?,?,?,?)")
          .run(req.issue, actor, now(), body);
      }
      activity = this.db
        .prepare(
          "SELECT version,author,created,summary FROM issue_activity WHERE issue=? ORDER BY version DESC LIMIT 100",
        )
        .all(req.issue) as HubActivity[];
      comments = this.db
        .prepare("SELECT id,author,created,body FROM comments WHERE issue=? ORDER BY id")
        .all(req.issue)
        .map((row) => {
          const item = row as { id: number; author: string | null; created: number; body: string };
          return { id: item.id, issue: req.issue, author: item.author, created: item.created, body: item.body };
        });
    }
    if (req.action === "save") {
      const issue = { ...req.issue, title: req.issue.title.trim() };
      if (!issue.title || issue.title.length > 256 || issue.body.length > 65536) {
        throw new Error("Invalid issue title or description");
      }
      if (
        issue.labels.length > 32 ||
        issue.labels.some((label) => !label.trim() || label.length > 64)
      ) {
        throw new Error("Invalid labels");
      }
      if (issue.assignee && !settings.members.includes(issue.assignee)) {
        throw new Error("Unknown assignee");
      }
      if (issue.parent != null) {
        let ancestor: number | null = issue.parent;
        const seen = new Set<number>();
        while (ancestor != null) {
          if (ancestor === issue.id || seen.has(ancestor)) throw new Error("Circular parent issue");
          seen.add(ancestor);
          const row = this.db
            .prepare("SELECT json_extract(data,'$.parent') as parent FROM issues WHERE id=?")
            .get(ancestor) as { parent: number | null } | undefined;
          ancestor = row?.parent ?? null;
        }
      }
      this.db.run("BEGIN");
      try {
        let summary = "Created issue";
        if (issue.id === 0 && issue.version === 0) {
          this.db.prepare("INSERT INTO issues(version,data) VALUES(1,?)").run(JSON.stringify(issue));
          issue.id = Number(
            (this.db.prepare("SELECT last_insert_rowid() as id").get() as { id: number }).id,
          );
        } else {
          const previous = this.db
            .prepare("SELECT data FROM issues WHERE id=? AND version=?")
            .get(issue.id, issue.version) as { data: string } | undefined;
          if (!previous) throw new Error("Issue changed. Refresh before editing again.");
          const old = JSON.parse(previous.data) as HubIssue;
          const changes: string[] = [];
          for (const [field, label] of [
            ["title", "title"],
            ["body", "description"],
            ["assignee", "assignee"],
            ["labels", "labels"],
            ["priority", "priority"],
            ["parent", "parent"],
          ] as const) {
            if (JSON.stringify(old[field] ?? null) !== JSON.stringify(issue[field] ?? null)) {
              changes.push(label);
            }
          }
          if (old.stage !== issue.stage) {
            changes.push(`status (${stageLabel(old.stage)} → ${stageLabel(issue.stage)})`);
          }
          summary = changes.length ? `Changed ${changes.join(", ")}` : "Saved issue";
          const updated = this.db
            .prepare("UPDATE issues SET version=version+1, data=? WHERE id=? AND version=?")
            .run(JSON.stringify(issue), issue.id, issue.version);
          if (updated.changes !== 1) throw new Error("Issue changed. Refresh before editing again.");
        }
        this.db
          .prepare(
            "INSERT INTO issue_activity(issue,version,author,created,summary) VALUES(?,?,?,?,?)",
          )
          .run(issue.id, issue.version + 1, actor, now(), summary);
        this.db.run("COMMIT");
      } catch (error) {
        this.db.run("ROLLBACK");
        throw error;
      }
    }
    const issues = (
      this.db.prepare("SELECT id, version, data FROM issues ORDER BY id DESC").all() as {
        id: number;
        version: number;
        data: string;
      }[]
    ).map((row) => {
      const issue = JSON.parse(row.data) as HubIssue;
      issue.id = row.id;
      issue.version = row.version;
      return issue;
    });
    const next = `${this.instance}-${(this.db.prepare("SELECT COUNT(*) as n FROM issues").get() as { n: number }).n}-${(this.db.prepare("SELECT COUNT(*) as n FROM comments").get() as { n: number }).n}-${(this.db.prepare("SELECT COUNT(*) as n FROM issue_activity").get() as { n: number }).n}-${(this.db.prepare("SELECT COALESCE(SUM(version),0) as n FROM issues").get() as { n: number }).n}`;
    return {
      revision: next,
      unchanged: false,
      organization: settings.organization,
      members: settings.members,
      issues,
      comments,
      activity,
    };
  }

  documents(project: string | null, req: DocRequest, actor: string | null): DocLibrary {
    let scope: string;
    if (project != null) {
      if (actor != null || !project || project.length > 1024) throw new Error("Invalid project");
      scope = `private/${project}`;
    } else {
      if (!this.settings().enabled) throw new Error("Hub disabled");
      scope = "team";
    }
    const write = req.action === "save" || req.action === "remove";
    this.db.run(write ? "BEGIN IMMEDIATE" : "BEGIN");
    try {
      let search = "";
      let selection: { id: number; version: number | null } | null = null;
      if (req.action === "list") {
        search = (req.query ?? "").toLowerCase();
        if (search.length > 512) throw new Error("Search too long");
      } else if (req.action === "read") {
        selection = { id: req.id, version: req.version ?? null };
      } else if (req.action === "remove") {
        const child = this.db.prepare("SELECT 1 FROM pages WHERE scope=? AND parent=?").get(scope, req.id);
        if (child) throw new Error("Move child pages first");
        const removed = this.db
          .prepare("DELETE FROM pages WHERE scope=? AND id=? AND version=?")
          .run(scope, req.id, req.version);
        if (removed.changes !== 1) throw new Error("Page changed or no longer exists");
      } else if (req.action === "save") {
        const page = { ...req.page, title: req.page.title.trim() };
        if (!page.title || page.title.length > 512 || page.body.length > 256 * 1024) {
          throw new Error("Invalid title or page exceeds 256 KiB");
        }
        if (page.task != null && (!page.task || page.task.length > 1024)) throw new Error("Invalid task");
        if (page.task && project == null) {
          const found = this.db.prepare("SELECT 1 FROM issues WHERE CAST(id AS TEXT)=?").get(page.task);
          if (!found) throw new Error("Unknown issue");
        }
        let ancestor = page.parent;
        while (ancestor != null) {
          if (ancestor === page.id) throw new Error("Cannot nest a page inside itself");
          const row = this.db
            .prepare("SELECT parent FROM pages WHERE scope=? AND id=?")
            .get(scope, ancestor) as { parent: number | null } | undefined;
          if (!row) throw new Error("Page changed or no longer exists");
          ancestor = row.parent;
        }
        if (page.id === 0 && page.version === 0) {
          this.db.prepare("INSERT INTO pages(scope,parent,version) VALUES(?,?,1)").run(scope, page.parent);
          page.id = Number(
            (this.db.prepare("SELECT last_insert_rowid() as id").get() as { id: number }).id,
          );
        } else {
          const updated = this.db
            .prepare("UPDATE pages SET parent=?, version=version+1 WHERE scope=? AND id=? AND version=?")
            .run(page.parent, scope, page.id, page.version);
          if (updated.changes !== 1) throw new Error("Page changed or no longer exists");
        }
        this.db
          .prepare("INSERT INTO page_versions VALUES(?,?,?,?,?,?,?)")
          .run(page.id, page.version + 1, page.title, page.body, page.task, actor, now());
        selection = { id: page.id, version: null };
      } else {
        throw new Error("Unknown document action");
      }
      const pages: DocEntry[] = [];
      for (const row of this.db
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
        if (search && !row.title.toLowerCase().includes(search) && !row.body.toLowerCase().includes(search)) {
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
      let history: DocRevision[] = [];
      let page: DocPage | null = null;
      if (selection) {
        const row = this.db
          .prepare(
            `SELECT p.parent,v.task,v.version,v.title,v.body FROM pages p JOIN page_versions v ON p.id=v.page
             WHERE p.scope=? AND p.id=? AND v.version=coalesce(?,p.version)`,
          )
          .get(scope, selection.id, selection.version) as
          | { parent: number | null; task: string | null; version: number; title: string; body: string }
          | undefined;
        if (!row) throw new Error("Page changed or no longer exists");
        page = {
          id: selection.id,
          parent: row.parent,
          task: row.task,
          version: row.version,
          title: row.title,
          body: row.body,
        };
        history = this.db
          .prepare("SELECT version,updated,author,title FROM page_versions WHERE page=? ORDER BY version DESC")
          .all(selection.id) as DocRevision[];
      }
      this.db.run("COMMIT");
      return { pages, page, history };
    } catch (error) {
      this.db.run("ROLLBACK");
      throw error;
    }
  }
}
