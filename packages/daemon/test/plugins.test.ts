import { afterEach, describe, expect, it } from "bun:test";
import {
  mkdirSync,
  mkdtempSync,
  readdirSync,
  readFileSync,
  rmSync,
  symlinkSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import type { PluginState } from "@saturn/protocol";
import { SaturnClient } from "@saturn/protocol/client";
import { DesktopService } from "../src/desktop.ts";
import { saturnPaths } from "../src/home.ts";
import { createPlugin, pluginState } from "../src/plugins.ts";
import { startDesignServer } from "../src/server.ts";

const homes: string[] = [];

function fixture() {
  const home = mkdtempSync(join(tmpdir(), "saturn-plugins-"));
  homes.push(home);
  const paths = saturnPaths(home);
  mkdirSync(paths.config, { recursive: true });
  mkdirSync(paths.state, { recursive: true });
  writeFileSync(join(paths.config, "config.toml"), '[daemon]\nname = "plugins"\n');
  writeFileSync(join(paths.state, "token"), "plugin-secret\n");
  return { home, paths };
}

afterEach(() => {
  while (homes.length) rmSync(homes.pop()!, { recursive: true, force: true });
});

describe("plugin store RPCs", () => {
  it("lists built-in themes and a created plugin", () => {
    const { paths } = fixture();
    createPlugin(paths, "zen", "plugin");
    createPlugin(paths, "dusk", "theme");
    const state = pluginState(paths);
    expect(state.plugins.map((item) => item.id)).toEqual(["dusk", "nord", "paper", "zen"]);
    expect(state.plugins.find((item) => item.id === "nord")).toMatchObject({
      builtin: true,
      kind: "theme",
      active: false,
    });
    expect(state.plugins.find((item) => item.id === "zen")).toMatchObject({
      builtin: false,
      js: true,
      active: false,
    });
  });

  it("turns plugins and themes on, writes config.toml, and reports the new state", async () => {
    const { paths } = fixture();
    const events: PluginState[] = [];
    const desktop = new DesktopService(paths, (event, data) => {
      if (event === "plugins.changed") events.push(data as PluginState);
    });
    await desktop.handle("plugins.create", { id: "zen", kind: "plugin" });
    await desktop.handle("plugins.create", { id: "dusk", kind: "theme" });
    const enabled = await desktop.handle("plugins.set", { id: "zen", active: true }) as PluginState;
    expect(enabled.plugins.find((item) => item.id === "zen")?.active).toBe(true);
    expect(enabled.code.map((item) => item.id)).toEqual(["zen"]);
    const themed = await desktop.handle("plugins.set", { id: "dusk", active: true }) as PluginState;
    expect(themed.theme).toBe("dusk");
    expect(themed.code.map((item) => item.id)).toEqual(["dusk", "zen"]);
    const config = readFileSync(join(paths.config, "config.toml"), "utf8");
    expect(config).toContain('theme = "dusk"');
    expect(config).toContain('enabled = ["zen"]');
    const cleared = await desktop.handle("plugins.set", { id: "dusk", active: false }) as PluginState;
    expect(cleared.theme).toBeNull();
    expect(cleared.code.map((item) => item.id)).toEqual(["zen"]);
    expect(events.length).toBe(5);
  });

  it("refuses a missing plugin, a bad id, and a second create", async () => {
    const { paths } = fixture();
    const desktop = new DesktopService(paths);
    await expect(desktop.handle("plugins.set", { id: "missing", active: true })).rejects.toThrow(
      'no plugin named "missing"',
    );
    await expect(desktop.handle("plugins.create", { id: "../x", kind: "plugin" })).rejects.toThrow(
      "a plugin id is lowercase letters, digits, - and _",
    );
    await desktop.handle("plugins.create", { id: "zen", kind: "plugin" });
    await expect(desktop.handle("plugins.create", { id: "zen", kind: "plugin" })).rejects.toThrow(
      "zen already exists. Choose a new package ID.",
    );
  });

  it("matches saturnd listing, replacement, and confirmation checks", async () => {
    const { paths } = fixture();
    createPlugin(paths, "zen", "plugin");
    createPlugin(paths, "dusk", "theme");
    const dir = join(paths.config, "plugins");
    writeFileSync(join(dir, "zen", "style.css"), ".sidebar{display:none}");
    mkdirSync(join(dir, "broken"));
    writeFileSync(join(dir, "broken", "plugin.toml"), 'kind = "skin"\n');
    mkdirSync(join(dir, "empty"));
    writeFileSync(join(dir, "empty", "plugin.toml"), "");
    mkdirSync(join(dir, "Bad Id"));
    writeFileSync(join(dir, "Bad Id", "plugin.toml"), "");
    mkdirSync(join(dir, "dirman", "plugin.toml"), { recursive: true });
    mkdirSync(join(dir, "hashy"));
    writeFileSync(
      join(dir, "hashy", "plugin.toml"),
      'name = "Hashy"\ndescription = "foo # bar"\nkind = "plugin"\n',
    );
    writeFileSync(join(dir, "hashy", "main.js"), "export default function activate() {}\n");

    const listed = pluginState(paths);
    expect(listed.plugins.map((item) => item.id)).toEqual([
      "broken",
      "dusk",
      "empty",
      "hashy",
      "nord",
      "paper",
      "zen",
    ]);
    expect(listed.plugins.find((item) => item.id === "broken")?.error).toContain("kind is");
    expect(listed.plugins.find((item) => item.id === "empty")?.error).toBe(
      "no style.css or main.js",
    );
    expect(listed.plugins.find((item) => item.id === "hashy")?.description).toBe("foo # bar");

    const desktop = new DesktopService(paths);
    await desktop.handle("plugins.set", { id: "zen", active: true });
    const duskOn = await desktop.handle("plugins.set", { id: "dusk", active: true }) as PluginState;
    expect(duskOn.code.map((item) => item.id)).toEqual(["dusk", "zen"]);
    expect(duskOn.plugins.find((item) => item.id === "zen")).toMatchObject({
      active: true,
      css: true,
      js: true,
    });

    await expect(desktop.handle("plugins.set", { id: "zen", active: true, kind: "theme" })).rejects.toThrow(
      "Plugin changed. Refresh the list and review it again.",
    );
    await expect(desktop.handle("plugins.set", { id: "zen", active: true, allowJs: false })).rejects.toThrow(
      "Plugin changed. Refresh the list and review it again.",
    );

    writeFileSync(join(paths.config, "config.toml"), '[plugins]\ntheme = "gone"\n');
    const cleared = await desktop.handle("plugins.set", {
      id: "gone",
      active: false,
      kind: "theme",
    }) as PluginState;
    expect(cleared.theme).toBeNull();

    const nord = await desktop.handle("plugins.set", { id: "nord", active: true }) as PluginState;
    expect(nord.theme).toBe("nord");
    expect(nord.code[0]?.css).toContain("#2e3440");
    createPlugin(paths, "nord", "theme");
    const replaced = pluginState(paths);
    expect(replaced.plugins.find((item) => item.id === "nord")?.builtin).toBe(false);
    expect(replaced.code[0]?.css).not.toContain("#2e3440");
  });

  it("refuses a plugins folder that is a symlink", () => {
    const { paths } = fixture();
    const outside = mkdtempSync(join(tmpdir(), "saturn-plugins-out-"));
    homes.push(outside);
    symlinkSync(outside, join(paths.config, "plugins"));
    expect(() => createPlugin(paths, "zen", "plugin")).toThrow("plugins is a symlink");
    expect(readdirSync(outside)).toEqual([]);
  });

  it("emits plugins.changed over the design server", async () => {
    const { paths } = fixture();
    const { server, close } = startDesignServer({
      token: "plugin-secret",
      paths,
      databasePath: ":memory:",
    });
    const client = new SaturnClient(`ws://127.0.0.1:${server.port}`, "plugin-secret", false);
    const seen: PluginState[] = [];
    try {
      await client.connect();
      client.on("plugins.changed", (state) => seen.push(state));
      const listed = await client.call("plugins.get", {});
      expect(listed.plugins.some((item) => item.id === "nord")).toBe(true);
      const created = await client.call("plugins.create", { id: "zen", kind: "plugin" });
      expect(created.plugins.some((item) => item.id === "zen")).toBe(true);
      const enabled = await client.call("plugins.set", { id: "zen", active: true });
      expect(enabled.code.map((item) => item.id)).toEqual(["zen"]);
      const reloaded = await client.call("plugins.reload", {});
      expect(reloaded.plugins.some((item) => item.id === "zen" && item.active)).toBe(true);
      await Bun.sleep(20);
      expect(seen.map((state) => state.plugins.some((item) => item.id === "zen" && item.active))).toEqual([
        false,
        true,
        true,
      ]);
    } finally {
      client.close();
      server.stop(true);
      close();
    }
  });
});
