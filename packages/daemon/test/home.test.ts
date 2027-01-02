import { afterEach, describe, expect, it } from "bun:test";
import { Database } from "bun:sqlite";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import type { Design } from "@saturn/protocol";
import { SaturnClient } from "@saturn/protocol/client";
import {
  databasePath,
  openSaturnDatabase,
  readSaturnToken,
  saturnPaths,
} from "../src/home.ts";
import { startDesignServer } from "../src/server.ts";

const homes: string[] = [];

function fixtureHome() {
  const home = mkdtempSync(join(tmpdir(), "saturn-home-"));
  homes.push(home);
  const paths = saturnPaths(home);
  mkdirSync(paths.state, { recursive: true });
  writeFileSync(join(paths.state, "token"), "home-secret\n");
  mkdirSync(paths.config, { recursive: true });
  writeFileSync(
    join(paths.config, "config.toml"),
    '[daemon]\nname = "home-it"\neditor = "nvim"\n',
  );
  const db = new Database(databasePath(paths));
  db.run(`create table projects (
    id text primary key,
    name text not null,
    repos text not null,
    wiki text,
    created_at integer not null,
    hidden text not null default '[]'
  )`);
  db.run(`create table sessions (
    id text primary key,
    project_id text not null,
    repo text not null,
    branch text,
    cwd text not null,
    kind text not null,
    agent text,
    model text,
    command text not null,
    title text not null,
    title_locked integer not null default 0,
    status text not null,
    exit_code integer,
    archived integer not null default 0,
    created_at integer not null,
    last_activity integer not null
  )`);
  db.run("create table kv (key text primary key, value text not null)");
  db.run(
    "insert into projects values ('project', 'Demo', '[]', null, 1, '[]')",
  );
  db.run(
    "insert into sessions values ('session', 'project', 'demo', 'main', '/tmp/demo', 'shell', null, null, '[]', 'shell', 0, 'idle', null, 0, 1, 1)",
  );
  db.close();
  return { home, paths };
}

afterEach(() => {
  while (homes.length) {
    rmSync(homes.pop()!, { recursive: true, force: true });
  }
});

describe("SATURN_HOME design daemon", () => {
  it("reads the saturnd token and default paths from SATURN_HOME", () => {
    const { home, paths } = fixtureHome();
    expect(saturnPaths(home)).toEqual(paths);
    expect(readSaturnToken(paths)).toBe("home-secret");
    expect(databasePath(paths)).toBe(join(home, "state", "saturn.db"));
  });

  it("serves design methods against the existing saturn.db", async () => {
    const { paths } = fixtureHome();
    const db = openSaturnDatabase(databasePath(paths));
    const { server, service } = startDesignServer({
      token: readSaturnToken(paths),
      database: db,
      paths,
    });
    const bad = new SaturnClient(
      `ws://127.0.0.1:${server.port}`,
      "wrong",
      false,
    );
    await expect(bad.connect()).rejects.toThrow();
    bad.close();

    const client = new SaturnClient(
      `ws://127.0.0.1:${server.port}`,
      "home-secret",
      false,
    );
    try {
      await client.connect();
      const saved = (await client.call("design.save", {
        projectId: "project",
        version: 0,
        html: "<p>home</p>",
      })) as Design;
      expect(saved.version).toBe(1);
      expect(
        (await client.call("design.read", { session: "session" })) as Design,
      ).toEqual(saved);
      expect(
        await client.call("design.history", { projectId: "project" }),
      ).toEqual([]);
      expect(await client.call("hello", {})).toMatchObject({
        protocol: 1,
        machine: "home-it",
        editor: "nvim",
      });
      expect(await client.call("projects.list", {})).toEqual([
        {
          id: "project",
          name: "Demo",
          repos: [],
          wiki: null,
          createdAt: 1,
          hidden: [],
        },
      ]);
      expect(await client.call("sessions.list", {})).toMatchObject([
        { id: "session", projectId: "project", title: "shell" },
      ]);
      expect(await client.call("wiki.status", {})).toMatchObject({
        path: null,
        exists: false,
      });
    } finally {
      client.close();
      server.stop(true);
      service.close();
    }
  });

  it("adds a project folder without the Rust daemon", async () => {
    const { home, paths } = fixtureHome();
    const folder = join(home, "app");
    mkdirSync(folder, { recursive: true });
    const db = openSaturnDatabase(databasePath(paths));
    const { server, service } = startDesignServer({
      token: readSaturnToken(paths),
      database: db,
      paths,
    });
    const client = new SaturnClient(
      `ws://127.0.0.1:${server.port}`,
      "home-secret",
      false,
    );
    try {
      await client.connect();
      const added = await client.call("projects.add", {
        paths: [folder],
        name: "App",
      });
      expect(added).toMatchObject({ name: "App" });
      expect(added.repos[0]?.path).toBe(folder);
      expect(await client.call("projects.list", {})).toEqual(
        expect.arrayContaining([
          expect.objectContaining({ id: added.id, name: "App" }),
        ]),
      );
      const saved = await client.call("design.save", {
        projectId: added.id,
        version: 0,
        html: "<p>bun only</p>",
      });
      expect(saved.version).toBe(1);
    } finally {
      client.close();
      server.stop(true);
      service.close();
    }
  });
});
