import { afterEach, describe, expect, it } from "bun:test";
import { execFileSync } from "node:child_process";
import {
  chmodSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import type { UpdateStatus } from "@saturn/protocol";
import { SaturnClient } from "@saturn/protocol/client";
import { databasePath, openSaturnDatabase, saturnPaths } from "../src/home.ts";
import { startDesignServer } from "../src/server.ts";
import {
  channelKey,
  commandOf,
  methodOf,
  newestTag,
  parseChannel,
  rollback,
  SPECS,
  versionOf,
} from "../src/updates.ts";

const homes: string[] = [];
const oldPath = process.env.PATH;

afterEach(() => {
  process.env.PATH = oldPath;
  while (homes.length) rmSync(homes.pop()!, { recursive: true, force: true });
});

function git(cwd: string, ...args: string[]): void {
  execFileSync("git", args, { cwd, stdio: "ignore" });
}

function fixture(agents = false) {
  const home = mkdtempSync(join(tmpdir(), "saturn-up-"));
  homes.push(home);
  const paths = saturnPaths(home);
  mkdirSync(paths.state, { recursive: true });
  mkdirSync(paths.config, { recursive: true });
  mkdirSync(paths.data, { recursive: true });
  writeFileSync(join(paths.state, "token"), "up-secret\n");
  const repo = join(home, "repo");
  mkdirSync(repo, { recursive: true });
  writeFileSync(join(repo, "README"), "saturn\n");
  git(repo, "init", "-q", "-b", "main");
  git(repo, "add", "-A");
  git(repo, "-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm", "init");
  git(repo, "tag", "-f", "nightly");
  writeFileSync(
    join(paths.config, "config.toml"),
    `[daemon]\nname = "up"\n\n[update]\nrepo = "${repo}"\nagents = ${agents}\n`,
  );
  const bin = join(home, "bin");
  mkdirSync(bin);
  process.env.PATH = `${bin}:${oldPath ?? ""}`;
  const db = openSaturnDatabase(databasePath(paths));
  const daemon = startDesignServer({ token: "up-secret", database: db, paths });
  const client = new SaturnClient(`ws://127.0.0.1:${daemon.server.port}`, "up-secret", false);
  return { home, paths, repo, bin, daemon, client };
}

describe("update helpers", () => {
  it("parses channels and round-trips keys", () => {
    for (const [raw, key] of [
      ["nightly", "nightly"],
      ["stable", "stable"],
      ["main", "main"],
      ["pr:12", "pr:12"],
      ["#12", "pr:12"],
      ["branch:fix/login", "branch:fix/login"],
      ["fix/login", "branch:fix/login"],
    ] as const) {
      expect(channelKey(parseChannel(raw))).toBe(key);
    }
    expect(() => parseChannel("pr:x")).toThrow("Not a PR number");
    expect(() => parseChannel("--upload-pack=x")).toThrow("Not a branch name");
    expect(() => parseChannel("a..b")).toThrow("Not a branch name");
  });

  it("knows how an agent was installed", () => {
    const claude = SPECS[0]!;
    const gemini = SPECS.find((s) => s.bin === "gemini")!;
    expect(methodOf(claude, "/nix/store/abc-claude/bin/claude")).toBe("nix");
    expect(methodOf(claude, "/home/u/.local/share/claude/versions/2.1.3")).toBe("self");
    expect(methodOf(gemini, "/usr/lib/node_modules/@google/gemini-cli/dist/index.js")).toBe("npm");
    expect(methodOf(gemini, "/usr/bin/gemini")).toBe("other");
    expect(commandOf(gemini, "/usr/bin/gemini", "npm")?.join(" ")).toBe(
      "npm install -g @google/gemini-cli@latest",
    );
    expect(commandOf(claude, "/b/claude", "self")?.join(" ")).toBe("/b/claude update");
  });

  it("compares versions by number", () => {
    expect(versionOf("2.1.333")).toEqual([2, 1, 333]);
    expect(versionOf("2.1.40")).toEqual([2, 1, 40]);
    expect(versionOf("1.7.0-beta.1")).toEqual([1, 7, 0]);
    expect(versionOf("x")).toBeNull();
  });

  it("picks the newest vMAJOR.MINOR.PATCH tag", () => {
    expect(newestTag("v0.9.0\nv0.10.0\nv0.2.1\nnightly\nvx")).toBe("v0.10.0");
    expect(newestTag("nightly")).toBeNull();
    expect(newestTag("v2.0.0-nightly.1\nv1.0.0\nv2.0.0-rc.3\nv99")).toBe("v1.0.0");
  });

  it("swaps the install with the previous one", () => {
    const home = mkdtempSync(join(tmpdir(), "saturn-rb-"));
    homes.push(home);
    const paths = saturnPaths(home);
    mkdirSync(paths.state, { recursive: true });
    mkdirSync(paths.data, { recursive: true });
    writeFileSync(join(paths.data, "app"), "new");
    writeFileSync(join(paths.data, "app.prev"), "old");
    writeFileSync(join(paths.data, "ui"), "new-ui");
    writeFileSync(join(paths.data, "ui.prev"), "old-ui");
    writeFileSync(join(paths.data, "app.json"), '{"commit":"new"}');
    writeFileSync(join(paths.data, "app.prev.json"), '{"commit":"old"}');
    rollback(paths);
    expect(readFileSync(join(paths.data, "app"), "utf8")).toBe("old");
    expect(readFileSync(join(paths.data, "app.prev"), "utf8")).toBe("new");
    expect(readFileSync(join(paths.data, "ui"), "utf8")).toBe("old-ui");
    expect(readFileSync(join(paths.data, "app.json"), "utf8")).toBe('{"commit":"old"}');
    expect(readFileSync(join(paths.state, "update.json"), "utf8")).toContain('"state":"installed"');
  });
});

describe("Bun update methods", () => {
  it("runs local, channel and rollback installs through the real CLI", () => {
    const { home, paths, repo, bin, daemon } = fixture();
    daemon.server.stop(true);
    daemon.close();
    const cli = join(import.meta.dir, "../../cli/src/main.ts");
    const run = (...args: string[]) => execFileSync(process.execPath, [cli, "update", ...args], {
      cwd: repo, env: { ...process.env, SATURN_HOME: home }, stdio: "pipe",
    });
    const install = join(repo, "scripts/install.sh");
    mkdirSync(join(repo, "scripts"));
    mkdirSync(join(repo, "packages/daemon/src"), { recursive: true });
    writeFileSync(join(repo, "packages/daemon/src/main.ts"), "");
    writeFileSync(install, `#!/bin/sh
set -e
cd "$SATURN_HOME/data"
if test -f app; then mv app app.prev; fi
echo "$SATURN_UPDATE_REF" > app
`, { mode: 0o755 });
    writeFileSync(join(bin, "systemctl"), `#!/bin/sh
echo "$SATURN_HOME/data/app/bin/saturnd"
echo "$@" >> "$SATURN_HOME/calls"
`, { mode: 0o755 });
    git(repo, "add", "-A");
    git(repo, "-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm", "installer");
    git(repo, "switch", "-qc", "local-theme");
    writeFileSync(join(repo, "untracked"), "keep");
    const app = () => readFileSync(join(paths.data, "app"), "utf8").trim();
    run("--local");
    expect(app()).toBe("local-theme");
    expect(readFileSync(join(repo, "untracked"), "utf8")).toBe("keep");
    expect(readFileSync(join(paths.config, "config.toml"), "utf8")).not.toContain("channel =");
    run("--apply", "main");
    expect(app()).toBe("main");
    run("--apply-rollback");
    expect(app()).toBe("local-theme");
    writeFileSync(install, "#!/bin/sh\nexit 1\n");
    expect(() => run("--local", repo)).toThrow();
    expect(app()).toBe("local-theme");
    expect(readFileSync(join(home, "calls"), "utf8").match(/restart saturnd/g)).toHaveLength(3);
  });

  it("looks up a channel, installs through saturn, and rolls back", async () => {
    const { paths, repo, bin, daemon, client } = fixture();
    const marker = join(paths.state, "saturn-args");
    writeFileSync(
      join(bin, "saturn"),
      `#!/bin/sh
printf '%s\\n' "$*" >> "${marker}"
mkdir -p "${paths.state}"
now=$(date +%s)
printf '{"state":"running","channel":"%s","commit":null,"rollback":%s,"started":%s,"finished":null,"restarted":false,"error":null}\\n' "$3" "$([ "$2" = "--apply-rollback" ] && echo true || echo false)" "$now" > "${paths.state}/update.json"
echo "Updating" > "${paths.state}/update.log"
sleep 0.2
printf '{"state":"installed","channel":"%s","commit":null,"rollback":%s,"started":%s,"finished":%s,"restarted":false,"error":null}\\n' "$3" "$([ "$2" = "--apply-rollback" ] && echo true || echo false)" "$now" "$now" > "${paths.state}/update.json"
echo "Installed; restart saturnd to switch." >> "${paths.state}/update.log"
`,
    );
    chmodSync(join(bin, "saturn"), 0o755);
    try {
      await client.connect();
      const head = execFileSync("git", ["rev-parse", "HEAD"], { cwd: repo, encoding: "utf8" }).trim();
      const checked = (await client.call("update.status", { check: true })) as UpdateStatus;
      expect(checked.channel).toBe("nightly");
      expect(checked.latest?.commit).toBe(head);
      expect(checked.error).toBeNull();
      expect(checked.current).toBeNull();
      expect(checked.available).toBe(false);
      expect(checked.agents).toEqual([]);

      const pr = (await client.call("update.status", { channel: "pr:7" })) as UpdateStatus;
      expect(pr.channel).toBe("pr:7");
      expect(pr.latest).toBeNull();
      expect(pr.error).toContain("refs/pull/7/head");
      expect(readFileSync(join(paths.config, "config.toml"), "utf8")).toContain('channel = "pr:7"');
      let rejected = "";
      try {
        await client.call("update.status", { channel: "--upload-pack=x" });
      } catch (cause) {
        rejected = cause instanceof Error ? cause.message : String(cause);
      }
      expect(rejected).toContain("Not a branch name");
      expect(((await client.call("update.status", { channel: "main" })) as UpdateStatus).latest?.commit).toBe(
        head,
      );

      const changed: UpdateStatus[] = [];
      const off = client.on("update.changed", (status) => {
        changed.push(status);
      });
      const started = (await client.call("update.run", { channel: "main" })) as UpdateStatus;
      expect(started.channel).toBe("main");
      expect(readFileSync(join(paths.config, "config.toml"), "utf8")).toContain('channel = "main"');
      const installed = await new Promise<UpdateStatus>((resolve, reject) => {
        const timer = setTimeout(() => reject(new Error("update.changed timed out")), 5000);
        const wait = client.on("update.changed", (status) => {
          if (status.job?.state === "installed") {
            clearTimeout(timer);
            wait();
            resolve(status);
          }
        });
      });
      off();
      expect(installed.job?.rollback).toBe(false);
      expect(installed.log.at(-1)).toContain("Installed");
      expect(readFileSync(marker, "utf8")).toContain("update --apply main");
      expect(changed.length).toBeGreaterThan(0);

      const rolled = (await client.call("update.rollback", {})) as UpdateStatus;
      expect(rolled.job?.rollback ?? false).toBe(false);
      await new Promise((resolve) => setTimeout(resolve, 400));
      expect(readFileSync(marker, "utf8")).toContain("update --apply-rollback");
    } finally {
      client.close();
      daemon.server.stop(true);
      daemon.close();
    }
  });

  it("updates an agent CLI after a check", async () => {
    const { bin, daemon, client } = fixture(true);
    writeFileSync(
      join(bin, "claude"),
      `#!/bin/sh
if [ "$1" = "--version" ]; then echo "1.0.0 (Claude Code)"; exit 0; fi
if [ "$1" = "update" ]; then echo updated; exit 0; fi
exit 1
`,
    );
    chmodSync(join(bin, "claude"), 0o755);
    try {
      await client.connect();
      const checked = (await client.call("update.status", { check: true })) as UpdateStatus;
      const claude = checked.agents.find((agent) => agent.name === "claude");
      expect(claude?.path).toBe(join(bin, "claude"));
      expect(claude?.current).toBe("1.0.0");
      expect(claude?.method).toBe("self");
      const done = new Promise<UpdateStatus>((resolve, reject) => {
        const timer = setTimeout(() => reject(new Error("agent update timed out")), 8000);
        let sawUpdating = false;
        const off = client.on("update.changed", (status) => {
          const agent = status.agents.find((item) => item.name === "claude");
          if (agent?.updating) sawUpdating = true;
          if (sawUpdating && agent && !agent.updating) {
            clearTimeout(timer);
            off();
            resolve(status);
          }
        });
      });
      const started = (await client.call("update.agent", { name: "claude" })) as UpdateStatus;
      expect(started.agents.find((agent) => agent.name === "claude")).toBeDefined();
      const finished = await done;
      const agent = finished.agents.find((item) => item.name === "claude");
      expect(agent?.updating).toBe(false);
      expect(agent?.error).toBeNull();
      expect(agent?.current).toBe("1.0.0");
    } finally {
      client.close();
      daemon.server.stop(true);
      daemon.close();
    }
  }, 20000);
});
