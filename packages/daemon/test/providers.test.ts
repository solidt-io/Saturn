import { describe, expect, test } from "bun:test";
import { existsSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { agentSpec, readConfig } from "../src/config.ts";
import { agentsFromConfig } from "../src/drivers/models.ts";
import { saturnPaths } from "../src/home.ts";
import { ProvidersService } from "../src/providers.ts";

describe("ProvidersService", () => {
  test("adds and removes isolated provider accounts across all bases", async () => {
    const root = mkdtempSync(join(tmpdir(), "saturn-providers-"));
    const previousPath = process.env.PATH;
    try {
      writeFileSync(join(root, "agy"), "#!/bin/sh\nexit 1\n", { mode: 0o755 });
      process.env.PATH = root;
      const paths = saturnPaths(root);
      mkdirSync(paths.config, { recursive: true });
      mkdirSync(paths.data, { recursive: true });
      mkdirSync(paths.state, { recursive: true });
      const events: string[] = [];
      const svc = new ProvidersService(paths, (event) => events.push(event));

      const afterAdd = await svc.add("antigravity", "agy-work");
      const added = afterAdd.find((p) => p.name === "agy-work");
      expect(added).toBeDefined();
      expect(added?.kind).toBe("antigravity");
      expect(added?.isolated).toBe(true);
      expect(added?.builtin).toBe(false);
      expect(added?.home).toBe(join(paths.data, "providers", "agy-work"));
      expect(existsSync(added!.home!)).toBe(true);

      const cfg = readConfig(paths);
      const spec = agentSpec(cfg, "agy-work");
      expect(spec.chat).toBe("acp");
      expect(spec.acp).toBe("agy acp");
      expect(spec.home).toBe(join(paths.data, "providers", "agy-work"));

      const defs = agentsFromConfig(cfg);
      const def = defs.find((a) => a.name === "agy-work");
      expect(def?.chat).toBe("acp");
      expect(def?.home).toBe(join(paths.data, "providers", "agy-work"));

      // Simulate isolated sign-in marker and verify status + logout
      writeFileSync(join(added!.home!, ".saturn-signed-in.json"), JSON.stringify({ account: "work@example.com" }));
      const listed = await svc.list();
      const signed = listed.find((p) => p.name === "agy-work");
      expect(signed?.signedIn).toBe(true);
      expect(signed?.account).toBe("work@example.com");

      const afterLogout = await svc.logout("agy-work");
      expect(afterLogout.signedIn).toBe(false);

      const afterRemove = await svc.remove("agy-work");
      expect(afterRemove.some((p) => p.name === "agy-work")).toBe(false);
      expect(events).toContain("providers.changed");
      expect(events).toContain("agents.changed");
      svc.close();
    } finally {
      if (previousPath === undefined) delete process.env.PATH;
      else process.env.PATH = previousPath;
      rmSync(root, { recursive: true, force: true });
    }
  });
});
