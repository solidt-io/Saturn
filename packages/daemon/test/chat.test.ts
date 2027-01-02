import { afterEach, describe, expect, it } from "bun:test";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import type { ChatState, Session } from "@saturn/protocol";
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

describe("Bun Claude chats", () => {
  it("starts a fake chat, streams the reply and allows a tool", async () => {
    const home = mkdtempSync(join(tmpdir(), "saturn-chat-"));
    homes.push(home);
    const paths = saturnPaths(home);
    mkdirSync(paths.state, { recursive: true });
    mkdirSync(paths.config, { recursive: true });
    writeFileSync(join(paths.state, "token"), "chat-secret\n");
    writeFileSync(
      join(paths.config, "config.toml"),
      `[agents.fake]\nrun = "${fake} --model {model} {prompt}"\nchat = "claude"\n`,
    );
    const folder = join(home, "app");
    mkdirSync(folder, { recursive: true });
    process.env.CLAUDE_CONFIG_DIR = join(home, "claude");

    const db = openSaturnDatabase(databasePath(paths));
    const daemon = startDesignServer({
      token: "chat-secret",
      database: db,
      paths,
    });
    const client = new SaturnClient(
      `ws://127.0.0.1:${daemon.server.port}`,
      "chat-secret",
      false,
    );
    try {
      await client.connect();
      const project = await client.call("projects.add", {
        paths: [folder],
        name: "App",
      });
      const idle = (id: string) =>
        new Promise<void>((resolve) => {
          const off = client.on("chat.status", (event) => {
            if (event.sessionId === id && !event.busy) {
              off();
              resolve();
            }
          });
        });
      const started = idleWait(client);
      const session = (await client.call("compose.start", {
        projectId: project.id,
        agent: "fake",
        model: "m",
        prompt: "hello",
        view: "chat",
      })) as Session;
      await started(session.id);
      const chat = (await client.call("chat.get", { id: session.id })) as ChatState;
      expect(chat.items.map((item) => [item.kind, "text" in item ? item.text : ""])).toEqual([
        ["user", "hello"],
        ["assistant", "echo: hello"],
      ]);

      const asked = new Promise<string>((resolve) => {
        const off = client.on("chat.status", (event) => {
          if (event.sessionId === session.id && event.approvals[0]) {
            off();
            resolve(event.approvals[0].id);
          }
        });
      });
      const after = idle(session.id);
      await client.call("chat.send", { id: session.id, text: "use a tool" });
      const approval = await asked;
      await client.call("chat.approve", {
        id: session.id,
        approval,
        decision: "allow",
      });
      await after;
      expect(
        ((await client.call("chat.get", { id: session.id })) as ChatState).items.at(-1),
      ).toMatchObject({ kind: "assistant", text: "ran it" });
    } finally {
      client.close();
      daemon.server.stop(true);
      daemon.close();
    }
  });

  it("previews argv, changes access and effort, and branches a chat", async () => {
    const home = mkdtempSync(join(tmpdir(), "saturn-chat-"));
    homes.push(home);
    const paths = saturnPaths(home);
    mkdirSync(paths.state, { recursive: true });
    mkdirSync(paths.config, { recursive: true });
    mkdirSync(paths.data, { recursive: true });
    writeFileSync(join(paths.state, "token"), "chat-secret\n");
    writeFileSync(
      join(paths.config, "config.toml"),
      `[agents.fake]\nrun = "${fake} --model {model} {prompt}"\nchat = "claude"\n`,
    );
    const folder = join(home, "app");
    mkdirSync(folder, { recursive: true });
    process.env.CLAUDE_CONFIG_DIR = join(home, "claude");

    const db = openSaturnDatabase(databasePath(paths));
    const daemon = startDesignServer({
      token: "chat-secret",
      database: db,
      paths,
    });
    const client = new SaturnClient(
      `ws://127.0.0.1:${daemon.server.port}`,
      "chat-secret",
      false,
    );
    try {
      await client.connect();
      const preview = (await client.call("compose.preview", {
        agent: "fake",
        model: "m",
        prompt: "hello there",
        access: "full",
        effort: "high",
      })) as { argv: string[]; display: string };
      expect(preview.argv).toContain("--session-id");
      expect(preview.argv).toContain("<id>");
      expect(preview.argv).toContain("--dangerously-skip-permissions");
      expect(preview.argv).toContain("--effort");
      expect(preview.argv).toContain("high");
      expect(preview.display).toContain("hello there");
      const emptyPreview = (await client.call("compose.preview", {
        agent: "fake",
        model: "m",
        prompt: "",
      })) as { argv: string[]; display: string };
      expect(emptyPreview.argv).toContain("…");
      expect(emptyPreview.argv).toContain("--permission-mode");
      expect(emptyPreview.argv).toContain("auto");

      const project = await client.call("projects.add", {
        paths: [folder],
        name: "App",
      });
      const ready = idleWait(client);
      const session = (await client.call("compose.start", {
        projectId: project.id,
        agent: "fake",
        model: "m",
        prompt: "hello",
        view: "chat",
      })) as Session;
      await ready(session.id);
      await client.call("chat.get", { id: session.id });

      const asked = (await client.call("chat.access", {
        id: session.id,
        access: "ask",
      })) as Session;
      expect(asked.access).toBe("ask");
      await expect(
        client.call("chat.access", { id: session.id, access: "readonly" }),
      ).rejects.toThrow(/read-only/);

      const effort = (await client.call("chat.effort", {
        id: session.id,
        effort: "high",
      })) as Session;
      expect(effort.effort).toBe("high");
      await expect(
        client.call("chat.effort", { id: session.id, effort: "ultra" }),
      ).rejects.toThrow(/does not support ultra/);
      const cleared = (await client.call("chat.effort", {
        id: session.id,
        effort: null,
      })) as Session;
      expect(cleared.effort).toBe("default");
      await client.call("chat.get", { id: session.id });

      const chat = (await client.call("chat.get", { id: session.id })) as ChatState;
      const user = chat.items.find((item) => item.kind === "user");
      const reply = chat.items.find((item) => item.kind === "assistant");
      expect(user && reply).toBeTruthy();
      const rewind = (await client.call("chat.branch", {
        id: session.id,
        message: user!.id,
        before: true,
      })) as Session;
      expect(rewind.id).not.toBe(session.id);
      expect(rewind.title.startsWith("Rewind")).toBe(true);
      expect(rewind.cwd).toBe(session.cwd);
      const empty = (await client.call("chat.get", { id: rewind.id })) as ChatState;
      expect(empty.items).toEqual([]);

      const fork = (await client.call("chat.branch", {
        id: session.id,
        message: reply!.id,
        before: false,
      })) as Session;
      expect(fork.title.startsWith("Fork")).toBe(true);
      const kept = (await client.call("chat.get", { id: fork.id })) as ChatState;
      expect(kept.items.map((item) => item.kind)).toEqual(["user", "assistant"]);
      expect(kept.items.map((item) => ("text" in item ? item.text : ""))).toEqual([
        "hello",
        "echo: hello",
      ]);
      const carried = idleWait(client);
      const carryDone = carried(fork.id);
      await client.call("chat.send", { id: fork.id, text: "continue" });
      await carryDone;
      const afterCarry = (await client.call("chat.get", { id: fork.id })) as ChatState;
      expect(afterCarry.items.find((item) => item.kind === "user" && item.text.startsWith("continue"))).toBeTruthy();
      const carryReply = afterCarry.items.at(-1);
      expect(carryReply && "text" in carryReply ? carryReply.text : "").toContain(
        "continues an earlier conversation",
      );

      await client.call("chat.get", { id: session.id });
      const current = asked;
      const target = {
        createdAt: current.createdAt,
        cwd: current.cwd,
        driver: current.driver,
        agent: current.agent,
        model: current.model,
        effort: cleared.effort ?? null,
        access: current.access,
      };
      const fresh = (await client.call("chat.branch", {
        id: session.id,
        message: user!.id,
        before: true,
        fresh: { expectedTarget: target, title: "Fresh start\nsecond line" },
      } as { id: string; message: string; before: boolean })) as Session;
      expect(fresh.title).toBe("Fresh start");
      const blank = (await client.call("chat.get", { id: fresh.id })) as ChatState;
      expect(blank.items).toEqual([]);
    } finally {
      client.close();
      daemon.server.stop(true);
      daemon.close();
    }
  });
});

function idleWait(client: SaturnClient) {
  return (id: string) =>
    new Promise<void>((resolve) => {
      const off = client.on("chat.status", (event) => {
        if (event.sessionId === id && !event.busy) {
          off();
          resolve();
        }
      });
    });
}
