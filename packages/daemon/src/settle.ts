import { spawn } from "node:child_process";
import { existsSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import type { Project, Session, TestRun } from "@saturn/protocol";
import { display, fillTemplate } from "./argv.ts";
import { isRepo, tryGit } from "./git.ts";

export const PENDING = "_Summarizing…_";
const TRANSCRIPT_CHARS = 12_000;

export function stripAnsi(text: string): string {
  const plain = text
    .replace(/\x1b\][^\x07\x1b]*(?:\x07|\x1b\\)/g, "")
    .replace(/\x1b\[[0-?]*[ -/]*[@-~]/g, "")
    .replace(/\x1b[@-_]/g, "");
  const lines = plain.split("\n").map((raw) => {
    let line = raw.endsWith("\r") ? raw.slice(0, -1) : raw;
    const cr = line.lastIndexOf("\r");
    if (cr >= 0) line = line.slice(cr + 1);
    let out = "";
    for (const ch of line) {
      if (ch === "\b") out = out.slice(0, -1);
      else if (ch >= " " || ch === "\t") out += ch;
    }
    return out.trimEnd();
  });
  return lines.join("\n").replace(/\n{3,}/g, "\n\n").trim();
}

export function tail(text: string, max = TRANSCRIPT_CHARS): string {
  if (text.length <= max) return text;
  const cut = text.slice(text.length - max);
  const nl = cut.indexOf("\n");
  return nl >= 0 && nl < 400 ? cut.slice(nl + 1) : cut;
}

export function slug(text: string, max = 48): string {
  const s = text
    .normalize("NFKD")
    .replace(/[̀-ͯ]/g, "")
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, "-")
    .replace(/^-+|-+$/g, "");
  return s.slice(0, max).replace(/-+$/, "") || "session";
}

export function settleDir(project: Project, wiki: string | null, data: string): string {
  if (project.wiki) return project.wiki;
  if (wiki && project.id === "wiki") return wiki;
  if (wiki) return join(wiki, "projects", slug(project.name));
  return join(data, "settled", slug(project.name));
}

export function settleFile(dir: string, s: Session, at: number): string {
  if (s.summaryPath && s.summaryPath.startsWith(dir + "/")) return s.summaryPath;
  const date = new Date(at).toISOString().slice(0, 10);
  const base = join(dir, "sessions", `${date}-${slug(s.title)}`);
  let file = `${base}.md`;
  for (let i = 2; existsSync(file); i++) file = `${base}-${i}.md`;
  return file;
}

export interface GitFacts {
  commits: string[];
  status: string[];
  diffstat: string | null;
}

export function gitFacts(cwd: string, since: number): GitFacts | null {
  if (!existsSync(cwd) || !isRepo(cwd)) return null;
  const log = tryGit(cwd, ["log", `--since=@${Math.floor(since / 1000)}`, "--format=%h %s", "-n", "50"]);
  const status = tryGit(cwd, ["status", "--short"]);
  const stat = tryGit(cwd, ["diff", "--stat", "HEAD"]);
  return {
    commits: log ? log.split("\n").filter(Boolean) : [],
    status: status ? status.split("\n").filter(Boolean).slice(0, 50) : [],
    diffstat: stat ? (stat.split("\n").pop() ?? null) : null,
  };
}

export interface SettleFacts {
  session: Session;
  project: Project;
  settledAt: number;
  runs: TestRun[];
  git: GitFacts | null;
  transcript: string;
  summary: string;
}

function latestRuns(runs: TestRun[]): TestRun[] {
  const seen = new Set<string>();
  const out: TestRun[] = [];
  for (const r of [...runs].sort((a, b) => b.startedAt - a.startedAt)) {
    if (seen.has(r.name) || r.status === "running") continue;
    seen.add(r.name);
    out.push(r);
  }
  return out;
}

function yaml(v: string | null): string {
  return v === null ? "null" : JSON.stringify(v);
}

export function factsBlock(f: SettleFacts): string {
  const s = f.session;
  const out: string[] = [];
  if (s.prompt) out.push("## Prompt", "", s.prompt.trim(), "");
  if (f.git && (f.git.commits.length || f.git.status.length)) {
    out.push("## Changes", "");
    for (const c of f.git.commits) out.push(`- ${c}`);
    if (f.git.status.length) {
      if (f.git.commits.length) out.push("");
      out.push("Uncommitted:", "", "```", ...f.git.status, "```");
    }
    if (f.git.diffstat) out.push("", f.git.diffstat.trim());
    out.push("");
  }
  const runs = latestRuns(f.runs);
  if (runs.length) {
    out.push("## Tests", "");
    for (const r of runs) {
      out.push(`- **${r.name}** ${r.status}: ${r.passed} passed, ${r.failed} failed (\`${r.command}\`)`);
      for (const x of r.failures.slice(0, 10)) out.push(`  - ${x.file ? `${x.file}:${x.line ?? 1} ` : ""}${x.name}${x.message ? ` — ${x.message.split("\n")[0]}` : ""}`);
    }
    out.push("");
  }
  return out.join("\n");
}

export function settleMarkdown(f: SettleFacts): string {
  const s = f.session;
  const front = [
    "---",
    `session: ${s.id}`,
    `project: ${yaml(f.project.name)}`,
    `repo: ${yaml(s.repo)}`,
    `branch: ${yaml(s.branch)}`,
    `kind: ${s.kind}`,
    `agent: ${yaml([s.agent, s.model].filter(Boolean).join(" ") || null)}`,
    `started: ${new Date(s.createdAt).toISOString()}`,
    `settled: ${new Date(f.settledAt).toISOString()}`,
    "---",
  ];
  const body = [
    `# ${s.title}`,
    "",
    "## Summary",
    "",
    f.summary.trim(),
    "",
    factsBlock(f),
    "## Transcript (tail)",
    "",
    "```text",
    tail(f.transcript).replace(/```/g, "ˋˋˋ"),
    "```",
    "",
  ];
  return [...front, "", ...body].join("\n");
}

export function summaryPrompt(f: SettleFacts): string {
  return [
    "You are closing a finished coding session. Read the facts and the end of its terminal transcript below.",
    "Reply with markdown only, using exactly these three headings:",
    "### What was done (2-4 sentences)",
    "### Decisions (bullets, with the reason when it is visible)",
    "### Open threads (bullets: unfinished work, failing tests, questions; or 'None')",
    "Only state what the facts or transcript show. Do not run tools or edit files.",
    "",
    `Session: ${f.session.title}`,
    `Project: ${f.project.name}${f.session.branch ? `, branch ${f.session.branch}` : ""}`,
    "",
    factsBlock(f),
    "## Transcript (tail)",
    "",
    tail(f.transcript, 10_000),
  ].join("\n");
}

export function searchBody(md: string): string {
  return md.replace(/^---\n[\s\S]*?\n---\n/, "");
}

export function fillSummary(file: string, summary: string): void {
  const text = readFileSync(file, "utf8");
  if (!text.includes(PENDING)) return;
  writeFileSync(file, text.replace(PENDING, () => summary.trim()));
}

export function runSummarizer(template: string, prompt: string, shell: string, cwd: string, timeoutMs = 300_000): Promise<string> {
  const usesArg = template.includes("{prompt}");
  const argv = fillTemplate(template, { prompt: usesArg ? prompt : "" });
  return new Promise((resolve, reject) => {
    const child = spawn(shell, ["-lc", display(argv)], { cwd, stdio: ["pipe", "pipe", "pipe"], env: { ...process.env, SATURN_SETTLE: "1" } });
    let out = "";
    let err = "";
    const timer = setTimeout(() => {
      child.kill("SIGTERM");
      reject(new Error(`summarizer timed out after ${Math.round(timeoutMs / 1000)}s`));
    }, timeoutMs);
    child.stdout.on("data", (d: Buffer) => (out += d.toString()));
    child.stderr.on("data", (d: Buffer) => (err += d.toString()));
    child.on("error", (e) => {
      clearTimeout(timer);
      reject(e);
    });
    child.on("close", (code) => {
      clearTimeout(timer);
      const text = stripAnsi(out).trim();
      if (code === 0 && text) resolve(text);
      else reject(new Error((stripAnsi(err).trim().split("\n").pop() || `summarizer exited ${code}`).slice(0, 300)));
    });
    child.stdin.end(usesArg ? "" : prompt);
  });
}
