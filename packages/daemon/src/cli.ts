#!/usr/bin/env node
import { hostname } from "node:os";
import { resolve } from "node:path";
import { SaturnClient } from "@saturn/protocol/client";
import type { Project, Session, TestRun, Usage, WikiStatus } from "@saturn/protocol";
import { loadConfig } from "./config.ts";
import { serveMcp } from "./mcp.ts";
import { paths } from "./paths.ts";
import { readToken } from "./token.ts";

const HELP = `saturn — terminal-first workspace

usage:
  saturn daemon [--host H] [--port P]   run saturnd in the foreground
  saturn status                          daemon, machine and plan usage
  saturn projects                        list projects
  saturn add <dir...> [--name N]         add a project with one or more repos
  saturn ls [--archived]                 list sessions
  saturn search <words> [-p project]     search all sessions, including settled ones
  saturn settle [id] [--notes TEXT]      summary to the project wiki, then archive (default: this session)
  saturn new [-a agent] [-m model] [-p project] [-b branch] <prompt>
  saturn shell [-p project] [-b branch]  open a shell session
  saturn open <file[:line]>              open a file in the editor (inside a session)
  saturn test [name]                     run a test from saturn.toml (inside a session)
  saturn config suggest [-p project]     print a suggested saturn.toml
  saturn usage                           plan limits and machine stats
  saturn wiki status|sync|maintain
  saturn wiki setup <dir> [--remote URL] [--sync-at HH:MM] [--maintainer CMD] [--maintainer-at HH:MM]
  saturn token                           print the URL and token for remote clients
  saturn mcp [--parent id]               MCP server that lets an agent delegate to other agents (default: this session)

env: SATURN_URL and SATURN_TOKEN point the CLI at another machine.`;

const argv = process.argv.slice(2);

function opt(...names: string[]): string | undefined {
  for (const n of names) {
    const i = argv.indexOf(n);
    if (i >= 0) {
      const v = argv[i + 1];
      argv.splice(i, 2);
      return v;
    }
  }
  return undefined;
}

function has(name: string): boolean {
  const i = argv.indexOf(name);
  if (i >= 0) argv.splice(i, 1);
  return i >= 0;
}

function die(msg: string): never {
  console.error(`saturn: ${msg}`);
  process.exit(1);
}

async function connect(): Promise<SaturnClient> {
  const p = paths();
  const url = process.env.SATURN_URL ?? `ws://127.0.0.1:${loadConfig(p.config).port}`;
  const token = process.env.SATURN_TOKEN ?? readToken(p);
  const c = new SaturnClient(url, token, false);
  await c.connect().catch(() => die(`saturnd is not running at ${url}. Start it with: saturn daemon`));
  return c;
}

function ago(ms: number): string {
  const s = Math.round((Date.now() - ms) / 1000);
  if (s < 60) return `${s}s`;
  if (s < 3600) return `${Math.round(s / 60)}m`;
  if (s < 86400) return `${Math.round(s / 3600)}h`;
  return `${Math.round(s / 86400)}d`;
}

function until(ms: number): string {
  const m = Math.max(0, Math.round((ms - Date.now()) / 60000));
  return m >= 60 * 24 ? `${Math.floor(m / 1440)}d ${Math.floor((m % 1440) / 60)}h` : m >= 60 ? `${Math.floor(m / 60)}h ${m % 60}m` : `${m}m`;
}

function bar(pct: number, width = 20): string {
  const n = Math.round((Math.min(100, Math.max(0, pct)) / 100) * width);
  return "█".repeat(n) + "░".repeat(width - n);
}

function gb(b: number): string {
  return `${(b / 1024 ** 3).toFixed(1)} GB`;
}

function printUsage(u: Usage): void {
  const name = Math.max(7, ...u.plans.map((p) => p.label.length));
  const span = Math.max(12, ...u.plans.flatMap((p) => p.windows.map((w) => w.label.length)));
  for (const p of u.plans) {
    if (p.error) {
      console.log(`${p.label.padEnd(name)} ${p.error}`);
      continue;
    }
    for (const w of p.windows) {
      const reset = w.resetsAt ? `  resets in ${until(w.resetsAt)}` : "";
      console.log(`${p.label.padEnd(name)} ${w.label.padEnd(span)} ${bar(w.used)} ${String(Math.round(w.used)).padStart(3)}%${reset}`);
    }
  }
  const m = u.machine;
  console.log(
    `${m.name}: cpu ${m.cpu.toFixed(0)}% · ram ${gb(m.memUsed)} / ${gb(m.memTotal)} · load ${m.load[0].toFixed(2)} · ${m.agents} agents, ${m.sessions} sessions`,
  );
}

function printWiki(w: WikiStatus): void {
  if (!w.path) {
    console.log("no wiki set up. Run: saturn wiki setup ~/wiki");
    return;
  }
  console.log(`wiki       ${w.path}${w.exists ? "" : " (missing)"}${w.isGit ? " · git" : ""}`);
  console.log(`remote     ${w.remote ?? "none"}`);
  console.log(`sync       ${w.sync.at ? `daily at ${w.sync.at}` : "manual"}${w.sync.lastRun ? ` · last ${ago(w.sync.lastRun)} ago: ${w.sync.lastResult}` : ""}`);
  console.log(`maintainer ${w.maintainer.run ?? "none"}${w.maintainer.at ? ` at ${w.maintainer.at}` : ""}${w.maintainer.lastRun ? ` · last ${ago(w.maintainer.lastRun)} ago` : ""}`);
}

function findProject(list: Project[], name: string | undefined): Project {
  if (name) {
    const p = list.find((x) => x.id === name || x.name === name);
    if (!p) die(`no project called ${name}`);
    return p;
  }
  const cwd = process.cwd();
  const inside = list.find((p) => p.repos.some((r) => cwd === r.path || cwd.startsWith(r.path + "/")));
  if (inside) return inside;
  if (list.length === 1) return list[0];
  die("which project? pass -p <name>");
}

function needSession(): string {
  const s = process.env.SATURN_SESSION;
  if (!s) die("run this inside a Saturn session (SATURN_SESSION is not set)");
  return s;
}

function printRun(r: TestRun): void {
  const icon = r.status === "passed" ? "✓" : r.status === "running" ? "…" : "✗";
  const secs = r.endedAt ? ` in ${((r.endedAt - r.startedAt) / 1000).toFixed(1)}s` : "";
  console.log(`${icon} ${r.name}: ${r.passed} passed, ${r.failed} failed, ${r.skipped} skipped${secs}`);
  for (const f of r.failures) {
    console.log(`  ${f.file ? `${f.file}:${f.line ?? 1}` : "?"}  ${f.name}`);
    if (f.message) console.log(`    ${f.message}`);
  }
}

async function main(): Promise<void> {
  const cmd = argv.shift();
  if (!cmd || cmd === "help" || cmd === "-h" || cmd === "--help") {
    console.log(HELP);
    return;
  }
  if (cmd === "daemon") {
    process.argv = [process.argv[0], process.argv[1], ...argv];
    await import("./main.ts");
    return;
  }
  if (cmd === "token") {
    const p = paths();
    const cfg = loadConfig(p.config);
    const token = readToken(p) ?? die("no token yet. Start saturnd once first.");
    const host = cfg.host === "0.0.0.0" || cfg.host === "::" ? hostname() : cfg.host;
    console.log(`url   ws://${host}:${cfg.port}\ntoken ${token}`);
    return;
  }

  if (cmd === "mcp") {
    const parent = opt("--parent") ?? process.env.SATURN_SESSION ?? die("saturn mcp runs inside a session, or with --parent <id>");
    const c = await connect();
    await serveMcp(c, parent);
    c.close();
    return;
  }

  const c = await connect();
  try {
    switch (cmd) {
      case "status": {
        const h = await c.call("hello", {});
        console.log(`saturnd ${h.version} on ${h.machine} · editor: ${h.editor}`);
        printUsage(await c.call("usage.get", {}));
        break;
      }
      case "usage":
        printUsage(await c.call("usage.get", { refresh: has("--refresh") }));
        break;
      case "projects": {
        for (const p of await c.call("projects.list", {})) {
          console.log(`${p.name.padEnd(20)} ${p.id}  ${p.repos.map((r) => r.path).join(", ")}`);
        }
        break;
      }
      case "add": {
        const name = opt("--name", "-n");
        const dirs = argv.length ? argv.map((d) => resolve(d)) : [process.cwd()];
        const p = await c.call("projects.add", { name, paths: dirs });
        console.log(`added ${p.name} (${p.id})`);
        break;
      }
      case "ls": {
        const archived = has("--archived");
        const projects = new Map((await c.call("projects.list", {})).map((p) => [p.id, p.name]));
        const list: Session[] = await c.call("sessions.list", { archived });
        for (const s of list) {
          const where = `${projects.get(s.projectId) ?? "?"}${s.branch ? `@${s.branch}` : ""}`;
          console.log(`${s.id}  ${s.status.padEnd(7)} ${s.kind.padEnd(7)} ${where.padEnd(28)} ${s.title}`);
        }
        break;
      }
      case "search": {
        const pname = opt("--project", "-p");
        const projects = await c.call("projects.list", {});
        const pid = pname ? findProject(projects, pname).id : undefined;
        const names = new Map(projects.map((p) => [p.id, p.name]));
        for (const h of await c.call("sessions.search", { query: argv.join(" "), projectId: pid, limit: 50 })) {
          const s = h.session;
          const state = s.settledAt ? "settled" : s.archived ? "archived" : s.status;
          console.log(`${s.id}  ${state.padEnd(8)} ${`${names.get(s.projectId) ?? "?"}${s.branch ? `@${s.branch}` : ""}`.padEnd(28)} ${s.title}`);
          if (h.snippet) console.log(`          ${h.snippet.replace(/\s+/g, " ").replace(/\u0001/g, "\x1b[1m").replace(/\u0002/g, "\x1b[0m")}`);
          if (s.summaryPath) console.log(`          ${s.summaryPath}`);
        }
        break;
      }
      case "settle": {
        const notes = opt("--notes");
        const sid = argv[0] ?? needSession();
        const r = await c.call("sessions.settle", { id: sid, notes });
        console.log(`settled to ${r.path}${r.summarizer ? " (summary is being written)" : ""}`);
        break;
      }
      case "new": {
        const agent = opt("--agent", "-a") ?? "claude";
        const model = opt("--model", "-m") ?? "";
        const project = findProject(await c.call("projects.list", {}), opt("--project", "-p"));
        const branch = opt("--branch", "-b");
        const prompt = argv.join(" ");
        if (!prompt) die("write a prompt");
        const s = await c.call("compose.start", { projectId: project.id, branch, agent, model, prompt });
        console.log(`started ${s.title} (${s.id})`);
        break;
      }
      case "shell": {
        const project = findProject(await c.call("projects.list", {}), opt("--project", "-p"));
        const s = await c.call("sessions.create", { projectId: project.id, branch: opt("--branch", "-b"), kind: "shell" });
        console.log(`opened shell ${s.id} in ${s.cwd}`);
        break;
      }
      case "open": {
        const target = argv[0] ?? die("which file?");
        const m = /^(.*?)(?::(\d+))?(?::\d+)?$/.exec(target)!;
        const s = await c.call("editor.open", { sessionId: needSession(), file: resolve(m[1]), line: m[2] ? Number(m[2]) : null });
        console.log(`opened ${s.title}`);
        break;
      }
      case "test": {
        const sid = needSession();
        const name = argv[0] ?? "unit";
        const started = await c.call("tests.run", { sessionId: sid, name });
        console.log(`running ${name}: ${started.command}`);
        const done = await new Promise<TestRun>((res) => {
          c.on("test.changed", (r) => {
            if (r.id === started.id && r.status !== "running") res(r);
          });
        });
        printRun(done);
        if (done.status !== "passed") process.exitCode = 1;
        break;
      }
      case "config": {
        if (argv[0] !== "suggest") die("usage: saturn config suggest [-p project]");
        const project = findProject(await c.call("projects.list", {}), opt("--project", "-p"));
        const s = await c.call("config.suggest", { projectId: project.id });
        console.log(`# ${s.path}\n${s.content}`);
        break;
      }
      case "wiki": {
        const sub = argv.shift() ?? "status";
        if (sub === "status") printWiki(await c.call("wiki.status", {}));
        else if (sub === "sync") printWiki(await c.call("wiki.sync", {}));
        else if (sub === "maintain") console.log(`started ${(await c.call("wiki.maintain", {})).title}`);
        else if (sub === "setup") {
          const remote = opt("--remote");
          const syncAt = opt("--sync-at");
          const maintainerRun = opt("--maintainer");
          const maintainerAt = opt("--maintainer-at");
          const dir = argv[0] ?? die("which folder? e.g. saturn wiki setup ~/wiki");
          printWiki(await c.call("wiki.setup", { path: resolve(dir), remote, syncAt, maintainerRun, maintainerAt }));
        } else die(`unknown wiki command ${sub}`);
        break;
      }
      default:
        die(`unknown command ${cmd}. Try: saturn help`);
    }
  } finally {
    c.close();
  }
}

await main().catch((e: Error) => {
  console.error(`saturn: ${e.message}`);
  process.exitCode = 1;
});
