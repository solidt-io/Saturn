import { chmodSync, mkdtempSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { describe, expect, it } from "bun:test";
import { agentBinary, onPath, withInstalled } from "../src/agents.ts";
import { fillTemplate } from "../src/argv.ts";

describe("agents", () => {
  it("finds the binary behind env and variable prefixes", () => {
    expect(agentBinary("claude --model {model} {prompt}")).toBe("claude");
    expect(agentBinary("env VIBE_ACTIVE_MODEL={model} vibe {prompt}")).toBe("vibe");
    expect(agentBinary("env -u FOO A=1 B=2 /opt/x/bin/agy")).toBe("/opt/x/bin/agy");
    expect(agentBinary("FOO=1 grok")).toBe("grok");
    expect(agentBinary("env")).toBeNull();
    expect(agentBinary("'unclosed")).toBeNull();
  });

  it("checks PATH for executables", () => {
    const dir = mkdtempSync(join(tmpdir(), "saturn-path-"));
    writeFileSync(join(dir, "fake-agent"), "#!/bin/sh\n");
    chmodSync(join(dir, "fake-agent"), 0o755);
    writeFileSync(join(dir, "plain"), "");
    expect(onPath("fake-agent", dir)).toBe(true);
    expect(onPath("plain", dir)).toBe(false);
    expect(onPath(join(dir, "fake-agent"), "")).toBe(true);
    const list = withInstalled(
      [
        { name: "a", run: "env X={model} fake-agent", models: [] },
        { name: "b", run: "missing-agent", models: [] },
      ],
      dir,
    );
    expect(list.map((a) => [a.name, a.installed])).toEqual([
      ["a", true],
      ["b", false],
    ]);
  });

  it("drops an env assignment whose value is empty", () => {
    expect(fillTemplate("env VIBE_ACTIVE_MODEL={model} vibe {prompt}", { model: "", prompt: "hi" })).toEqual(["env", "vibe", "hi"]);
    expect(fillTemplate("env VIBE_ACTIVE_MODEL={model} vibe {prompt}", { model: "glm-5-3", prompt: null })).toEqual(["env", "VIBE_ACTIVE_MODEL=glm-5-3", "vibe"]);
  });
});
