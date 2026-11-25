import { describe, expect, it } from "bun:test";
import { mkdtempSync, rmSync, writeFileSync, mkdirSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { display, fillTemplate, splitWords } from "../src/argv.ts";
import { parseConfig } from "../src/config.ts";
import { loadRepoConfig, suggestRepoConfig } from "../src/repo-config.ts";
import { locations, parseJUnit, parseOutput, summarize } from "../src/tests.ts";
import { claudeWindows, codexWindows, spanLabel } from "../src/usage.ts";
import { dueAt } from "../src/wiki.ts";
import { Scrollback } from "../src/pty.ts";

function tempRepo(files: Record<string, string>): string {
  const dir = mkdtempSync(join(tmpdir(), "saturn-test-"));
  for (const [name, body] of Object.entries(files)) {
    mkdirSync(join(dir, name, ".."), { recursive: true });
    writeFileSync(join(dir, name), body);
  }
  return dir;
}

describe("argv", () => {
  it("splits like a shell", () => {
    expect(splitWords(`claude --model "opus 4" -p "it's \\"x\\"" 'a $b' c\\ d ""`)).toEqual(["claude", "--model", "opus 4", "-p", `it's "x"`, "a $b", "c d", ""]);
  });

  it("drops an empty placeholder together with its flag", () => {
    expect(fillTemplate("claude --model {model} {prompt}", { model: "", prompt: "fix it" })).toEqual(["claude", "fix it"]);
    expect(fillTemplate("claude --model {model} {prompt}", { model: "opus", prompt: "fix it" })).toEqual(["claude", "--model", "opus", "fix it"]);
  });

  it("keeps prompts as one argument", () => {
    const argv = fillTemplate("codex {prompt}", { prompt: `say "hi"; rm -rf /` });
    expect(argv).toEqual(["codex", `say "hi"; rm -rf /`]);
    expect(display(argv)).toBe(`codex 'say "hi"; rm -rf /'`);
  });

  it("throws on unclosed quotes", () => {
    expect(() => splitWords(`echo "oops`)).toThrow(/unclosed/);
  });
});

describe("config", () => {
  it("merges agents and wiki settings", () => {
    const c = parseConfig({
      daemon: { port: 9000, name: "box" },
      agents: { claude: { models: ["opus"] }, mine: { run: "mine {prompt}" } },
      disabled_agents: ["gemini"],
      wiki: { path: "/w", sync: { remote: "git@x:y.git", at: "03:30" }, maintainer: { run: "claude -p {prompt}", at: "03:00" } },
    });
    expect(c.port).toBe(9000);
    expect(c.machine).toBe("box");
    expect(c.agents.find((a) => a.name === "claude")?.models).toEqual(["opus"]);
    expect(c.agents.find((a) => a.name === "mine")?.run).toBe("mine {prompt}");
    expect(c.agents.some((a) => a.name === "gemini")).toBe(false);
    expect(c.wiki).toMatchObject({ path: "/w", remote: "git@x:y.git", syncAt: "03:30", maintainer: { run: "claude -p {prompt}", at: "03:00" } });
    expect(c.wiki.maintainer.prompt.length).toBeGreaterThan(20);
  });

  it("has sane defaults", () => {
    const c = parseConfig({});
    expect(c.host).toBe("127.0.0.1");
    expect(c.wiki.path).toBeNull();
    expect(c.agents.map((a) => a.name)).toContain("claude");
  });
});

describe("repo config", () => {
  it("reads saturn.toml and lets saturn.local.toml override", () => {
    const dir = tempRepo({
      "saturn.toml": `setup = ["pnpm i"]\n[commands]\ndev = "pnpm dev"\n[tests.unit]\nrun = "vitest run"\nreport = "junit.xml"\n`,
      "saturn.local.toml": `[commands]\ndev = "pnpm dev --port 4000"\n`,
    });
    const c = loadRepoConfig(dir);
    expect(c.hasConfig).toBe(true);
    expect(c.setup).toEqual(["pnpm i"]);
    writeFileSync(join(dir, "saturn.toml"), `[setup]\nrun = ["a", "b"]\n`);
    expect(loadRepoConfig(dir).setup).toEqual(["a", "b"]);
    expect(c.commands.find((x) => x.name === "dev")?.run).toBe("pnpm dev --port 4000");
    expect(c.tests).toEqual([expect.objectContaining({ name: "unit", run: "vitest run", report: "junit.xml" })]);
    rmSync(dir, { recursive: true });
  });

  it("reports a broken saturn.toml instead of guessing", () => {
    const dir = tempRepo({ "saturn.toml": `[tests.unit\nrun = 1` });
    const c = loadRepoConfig(dir);
    expect(c.errors.length).toBe(1);
    rmSync(dir, { recursive: true });
  });

  it("reads scripts, tests, setup, compose and ports without a saturn.toml", () => {
    const dir = tempRepo({
      "docker-compose.yml": "services:\n  web:\n    ports: ['${WEB_PORT:-8088}:80']\n",
      "docker-compose.override.yml": "services:\n  db:\n    ports: ['${DB_PORT:-3306}:3306']\n",
      "e2e/package-lock.json": "{}",
      "e2e/compose.e2e.yml": "services: {}\n",
      "e2e/package.json": JSON.stringify({
        scripts: {
          test: "playwright test",
          "test:runtime": "npm run -s sanitize && playwright test --grep @admin",
          "test:ui": "playwright test --ui",
          pretest: "echo hi",
          "stack:up": "tsx up.ts",
        },
      }),
      "apps/notes/x": "",
    });
    const c = loadRepoConfig(dir);
    expect(c.hasConfig).toBe(false);
    expect(c.tests.map((t) => [t.name, t.dir, t.run])).toEqual([
      ["e2e/test", "e2e", "npm run test"],
      ["e2e/test:runtime", "e2e", "npm run test:runtime"],
    ]);
    expect(c.tests[0].reporter).toEqual({ args: ["--", "--reporter=list,junit"], env: { PLAYWRIGHT_JUNIT_OUTPUT_FILE: "{report}" } });
    expect(c.tests[1].reporter).toBeNull();
    expect(c.commands.map((x) => x.name)).toEqual(["e2e/test:ui", "e2e/stack:up"]);
    expect(c.setup).toEqual(['(cd "e2e" && npm ci)']);
    expect(c.services).toEqual({ compose: "docker-compose.yml", ports: { DB_PORT: 3306, WEB_PORT: 8088 } });
    expect(suggestRepoConfig(dir)).toMatch(/^# Optional/);
    rmSync(dir, { recursive: true });
  });

  it("follows workspaces and lets saturn.toml override, add and hide", () => {
    const dir = tempRepo({
      "pnpm-lock.yaml": "",
      "pnpm-workspace.yaml": "packages:\n  - 'packages/*'\n",
      "package.json": JSON.stringify({ scripts: { test: "vitest run", build: "tsc -b" } }),
      "packages/api/package.json": JSON.stringify({ scripts: { test: "vitest", "test:e2e": "playwright test", lint: "eslint ." } }),
      "saturn.toml": `hide = ["api/lint"]\n[tests.smoke]\nrun = "pytest -k smoke"\ndir = "py"\n[commands]\nbuild = "make all"\n`,
    });
    const c = loadRepoConfig(dir);
    expect(c.setup).toEqual(["pnpm install --frozen-lockfile"]);
    expect(c.tests.map((t) => t.name)).toEqual(["test", "api/test", "api/test:e2e", "smoke"]);
    expect(c.tests[0].reporter?.args).toEqual(["--", "--reporter=default", "--reporter=junit", "--outputFile.junit={report}"]);
    expect(c.tests[3]).toMatchObject({ dir: "py", source: "saturn.toml", reporter: { args: ["--junitxml={report}"] } });
    expect(c.commands.map((x) => [x.name, x.run])).toEqual([["build", "make all"]]);
    rmSync(dir, { recursive: true });
  });
});

describe("test parsing", () => {
  const dir = tempRepo({ "src/math.ts": "x", "test/math.test.ts": "x" });

  it("finds file:line inside the repo only", () => {
    const text = `at x (file://${dir}/test/math.test.ts:10:5)\n at node_modules/vitest/a.js:3\n ❯ src/math.ts:4\n /etc/passwd.c:1\n ghost.ts:9`;
    expect(locations(text, dir)).toEqual([
      { file: "test/math.test.ts", line: 10, col: 5 },
      { file: "src/math.ts", line: 4, col: null },
    ]);
  });

  it("parses JUnit from vitest and node --test", () => {
    const vitest = `<testsuites><testsuite name="a"><testcase classname="test/math.test.ts" name="ok"/><testcase classname="test/math.test.ts" name="bad"><failure message="expected 1 to be 2">AssertionError\n ❯ test/math.test.ts:7:3</failure></testcase><testcase name="s"><skipped/></testcase></testsuite></testsuites>`;
    expect(parseJUnit(vitest, dir)).toEqual({
      passed: 1,
      failed: 1,
      skipped: 1,
      failures: [{ name: "test/math.test.ts › bad", file: "test/math.test.ts", line: 7, col: 3, message: "expected 1 to be 2\nAssertionError" }],
    });
    const node = `<testsuites><testcase name="pct" classname="test" file="${dir}/test/math.test.ts" failure="x"><failure type="testCodeFailure" message="Expected equal:&#10;&#10;1 !== 2">at (file://${dir}/test/math.test.ts:10:10)</failure></testcase><testcase name="ok" classname="test"/></testsuites>`;
    const r = parseJUnit(node, dir);
    expect(r).toMatchObject({ passed: 1, failed: 1 });
    expect(r.failures[0]).toMatchObject({ file: "test/math.test.ts", line: 10, message: "Expected equal:\n1 !== 2" });
  });

  it("reads summaries from plain output", () => {
    expect(parseOutput("test result: FAILED. 3 passed; 1 failed; 0 ignored", dir)).toMatchObject({ passed: 3, failed: 1 });
    expect(parseOutput(" Tests  2 failed | 5 passed (7)", dir)).toMatchObject({ passed: 5, failed: 2 });
    expect(parseOutput("Tests:       1 failed, 4 passed, 5 total", dir)).toMatchObject({ passed: 4, failed: 1 });
    expect(parseOutput("==== 2 failed, 8 passed in 0.12s ====", dir)).toMatchObject({ passed: 8, failed: 2 });
  });

  it("never reports a failing exit as green", () => {
    const r = summarize("garbage", 0, dir, null, Date.now());
    expect(r.failures).toEqual([]);
  });
});

describe("usage", () => {
  it("labels windows", () => {
    expect(spanLabel(18000)).toBe("5h");
    expect(spanLabel(604800)).toBe("week");
    expect(spanLabel(2 * 86400)).toBe("2d");
  });

  it("reads Claude windows", () => {
    const w = claudeWindows({
      five_hour: { utilization: 12.5, resets_at: "2026-11-25T03:00:00Z" },
      seven_day: { utilization: 40, resets_at: null },
      seven_day_opus: null,
    });
    expect(w).toEqual([
      { label: "5h", used: 12.5, resetsAt: Date.parse("2026-11-25T03:00:00Z") },
      { label: "week", used: 40, resetsAt: null },
    ]);
  });

  it("reads Codex windows", () => {
    const w = codexWindows({
      rate_limit: {
        primary_window: { used_percent: 3, limit_window_seconds: 18000, reset_at: 1_800_000_000 },
        secondary_window: { used_percent: 20, limit_window_seconds: 604800 },
      },
    });
    expect(w).toEqual([
      { label: "5h", used: 3, resetsAt: 1_800_000_000_000 },
      { label: "week", used: 20, resetsAt: null },
    ]);
  });
});

describe("wiki schedule", () => {
  const at = (h: number, m = 0) => new Date(2026, 10, 24, h, m);

  it("runs once after the slot and catches up within 12h", () => {
    expect(dueAt("03:00", null, at(2, 59))).toBe(false);
    expect(dueAt("03:00", null, at(3, 0))).toBe(true);
    expect(dueAt("03:00", at(3, 0).getTime(), at(3, 30))).toBe(false);
    expect(dueAt("03:00", at(2, 0).getTime() - 86400_000, at(14, 0))).toBe(true);
    expect(dueAt("03:00", null, at(15, 1))).toBe(false);
  });

  it("handles a slot from yesterday", () => {
    expect(dueAt("23:00", null, at(1, 0))).toBe(true);
    expect(dueAt("bad", null, at(3, 0))).toBe(false);
    expect(dueAt(null, null, at(3, 0))).toBe(false);
  });
});

describe("scrollback", () => {
  it("keeps the tail and cuts at a line break", () => {
    const s = new Scrollback(100);
    for (let i = 0; i < 50; i++) s.push(`line ${i}\n`);
    const t = s.text();
    expect(t.length).toBeLessThanOrEqual(125);
    expect(t.endsWith("line 49\n")).toBe(true);
    expect(t.startsWith("line ")).toBe(true);
  });
});
