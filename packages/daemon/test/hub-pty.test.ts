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

function fixture(name: string) {
  const home = mkdtempSync(join(tmpdir(), `saturn-hub-pty-${name}-`));
  homes.push(home);
  const paths = saturnPaths(home);
  mkdirSync(paths.state, { recursive: true });
  mkdirSync(paths.config, { recursive: true });
  writeFileSync(join(paths.state, "token"), `${name}-secret\n`);
  writeFileSync(join(paths.config, "config.toml"), `[daemon]\nname = "${name}"\nshell = "/bin/sh"\n`);
  const folder = join(home, "app");
  mkdirSync(folder, { recursive: true });
  const db = new Database(databasePath(paths));
  db.close();
  return { home, paths, folder };
}

async function start(name: string) {
  const { paths, folder } = fixture(name);
  const db = openSaturnDatabase(databasePath(paths));
  const daemon = startDesignServer({
    token: readSaturnToken(paths),
    database: db,
    paths,
  });
  const client = new SaturnClient(
    `ws://127.0.0.1:${daemon.server.port}`,
    `${name}-secret`,
    false,
  );
  await client.connect();
  return {
    paths,
    folder,
    daemon,
    client,
    url: `ws://127.0.0.1:${daemon.server.port}`,
    token: `${name}-secret`,
    async close() {
      client.close();
      daemon.server.stop(true);
      daemon.close();
    },
  };
}

async function eventually(label: string, check: () => boolean | Promise<boolean>, ms = 5000) {
  const deadline = Date.now() + ms;
  while (Date.now() < deadline) {
    if (await check()) return;
    await Bun.sleep(40);
  }
  throw new Error(`timed out waiting for ${label}`);
}

afterEach(() => {
  while (homes.length) rmSync(homes.pop()!, { recursive: true, force: true });
});

describe("Hub remote terminals", () => {
  it("attaches a hub socket to a remote shell without sharing bytes or killing the PTY", async () => {
    const hub = await start("odin");
    const remote = await start("thor");
    const other = new SaturnClient(hub.url, hub.token, false);
    try {
      await other.connect();
      const project = await remote.client.call("projects.add", {
        paths: [remote.folder],
        name: "App",
      });
      const session = (await remote.client.call("sessions.create", {
        projectId: project.id,
        kind: "shell",
      })) as Session;
      const id = session.id;
      await remote.client.call("pty.attach", { id, cols: 80, rows: 24 });
      await remote.client.call("pty.input", { id, data: "printf 'shell-ok\\n'\n" });
      await eventually("remote shell", async () => {
        const replay = await remote.client.call("pty.attach", { id, cols: 80, rows: 24 });
        return replay.scrollback.includes("shell-ok");
      });

      await hub.client.call("hub.configure", { enabled: true, organization: "Test" });
      await hub.client.call("machines.add", { name: "thor", url: remote.url, token: remote.token });
      await eventually("thor online", async () =>
        (await hub.client.call("hub.environments", {})).some((item) => item.name === "thor" && item.online),
      );

      await expect(
        hub.client.call("hub.pty", {
          name: "thor",
          method: "sessions.kill" as never,
          params: { id },
        }),
      ).rejects.toThrow("Invalid terminal method");
      await expect(
        hub.client.call("hub.pty", {
          name: "thor",
          method: "pty.input",
          params: { id, data: "wrong\n" },
        }),
      ).rejects.toThrow("Attach the terminal first");

      const leaked: string[] = [];
      other.on("hub.pty.data", (event) => leaked.push(event.data));
      const stream: string[] = [];
      hub.client.on("hub.pty.data", (event) => {
        if (event.name === "thor" && event.id === id) stream.push(event.data);
      });

      const replay = await hub.client.call("hub.pty", {
        name: "thor",
        method: "pty.attach",
        params: { id, cols: 90, rows: 30 },
      });
      expect(replay && "scrollback" in replay ? replay.scrollback : "").toContain("shell-ok");

      await hub.client.call("hub.pty", {
        name: "thor",
        method: "pty.resize",
        params: { id, cols: 100, rows: 32 },
      });
      await hub.client.call("hub.pty", {
        name: "thor",
        method: "pty.input",
        params: { id, data: "printf 'hub-pty\\n'\n" },
      });
      await eventually("hub.pty.data", () => stream.join("").includes("hub-pty"));
      expect(leaked.join("")).not.toContain("hub-pty");

      hub.client.close();
      await eventually("shell still running", async () => {
        const listed = (await remote.client.call("sessions.list", {})) as Session[];
        return listed.some((item) => item.id === id && item.status === "running");
      });
      const again = new SaturnClient(hub.url, hub.token, false);
      await again.connect();
      const resumed = await again.call("hub.pty", {
        name: "thor",
        method: "pty.attach",
        params: { id, cols: 90, rows: 30 },
      });
      expect(resumed && "scrollback" in resumed ? resumed.scrollback : "").toContain("hub-pty");
      await again.call("hub.pty", { name: "thor", method: "pty.detach", params: { id } });
      again.close();
      expect(
        ((await remote.client.call("sessions.list", {})) as Session[]).filter((item) => item.kind === "shell"),
      ).toHaveLength(1);
    } finally {
      other.close();
      await hub.close();
      await remote.close();
    }
  }, 30_000); // The two daemons start before several independent 5s readiness checks.
});
