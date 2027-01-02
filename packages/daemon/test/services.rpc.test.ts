import { afterEach, describe, expect, it } from "bun:test";
import { execFileSync } from "node:child_process";
import { chmodSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import type { Session, ServicesState } from "@saturn/protocol";
import { SaturnClient } from "@saturn/protocol/client";
import { databasePath, openSaturnDatabase, saturnPaths } from "../src/home.ts";
import { startDesignServer } from "../src/server.ts";
import { shellCommand } from "../src/services.ts";

const homes: string[] = [];
const pathsSaved: string[] = [];

afterEach(() => {
  while (pathsSaved.length) process.env.PATH = pathsSaved.pop();
  while (homes.length) rmSync(homes.pop()!, { recursive: true, force: true });
});

function fakeDocker(bin: string, log: string): void {
  writeFileSync(
    join(bin, "docker"),
    `#!/usr/bin/env bun
import { appendFileSync } from "node:fs";
const args = process.argv.slice(2);
appendFileSync(${JSON.stringify(log)}, JSON.stringify(args) + "\\n");
if (args[0] === "stats") {
  const name = args.at(-1) ?? "";
  console.log(JSON.stringify({ Name: name, CPUPerc: "1.50%", MemUsage: "10MiB / 1GiB" }));
  process.exit(0);
}
let i = 0;
if (args[0] === "compose") {
  i = 1;
  while (i < args.length && (args[i] === "-p" || args[i] === "-f")) i += 2;
}
const verb = args[i];
if (verb === "config" && args.includes("--services")) {
  console.log("web");
  process.exit(0);
}
if (verb === "config") {
  console.log(JSON.stringify({ services: { web: { image: "x", ports: [{ target: 80, published: "8080" }] } } }));
  process.exit(0);
}
if (verb === "ps") {
  console.log(JSON.stringify({
    Name: "saturn-app-main-web-1",
    Service: "web",
    State: "running",
    Status: "Up 3 seconds",
    Health: "",
    Image: "x",
    Publishers: [{ PublishedPort: 8080 }],
  }));
  process.exit(0);
}
if (verb === "logs") {
  if (args.includes("--no-log-prefix")) console.log("2026-01-01T00:00:00Z hello from web");
  else console.log("web-1  | 2026-01-01T00:00:00Z hello from web");
  process.exit(0);
}
if (verb === "up" || verb === "down" || verb === "stop" || verb === "start" || verb === "restart" || verb === "rm") {
  const sleep = Number(process.env.FAKE_DOCKER_SLEEP ?? "0");
  if (sleep > 0) await Bun.sleep(sleep);
  process.exit(0);
}
if (verb === "exec") process.exit(0);
console.error("unexpected docker " + args.join(" "));
process.exit(1);
`,
  );
  chmodSync(join(bin, "docker"), 0o755);
}

describe("compose service RPCs", () => {
  it("quotes a services.shell command the way saturnd wraps inner argv", () => {
    expect(shellCommand("/bin/sh", ["docker", "compose", "exec", "web", "sh", "-c", "echo hi"])).toEqual([
      "/bin/sh",
      "-lc",
      "docker compose exec web sh -c 'echo hi'; exec /bin/sh -l",
    ]);
  });

  it("runs action, logs, shell and emits services.changed", async () => {
    const home = mkdtempSync(join(tmpdir(), "saturn-svc-rpc-"));
    homes.push(home);
    const paths = saturnPaths(home);
    mkdirSync(paths.state, { recursive: true });
    mkdirSync(paths.config, { recursive: true });
    mkdirSync(paths.data, { recursive: true });
    writeFileSync(join(paths.state, "token"), "svc-secret\n");
    writeFileSync(join(paths.config, "config.toml"), '[daemon]\nshell = "/bin/sh"\n');
    const repo = join(home, "app");
    mkdirSync(repo, { recursive: true });
    writeFileSync(join(repo, "compose.yaml"), "services:\n  web:\n    image: x\n");
    execFileSync("git", ["init", "-q", "-b", "main"], { cwd: repo });
    execFileSync("git", ["add", "-A"], { cwd: repo });
    execFileSync("git", ["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm", "init"], { cwd: repo });

    const bin = join(home, "bin");
    mkdirSync(bin);
    const log = join(home, "docker.log");
    writeFileSync(log, "");
    fakeDocker(bin, log);
    pathsSaved.push(process.env.PATH ?? "");
    process.env.PATH = `${bin}:${process.env.PATH ?? ""}`;

    const db = openSaturnDatabase(databasePath(paths));
    const daemon = startDesignServer({ token: "svc-secret", database: db, paths });
    const client = new SaturnClient(`ws://127.0.0.1:${daemon.server.port}`, "svc-secret", false);
    try {
      await client.connect();
      const project = await client.call("projects.add", { paths: [repo], name: "App" });
      const session = (await client.call("sessions.create", {
        projectId: project.id,
        kind: "shell",
      })) as Session;

      const got = (await client.call("services.get", { sessionId: session.id })) as ServicesState;
      expect(got).toMatchObject({
        compose: join(repo, "compose.yaml"),
        project: "saturn-app-main",
        slot: 0,
        busy: null,
        error: null,
      });
      expect(got.services).toEqual([
        {
          name: "web",
          state: "running",
          status: "Up 3 seconds",
          health: null,
          image: "x",
          ports: [":8080"],
          cpu: 1.5,
          mem: 10 * 1024 ** 2,
          errors: 0,
        },
      ]);

      const logs = await client.call("services.logs", { sessionId: session.id, service: "web", tail: 20 });
      expect(logs).toEqual({ lines: ["2026-01-01T00:00:00Z hello from web"] });
      const logCalls = readFileSync(log, "utf8")
        .trim()
        .split("\n")
        .map((line) => JSON.parse(line) as string[]);
      expect(logCalls.some((args) => args.includes("logs") && args.includes("--no-log-prefix") && args.includes("--tail") && args.includes("20") && args.includes("web"))).toBe(true);

      const changed: ServicesState[] = [];
      const off = client.on("services.changed", (state) => {
        changed.push(state);
      });
      process.env.FAKE_DOCKER_SLEEP = "250";
      const started = (await client.call("services.action", {
        sessionId: session.id,
        action: "up",
      })) as ServicesState;
      expect(started.busy).toBe("up");
      const busy = await client.call("services.action", { sessionId: session.id, action: "stop" }).then(
        () => "ok",
        (error: Error) => error.message,
      );
      expect(busy).toBe("still busy: up");
      const done = await new Promise<ServicesState>((resolve, reject) => {
        const timer = setTimeout(() => reject(new Error("services.changed timed out")), 4000);
        const wait = client.on("services.changed", (state) => {
          if (state.busy == null) {
            clearTimeout(timer);
            wait();
            resolve(state);
          }
        });
      });
      off();
      delete process.env.FAKE_DOCKER_SLEEP;
      expect(changed[0]?.busy).toBe("up");
      expect(done.busy).toBeNull();
      expect(done.error).toBeNull();
      const after = readFileSync(log, "utf8");
      expect(after).toContain('"up"');
      expect(after).toContain('"-d"');

      const shell = (await client.call("services.shell", {
        sessionId: session.id,
        service: "web",
      })) as Session;
      expect(shell).toMatchObject({ kind: "shell", title: "web shell", cwd: session.cwd });
      expect(shell.command[0]).toBe("/bin/sh");
      expect(shell.command[2]).toContain("docker compose");
      expect(shell.command[2]).toContain("exec web sh -c");
      expect(shell.command[2]).toContain("exec /bin/sh -l");

      await client.call("sessions.kill", { id: shell.id });
      await client.call("sessions.kill", { id: session.id });
    } finally {
      client.close();
      daemon.server.stop(true);
      daemon.close();
    }
  });
});
