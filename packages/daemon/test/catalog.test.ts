import { afterEach, describe, expect, it } from "bun:test";
import { Database } from "bun:sqlite";
import { mkdirSync, mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { CatalogService } from "../src/catalog.ts";

const dirs: string[] = [];

afterEach(() => {
  while (dirs.length) rmSync(dirs.pop()!, { recursive: true, force: true });
});

describe("CatalogService projects.remove", () => {
  it("is idempotent when removing an already-removed project", () => {
    const root = mkdtempSync(join(tmpdir(), "saturn-catalog-"));
    dirs.push(root);
    const repo = join(root, "repo");
    mkdirSync(repo);

    const db = new Database(":memory:");
    const catalog = new CatalogService(db, {
      home: root,
      config: root,
      data: root,
      state: root,
    });

    const project = catalog.handle("projects.add", { paths: [repo], name: "twin" }) as {
      id: string;
    };
    expect(catalog.hasProject(project.id)).toBe(true);
    expect(catalog.handle("projects.remove", { id: project.id })).toBeNull();
    expect(catalog.hasProject(project.id)).toBe(false);
    expect(catalog.handle("projects.remove", { id: project.id })).toBeNull();
    db.close();
  });
});

describe("CatalogService model labels", () => {
  it("drops the Opus label saved on chats with another model", () => {
    const root = mkdtempSync(join(tmpdir(), "saturn-catalog-"));
    dirs.push(root);
    const paths = { home: root, config: root, data: root, state: root };
    const db = new Database(":memory:");
    new CatalogService(db, paths);
    const add = db.prepare(`insert into sessions
      (id, project_id, repo, cwd, kind, model, command, title, status, created_at, last_activity, driver, model_label)
      values (?, 'p', 'r', '/r', 'agent', ?, '[]', 't', 'idle', 0, 0, ?, ?)`);
    add.run("neon", "gemini-4-neon", "acp", "Opus 5.5 · medium effort");
    add.run("opus", "opus", "claude", "Opus 5.5 · high effort");
    add.run("codex", "gpt-6.3-astra", "codex", "gpt-6.3-astra · low effort");
    new CatalogService(db, paths);
    expect(db.prepare("select id, model_label from sessions order by id").values()).toEqual([
      ["codex", "gpt-6.3-astra · low effort"],
      ["neon", null],
      ["opus", "Opus 5.5 · high effort"],
    ]);
    db.close();
  });
});
