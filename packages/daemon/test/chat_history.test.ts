import { afterEach, describe, expect, it } from "bun:test";
import { execFileSync } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import type { ChatState, Session, TurnRecord } from "@saturn/protocol";
import { SaturnClient } from "@saturn/protocol/client";
import {
  databasePath,
  openSaturnDatabase,
  saturnPaths,
} from "../src/home.ts";
import { startDesignServer } from "../src/server.ts";

const homes: string[] = [];
const fake = join(import.meta.dirname, "../../../tests/fake-claude.mjs");

afterEach(() => {
  while (homes.length) rmSync(homes.pop()!, { recursive: true, force: true });
});

function git(cwd: string, ...args: string[]): void {
  execFileSync("git", args, { cwd, stdio: "ignore" });
}

async function withChat(
  run: (client: SaturnClient, projectId: string, folder: string) => Promise<void>,
): Promise<void> {
  const home = mkdtempSync(join(tmpdir(), "saturn-history-"));
  homes.push(home);
  const paths = saturnPaths(home);
  mkdirSync(paths.state, { recursive: true });
  mkdirSync(paths.config, { recursive: true });
  writeFileSync(join(paths.state, "token"), "history-secret\n");
  writeFileSync(
    join(paths.config, "config.toml"),
    `[agents.fake]\nrun = "${fake} --model {model} {prompt}"\nchat = "claude"\n`,
  );
  const folder = join(home, "app");
  mkdirSync(folder, { recursive: true });
  writeFileSync(join(folder, "turn-example.txt"), "existing draft\n");
  git(folder, "init", "-q", "-b", "main");
  git(folder, "add", "-A");
  git(folder, "-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm", "init");
  process.env.CLAUDE_CONFIG_DIR = join(home, "claude");

  const db = openSaturnDatabase(databasePath(paths));
  const daemon = startDesignServer({
    token: "history-secret",
    database: db,
    paths,
  });
  const client = new SaturnClient(
    `ws://127.0.0.1:${daemon.server.port}`,
    "history-secret",
    false,
  );
  try {
    await client.connect();
    const project = await client.call("projects.add", {
      paths: [folder],
      name: "App",
    });
    await run(client, project.id, folder);
  } finally {
    client.close();
    daemon.server.stop(true);
    daemon.close();
  }
}

describe("Bun chat history methods", () => {
  it("plans, records turns, restores files, reports context and compact", async () => {
    await withChat(async (client, projectId, folder) => {
      const done = Promise.withResolvers<string>();
      const off = client.on("chat.status", (event) => {
        if (!event.busy) {
          off();
          done.resolve(event.sessionId);
        }
      });
      const session = (await client.call("compose.plan", {
        projectId,
        agent: "fake",
        model: "m",
        prompt: "Draft a release checklist",
        view: "chat",
      })) as Session;
      const id = session.id;
      await Promise.race([
        done.promise,
        Bun.sleep(8000).then(() => {
          throw new Error("plan chat stayed busy");
        }),
      ]);
      const planned = (await client.call("chat.get", { id })) as ChatState;
      expect(planned.items.at(-1)).toMatchObject({
        kind: "assistant",
        text: "# Release checklist\n\n1. Read notes\n2. Test the build",
      });
      const planTurns = (await client.call("chat.turns", { id })) as TurnRecord[];
      expect(planTurns).toHaveLength(1);
      expect(planTurns[0]?.plan).toBe(true);

      const saved = await client.call("chat.savePlan", {
        id,
        filename: "release-checklist.md",
        text: "# Release checklist\n",
      });
      expect(saved).toBe("release-checklist.md");
      expect(readFileSync(join(folder, "release-checklist.md"), "utf8")).toContain(
        "# Release checklist",
      );

      await client.call("chat.send", {
        id,
        text: "PLEASE IMPLEMENT THIS PLAN:\n# Release checklist",
      });
      for (let n = 0; n < 80; n++) {
        const chat = (await client.call("chat.get", { id })) as ChatState;
        if (!chat.busy && chat.items.some((item) => item.kind === "assistant" && item.text === "Checklist implemented.")) {
          break;
        }
        if (n === 79) {
          throw new Error(`implement did not finish: ${JSON.stringify(chat.items.slice(-3))}`);
        }
        await Bun.sleep(50);
      }
      expect(readFileSync(join(folder, "turn-example.txt"), "utf8")).toBe(
        "existing draft\nrelease ready\n",
      );
      const turns = (await client.call("chat.turns", { id })) as TurnRecord[];
      expect(turns.map((turn) => turn.plan)).toEqual([true, false]);
      expect(turns[1]?.changes?.files[0]?.path).toBe("turn-example.txt");
      expect(turns[1]?.changes?.files[0]?.patch).toContain("+release ready");

      await client.call("chat.restoreFile", {
        id,
        message: turns[1]!.id,
        path: "turn-example.txt",
        redo: false,
      });
      expect(readFileSync(join(folder, "turn-example.txt"), "utf8")).toBe("existing draft\n");
      await client.call("chat.restoreFile", {
        id,
        message: turns[1]!.id,
        path: "turn-example.txt",
        redo: true,
      });
      expect(readFileSync(join(folder, "turn-example.txt"), "utf8")).toBe(
        "existing draft\nrelease ready\n",
      );

      const range = { id, messages: turns.map((turn) => turn.id) };
      expect(await client.call("chat.rewindFiles", range)).toBe(1);
      expect(readFileSync(join(folder, "turn-example.txt"), "utf8")).toBe("existing draft\n");
      await client.call("chat.rewindFiles", { ...range, redo: true });
      expect(readFileSync(join(folder, "turn-example.txt"), "utf8")).toBe(
        "existing draft\nrelease ready\n",
      );
      writeFileSync(join(folder, "turn-example.txt"), "later work\n");
      await expect(client.call("chat.rewindFiles", range)).rejects.toThrow(/changed outside/);
      await expect(
        client.call("chat.restoreFile", {
          id,
          message: turns[1]!.id,
          path: "turn-example.txt",
          redo: false,
        }),
      ).rejects.toThrow(/newer edits/);

      expect(await client.call("chat.context", { id })).toEqual({ used: 900, limit: 1000 });
      expect(await client.call("chat.compact", { id })).toBe(true);
      for (let n = 0; n < 80; n++) {
        const state = (await client.call("chat.get", { id })) as ChatState;
        if (!state.busy && state.items.some((item) => item.kind === "notice" && item.text === "Context compacted")) {
          break;
        }
        if (n === 79) throw new Error("compact did not finish");
        await Bun.sleep(50);
      }
      const chat = (await client.call("chat.get", { id })) as ChatState;
      expect(chat.items.some((item) => item.kind === "notice" && item.text === "Context compacted")).toBe(
        true,
      );
      expect((await client.call("chat.context", { id }))?.used).toBeNull();
      expect(existsSync(join(folder, "release-checklist.md"))).toBe(true);

      await expect(
        client.call("chat.savePlan", { id, filename: "bad name.md", text: "# x" }),
      ).rejects.toThrow(/Invalid plan filename/);

      await client.call("chat.plan", { id, text: "Draft a release checklist" });
      for (let n = 0; n < 80; n++) {
        const state = (await client.call("chat.get", { id })) as ChatState;
        if (!state.busy && state.items.filter((item) => item.kind === "assistant").length >= 4) {
          break;
        }
        if (n === 79) throw new Error("chat.plan did not finish");
        await Bun.sleep(50);
      }
      const plannedAgain = (await client.call("chat.turns", { id })) as TurnRecord[];
      expect(plannedAgain.at(-1)?.plan).toBe(true);
      const afterPlan = (await client.call("chat.get", { id })) as ChatState;
      expect(afterPlan.items.at(-1)).toMatchObject({
        kind: "assistant",
        text: "# Release checklist\n\n1. Read notes\n2. Test the build",
      });
    });
  });
});
