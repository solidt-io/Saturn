import { execFileSync } from "node:child_process";
import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import type { Project, Session, SessionHit, SettleResult } from "@saturn/protocol";
import type { CatalogService } from "./catalog.ts";
import { readConfig, settleRun, wikiPath } from "./config.ts";
import type { SaturnPaths } from "./home.ts";
import { slug } from "./slug.ts";
import { clearTmp } from "./snapshots.ts";

type Emit = (event: string, data: unknown) => void;

const PENDING = "_Summarizing…_";

function iso(ms: number): string {
  return new Date(ms).toISOString();
}

export function settleDir(project: Project, wiki: string | null, data: string): string {
  if (project.wiki) return project.wiki;
  if (wiki) return project.id === "wiki" ? wiki : join(wiki, "projects", slug(project.name));
  return join(data, "settled", slug(project.name));
}

function settleFile(dir: string, session: Session, at: number): string {
  const date = iso(at).slice(0, 10);
  const base = join(dir, "sessions", `${date}-${slug(session.title)}`);
  let file = `${base}.md`;
  let n = 2;
  while (existsSync(file)) {
    file = `${base}-${n}.md`;
    n += 1;
  }
  return file;
}

function yaml(value: string | null): string {
  return value == null ? "null" : JSON.stringify(value);
}

function stripAnsi(text: string): string {
  return text
    .replace(/\x1b\][^\x07\x1b]*(?:\x07|\x1b\\)/g, "")
    .replace(/\x1b\[[0-?]*[ -/]*[@-~]/g, "")
    .replace(/\x1b[@-_]/g, "")
    .replace(/\r/g, "")
    .trim();
}

function summaryPrompt(session: Session, project: Project, transcript: string): string {
  return [
    "You are closing a finished coding session. Read the facts and the end of its terminal transcript below.",
    "Reply with markdown only, using exactly these three headings:",
    "### What was done (2-4 sentences)",
    "### Decisions (bullets, with the reason when it is visible)",
    "### Open threads (bullets: unfinished work, failing tests, questions; or 'None')",
    "Only state what the facts or transcript show. Do not run tools or edit files.",
    "",
    `Session: ${session.title}`,
    `Project: ${project.name}${session.branch ? `, branch ${session.branch}` : ""}`,
    "",
    "## Transcript (tail)",
    "",
    transcript.slice(-10_000),
  ].join("\n");
}

function markdown(session: Session, project: Project, at: number, summary: string, transcript: string): string {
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
  return `${front}\n\n# ${session.title}\n\n## Summary\n\n${summary.trim()}\n\n## Transcript (tail)\n\n\`\`\`text\n${transcript.replaceAll("```", "ˋˋˋ")}\n\`\`\`\n`;
}

function runSummarizer(run: string, prompt: string, shell: string, cwd: string): string {
  const words = run.match(/(?:[^\s"]+|"[^"]*")+/g)?.map((part) => part.replaceAll('"', "")) ?? [];
  if (!words.length) throw new Error("Choose a summary command");
  return execFileSync(shell, ["-lc", 'exec "$@"', "saturn-settle", ...words], {
    cwd,
    encoding: "utf8",
    input: prompt,
    timeout: 300_000,
    env: { ...process.env, SATURN_SETTLE: "1" },
  }).trim();
}

export class SettleService {
  private readonly catalog: CatalogService;
  private readonly paths: SaturnPaths;
  private readonly emit: Emit;
  private readonly transcript: (session: Session) => string;
  private readonly archive: (id: string) => void;

  constructor(
    catalog: CatalogService,
    paths: SaturnPaths,
    emit: Emit,
    transcript: (session: Session) => string,
    archive: (id: string) => void,
  ) {
    this.catalog = catalog;
    this.paths = paths;
    this.emit = emit;
    this.transcript = transcript;
    this.archive = archive;
  }

  supports(method: string): boolean {
    return method === "sessions.settle" || method === "sessions.search";
  }

  async handle(method: string, params: Record<string, unknown>): Promise<unknown> {
    if (method === "sessions.search") return this.search(params);
    return this.settle(params);
  }

  search(params: Record<string, unknown>): SessionHit[] {
    const query = String(params.query ?? "").toLowerCase();
    const limit = Math.min(500, Math.max(1, Number(params.limit ?? 100)));
    const settledOnly = params.settledOnly === true;
    const projectId = typeof params.projectId === "string" ? params.projectId : null;
    return this.catalog
      .allSessions()
      .filter((session) => (projectId ? session.projectId === projectId : true))
      .filter((session) => (settledOnly ? session.settledAt != null : true))
      .map((session) => {
        const body = this.catalog.kv(`settle:${session.id}`) ?? "";
        const hay = `${session.title} ${session.prompt ?? ""} ${body}`.toLowerCase();
        return { session, snippet: body ? body.slice(0, 200) : null, hay };
      })
      .filter((hit) => {
        if (!query) return true;
        return query.split(/\s+/).filter(Boolean).every((token) => hit.hay.includes(token));
      })
      .sort((a, b) => b.session.lastActivity - a.session.lastActivity)
      .slice(0, limit)
      .map(({ session, snippet }) => ({ session, snippet }));
  }

  private async settle(params: Record<string, unknown>): Promise<SettleResult> {
    const session = this.catalog.session(String(params.id ?? ""));
    if (session.archived && session.settledAt != null) {
      throw new Error("This session is already settled. Restore it first.");
    }
    const project = this.catalog.project(session.projectId);
    const config = readConfig(this.paths);
    const dir = settleDir(project, wikiPath(config), this.paths.data);
    const at = Date.now();
    const path = settleFile(dir, session, at);
    const summarizer = settleRun(config);
    if (params.dryRun === true) return { session, path, summarizer };
    let summary = String(params.notes ?? "").trim();
    if (summarizer) {
      if (summary) summary += "\n\n";
      summary += PENDING;
    } else if (!summary) {
      summary =
        "_No summary. Write notes when you settle, or set `[settle] run` in config.toml to have an agent write one._";
    }
    const transcript = stripAnsi(this.transcript(session));
    mkdirSync(dirname(path), { recursive: true });
    writeFileSync(path, markdown(session, project, at, summary, transcript));
    session.archived = true;
    session.settledAt = at;
    session.summaryPath = path;
    session.lastActivity = at;
    this.catalog.saveSession(session);
    this.catalog.setKv(`settle:${session.id}`, readFileSync(path, "utf8").replace(/^---\n[\s\S]*?\n---\n/, ""));
    this.archive(session.id);
    try {
      clearTmp(this.paths.state, session.id);
    } catch {
      // Settling still succeeds if the tmp folder is already gone.
    }
    this.emit("session.changed", session);
    const event = { id: session.id, path, summarized: false, error: null as string | null };
    if (summarizer) {
      const cwd = existsSync(session.cwd) ? session.cwd : dirname(path);
      void Promise.resolve().then(() => {
        try {
          const output = runSummarizer(
            summarizer,
            summaryPrompt(session, project, transcript),
            this.catalog.shellPath(),
            cwd,
          );
          const current = readFileSync(path, "utf8");
          const finished = current.replace(PENDING, output || "_No summary._");
          writeFileSync(path, finished);
          this.catalog.setKv(`settle:${session.id}`, finished.replace(/^---\n[\s\S]*?\n---\n/, ""));
          event.summarized = true;
        } catch (error) {
          event.error = error instanceof Error ? error.message : String(error);
          const current = existsSync(path) ? readFileSync(path, "utf8") : "";
          writeFileSync(path, current.replace(PENDING, `_Summarizer failed: ${event.error}_`));
        }
        this.emit("session.settled", event);
      });
    } else {
      this.emit("session.settled", event);
    }
    return { session: this.catalog.session(session.id), path, summarizer };
  }
}
