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
