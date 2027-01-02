import { afterEach, describe, expect, it } from "bun:test";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import type { KeyConfig } from "@saturn/protocol";
import { SaturnClient } from "@saturn/protocol/client";
import { databasePath, openSaturnDatabase, saturnPaths } from "../src/home.ts";
import { loadKeys, saveChecked, saveKeys, stringify, validKeys } from "../src/keys.ts";
import { startDesignServer } from "../src/server.ts";

const homes: string[] = [];

afterEach(() => {
  while (homes.length) rmSync(homes.pop()!, { recursive: true, force: true });
});

function tempDir(): string {
  const dir = mkdtempSync(join(tmpdir(), "saturn-keys-"));
  homes.push(dir);
  return dir;
}

describe("keys.toml", () => {
  it("only accepts combos that cannot swallow plain typing", () => {
    expect(validKeys("Ctrl+Shift+P")).toBe(true);
    expect(validKeys("Alt+R")).toBe(true);
    expect(validKeys("F5")).toBe(true);
    expect(validKeys("Shift+F5")).toBe(true);
    expect(validKeys("Shift+A")).toBe(false);
    expect(validKeys("A")).toBe(false);
    expect(validKeys("Ctrl+Shift")).toBe(false);
    expect(validKeys("Hyper+A")).toBe(false);
    expect(validKeys("")).toBe(false);
    expect(validKeys("F13")).toBe(false);
  });

  it("round-trips valid bindings and drops invalid entries", () => {
    const dir = tempDir();
    const empty = loadKeys(dir);
    expect(empty.bindings).toEqual({});
    expect(empty.custom).toEqual([]);
    expect(empty.error).toBeNull();

    const saved = saveKeys(
      dir,
      { palette: "Ctrl+K", "tab.close": "", bad: "Q" },
      [
        { keys: "Ctrl+Alt+G", label: "", action: "shell", value: "git pull --rebase" },
        { keys: "X", label: "typing", action: "shell", value: "ls" },
        { keys: "Alt+V", label: "nope", action: "explode", value: "x" },
      ],
    );
    expect(saved.bindings).toEqual({ palette: "Ctrl+K", "tab.close": "" });
    expect(saved.custom).toEqual([
      {
        keys: "Ctrl+Alt+G",
        label: "git pull --rebase",
        action: "shell",
        value: "git pull --rebase",
      },
    ]);
    expect(readFileSync(saved.path, "utf8")).toContain('"tab.close" = ""');
  });

  it("writes the same layout as smol-toml", () => {
    const custom = (keys: string, value: string) => ({
      keys,
      label: "a",
      action: "view" as const,
      value,
    });
    expect(
      stringify(
        [
          ["palette", "Ctrl+K"],
          ["tab.close", ""],
        ],
        [custom("F5", 'echo "hi"\n\tx \'y\' \\ ø \u0001\u007f'), custom("F6", "b")],
      ),
    ).toBe(
      '[bindings]\npalette = "Ctrl+K"\n"tab.close" = ""\n\n[[custom]]\nkeys = "F5"\nlabel = "a"\naction = "view"\nvalue = "echo \\"hi\\"\\n\\tx \'y\' \\\\ ø \\u0001\\u007f"\n\n[[custom]]\nkeys = "F6"\nlabel = "a"\naction = "view"\nvalue = "b"\n',
    );
    expect(stringify([], [])).toBe("custom = []\n\n[bindings]\n");
    expect(stringify([], [custom("F1", "x")])).toBe(
      '[bindings]\n[[custom]]\nkeys = "F1"\nlabel = "a"\naction = "view"\nvalue = "x"\n',
    );

    const dir = tempDir();
    const saved = saveKeys(dir, { "a b": "F1", "": "F2", zebra: "F3", alpha: "F4" }, null);
    expect(Object.keys(saved.bindings)).toEqual(["", "a b", "alpha", "zebra"]);
    expect(readFileSync(saved.path, "utf8")).toContain('"a b" = "F1"\n"" = "F2"\n');
    expect(readFileSync(saved.path, "utf8")).toContain('zebra = "F3"\nalpha = "F4"\n');
  });

  it("reports a broken file instead of throwing", () => {
    const dir = tempDir();
    writeFileSync(join(dir, "keys.toml"), "[bindings\n");
    const loaded = loadKeys(dir);
    expect(loaded.error).toContain("keys.toml");
    expect(loaded.custom).toEqual([]);
  });

  it("rejects a stale or invalid checked save and does not replace a symlink", () => {
    const dir = tempDir();
    const empty = loadKeys(dir);
    const first = saveChecked(dir, { "view.wiki": "Ctrl+Shift+F8" }, [], empty);
    expect(first.bindings["view.wiki"]).toBe("Ctrl+Shift+F8");
    expect(() => saveChecked(dir, {}, [], empty)).toThrow(/changed in another editor/);
    expect(() => saveChecked(dir, { "pane.mode": "a" }, [], first)).toThrow(/Invalid shortcut/);
    expect(loadKeys(dir)).toEqual(first);

    const outside = join(dir, "saved");
    const path = join(dir, "keys.toml");
    writeFileSync(outside, readFileSync(path));
    rmSync(path);
    symlinkSync(outside, path);
    expect(() => saveChecked(dir, {}, [], first)).toThrow(/regular keys.toml/);
    expect(loadKeys(dir)).toEqual(first);
  });
});

describe("Bun keys methods", () => {
  it("loads, saves and broadcasts keys.changed", async () => {
    const home = tempDir();
    const paths = saturnPaths(home);
    mkdirSync(paths.state, { recursive: true });
    mkdirSync(paths.config, { recursive: true });
    mkdirSync(paths.data, { recursive: true });
    writeFileSync(join(paths.state, "token"), "keys-secret\n");
    writeFileSync(join(paths.config, "config.toml"), '[daemon]\nshell = "/bin/sh"\n');

    const db = openSaturnDatabase(databasePath(paths));
    const daemon = startDesignServer({
      token: "keys-secret",
      database: db,
      paths,
    });
    const client = new SaturnClient(`ws://127.0.0.1:${daemon.server.port}`, "keys-secret", false);
    try {
      await client.connect();
      const initial = (await client.call("keys.get", {})) as KeyConfig;
      expect(initial).toMatchObject({
        path: join(paths.config, "keys.toml"),
        bindings: {},
        custom: [],
        error: null,
      });

      const changed = new Promise<KeyConfig>((resolve) => {
        const off = client.on("keys.changed", (keys) => {
          off();
          resolve(keys);
        });
      });
      const saved = (await client.call("keys.set", {
        bindings: { palette: "Ctrl+K" },
        custom: [],
      })) as KeyConfig;
      expect(saved.bindings).toEqual({ palette: "Ctrl+K" });
      expect(await changed).toEqual(saved);
      expect(await client.call("keys.get", {})).toEqual(saved);

      const checked = (await client.call("keys.set", {
        expected: saved,
        bindings: { palette: "Ctrl+K", "tab.close": "Ctrl+W" },
        custom: [],
      } as never)) as KeyConfig;
      expect(checked.bindings).toEqual({ palette: "Ctrl+K", "tab.close": "Ctrl+W" });
      await expect(
        client.call("keys.set", { expected: saved, bindings: {}, custom: [] } as never),
      ).rejects.toThrow(/changed in another editor/);
    } finally {
      client.close();
      daemon.close();
    }
  });
});
