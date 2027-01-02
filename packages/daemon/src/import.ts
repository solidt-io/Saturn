import { Database } from "bun:sqlite";
import {
  existsSync,
  mkdirSync,
  readFileSync,
  writeFileSync,
} from "node:fs";
import { homedir } from "node:os";
import { basename, join } from "node:path";
import type {
  Access,
  ChatDriver,
  ChatItem,
  Effort,
  ImportResult,
  ImportedThread,
  Project,
  Session,
} from "@saturn/protocol";
import type { CatalogService } from "./catalog.ts";
import { tryGit } from "./git.ts";
import type { SaturnPaths } from "./home.ts";
import { ImageStore } from "./images.ts";
import { slug } from "./slug.ts";
import { claudeTranscript } from "./drivers/claude.ts";
import { codexHome, codexRollout } from "./drivers/detect.ts";

type Thread = {
  title: string;
  agent: string;
  driver: ChatDriver | null;
  ref: string | null;
  model: string | null;
  effort: Effort | null;
  access: Access;
  branch: string | null;
  worktree: string | null;
  settledAt: number | null;
  createdAt: number;
  updatedAt: number;
  items: ChatItem[];
};

const EFFORTS = new Set<Effort>([
  "low",
  "medium",
  "high",
  "xhigh",
  "max",
  "ultra",
  "persistent",
]);

function newId(): string {
  return Buffer.from(crypto.getRandomValues(new Uint8Array(8))).toString(
    "base64url",
  );
}

function safeId(id: string): boolean {
  return (
    !!id &&
    id.length <= 192 &&
    id !== "." &&
    id !== ".." &&
    !id.includes("/") &&
    !id.includes("\\") &&
    !id.includes(":") &&
    ![...id].some((char) => char.charCodeAt(0) < 32)
  );
}

function text(value: unknown): string | null {
  return typeof value === "string" && value ? value : null;
}

function ms(value: unknown): number | null {
  if (typeof value !== "string" || !value) return null;
  const at = Date.parse(value);
  return Number.isFinite(at) ? at : null;
}

function titleFrom(value: string, max: number): string {
  const line =
    value
      .split("\n")
      .map((part) => part.trim())
      .find(Boolean) ?? "";
  if ([...line].length > max) {
    return `${[...line].slice(0, max - 1).join("").trimEnd()}…`;
  }
  return line;
}

function agentCommand(paths: SaturnPaths, agent: string, model: string | null, prompt: string): string[] {
  const path = join(paths.config, "config.toml");
  const config = existsSync(path) ? readFileSync(path, "utf8") : "";
  const block =
    config.split(/\n(?=\[)/).find((part) => part.startsWith(`[agents.${agent}]`)) ?? "";
  const run = /^\s*run\s*=\s*"([^"]*)"/m.exec(block)?.[1] ?? "";
  const withModel = run.replaceAll("{model}", model ?? "");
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

function currentBranch(cwd: string): string | null {
  return tryGit(cwd, ["symbolic-ref", "--quiet", "--short", "HEAD"]);
}

function mediaType(bytes: Buffer, name: string): string | null {
  if (bytes.length >= 8 && bytes[0] === 0x89 && bytes[1] === 0x50) return "image/png";
  if (bytes.length >= 3 && bytes[0] === 0xff && bytes[1] === 0xd8) return "image/jpeg";
  if (bytes.length >= 6 && bytes.subarray(0, 3).toString() === "GIF") return "image/gif";
  if (
    bytes.length >= 12 &&
    bytes.subarray(0, 4).toString() === "RIFF" &&
    bytes.subarray(8, 12).toString() === "WEBP"
  ) {
    return "image/webp";
  }
  const ext = name.slice(name.lastIndexOf(".") + 1).toLowerCase();
  if (ext === "png") return "image/png";
  if (ext === "jpg" || ext === "jpeg") return "image/jpeg";
  if (ext === "gif") return "image/gif";
  if (ext === "webp") return "image/webp";
  return null;
}

function attached(
  attachment: Record<string, unknown>,
  dir: string,
  store: ImageStore | null,
): string | null {
  if (!store || attachment.type !== "image") return null;
  const id = typeof attachment.id === "string" ? attachment.id : "";
  if (!safeId(id)) return null;
  for (const ext of ["png", "jpg", "jpeg", "gif", "webp"]) {
    const path = join(dir, `${id}.${ext}`);
    if (!existsSync(path)) continue;
    try {
      const bytes = readFileSync(path);
      const type = mediaType(bytes, path);
      if (!type) continue;
      return store.put(type, bytes).id;
    } catch {
      continue;
    }
  }
  return null;
}

function item(
  message: Record<string, unknown>,
  dir: string,
  store: ImageStore | null,
): ChatItem | null {
  const id = typeof message.id === "string" ? message.id : "";
  const role = message.role;
  if (!id || (role !== "user" && role !== "assistant")) return null;
  const parts: string[] = [];
  if (typeof message.text === "string" && message.text) parts.push(message.text);
  const images: string[] = [];
  const attachments = Array.isArray(message.attachments) ? message.attachments : [];
  for (const raw of attachments) {
    const attachment = raw as Record<string, unknown>;
    if (role === "user") {
      const stored = attached(attachment, dir, store);
      if (stored) {
        images.push(stored);
        continue;
      }
    }
    parts.push(`[attached: ${typeof attachment.name === "string" ? attachment.name : "file"}]`);
  }
  const body = parts.join("\n\n");
  if (!body.trim() && !images.length) return null;
  if (role === "user") {
    return {
      kind: "user",
      id,
      text: body,
      ...(images.length ? { images } : {}),
    };
  }
  return { kind: "assistant", id, text: body };
}

function conversation(items: ChatItem[], agent: string): string {
  return items
    .map((entry) => {
      if (entry.kind === "user") return `### You\n\n${entry.text}`;
      if (entry.kind === "assistant") return `### ${agent}\n\n${entry.text}`;
      return "";
    })
    .filter(Boolean)
    .join("\n\n");
}

function importedMarkdown(
  session: Session,
  project: Project,
  at: number,
  talk: string,
): string {
  const iso = (value: number) => new Date(value).toISOString();
  const yaml = (value: string | null) => (value == null ? "null" : JSON.stringify(value));
  const agent = [session.agent, session.model].filter(Boolean).join(" ");
  const front = [
    "---",
    `session: ${session.id}`,
    `project: ${yaml(project.name)}`,
    `repo: ${yaml(session.repo)}`,
    `branch: ${yaml(session.branch)}`,
    `kind: ${session.kind}`,
    `agent: ${yaml(agent || null)}`,
    `started: ${iso(session.createdAt)}`,
    `settled: ${iso(at)}`,
    "---",
  ].join("\n");
  return `${front}\n\n# ${session.title}\n\n## Conversation\n\n${talk}\n`;
}

function parsePayload(raw: unknown): Record<string, unknown> {
  if (typeof raw !== "string") return {};
  try {
    const value = JSON.parse(raw) as unknown;
    return value && typeof value === "object" ? (value as Record<string, unknown>) : {};
  } catch {
    return {};
  }
}

/** Brings T3 Code threads over as Saturn sessions. T3's own database is only read. */
export class ImportService {
  private readonly catalog: CatalogService;
  private readonly paths: SaturnPaths;
  private readonly images: ImageStore;

  constructor(catalog: CatalogService, paths: SaturnPaths) {
    this.catalog = catalog;
    this.paths = paths;
    this.images = new ImageStore(join(paths.data, "images"));
  }

  supports(method: string): boolean {
    return method === "import.t3";
  }

  handle(params: Record<string, unknown>): ImportResult {
    const file =
      typeof params.path === "string" && params.path
        ? params.path
        : join(homedir(), ".t3/userdata/statev2.sqlite");
    return this.importT3(file, params.dryRun === true);
  }

  private open(file: string): Database {
    if (!existsSync(file)) throw new Error(`cannot open ${file}`);
    try {
      const db = new Database(file, { readonly: true });
      db.run("pragma query_only = on");
      return db;
    } catch (error) {
      throw new Error(
        `cannot open ${file}${error instanceof Error ? `: ${error.message}` : ""}`,
      );
    }
  }

  private importT3(file: string, dryRun: boolean): ImportResult {
    const db = this.open(file);
    const out: ImportResult = {
      dryRun,
      source: file,
      projects: [],
      threads: [],
      existing: 0,
    };
    try {
      this.read(db, file, dryRun, out);
    } catch (error) {
      db.close();
      throw new Error(
        `${file} is not a T3 Code database this version can read${
          error instanceof Error ? `: ${error.message}` : ""
        }`,
      );
    }
    db.close();
    return out;
  }

  private read(
    db: Database,
    file: string,
    dryRun: boolean,
    out: ImportResult,
  ): void {
    const dir = join(file, "..", "attachments");
    const projects = new Map<string, { name: string; root: string }>();
    for (const row of db
      .prepare("select project_id, title, workspace_root from projection_projects")
      .all() as Array<{ project_id: string; title: string; workspace_root: string }>) {
      projects.set(row.project_id, { name: row.title, root: row.workspace_root });
    }
    const known = this.catalog.allProjects();
    const seen = new Set<string>();
    const rows = db
      .prepare(
        "select payload_json from orchestration_v2_projection_threads order by created_at",
      )
      .all() as Array<{ payload_json: string }>;
    for (const row of rows) {
      const raw = parsePayload(row.payload_json);
      if (raw.deletedAt != null) continue;
      const lineage = (raw.lineage ?? {}) as Record<string, unknown>;
      if (lineage.relationshipToParent === "subagent") continue;
      const tid = typeof raw.id === "string" && safeId(raw.id) ? raw.id : "";
      const pid = typeof raw.projectId === "string" ? raw.projectId : "";
      const projectInfo = projects.get(pid);
      if (!tid || !projectInfo) continue;
      const sid = `t3-${tid}`;
      let exists = false;
      try {
        this.catalog.session(sid);
        exists = true;
      } catch {
        exists = false;
      }
      if (seen.has(sid) || exists) {
        out.existing += 1;
        continue;
      }
      const thread = this.thread(db, raw, dir, dryRun ? null : this.images);
      if (!thread) continue;
      seen.add(sid);
      let project = known.find((item) =>
        item.repos.some((repo) => repo.path === projectInfo.root),
      );
      if (!project) {
        project = {
          id: newId(),
          name: projectInfo.name,
          repos: [{ name: basename(projectInfo.root), path: projectInfo.root }],
          wiki: null,
          createdAt: Date.now(),
          hidden: [],
        };
        out.projects.push(project);
        known.push(project);
        if (!dryRun) this.catalog.saveProject(project);
      }
      const imported: ImportedThread = {
        id: sid,
        title: thread.title,
        project: project.name,
        agent: thread.agent,
        settled: thread.settledAt != null,
        resumes: thread.ref != null,
      };
      out.threads.push(imported);
      if (!dryRun) this.stage(sid, project, projectInfo.root, thread);
    }
  }

  private thread(
    db: Database,
    raw: Record<string, unknown>,
    dir: string,
    store: ImageStore | null,
  ): Thread | null {
    const providerId =
      typeof raw.activeProviderThreadId === "string" ? raw.activeProviderThreadId : "";
    const provider = db
      .prepare(
        "select payload_json from orchestration_v2_projection_provider_threads where provider_thread_id = ? limit 1",
      )
      .get(providerId) as { payload_json: string } | undefined;
    const run = parsePayload(provider?.payload_json);
    const selection = (raw.modelSelection ?? {}) as Record<string, unknown>;
    const instance = text(selection.instanceId) ?? "";
    const name = text(run.driver) ?? instance;
    const agent =
      name === "claudeAgent" ? "claude" : name === "codex" ? "codex" : instance.replace(/^acpRegistry_/, "");
    const driver: ChatDriver | null =
      name === "claudeAgent" ? "claude" : name === "codex" ? "codex" : null;
    const native = (run.nativeThreadRef ?? {}) as Record<string, unknown>;
    const nativeId = text(native.nativeId);
    const ref =
      nativeId && safeId(nativeId) && !nativeId.startsWith("-")
        ? (driver === "claude" && claudeTranscript(nativeId)) ||
          (driver === "codex" && codexRollout(nativeId, codexHome()))
          ? nativeId
          : null
        : null;
    const options = Array.isArray(selection.options) ? selection.options : [];
    let effort: Effort | null = null;
    for (const option of options) {
      const item = option as { id?: string; value?: string };
      if (item.id !== "effort" && item.id !== "reasoningEffort") continue;
      if (item.value && EFFORTS.has(item.value as Effort)) effort = item.value as Effort;
    }
    const items: ChatItem[] = [];
    const seen = new Set<string>();
    const messages = db
      .prepare(
        "select payload_json from orchestration_v2_projection_messages where thread_id = ? order by created_at, rowid",
      )
      .all(typeof raw.id === "string" ? raw.id : "") as Array<{ payload_json: string }>;
    for (const row of messages) {
      const message = parsePayload(row.payload_json);
      const mid = typeof message.id === "string" ? message.id : "";
      if (!mid || seen.has(mid)) continue;
      const parsed = item(message, dir, store);
      if (!parsed) continue;
      seen.add(mid);
      items.push(parsed);
    }
    if (!items.length && !ref) return null;
    const createdAt = ms(raw.createdAt) ?? Date.now();
    const updatedAt = ms(raw.updatedAt) ?? createdAt;
    const reopened = raw.settledOverride === "active" || raw.unsettledAt != null;
    const settledAt =
      ms(raw.archivedAt) ??
      (raw.settledOverride === "settled" || (!reopened && raw.settledAt != null)
        ? (ms(raw.settledAt) ?? updatedAt)
        : null);
    const runtime = typeof raw.runtimeMode === "string" ? raw.runtimeMode : "";
    return {
      title: text(raw.title) ?? "Untitled",
      agent,
      driver,
      ref,
      model: text(selection.model),
      effort,
      access: runtime === "full-access" ? "full" : runtime.startsWith("auto") ? "auto" : "ask",
      branch: text(raw.branch),
      worktree: text(raw.worktreePath),
      settledAt,
      createdAt,
      updatedAt,
      items,
    };
  }

  private stage(sid: string, project: Project, root: string, thread: Thread): void {
    const worktree = thread.worktree && existsSync(thread.worktree) ? thread.worktree : null;
    const cwd = worktree ?? root;
    const branch =
      thread.settledAt != null ? thread.branch : (currentBranch(cwd) ?? thread.branch);
    const prompt = thread.items.find((entry) => entry.kind === "user")?.text ?? null;
    const repo =
      project.repos.find((item) => item.path === root)?.name ?? project.repos[0]?.name ?? "";
    const session: Session = {
      id: sid,
      projectId: project.id,
      repo,
      branch,
      cwd,
      kind: "agent",
      agent: thread.agent,
      model: thread.model,
      effort: thread.effort,
      modelLabel: null,
      command: agentCommand(this.paths, thread.agent, thread.model, prompt ?? ""),
      title: titleFrom(thread.title, 200),
      titleLocked: true,
      status: "idle",
      exitCode: null,
      archived: thread.settledAt != null,
      createdAt: thread.createdAt,
      lastActivity: thread.updatedAt,
      prompt,
      settledAt: thread.settledAt,
      summaryPath: null,
      view: "chat",
      driver: thread.driver,
      ref: thread.ref,
      refs: {},
      access: thread.access,
      parentId: null,
    };
    const talk = conversation(thread.items, thread.agent);
    const id = sid.slice(3);
    const relative = join("imported", "t3", `${slug(session.title)}-${id}.md`);
    const path = join(this.paths.data, relative);
    mkdirSync(join(this.paths.data, "imported", "t3"), { recursive: true });
    const at = session.settledAt ?? session.lastActivity;
    const markdown = importedMarkdown(session, project, at, talk);
    writeFileSync(path, markdown);
    if (!thread.ref) {
      this.catalog.setKv(`chat-items:${sid}`, JSON.stringify(thread.items));
      this.catalog.setKv(`carry:${sid}`, path);
    }
    if (session.settledAt != null) {
      session.summaryPath = path;
      this.catalog.setKv(`settle:${sid}`, markdown.replace(/^---\n[\s\S]*?\n---\n/, ""));
    }
    this.catalog.saveSession(session);
  }
}
