import { afterEach, describe, expect, it } from "bun:test";
import { execFileSync } from "node:child_process";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import type { Session, TestRun } from "@saturn/protocol";
import { SaturnClient } from "@saturn/protocol/client";
import {
  databasePath,
  openSaturnDatabase,
  saturnPaths,
} from "../src/home.ts";
import { startDesignServer } from "../src/server.ts";

const homes: string[] = [];

afterEach(() => {
  while (homes.length) rmSync(homes.pop()!, { recursive: true, force: true });
});

describe("Bun runtime methods", () => {
  it("runs tests, uploads a file, pairs and opens a worktree branch", async () => {
    const home = mkdtempSync(join(tmpdir(), "saturn-rt-"));
    homes.push(home);
    const paths = saturnPaths(home);
    mkdirSync(paths.state, { recursive: true });
    mkdirSync(paths.config, { recursive: true });
    mkdirSync(paths.data, { recursive: true });
    writeFileSync(join(paths.state, "token"), "rt-secret\n");
    writeFileSync(join(paths.config, "config.toml"), '[daemon]\nshell = "/bin/sh"\n');
    const repo = join(home, "app");
    mkdirSync(join(repo, "src"), { recursive: true });
    writeFileSync(join(repo, "src", "a.js"), "export const x = 1;\n");
    writeFileSync(
      join(repo, "saturn.toml"),
      `[commands]\nhello = "echo hello"\n\n[tests.unit]\nrun = "echo 'src/a.js:1: boom'; echo 'Tests:       1 failed, 2 passed, 3 total'; exit 1"\n`,
    );
    execFileSync("git", ["init", "-q", "-b", "main"], { cwd: repo });
    execFileSync("git", ["add", "-A"], { cwd: repo });
    execFileSync(
      "git",
      ["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm", "init"],
      { cwd: repo },
    );

    const db = openSaturnDatabase(databasePath(paths));
    const daemon = startDesignServer({
      token: "rt-secret",
      database: db,
      paths,
    });
    const client = new SaturnClient(
      `ws://127.0.0.1:${daemon.server.port}`,
      "rt-secret",
      false,
    );
    try {
      await client.connect();
      const project = await client.call("projects.add", {
        paths: [repo],
        name: "App",
      });
      const session = (await client.call("sessions.create", {
        projectId: project.id,
        kind: "shell",
      })) as Session;
      const started = (await client.call("tests.run", {
        sessionId: session.id,
        name: "unit",
      })) as TestRun;
      expect(started.status).toBe("running");
      const done = await new Promise<TestRun>((resolve) => {
        const off = client.on("test.changed", (run) => {
          if (run.id === started.id && run.status !== "running") {
            off();
            resolve(run);
          }
        });
      });
      expect(done).toMatchObject({ status: "failed", passed: 2, failed: 1 });
      expect(done.failures[0]).toMatchObject({ file: "src/a.js", line: 1 });
      expect((await client.call("tests.list", { sessionId: session.id }))[0]?.id).toBe(
        done.id,
      );

      const payload = Buffer.from("upload-ok");
      const upload = await client.call("upload.begin", {
        files: [{ name: "notes.txt", size: payload.length }],
      });
      await client.call("upload.chunk", {
        upload,
        index: 0,
        offset: 0,
        data: payload.toString("base64"),
      });
      const uploaded = daemon.runtime.finishUpload(upload);
      expect(uploaded).toHaveLength(1);
      expect(readFileSync(uploaded[0]!, "utf8")).toBe("upload-ok");

      const pair = await client.call("pair.link", {});
      expect(pair.url).toBe(`ws://127.0.0.1:${daemon.server.port}`);
      expect(pair.link).toContain("saturn://pair?");
      expect(pair.svg).toStartWith("<?xml");

      const branched = (await client.call("sessions.create", {
        projectId: project.id,
        kind: "shell",
        branch: "feat/x",
      })) as Session;
      expect(branched.cwd).toContain("/worktrees/");
      const refused = (method: "services.action" | "services.logs" | "services.shell", params: Record<string, unknown>) =>
        client.call(method, params as never).then(
          () => "ok",
          (error: Error) => error.message,
        );
      expect(await refused("services.action", { sessionId: session.id, action: "up" })).toBe(
        "no compose file found in this checkout",
      );
      expect(await refused("services.logs", { sessionId: session.id, service: "web" })).toBe(
        "no compose file in this checkout",
      );
      expect(await refused("services.shell", { sessionId: session.id, service: "web" })).toBe(
        "no compose file in this checkout",
      );

      await client.call("sessions.kill", { id: session.id });
      await client.call("sessions.kill", { id: branched.id });
    } finally {
      client.close();
      daemon.server.stop(true);
      daemon.close();
    }
  });
});
