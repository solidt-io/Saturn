import { describe, expect, it } from "bun:test";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import {
  composePorts,
  loadRepoConfig,
  reporterFor,
  suggestRepoConfig,
} from "../src/repo_config.ts";

function tempRepo(files: Record<string, string>): string {
  const dir = mkdtempSync(join(tmpdir(), "saturn-repo-"));
  for (const [name, body] of Object.entries(files)) {
    const path = join(dir, name);
    mkdirSync(join(path, ".."), { recursive: true });
    writeFileSync(path, body);
  }
  return dir;
}

describe("repo config", () => {
  it("reads saturn.toml and lets saturn.local.toml override", () => {
    const dir = tempRepo({
      "saturn.toml":
        'setup = ["pnpm i"]\n[commands]\ndev = "pnpm dev"\n[tests.unit]\nrun = "vitest run"\nreport = "junit.xml"\n',
      "saturn.local.toml": '[commands]\ndev = "pnpm dev --port 4000"\n',
    });
    try {
      const cfg = loadRepoConfig(dir);
      expect(cfg.hasConfig).toBe(true);
      expect(cfg.setup).toEqual(["pnpm i"]);
      expect(cfg.commands.find((item) => item.name === "dev")).toMatchObject({
        run: "pnpm dev --port 4000",
        source: "saturn.local.toml",
      });
      expect(cfg.tests).toHaveLength(1);
      expect(cfg.tests[0]).toMatchObject({ name: "unit", run: "vitest run", report: "junit.xml", reporter: null });
      writeFileSync(join(dir, "saturn.toml"), '[setup]\nrun = ["a", "b"]\n');
      expect(loadRepoConfig(dir).setup).toEqual(["a", "b"]);
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });

  it("reports a broken saturn.toml instead of guessing", () => {
    const dir = tempRepo({ "saturn.toml": "[tests.unit\nrun = 1" });
    try {
      const cfg = loadRepoConfig(dir);
      expect(cfg.errors).toHaveLength(1);
      expect(cfg.errors[0]?.startsWith(`${dir}/saturn.toml: `)).toBe(true);
      expect(cfg.hasConfig).toBe(false);
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });

  it("reads scripts, tests, setup, compose and ports without a saturn.toml", () => {
    const pkg = JSON.stringify({
      scripts: {
        test: "playwright test",
        "test:runtime": "npm run -s sanitize && playwright test --grep @admin",
        "test:ui": "playwright test --ui",
        pretest: "echo hi",
        "stack:up": "tsx up.ts",
      },
    });
    const dir = tempRepo({
      "docker-compose.yml": "services:\n  web:\n    ports: ['${WEB_PORT:-8088}:80']\n",
      "docker-compose.override.yml": "services:\n  db:\n    ports: ['${DB_PORT:-3306}:3306']\n",
      "e2e/package-lock.json": "{}",
      "e2e/compose.e2e.yml": "services: {}\n",
      "e2e/package.json": pkg,
      "apps/notes/x": "",
    });
    try {
      const cfg = loadRepoConfig(dir);
      expect(cfg.hasConfig).toBe(false);
      expect(cfg.tests.map((item) => [item.name, item.dir, item.run])).toEqual([
        ["e2e/test", "e2e", "npm run test"],
        ["e2e/test:runtime", "e2e", "npm run test:runtime"],
      ]);
      expect(cfg.tests[0]?.reporter).toEqual({
        args: ["--", "--reporter=list,junit"],
        env: { PLAYWRIGHT_JUNIT_OUTPUT_FILE: "{report}" },
      });
      expect(cfg.tests[1]?.reporter).toBeNull();
      expect(cfg.commands.map((item) => item.name)).toEqual(["e2e/test:ui", "e2e/stack:up"]);
      expect(cfg.setup).toEqual(['(cd "e2e" && npm ci)']);
      expect(cfg.services).toEqual({
        compose: "docker-compose.yml",
        ports: { DB_PORT: 3306, WEB_PORT: 8088 },
      });
      const suggestion = suggestRepoConfig(dir);
      expect(suggestion.startsWith("# Optional")).toBe(true);
      expect(suggestion).toContain('# "e2e/test:ui" = "…"');
      expect(suggestion).toContain('# run = "npm run test"');
      expect(suggestion).toContain("# ports = { DB_PORT = 3306, WEB_PORT = 8088 }");
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });

  it("follows workspaces and lets saturn.toml override, add and hide", () => {
    const dir = tempRepo({
      "pnpm-lock.yaml": "",
      "pnpm-workspace.yaml": "packages:\n  - 'packages/*'\n",
      "package.json": JSON.stringify({ scripts: { test: "vitest run", build: "tsc -b" } }),
      "packages/api/package.json": JSON.stringify({
        scripts: { test: "vitest", "test:e2e": "playwright test", lint: "eslint ." },
      }),
      "saturn.toml":
        'hide = ["api/lint"]\n[tests.smoke]\nrun = "pytest -k smoke"\ndir = "py"\n[commands]\nbuild = "make all"\n',
    });
    try {
      const cfg = loadRepoConfig(dir);
      expect(cfg.setup).toEqual(["pnpm install --frozen-lockfile"]);
      expect(cfg.tests.map((item) => item.name)).toEqual(["test", "api/test", "api/test:e2e", "smoke"]);
      expect(cfg.tests[0]?.reporter?.args).toEqual([
        "--",
        "--reporter=default",
        "--reporter=junit",
        "--outputFile.junit={report}",
      ]);
      expect(cfg.tests[3]).toMatchObject({ dir: "py", source: "saturn.toml" });
      expect(cfg.tests[3]?.reporter?.args).toEqual(["--junitxml={report}"]);
      expect(cfg.commands.map((item) => [item.name, item.run])).toEqual([["build", "make all"]]);
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });

  it("picks reporters only for single runner calls", () => {
    expect(reporterFor("vitest run", "bun")?.args).toHaveLength(3);
    expect(reporterFor("pytest -q", "npm")?.args).toEqual(["--", "--junitxml={report}"]);
    expect(reporterFor("vitest run && echo done", null)).toBeNull();
    expect(reporterFor('vitest run -t "a && b"', null)).not.toBeNull();
    expect(reporterFor("jest", null)).toBeNull();
  });

  it("reads compose ports with the first value winning", () => {
    expect(
      composePorts("${api_port:-3000} ${API_PORT:-4000} ${DB_PORT-5432} ${X_PORT:-9} ${BIG_PORT:-70000}"),
    ).toEqual({ api_port: 3000, API_PORT: 4000, DB_PORT: 5432 });
  });
});
