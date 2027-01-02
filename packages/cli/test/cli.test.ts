import { describe, expect, test } from "bun:test";
import { Args } from "../src/args.ts";
import { HELP, run, type Ctx } from "../src/cli.ts";
import { findProject, parseTarget, toFixed, bar, ago, until } from "../src/format.ts";
import { pairLink, resolvePath } from "../src/home.ts";
import { profileRequest } from "../src/profile.ts";
import { packageRequest } from "../src/packages.ts";
import { workflowRequest } from "../src/workflows.ts";
import { desktopOptions } from "../src/desktop.ts";
import type { Project } from "@saturn/protocol";

function project(id: string, name: string, path: string): Project {
  return { id, name, repos: [{ name: "app", path }], wiki: null, createdAt: 0, hidden: [] };
}

describe("cli helpers", () => {
  test("takes flags out of the arguments", () => {
    const x = new Args(["-p", "demo", "fix", "--archived", "it", "-b"]);
    expect(x.opt(["--project", "-p"])).toBe("demo");
    expect(x.has("--archived")).toBe(true);
    expect(x.has("--archived")).toBe(false);
    expect(x.opt(["--branch", "-b"])).toBeUndefined();
    expect(x.joined()).toBe("fix it");
  });

  test("formats numbers and bars", () => {
    expect(toFixed(2.5, 0)).toBe("3");
    expect(bar(50, 10)).toBe("█████░░░░░");
    const now = 10_000_000_000;
    expect(ago(now - 59_000, now)).toBe("59s");
    expect(until(now + 125 * 60_000, now)).toBe("2h 5m");
  });

  test("finds the project by name folder or as the only one", () => {
    const list = [project("p1", "demo", "/x/app"), project("p2", "other", "/y")];
    expect(findProject(list, "other", "/").id).toBe("p2");
    expect(findProject(list, undefined, "/x/app/src").id).toBe("p1");
    expect(() => findProject(list, undefined, "/x/apple")).toThrow("which project? pass -p <name>");
  });

  test("splits file and line", () => {
    expect(parseTarget("src/a.ts:12:3")).toEqual({ file: "src/a.ts", line: 12 });
    expect(parseTarget("src/a.ts")).toEqual({ file: "src/a.ts", line: null });
  });

  test("normalizes relative paths", () => {
    expect(resolvePath("/x/app/src", "../README.md")).toBe("/x/app/README.md");
    expect(resolvePath("/x/app/src", "/b/../c")).toBe("/c");
  });

  test("pair links escape the token", () => {
    expect(pairLink("ws://h:1", "a+b/c")).toBe("saturn://pair?url=ws%3A%2F%2Fh%3A1&token=a%2Bb%2Fc");
  });

  test("mcp profile requires an explicit decision", () => {
    expect(profileRequest(["set", "role", "empty", "--revision", "2"], "s")).toEqual({
      method: "mcp.configure",
      params: { sessionId: "s", scope: "role", profile: "empty", revision: 2 },
    });
    expect(() => profileRequest(["decide", "1"], "s")).toThrow();
  });

  test("package preview happens before consent", () => {
    expect(packageRequest(["install", "cycle-planner", "--workspace", "demo", "--editable"])).toEqual({
      method: "packages.preview",
      params: { op: "install", id: "cycle-planner", workspace: "demo", editable: true },
    });
    expect(packageRequest(["profile", "minimal", "--approve", "abcd"]).method).toBe("packages.apply");
  });

  test("workflow run needs session and prompt", () => {
    expect(() => workflowRequest(["run", "f", "--prompt", "p"])).toThrow();
    const parsed = workflowRequest(["run", "f", "--session", "s", "--prompt", "p", "--worktree", "--revision", "12"]);
    expect(parsed.method).toBe("workflows.run");
    expect(parsed.params).toMatchObject({ id: "f", sessionId: "s", prompt: "p", revision: 12, worktree: true });
  });

  test("desktop rejects conflicting flags", () => {
    expect(() => desktopOptions(["--rune", "--legacy"])).toThrow();
    expect(() => desktopOptions(["--legacy", "--live"])).toThrow();
    expect(desktopOptions(["--sample", "--window-id", "work"]).flags).toEqual(["--sample", "--window-id", "work"]);
  });
});

describe("cli entry", () => {
  const ctx: Ctx = {
    paths: { config: "/tmp", state: "/tmp", data: "/tmp" },
    url: "ws://127.0.0.1:1",
    token: "tok",
    session: null,
    cwd: "/",
  };

  test("prints help", async () => {
    let out = "";
    const code = await run([], ctx, { write: (s) => (out += s) });
    expect(code).toBe(0);
    expect(out).toBe(`${HELP}\n`);
  });

  test("mcp needs a parent", async () => {
    await expect(run(["mcp"], ctx, { write() {} })).rejects.toThrow(
      "saturn mcp runs inside a session, or with --parent <id>",
    );
  });
});

function fakeDaemon() {
  const calls: [string, unknown][] = [];
  const server = Bun.serve({
    port: 0,
    fetch(req, srv) {
      if (srv.upgrade(req)) return undefined;
      return new Response("no", { status: 400 });
    },
    websocket: {
      message(ws, raw) {
        const msg = JSON.parse(String(raw)) as { id: number; method: string; params: Record<string, unknown> };
        calls.push([msg.method, msg.params]);
        const reply = (result: unknown) => ws.send(JSON.stringify({ id: msg.id, result }));
        if (msg.method === "projects.list") {
          reply([{ id: "p1", name: "demo", repos: [{ name: "app", path: "/x/app" }], wiki: null, createdAt: 0, hidden: [] }]);
        } else if (msg.method === "projects.add") {
          reply({ id: "p3", name: msg.params.name ?? "x", repos: [{ name: "app", path: "/z" }], wiki: null, createdAt: 0, hidden: [] });
        } else if (msg.method === "sessions.list") {
          reply([
            {
              id: "s1",
              projectId: "p1",
              repo: "app",
              branch: "main",
              cwd: "/x/app",
              kind: "agent",
              agent: "claude",
              model: null,
              modelLabel: null,
              command: ["sh"],
              title: "Fix it",
              titleLocked: false,
              status: "idle",
              exitCode: null,
              archived: false,
              createdAt: 0,
              lastActivity: 0,
              prompt: null,
              settledAt: null,
              summaryPath: null,
              view: "terminal",
              driver: null,
              ref: null,
              refs: {},
              access: "ask",
              parentId: null,
            },
          ]);
        } else if (msg.method === "hello") {
          reply({ protocol: 1, version: "0.1.0", machine: "box", home: "/home/u", editor: "nvim" });
        } else if (msg.method === "usage.get") {
          reply({
            plans: [],
            machine: {
              name: "box",
              platform: "linux",
              cpu: 12.5,
              memUsed: 4294967296,
              memTotal: 17179869184,
              load: [0.5, 0, 0],
              agents: 2,
              sessions: 5,
              uptime: 1,
              gpus: [],
            },
          });
        } else if (msg.method === "sessions.create") {
          reply({
            id: "s8",
            projectId: "p1",
            repo: "app",
            branch: null,
            cwd: "/x/app",
            kind: "shell",
            agent: null,
            model: null,
            modelLabel: null,
            command: ["sh"],
            title: "shell",
            titleLocked: false,
            status: "running",
            exitCode: null,
            archived: false,
            createdAt: 0,
            lastActivity: 0,
            prompt: null,
            settledAt: null,
            summaryPath: null,
            view: "terminal",
            driver: null,
            ref: null,
            refs: {},
            access: "ask",
            parentId: null,
          });
        } else {
          ws.send(JSON.stringify({ id: msg.id, error: { message: `unknown method ${msg.method}` } }));
        }
      },
    },
  });
  return { server, calls, url: `ws://127.0.0.1:${server.port}` };
}

describe("cli against a fake daemon", () => {
  test("runs projects, add, ls, status and shell", async () => {
    const fake = fakeDaemon();
    const ctx: Ctx = {
      paths: { config: "/tmp", state: "/tmp", data: "/tmp" },
      url: fake.url,
      token: "tok",
      session: "s1",
      cwd: "/x/app/src",
    };
    const runCmd = async (argv: string[]) => {
      let out = "";
      const code = await run(argv, ctx, { write: (s) => (out += s) });
      return { code, out };
    };
    try {
      expect(await runCmd(["projects"])).toEqual({ code: 0, out: "demo                 p1  /x/app\n" });
      expect((await runCmd(["add", "/z", "-n", "mine"])).out).toBe("added mine (p3)\n");
      expect((await runCmd(["ls"])).out).toBe("s1  idle    agent   demo@main                    Fix it\n");
      expect((await runCmd(["status"])).out).toContain("saturnd 0.1.0 on box · editor: nvim\n");
      expect((await runCmd(["shell", "-p", "demo"])).out).toBe("opened shell s8 in /x/app\n");
      expect(fake.calls.find(([m]) => m === "sessions.list")?.[1]).toEqual({ archived: false });
    } finally {
      fake.server.stop(true);
    }
  });
});
