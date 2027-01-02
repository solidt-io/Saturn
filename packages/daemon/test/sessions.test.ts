import { afterEach, describe, expect, it } from "bun:test";
import { Database } from "bun:sqlite";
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

function fixture() {
  const home = mkdtempSync(join(tmpdir(), "saturn-pty-"));
  homes.push(home);
  const paths = saturnPaths(home);
  mkdirSync(paths.state, { recursive: true });
  mkdirSync(paths.config, { recursive: true });
  writeFileSync(join(paths.state, "token"), "pty-secret\n");
  writeFileSync(join(paths.config, "config.toml"), '[daemon]\nshell = "/bin/sh"\n');
  const folder = join(home, "app");
  mkdirSync(folder, { recursive: true });
  const db = new Database(databasePath(paths));
  db.close();
  return { home, paths, folder };
}

afterEach(() => {
  while (homes.length) rmSync(homes.pop()!, { recursive: true, force: true });
});

describe("Bun shell sessions", () => {
  it("creates a shell, echoes through the PTY and kills it", async () => {
    const { paths, folder } = fixture();
    const db = openSaturnDatabase(databasePath(paths));
    const daemon = startDesignServer({
      token: readSaturnToken(paths),
      database: db,
      paths,
    });
    const client = new SaturnClient(
      `ws://127.0.0.1:${daemon.server.port}`,
      "pty-secret",
      false,
    );
    const output: string[] = [];
    try {
      await client.connect();
      client.on("pty.data", (event) => output.push(event.data));
      const project = await client.call("projects.add", {
        paths: [folder],
        name: "App",
      });
      const session = (await client.call("sessions.create", {
        projectId: project.id,
        kind: "shell",
      })) as Session;
      expect(session.status).toBe("running");
      expect(await client.call("sessions.list", {})).toEqual(
        expect.arrayContaining([expect.objectContaining({ id: session.id })]),
      );
      await client.call("pty.attach", { id: session.id, cols: 80, rows: 24 });
      await client.call("pty.input", {
        id: session.id,
        data: "printf 'pty-ok\\n'\n",
      });
      const deadline = Date.now() + 5000;
      while (!output.join("").includes("pty-ok") && Date.now() < deadline) {
        await Bun.sleep(50);
      }
      expect(output.join("")).toContain("pty-ok");
      await client.call("sessions.rename", { id: session.id, title: "Term" });
      expect(
        ((await client.call("sessions.list", {})) as Session[]).find(
          (item) => item.id === session.id,
        )?.title,
      ).toBe("Term");
      await client.call("sessions.kill", { id: session.id });
    } finally {
      client.close();
      daemon.server.stop(true);
      daemon.close();
    }
  });
});
