import { afterEach, describe, expect, it } from "bun:test";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import type { DocLibrary, Guide, WikiFile, WikiPage } from "@saturn/protocol";
import { skillDescription, skillPath, wikiGuide } from "../src/wiki.ts";
import { SaturnClient } from "@saturn/protocol/client";
import { databasePath, openSaturnDatabase, saturnPaths } from "../src/home.ts";
import { startDesignServer } from "../src/server.ts";

const homes: string[] = [];

afterEach(() => {
  while (homes.length) rmSync(homes.pop()!, { recursive: true, force: true });
});

describe("Bun wiki pages and board docs", () => {
  it("reads, writes and removes wiki pages, and stores private board docs", async () => {
    const home = mkdtempSync(join(tmpdir(), "saturn-wiki-"));
    homes.push(home);
    const paths = saturnPaths(home);
    mkdirSync(paths.state, { recursive: true });
    mkdirSync(paths.config, { recursive: true });
    mkdirSync(paths.data, { recursive: true });
    writeFileSync(join(paths.state, "token"), "wiki-secret\n");
    writeFileSync(join(paths.config, "config.toml"), '[daemon]\nshell = "/bin/sh"\n');

    const db = openSaturnDatabase(databasePath(paths));
    const daemon = startDesignServer({
      token: "wiki-secret",
      database: db,
      paths,
    });
    const client = new SaturnClient(
      `ws://127.0.0.1:${daemon.server.port}`,
      "wiki-secret",
      false,
    );
    try {
      await client.connect();
      const wiki = join(home, "wiki");
      await client.call("wiki.setup", { path: wiki });
      const pages = (await client.call("wiki.pages", {})) as WikiPage[];
      expect(pages.map((page) => page.path)).toContain("index.md");

      const missing = (await client.call("wiki.read", { path: "notes.md" })) as WikiFile;
      expect(missing).toMatchObject({ path: "notes.md", text: "", updatedAt: 0 });

      const written = (await client.call("wiki.write", {
        path: "notes.md",
        text: "# Notes\n",
        updatedAt: null,
      })) as WikiFile;
      expect(written.text).toBe("# Notes\n");
      expect(written.updatedAt).toBeGreaterThan(0);

      await expect(
        client.call("wiki.write", { path: "../escape.md", text: "no" }),
      ).rejects.toThrow("not a path inside the wiki");

      await client.call("wiki.remove", { path: "notes.md" });
      expect(((await client.call("wiki.read", { path: "notes.md" })) as WikiFile).updatedAt).toBe(0);

      const saved = (await client.call("board.docs", {
        project: "alpha",
        request: {
          action: "save",
          page: { id: 0, version: 0, parent: null, task: null, title: "Handbook", body: "Hello" },
        },
      })) as DocLibrary;
      expect(saved.page?.title).toBe("Handbook");
      expect(
        ((await client.call("board.docs", { project: "beta", request: { action: "list" } })) as DocLibrary)
          .pages,
      ).toHaveLength(0);
      expect(
        ((await client.call("board.docs", { project: "alpha", request: { action: "list" } })) as DocLibrary)
          .pages,
      ).toHaveLength(1);
    } finally {
      client.close();
      daemon.server.stop(true);
      daemon.close();
    }
  });

  it("returns AGENTS.md and skills from wiki.guide, and reads a skill by name", async () => {
    const home = mkdtempSync(join(tmpdir(), "saturn-wiki-guide-"));
    homes.push(home);
    const paths = saturnPaths(home);
    mkdirSync(paths.state, { recursive: true });
    mkdirSync(paths.config, { recursive: true });
    mkdirSync(paths.data, { recursive: true });
    writeFileSync(join(paths.state, "token"), "wiki-secret\n");
    writeFileSync(join(paths.config, "config.toml"), '[daemon]\nshell = "/bin/sh"\n');

    const db = openSaturnDatabase(databasePath(paths));
    const daemon = startDesignServer({
      token: "wiki-secret",
      database: db,
      paths,
    });
    const client = new SaturnClient(
      `ws://127.0.0.1:${daemon.server.port}`,
      "wiki-secret",
      false,
    );
    try {
      await client.connect();
      await expect(client.call("wiki.guide", {})).rejects.toThrow("set up the wiki first");

      const wiki = join(home, "wiki");
      await client.call("wiki.setup", { path: wiki });
      expect(await client.call("wiki.guide", {})).toEqual({ agents: null, skills: [] });

      await client.call("wiki.write", { path: "AGENTS.md", text: "Use bun.\n", updatedAt: null });
      await client.call("wiki.write", {
        path: skillPath("release"),
        text: '---\nname: release\ndescription: "How we cut a release"\n---\n\nTag, then push.\n',
        updatedAt: null,
      });
      await client.call("wiki.write", {
        path: skillPath("review"),
        text: "# Review\n\nRead the diff twice.\n",
        updatedAt: null,
      });
      mkdirSync(join(wiki, "skills", ".hidden"), { recursive: true });
      writeFileSync(join(wiki, "skills", ".hidden", "SKILL.md"), "secret\n");

      expect(await client.call("wiki.guide", {})).toEqual({
        agents: "Use bun.\n",
        skills: [
          { name: "release", description: "How we cut a release", path: "skills/release/SKILL.md" },
          { name: "review", description: "Read the diff twice.", path: "skills/review/SKILL.md" },
        ],
      });
      expect(((await client.call("wiki.skill", { name: " release " })) as WikiFile).text).toContain(
        "Tag, then push.",
      );
      await expect(client.call("wiki.skill", { name: "missing" })).rejects.toThrow(
        'no skill named "missing" in the wiki',
      );
    } finally {
      client.close();
      daemon.server.stop(true);
      daemon.close();
    }
  });
});

describe("wiki guide helpers", () => {
  it("reads skill descriptions from frontmatter or the first prose line", () => {
    expect(skillDescription('---\nname: release\ndescription: "How we cut a release"\n---\n\nSteps\n')).toBe(
      "How we cut a release",
    );
    expect(skillDescription("# Review\n\nRead the diff twice.\n")).toBe("Read the diff twice.");
    expect(skillDescription("")).toBe("");
  });

  it("lists an empty guide when the wiki has no agents file or skills", () => {
    const root = mkdtempSync(join(tmpdir(), "saturn-wiki-empty-"));
    homes.push(root);
    expect(wikiGuide(root)).toEqual({ agents: null, skills: [] } satisfies Guide);
  });
});
