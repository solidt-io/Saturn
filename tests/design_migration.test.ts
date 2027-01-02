import { afterAll, beforeAll, describe, expect, it } from "bun:test";
import { execFileSync } from "node:child_process";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { SaturnClient } from "@saturn/protocol/client";
import type { Design, Project } from "@saturn/protocol";
import { readToken, spawnDaemon } from "./saturnd.ts";

interface Proposal {
  id: number;
  session: string;
  version: number;
}

type Rpc = (
  method: string,
  params: Record<string, unknown>,
) => Promise<unknown>;

const root = mkdtempSync(join(tmpdir(), "saturn-design-"));
const home = join(root, "home");
let daemon: { port: number; close(): Promise<void> };
let client: SaturnClient;
let rpc: Rpc;

function git(cwd: string, ...args: string[]): void {
  execFileSync("git", args, { cwd, stdio: "ignore" });
}

async function makeProject(name: string): Promise<Project> {
  const path = join(root, name);
  mkdirSync(path, { recursive: true });
  writeFileSync(join(path, "README.md"), `${name}\n`);
  git(path, "init", "-q", "-b", "main");
  git(path, "add", "-A");
  git(
    path,
    "-c",
    "user.name=t",
    "-c",
    "user.email=t@t",
    "commit",
    "-qm",
    "init",
  );
  return client.call("projects.add", { paths: [path], name });
}

beforeAll(async () => {
  process.env.SATURN_HOME = home;
  daemon = await spawnDaemon();
  client = new SaturnClient(
    `ws://127.0.0.1:${daemon.port}`,
    readToken(home),
    false,
  );
  await client.connect();
  rpc = client.call.bind(client) as unknown as Rpc;
});

afterAll(async () => {
  client?.close();
  await daemon?.close();
  rmSync(root, { recursive: true, force: true });
});

describe("design migration", () => {
  it("rejects a wrong token", async () => {
    const bad = new SaturnClient(
      `ws://127.0.0.1:${daemon.port}`,
      "nope",
      false,
    );
    await expect(bad.connect()).rejects.toThrow();
    bad.close();
  });

  it("round trips designs, components, strokes and purposes while rejecting stale writes", async () => {
    const project = await makeProject("design-flow");
    const session = await client.call("sessions.create", {
      projectId: project.id,
      kind: "shell",
    });
    const target = { projectId: project.id };
    try {
      const initial = (await rpc("design.read", target)) as Design;
      expect(initial).toEqual({
        version: 0,
        html: "",
        css: "",
        purposes: {},
        strokes: [],
      });
      expect(await rpc("design.read", { ...target, version: 0 })).toBeNull();

      const strokes: Design["strokes"] = [
        [
          [5, 10],
          [35, 80],
        ],
      ];
      const draft = (await rpc("design.save", {
        ...target,
        version: 0,
        strokes,
      })) as Design;
      expect(draft).toMatchObject({ version: 1, strokes });
      expect(await rpc("design.read", target)).toEqual(draft);
      await expect(
        rpc("design.save", { ...target, version: 0, html: "stale" }),
      ).rejects.toThrow("Design changed");

      const html = '<button id="submit">Ship</button>';
      const purposes = { submit: "Save form" };
      const components = [
        {
          id: "submit",
          kind: "button" as const,
          text: "Ship",
          x: 10,
          y: 20,
          w: 120,
          h: 40,
        },
      ];
      const updated = (await rpc("design.save", {
        ...target,
        version: 1,
        html,
        purposes,
        components,
      })) as Design;
      expect(updated).toMatchObject({
        version: 2,
        html,
        purposes,
        strokes,
        components,
      });
      expect(await rpc("design.read", target)).toEqual(updated);
      await expect(
        rpc("design.save", { ...target, version: 1, html: "lost update" }),
      ).rejects.toThrow("Design changed");
      expect(await rpc("design.read", target)).toEqual(updated);

      const proposal = (await rpc("design.propose", {
        session: session.id,
        version: 2,
        css: "button {color:red}",
      })) as number;
      expect(typeof proposal).toBe("number");
      await expect(
        rpc("design.propose", {
          session: session.id,
          version: 1,
          css: "stale",
        }),
      ).rejects.toThrow("Design changed");

      const proposals = (await rpc("design.proposals", target)) as Proposal[];
      expect(proposals).toHaveLength(1);
      expect(proposals[0]).toMatchObject({
        id: proposal,
        session: session.id,
        version: 2,
      });
      const selection = { projectId: project.id, proposal };
      expect(await rpc("design.preview", selection)).toEqual({
        ...updated,
        css: "button {color:red}",
      });
      expect(await rpc("design.read", target)).toEqual(updated);
      expect(await rpc("design.dismiss", selection)).toBe(true);
      expect(await rpc("design.proposals", target)).toEqual([]);
      await expect(rpc("design.preview", selection)).rejects.toThrow(
        "Proposal unavailable",
      );

      expect(await rpc("design.history", target)).toEqual([1]);
      expect(await rpc("design.read", { ...target, revision: 1 })).toEqual(
        draft,
      );
      await expect(
        rpc("design.read", { ...target, revision: 99 }),
      ).rejects.toThrow("Design revision unavailable");

      await expect(
        rpc("design.save", { ...target, version: 2, strokes: [[[1201, 0]]] }),
      ).rejects.toThrow("Invalid sketch");
      await expect(
        rpc("design.save", {
          ...target,
          version: 2,
          purposes: { " ": "missing id" },
        }),
      ).rejects.toThrow("Invalid element purpose");
      expect(await rpc("design.read", target)).toEqual(updated);
    } finally {
      await client.call("sessions.kill", { id: session.id });
      await client.call("projects.remove", { id: project.id });
    }
  });

  it("keeps revision history bounded and project local", async () => {
    const first = await makeProject("design-history-a");
    const second = await makeProject("design-history-b");
    const a = { projectId: first.id };
    const b = { projectId: second.id };
    try {
      await rpc("design.save", { ...a, version: 0, html: "0" });
      await rpc("design.save", { ...b, version: 0, html: "other" });
      for (let version = 1; version <= 51; version++) {
        await rpc("design.save", { ...a, version, html: String(version) });
      }

      const history = (await rpc("design.history", a)) as number[];
      expect(history).toEqual(Array.from({ length: 50 }, (_, i) => 51 - i));
      await expect(rpc("design.read", { ...a, revision: 1 })).rejects.toThrow(
        "Design revision unavailable",
      );
      const revision = (await rpc("design.read", {
        ...a,
        revision: 2,
      })) as Design;
      expect(revision).toMatchObject({ version: 2, html: "1" });
      expect(await rpc("design.history", b)).toEqual([]);
      await expect(rpc("design.read", { ...b, revision: 2 })).rejects.toThrow(
        "Design revision unavailable",
      );
    } finally {
      await client.call("projects.remove", { id: first.id });
      await client.call("projects.remove", { id: second.id });
    }
  });
});
