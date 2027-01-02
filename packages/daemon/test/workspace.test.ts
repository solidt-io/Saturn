import { afterEach, describe, expect, it } from "bun:test";
import { execFileSync } from "node:child_process";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import type { Session } from "@saturn/protocol";
import { SaturnClient } from "@saturn/protocol/client";
import {
  databasePath,
  openSaturnDatabase,
  readSaturnToken,
  saturnPaths,
} from "../src/home.ts";
import { startDesignServer } from "../src/server.ts";

const homes: string[] = [];

afterEach(() => {
  while (homes.length) rmSync(homes.pop()!, { recursive: true, force: true });
});

describe("Bun workspace files", () => {
  it("lists, reads, saves and reviews files in a shell session", async () => {
    const home = mkdtempSync(join(tmpdir(), "saturn-ws-"));
    homes.push(home);
    const paths = saturnPaths(home);
    mkdirSync(paths.state, { recursive: true });
    mkdirSync(paths.config, { recursive: true });
    writeFileSync(join(paths.state, "token"), "ws-secret\n");
    writeFileSync(join(paths.config, "config.toml"), '[daemon]\nshell = "/bin/sh"\n');
    const repo = join(home, "app");
    mkdirSync(join(repo, "src"), { recursive: true });
    writeFileSync(join(repo, "src", "a.js"), "export const x = 1;\n");
    execFileSync("git", ["init", "-q", "-b", "main"], { cwd: repo });
    execFileSync("git", ["add", "-A"], { cwd: repo });
    execFileSync(
      "git",
      ["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm", "init"],
      { cwd: repo },
    );

    const db = openSaturnDatabase(databasePath(paths));
    const daemon = startDesignServer({
      token: "ws-secret",
      database: db,
      paths,
    });
    const client = new SaturnClient(
      `ws://127.0.0.1:${daemon.server.port}`,
      "ws-secret",
      false,
    );
    try {
      await client.connect();
      const project = await client.call("projects.add", {
        paths: [repo],
        name: "App",
      });
      const session = (await client.call("sessions.create", {
        projectId: project.id,
        kind: "shell",
      })) as Session;
      expect(await client.call("editor.list", { sessionId: session.id, path: "src" })).toEqual([
        { name: "a.js", directory: false },
      ]);
      const opened = await client.call("editor.read", {
        sessionId: session.id,
        path: "src/a.js",
      });
      expect(opened.text).toBe("export const x = 1;\n");
      writeFileSync(join(repo, "src", "a.js"), "export const x = 2;\n");
      await expect(
        client.call("editor.save", {
          sessionId: session.id,
          path: "src/a.js",
          revision: opened.revision,
          text: "mine\n",
        }),
      ).rejects.toThrow("changed on disk");
      const changes = await client.call("sessions.changes", { id: session.id });
      expect(changes).toMatchObject({
        total: 1,
        files: [{ path: "src/a.js", added: 1, removed: 1 }],
      });
      const agents = (await client.call(
        "agents.list",
        { metadataOnly: true } as unknown as Record<string, never>,
      )) as { name: string }[];
      expect(agents.some((agent) => agent.name === "claude")).toBe(true);
      expect(await client.call("projects.branches", { id: project.id })).toMatchObject({
        current: "main",
      });
      await client.call("sessions.kill", { id: session.id });
    } finally {
      client.close();
      daemon.server.stop(true);
      daemon.close();
    }
  });
});
