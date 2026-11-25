import { mkdtempSync, readFileSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { describe, expect, it } from "bun:test";
import { loadKeys, saveKeys, validKeys } from "../src/keys.ts";

describe("keys", () => {
  it("only accepts combos that cannot swallow plain typing", () => {
    expect(validKeys("Ctrl+Shift+P")).toBe(true);
    expect(validKeys("Alt+R")).toBe(true);
    expect(validKeys("F5")).toBe(true);
    expect(validKeys("Shift+F5")).toBe(true);
    expect(validKeys("Shift+A")).toBe(false);
    expect(validKeys("A")).toBe(false);
    expect(validKeys("Ctrl+Shift")).toBe(false);
    expect(validKeys("Hyper+A")).toBe(false);
  });

  it("round-trips through keys.toml and drops invalid entries", () => {
    const dir = mkdtempSync(join(tmpdir(), "saturn-keys-"));
    expect(loadKeys(dir)).toMatchObject({ bindings: {}, custom: [], error: null });
    const k = saveKeys(dir, { palette: "Ctrl+K", "tab.close": "", bad: "Q" }, [
      { keys: "Ctrl+Alt+G", label: "", action: "shell", value: "git pull --rebase" },
      { keys: "X", label: "typing", action: "shell", value: "ls" },
      { keys: "Alt+V", label: "nope", action: "explode" as "shell", value: "x" },
    ]);
    expect(k.bindings).toEqual({ palette: "Ctrl+K", "tab.close": "" });
    expect(k.custom).toEqual([{ keys: "Ctrl+Alt+G", label: "git pull --rebase", action: "shell", value: "git pull --rebase" }]);
    expect(readFileSync(k.path, "utf8")).toContain('"tab.close" = ""');
  });

  it("reports a broken file instead of throwing", () => {
    const dir = mkdtempSync(join(tmpdir(), "saturn-keys-"));
    writeFileSync(join(dir, "keys.toml"), "[bindings\n");
    const k = loadKeys(dir);
    expect(k.error).toContain("keys.toml");
    expect(k.custom).toEqual([]);
  });
});
