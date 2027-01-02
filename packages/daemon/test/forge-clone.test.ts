import { afterEach, describe, expect, it } from "bun:test";
import { execFileSync } from "node:child_process";
import { chmodSync, existsSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import type { AddressInfo } from "node:net";
import { tmpdir } from "node:os";
import { join } from "node:path";
import type { ForgeState, Project } from "@saturn/protocol";
import { SaturnClient } from "@saturn/protocol/client";
import { cloneRun } from "../src/forge.ts";
import {
  databasePath,
  openSaturnDatabase,
  saturnPaths,
} from "../src/home.ts";
import { startDesignServer } from "../src/server.ts";

type Cleanup = () => void;
const cleanups: Cleanup[] = [];
const savedEnv = {
  count: process.env.GIT_CONFIG_COUNT,
  key0: process.env.GIT_CONFIG_KEY_0,
  value0: process.env.GIT_CONFIG_VALUE_0,
  key1: process.env.GIT_CONFIG_KEY_1,
  value1: process.env.GIT_CONFIG_VALUE_1,
  token: process.env.SATURN_FORGE_CLONE_TOKEN,
  path: process.env.PATH,
};

afterEach(() => {
  while (cleanups.length) cleanups.pop()!();
  restoreEnv("GIT_CONFIG_COUNT", savedEnv.count);
  restoreEnv("GIT_CONFIG_KEY_0", savedEnv.key0);
  restoreEnv("GIT_CONFIG_VALUE_0", savedEnv.value0);
  restoreEnv("GIT_CONFIG_KEY_1", savedEnv.key1);
  restoreEnv("GIT_CONFIG_VALUE_1", savedEnv.value1);
  restoreEnv("SATURN_FORGE_CLONE_TOKEN", savedEnv.token);
  restoreEnv("PATH", savedEnv.path);
});

function restoreEnv(name: string, value: string | undefined): void {
  if (value === undefined) delete process.env[name];
  else process.env[name] = value;
}

function git(cwd: string, ...args: string[]): void {
  execFileSync("git", args, { cwd, stdio: "ignore" });
}

async function fixture(options: { github?: boolean } = {}) {
  const home = mkdtempSync(join(tmpdir(), "saturn-forge-clone-"));
  cleanups.push(() => rmSync(home, { recursive: true, force: true }));
  const paths = saturnPaths(home);
  mkdirSync(paths.state, { recursive: true });
  mkdirSync(paths.config, { recursive: true });
  writeFileSync(join(paths.state, "token"), "clone-secret\n");

  const src = join(home, "src-repo");
  mkdirSync(join(src, "lib"), { recursive: true });
  writeFileSync(join(src, "lib", "a.js"), "export const n = 1;\n");
  git(src, "init", "-q", "-b", "main");
  git(src, "add", "-A");
  git(src, "-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm", "init");
  const bare = join(home, "demo.git");
  execFileSync("git", ["clone", "-q", "--bare", src, bare]);

  const cloneDir = join(home, "checkouts");
  const cloneUrl = "https://127.0.0.1/o/demo.git";
  process.env.GIT_CONFIG_COUNT = "1";
  process.env.GIT_CONFIG_KEY_0 = `url.file://${bare}.insteadOf`;
  process.env.GIT_CONFIG_VALUE_0 = cloneUrl;
  const server = createServer((req, res) => {
    const url = `http://127.0.0.1:${(server.address() as AddressInfo).port}`;
    const routes: Record<string, unknown> = {
      "/api/v1/user": { login: "me" },
      "/api/v1/user/repos?limit=50": [
        {
          full_name: "o/demo",
          html_url: `${url}/o/demo`,
          clone_url: cloneUrl,
          ssh_url: "",
          updated_at: "2026-11-24T00:00:00Z",
          default_branch: "main",
        },
      ],
      "/api/v1/repos/issues/search?type=pulls&state=open&review_requested=true&limit=50": [],
      "/api/v1/repos/issues/search?type=pulls&state=open&created=true&limit=50": [],
      "/api/v1/repos/issues/search?type=issues&state=open&assigned=true&limit=50": [],
      "/api/v1/repos/o/demo/commits/main/status": { state: "success", total_count: 1 },
    };
    const body = routes[req.url ?? ""];
    res.writeHead(body ? 200 : 404, { "content-type": "application/json" }).end(JSON.stringify(body ?? { message: "not found" }));
  });
  await new Promise<void>((resolve) => server.listen(0, "127.0.0.1", resolve));
  cleanups.push(() => server.close());
  const forgeUrl = `http://127.0.0.1:${(server.address() as AddressInfo).port}`;
  process.env.GIT_CONFIG_COUNT = "2";
  process.env.GIT_CONFIG_KEY_1 = `url.file://${bare}.insteadOf`;
  process.env.GIT_CONFIG_VALUE_1 = `${forgeUrl}/o/demo.git`;

  if (options.github) {
    const bin = join(home, "bin");
    mkdirSync(bin, { recursive: true });
    const gh = join(bin, "gh");
    writeFileSync(
      gh,
      `#!/bin/sh
if [ "$1" = "repo" ] && [ "$2" = "clone" ]; then
  exec git clone -q "file://${bare}" "$4"
fi
echo "unexpected gh $*" >&2
exit 1
`,
    );
    chmodSync(gh, 0o755);
    process.env.PATH = `${bin}:${process.env.PATH ?? ""}`;
  }

  writeFileSync(
    join(paths.config, "config.toml"),
    options.github
      ? `[daemon]\nshell = "/bin/sh"\n\n[forge]\nclone_dir = "${cloneDir}"\n\n[forge.github]\nenabled = true\n`
      : `[daemon]\nshell = "/bin/sh"\n\n[forge]\nclone_dir = "${cloneDir}"\n\n[forge.github]\nenabled = false\n\n[forge.home]\nkind = "forgejo"\nurl = "${forgeUrl}"\ntoken_env = "SATURN_FORGE_CLONE_TOKEN"\n`,
  );
  process.env.SATURN_FORGE_CLONE_TOKEN = "secret";

  const db = openSaturnDatabase(databasePath(paths));
  const daemon = startDesignServer({ token: "clone-secret", database: db, paths });
  const client = new SaturnClient(`ws://127.0.0.1:${daemon.server.port}`, "clone-secret", false);
  await client.connect();
  return { home, paths, cloneDir, bare, daemon, client, forgeUrl };
}

async function waitForRepo(client: SaturnClient, name: string): Promise<ForgeState> {
  await client.call("forge.get", { refresh: true });
  for (let i = 0; i < 40; i++) {
    const state = (await client.call("forge.get", {})) as ForgeState;
    if (!state.loading && state.repos.some((repo) => repo.name === name)) return state;
    await new Promise((resolve) => setTimeout(resolve, 50));
  }
  return (await client.call("forge.get", {})) as ForgeState;
}

describe("cloneRun", () => {
  it("joins matching clone error lines and otherwise keeps the last line", () => {
    expect(() =>
      cloneRun("sh", ["-c", "echo Cloning >&2; echo 'fatal: repository not found' >&2; exit 128"]),
    ).toThrow("fatal: repository not found");
    expect(() => cloneRun("sh", ["-c", "echo one >&2; echo last >&2; exit 1"])).toThrow("last");
  });
});

describe("forge.clone", () => {
  it("clones a Forgejo repo into clone_dir and reuses an existing checkout", async () => {
    const { cloneDir, daemon, client } = await fixture();
    try {
      await waitForRepo(client, "o/demo");
      const project = (await client.call("forge.clone", { forge: "home", repo: "o/demo" })) as Project;
      const target = join(cloneDir, "demo");
      expect(project).toMatchObject({ name: "demo", repos: [{ name: "demo", path: target }] });
      expect(existsSync(join(target, "lib", "a.js"))).toBe(true);
      expect((await client.call("projects.list", {})).map((entry) => entry.id)).toContain(project.id);

      const linked = (await client.call("forge.get", {})) as ForgeState;
      expect(linked.repos.find((repo) => repo.name === "o/demo")?.projectId).toBe(project.id);

      const again = (await client.call("forge.clone", { forge: "home", repo: "o/demo" })) as Project;
      expect(again.id).toBe(project.id);

      const unknown = await client.call("forge.clone", { forge: "missing", repo: "o/demo" }).then(
        () => "cloned",
        (error: Error) => error.message,
      );
      expect(unknown).toMatch(/unknown forge missing/);
    } finally {
      client.close();
      daemon.server.stop(true);
      daemon.close();
    }
  });

  it("clones from the account URL when Forge has not been fetched yet", async () => {
    const { cloneDir, daemon, client } = await fixture();
    try {
      const custom = join(cloneDir, "elsewhere", "demo");
      const project = (await client.call("forge.clone", { forge: "home", repo: "o/demo", dir: custom })) as Project;
      expect(project.repos[0]?.path).toBe(custom);
      expect(existsSync(join(custom, "lib", "a.js"))).toBe(true);
    } finally {
      client.close();
      daemon.server.stop(true);
      daemon.close();
    }
  });

  it("clones a GitHub repo through gh repo clone", async () => {
    const { cloneDir, daemon, client } = await fixture({ github: true });
    try {
      const project = (await client.call("forge.clone", { forge: "github", repo: "o/demo" })) as Project;
      const target = join(cloneDir, "demo");
      expect(project).toMatchObject({ name: "demo", repos: [{ name: "demo", path: target }] });
      expect(existsSync(join(target, "lib", "a.js"))).toBe(true);
    } finally {
      client.close();
      daemon.server.stop(true);
      daemon.close();
    }
  });

  it("refuses a folder that is not a clone of the Forge repo", async () => {
    const { home, cloneDir, daemon, client } = await fixture();
    try {
      const occupied = join(cloneDir, "demo");
      mkdirSync(occupied, { recursive: true });
      writeFileSync(join(occupied, "readme.txt"), "nope\n");
      const refused = await client.call("forge.clone", { forge: "home", repo: "o/demo" }).then(
        () => "cloned",
        (error: Error) => error.message,
      );
      expect(refused).toMatch(/is not a clone of/);
      expect(existsSync(join(home, "src-repo", "lib", "a.js"))).toBe(true);
    } finally {
      client.close();
      daemon.server.stop(true);
      daemon.close();
    }
  });
});
