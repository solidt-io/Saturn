import { describe, expect, it } from "bun:test";
import { mkdirSync, mkdtempSync, readFileSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import type { Project, Session } from "@saturn/protocol";
import { MARK_CLOSE, MARK_OPEN } from "@saturn/protocol";
import { Store, ftsQuery } from "../src/db.ts";
import { fillSummary, PENDING, runSummarizer, settleDir, settleFile, settleMarkdown, slug, stripAnsi } from "../src/settle.ts";

const project: Project = { id: "p1", name: "My App", repos: [{ name: "app", path: "/x/app" }], wiki: null, createdAt: 0 };

function session(over: Partial<Session> = {}): Session {
  return {
    id: "s1",
    projectId: "p1",
    repo: "app",
    branch: "feat/rate-limit",
    cwd: "/x/app",
    kind: "agent",
    agent: "claude",
    model: "opus",
    command: ["sh"],
    title: "Add rate limiting to the API",
    titleLocked: false,
    status: "idle",
    exitCode: null,
    archived: false,
    createdAt: Date.UTC(2026, 10, 24, 9),
    lastActivity: Date.UTC(2026, 10, 24, 10),
    prompt: "Add a token bucket rate limiter to /api",
    settledAt: null,
    summaryPath: null,
    view: "terminal",
    driver: "claude",
    ref: null,
    access: "ask",
    parentId: null,
    modelLabel: null,
    ...over,
  };
}

describe("settle", () => {
  it("strips terminal escapes and carriage-return redraws", () => {
    const raw = "\x1b[1;32mok\x1b[0m done\r\n\x1b]0;title\x07progress 10%\rprogress 100%\r\nab\bc\r\n\r\n\r\n\r\nend";
    expect(stripAnsi(raw)).toBe("ok done\nprogress 100%\nac\n\nend");
  });

  it("slugs titles for file names", () => {
    expect(slug("Fix the flaky løgin test!")).toBe("fix-the-flaky-l-gin-test");
    expect(slug("Ærø café")).toBe("r-cafe");
    expect(slug("???")).toBe("session");
  });

  it("puts summaries in the project's wiki folder", () => {
    expect(settleDir(project, "/w", "/d")).toBe("/w/projects/my-app");
    expect(settleDir({ ...project, wiki: "/notes/app" }, "/w", "/d")).toBe("/notes/app");
    expect(settleDir(project, null, "/d")).toBe("/d/settled/my-app");
    expect(settleDir({ ...project, id: "wiki" }, "/w", "/d")).toBe("/w");
  });

  it("does not overwrite another session's file", () => {
    const dir = mkdtempSync(join(tmpdir(), "saturn-settle-"));
    const at = Date.UTC(2026, 10, 24, 12);
    const first = settleFile(dir, session(), at);
    expect(first).toBe(join(dir, "sessions", "2026-11-24-add-rate-limiting-to-the-api.md"));
    writeFileSync(join(dir, "x"), "");
    mkdirSync(join(dir, "sessions"), { recursive: true });
    writeFileSync(first, "taken");
    expect(settleFile(dir, session({ id: "s2" }), at)).toBe(join(dir, "sessions", "2026-11-24-add-rate-limiting-to-the-api-2.md"));
    expect(settleFile(dir, session({ summaryPath: first }), at)).toBe(first);
  });

  it("writes facts, tests and the transcript tail", () => {
    const md = settleMarkdown({
      session: session(),
      project,
      settledAt: Date.UTC(2026, 10, 24, 12),
      runs: [
        {
          id: "r1", sessionId: "s1", name: "unit", command: "pnpm test", cwd: "/x/app", status: "failed",
          startedAt: 2, endedAt: 3, passed: 4, failed: 1, skipped: 0, output: "",
          failures: [{ name: "limits", file: "src/limit.ts", line: 12, col: null, message: "expected 429\nmore" }],
        },
        { id: "r0", sessionId: "s1", name: "unit", command: "pnpm test", cwd: "/x/app", status: "passed", startedAt: 1, endedAt: 2, passed: 5, failed: 0, skipped: 0, output: "", failures: [] },
      ],
      git: { commits: ["abc123 add limiter"], status: [" M src/limit.ts"], diffstat: " 1 file changed, 10 insertions(+)" },
      transcript: "line with ``` fence",
      summary: PENDING,
    });
    expect(md).toContain('branch: "feat/rate-limit"');
    expect(md).toContain("# Add rate limiting to the API");
    expect(md).toContain("## Prompt\n\nAdd a token bucket rate limiter to /api");
    expect(md).toContain("- abc123 add limiter");
    expect(md).toContain("- **unit** failed: 4 passed, 1 failed (`pnpm test`)");
    expect(md).toContain("  - src/limit.ts:12 limits — expected 429");
    expect(md.match(/\*\*unit\*\*/g)).toHaveLength(1);
    expect(md).toContain("line with ˋˋˋ fence");
    const f = join(mkdtempSync(join(tmpdir(), "saturn-settle-")), "a.md");
    writeFileSync(f, md);
    fillSummary(f, "### What was done\nAdded $& a limiter.");
    expect(readFileSync(f, "utf8")).toContain("## Summary\n\n### What was done\nAdded $& a limiter.");
  });

  it("feeds the prompt on stdin unless the template has {prompt}", async () => {
    const cwd = tmpdir();
    await expect(runSummarizer("head -c 5", "hello world", "/bin/sh", cwd)).resolves.toBe("hello");
    await expect(runSummarizer("echo got {prompt}", "a 'b'", "/bin/sh", cwd)).resolves.toBe("got a 'b'");
    await expect(runSummarizer("sh -c 'echo nope >&2; exit 3'", "x", "/bin/sh", cwd)).rejects.toThrow("nope");
  });
});

describe("session search", () => {
  it("builds safe prefix queries", () => {
    expect(ftsQuery(`rate "limit" OR x*`)).toBe(`"rate"* "limit"* "OR"* "x"*`);
    expect(ftsQuery("  -- ")).toBeNull();
    expect(ftsQuery("løgin")).toBe(`"løgin"*`);
  });

  it("finds sessions by title, prompt and settled summary", () => {
    const db = new Store(join(mkdtempSync(join(tmpdir(), "saturn-db-")), "s.db"));
    const a = session();
    const b = session({ id: "s2", title: "Fix flaky login test", prompt: null, projectId: "p2", lastActivity: 5 });
    db.saveSession(a);
    db.saveSession(b);
    db.index(a);
    db.index(b);
    expect(db.search("rate lim", null, 10).map((h) => h.session.id)).toEqual(["s1"]);
    expect(db.search("token bucket", null, 10)[0].snippet).toContain(`${MARK_OPEN}token${MARK_CLOSE}`);
    db.index(b, "## Summary\nThe redis connection pool was exhausted");
    expect(db.search("redis", null, 10).map((h) => h.session.id)).toEqual(["s2"]);
    expect(db.search("redis", "p1", 10)).toEqual([]);
    db.index({ ...b, title: "Renamed" });
    expect(db.search("renamed", null, 10).map((h) => h.session.id)).toEqual(["s2"]);
    expect(db.search("redis", null, 10).map((h) => h.session.id)).toEqual(["s2"]);
    expect(db.search("", null, 10).map((h) => h.session.id)).toEqual(["s1", "s2"]);
    db.close();
  });
});
