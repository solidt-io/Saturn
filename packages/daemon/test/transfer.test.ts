import { afterEach, describe, expect, it } from "bun:test";
import { execFileSync } from "node:child_process";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import type { GitSnapshot, Session } from "@saturn/protocol";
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

function git(cwd: string, ...args: string[]): string {
  return execFileSync("git", args, { cwd, encoding: "utf8" }).trim();
}

function initRepo(path: string, file: string, text: string): void {
  mkdirSync(path, { recursive: true });
  writeFileSync(join(path, file), text);
  execFileSync("git", ["init", "-q", "-b", "main"], { cwd: path });
  execFileSync("git", ["add", "-A"], { cwd: path });
  execFileSync(
    "git",
    ["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm", "init"],
    { cwd: path },
  );
}

describe("Bun workspace.transfer", () => {
  it("snapshots a dirty worktree and imports the pack on the destination", async () => {
    const home = mkdtempSync(join(tmpdir(), "saturn-xfer-"));
    homes.push(home);
    const paths = saturnPaths(home);
    mkdirSync(paths.state, { recursive: true });
    mkdirSync(paths.config, { recursive: true });
    writeFileSync(join(paths.state, "token"), "xfer-secret\n");
    writeFileSync(join(paths.config, "config.toml"), '[daemon]\nshell = "/bin/sh"\n');

    const source = join(home, "source");
    const dest = join(home, "dest");
    initRepo(source, "a.txt", "one\n");
    execFileSync("git", ["clone", "-q", source, dest]);
    writeFileSync(join(source, "a.txt"), "changed\n");
    writeFileSync(join(source, "b.txt"), "new\n");
    const sourceHead = git(source, "rev-parse", "HEAD");
    const sourceIndex = git(source, "diff", "--cached", "--name-only");

    const db = openSaturnDatabase(databasePath(paths));
    const daemon = startDesignServer({
      token: "xfer-secret",
      database: db,
      paths,
    });
    const client = new SaturnClient(
      `ws://127.0.0.1:${daemon.server.port}`,
      "xfer-secret",
      false,
    );
    try {
      await client.connect();
      const from = await client.call("projects.add", { paths: [source], name: "Source" });
      const to = await client.call("projects.add", { paths: [dest], name: "Dest" });
      const session = (await client.call("sessions.create", {
        projectId: from.id,
        kind: "shell",
      })) as Session;

      const have = (await client.call("workspace.transfer", {
        op: "have",
        project: to.id,
        repo: to.repos[0]!.name,
        branch: "main",
      })) as string[];
      expect(have.length).toBeGreaterThan(0);
      expect(have[0]).toBe(git(dest, "rev-parse", "HEAD"));

      const snapshot = (await client.call("workspace.transfer", {
        op: "prepare",
        id: session.id,
        have,
      })) as GitSnapshot;
      expect(snapshot.dirty).toBe(true);
      expect(snapshot.size).toBeGreaterThan(0);
      expect(snapshot.tip).not.toBe(sourceHead);
      expect(snapshot.files.some((row) => row.includes("a.txt"))).toBe(true);
      expect(git(source, "rev-parse", "HEAD")).toBe(sourceHead);
      expect(git(source, "diff", "--cached", "--name-only")).toBe(sourceIndex);
      expect(readFileSync(join(source, "a.txt"), "utf8")).toBe("changed\n");

      const token = (await client.call("workspace.transfer", { op: "begin" })) as string;
      let offset = 0;
      while (offset < snapshot.size) {
        const part = (await client.call("workspace.transfer", {
          op: "read",
          token: snapshot.token,
          offset,
        })) as { data: string; size: number };
        expect(part.size).toBeGreaterThan(0);
        await client.call("workspace.transfer", {
          op: "append",
          token,
          offset,
          data: part.data,
        });
        offset += part.size;
      }
      expect(
        await client.call("workspace.transfer", {
          op: "import",
          token,
          project: to.id,
          repo: to.repos[0]!.name,
          tip: snapshot.tip,
        }),
      ).toBe(true);
      expect(git(dest, "rev-parse", "--verify", `${snapshot.tip}^{commit}`)).toBe(
        snapshot.tip,
      );
      expect(git(dest, "show", `${snapshot.tip}:a.txt`)).toBe("changed");
      expect(git(dest, "show", `${snapshot.tip}:b.txt`)).toBe("new");
      expect(await client.call("workspace.transfer", { op: "drop", token: snapshot.token })).toBe(
        true,
      );
      await expect(
        client.call("workspace.transfer", {
          op: "read",
          token: snapshot.token,
          offset: 0,
        }),
      ).rejects.toThrow("Snapshot expired");
      await client.call("sessions.kill", { id: session.id });
    } finally {
      client.close();
      daemon.server.stop(true);
      daemon.close();
    }
  });

  it("snapshots a clean worktree without rewriting HEAD", async () => {
    const home = mkdtempSync(join(tmpdir(), "saturn-xfer-"));
    homes.push(home);
    const paths = saturnPaths(home);
    mkdirSync(paths.state, { recursive: true });
    mkdirSync(paths.config, { recursive: true });
    writeFileSync(join(paths.state, "token"), "xfer-secret\n");
    writeFileSync(join(paths.config, "config.toml"), '[daemon]\nshell = "/bin/sh"\n');

    const source = join(home, "source");
    const dest = join(home, "dest");
    initRepo(source, "a.txt", "one\n");
    execFileSync("git", ["clone", "-q", source, dest]);
    const sourceHead = git(source, "rev-parse", "HEAD");

    const db = openSaturnDatabase(databasePath(paths));
    const daemon = startDesignServer({
      token: "xfer-secret",
      database: db,
      paths,
    });
    const client = new SaturnClient(
      `ws://127.0.0.1:${daemon.server.port}`,
      "xfer-secret",
      false,
    );
    try {
      await client.connect();
      const from = await client.call("projects.add", { paths: [source], name: "Source" });
      const to = await client.call("projects.add", { paths: [dest], name: "Dest" });
      const session = (await client.call("sessions.create", {
        projectId: from.id,
        kind: "shell",
      })) as Session;
      const have = (await client.call("workspace.transfer", {
        op: "have",
        project: to.id,
        repo: to.repos[0]!.name,
        branch: "main",
      })) as string[];
      const snapshot = (await client.call("workspace.transfer", {
        op: "prepare",
        id: session.id,
        have,
      })) as GitSnapshot;
      expect(snapshot.dirty).toBe(false);
      expect(snapshot.tip).toBe(sourceHead);
      expect(snapshot.common).toBe(sourceHead);
      expect(git(source, "rev-parse", "HEAD")).toBe(sourceHead);
      await client.call("workspace.transfer", { op: "drop", token: snapshot.token });
      await client.call("sessions.kill", { id: session.id });
    } finally {
      client.close();
      daemon.server.stop(true);
      daemon.close();
    }
  });

  it("rejects invalid destination history and unknown ops", async () => {
    const home = mkdtempSync(join(tmpdir(), "saturn-xfer-"));
    homes.push(home);
    const paths = saturnPaths(home);
    mkdirSync(paths.state, { recursive: true });
    mkdirSync(paths.config, { recursive: true });
    writeFileSync(join(paths.state, "token"), "xfer-secret\n");
    writeFileSync(join(paths.config, "config.toml"), '[daemon]\nshell = "/bin/sh"\n');
    const repo = join(home, "app");
    initRepo(repo, "a.txt", "one\n");

    const db = openSaturnDatabase(databasePath(paths));
    const daemon = startDesignServer({
      token: "xfer-secret",
      database: db,
      paths,
    });
    const client = new SaturnClient(
      `ws://127.0.0.1:${daemon.server.port}`,
      "xfer-secret",
      false,
    );
    try {
      await client.connect();
      const project = await client.call("projects.add", { paths: [repo], name: "App" });
      const session = (await client.call("sessions.create", {
        projectId: project.id,
        kind: "shell",
      })) as Session;
      await expect(
        client.call("workspace.transfer", {
          op: "prepare",
          id: session.id,
          have: ["not-a-commit"],
        }),
      ).rejects.toThrow("Invalid destination history");
      await expect(
        client.call("workspace.transfer", { op: "nope" } as never),
      ).rejects.toThrow("Unknown transfer op");
      expect(await client.call("workspace.transfer", { op: "drop", token: "missing" })).toBe(
        true,
      );
      const token = (await client.call("workspace.transfer", { op: "begin" })) as string;
      await expect(
        client.call("workspace.transfer", {
          op: "append",
          token,
          offset: 0,
          data: "!!!!",
        }),
      ).rejects.toThrow("Invalid transfer data");
      await client.call("workspace.transfer", { op: "drop", token });
      await client.call("sessions.kill", { id: session.id });
    } finally {
      client.close();
      daemon.server.stop(true);
      daemon.close();
    }
  });
});
