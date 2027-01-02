import { afterAll, beforeAll, describe, expect, it } from "bun:test";
import { execFileSync } from "node:child_process";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import type { Design, Project } from "@saturn/protocol";
import { SaturnClient } from "@saturn/protocol/client";
import { readToken, spawnDaemon } from "../../../tests/saturnd.ts";
import {
  databasePath,
  openSaturnDatabase,
  readSaturnToken,
  saturnPaths,
} from "../src/home.ts";
import { startDesignServer } from "../src/server.ts";

const root = mkdtempSync(join(tmpdir(), "saturn-live-home-"));
const home = join(root, "home");
const repo = join(root, "demo");

function git(...args: string[]): void {
  execFileSync("git", args, { cwd: repo, stdio: "ignore" });
}

describe("Bun daemon against a real saturnd home", () => {
  let project: Project;

  beforeAll(async () => {
    process.env.SATURN_HOME = home;
    mkdirSync(join(home, "config"), { recursive: true });
    writeFileSync(join(home, "config", "config.toml"), '[daemon]\nname = "live"\n');
    mkdirSync(repo, { recursive: true });
    writeFileSync(join(repo, "README.md"), "demo\n");
    git("init", "-q", "-b", "main");
    git("add", "-A");
    git("-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm", "init");

    const daemon = await spawnDaemon();
    const client = new SaturnClient(
      `ws://127.0.0.1:${daemon.port}`,
      readToken(home),
      false,
    );
    try {
      await client.connect();
      project = await client.call("projects.add", {
        paths: [repo],
        name: "Demo",
      });
      await client.call("design.save", {
        projectId: project.id,
        version: 0,
        html: "<p>from rust</p>",
      });
    } finally {
      client.close();
      await daemon.close();
    }
  });

  afterAll(() => {
    rmSync(root, { recursive: true, force: true });
  });

  it("lists the Rust project and continues the same design", async () => {
    const paths = saturnPaths(home);
    const db = openSaturnDatabase(databasePath(paths));
    const { server, service } = startDesignServer({
      token: readSaturnToken(paths),
      database: db,
      paths,
    });
    const client = new SaturnClient(
      `ws://127.0.0.1:${server.port}`,
      readSaturnToken(paths),
      false,
    );
    try {
      await client.connect();
      expect(await client.call("hello", {})).toMatchObject({
        protocol: 1,
        machine: "live",
      });
      expect(await client.call("projects.list", {})).toEqual(
        expect.arrayContaining([
          expect.objectContaining({ id: project.id, name: "Demo" }),
        ]),
      );
      const design = (await client.call("design.read", {
        projectId: project.id,
      })) as Design;
      expect(design).toMatchObject({ version: 1, html: "<p>from rust</p>" });
      const saved = (await client.call("design.save", {
        projectId: project.id,
        version: 1,
        html: "<p>from bun</p>",
      })) as Design;
      expect(saved.version).toBe(2);
    } finally {
      client.close();
      server.stop(true);
      service.close();
    }
  });
});
