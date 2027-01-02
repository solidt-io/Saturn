import { afterEach, describe, expect, it } from "bun:test";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import type { SyncBundle, SyncPart, SyncResult } from "@saturn/protocol";
import { SaturnClient } from "@saturn/protocol/client";
import { databasePath, openSaturnDatabase, saturnPaths } from "../src/home.ts";
import { startDesignServer } from "../src/server.ts";
import { exportSync, importSync, safePluginPath } from "../src/sync.ts";

const ALL: SyncPart[] = ["app", "keys", "plugins"];
const homes: string[] = [];

afterEach(() => {
  while (homes.length) rmSync(homes.pop()!, { recursive: true, force: true });
});

function temp(): string {
  const dir = mkdtempSync(join(tmpdir(), "saturn-sync-"));
  homes.push(dir);
  return dir;
}

describe("sync export and import", () => {
  it("copies settings once and keeps the machine's own", () => {
    const a = temp();
    const b = temp();
    writeFileSync(
      join(a, "config.toml"),
      'port = 1\n[app]\nsend_key = "mod-enter"\nsync_to = ["b"]\n[plugins]\nenabled = ["focus"]\n',
    );
    writeFileSync(join(a, "keys.toml"), '[bindings]\n"palette.open" = "Ctrl+K"\n');
    mkdirSync(join(a, "plugins/focus"), { recursive: true });
    writeFileSync(join(a, "plugins/focus/main.js"), "export default () => {}\n");
    writeFileSync(join(b, "config.toml"), 'port = 2\n[app]\nreasoning = "hidden"\nsync_auto = true\n');

    const bundle = exportSync(a, "a", ALL);
    expect(bundle.app?.sync_to).toBeUndefined();
    const result = importSync(b, bundle);
    expect(result).toEqual({ app: true, keys: true, plugins: true, files: 1 } satisfies SyncResult);

    const raw = Bun.TOML.parse(readFileSync(join(b, "config.toml"), "utf8")) as {
      port: number;
      app: Record<string, unknown>;
    };
    expect(raw.port).toBe(2);
    expect(raw.app.send_key).toBe("mod-enter");
    expect(raw.app.reasoning).toBeUndefined();
    expect(raw.app.sync_auto).toBe(true);
    expect(readFileSync(join(b, "plugins/focus/main.js"), "utf8")).toContain("export default");
    expect(readFileSync(join(b, "keys.toml"), "utf8")).toContain("Ctrl+K");
    expect(importSync(b, bundle)).toEqual({ app: false, keys: false, plugins: false, files: 0 });
  });

  it("refuses paths that leave the plugins folder", () => {
    for (const bad of ["../x", "/etc/x", "focus/../../x", "Bad Id/x", "focus", "./focus/main.js", "focus/./main.js"]) {
      expect(safePluginPath(bad)).toBe(false);
    }
    expect(safePluginPath("focus/main.js")).toBe(true);
    expect(safePluginPath("focus/img/a.svg")).toBe(true);
    const dir = temp();
    const bundle: SyncBundle = {
      machine: "",
      app: null,
      keys: null,
      plugins: { config: {}, files: [{ path: "../evil", text: "" }] },
    };
    expect(() => importSync(dir, bundle)).toThrow(/not allowed/);
  });

  it("serves sync.export and sync.import on the Bun daemon", async () => {
    const home = temp();
    const paths = saturnPaths(home);
    mkdirSync(paths.state, { recursive: true });
    mkdirSync(paths.config, { recursive: true });
    mkdirSync(paths.data, { recursive: true });
    writeFileSync(join(paths.state, "token"), "sync-secret\n");
    writeFileSync(
      join(paths.config, "config.toml"),
      '[daemon]\nname = "box"\n[app]\nsend_key = "mod-enter"\nsync_auto = true\n',
    );
    writeFileSync(join(paths.config, "keys.toml"), '[bindings]\n"palette.open" = "Ctrl+K"\n');

    const db = openSaturnDatabase(databasePath(paths));
    const daemon = startDesignServer({ token: "sync-secret", database: db, paths });
    const client = new SaturnClient(`ws://127.0.0.1:${daemon.server.port}`, "sync-secret", false);
    try {
      await client.connect();
      const bundle = await client.call("sync.export", { parts: ["app", "keys"] });
      expect(bundle.machine).toBe("box");
      expect(bundle.app).toEqual({ send_key: "mod-enter" });
      expect(bundle.keys).toContain("Ctrl+K");
      expect(bundle.plugins).toBeNull();

      writeFileSync(join(paths.config, "config.toml"), '[daemon]\nname = "box"\n[app]\nsync_auto = true\n');
      const imported = await client.call("sync.import", { bundle });
      expect(imported.app).toBe(true);
      expect(imported.keys).toBe(false);
      const again = await client.call("sync.import", { bundle });
      expect(again).toEqual({ app: false, keys: false, plugins: false, files: 0 });
      const keys = await client.call("keys.get", {});
      expect(keys.bindings["palette.open"]).toBe("Ctrl+K");
    } finally {
      client.close();
      daemon.server.stop(true);
      daemon.close();
    }
  });
});
