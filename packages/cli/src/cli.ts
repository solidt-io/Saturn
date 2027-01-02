import { spawn } from "node:child_process";
import { existsSync } from "node:fs";
import { dirname, join } from "node:path";
import type {
  Hello,
  ImportResult,
  Project,
  Session,
  SessionHit,
  TestRun,
  UpdateStatus,
  Usage,
  WikiStatus,
} from "@saturn/protocol";
import { Args } from "./args.ts";
import { desktopRun } from "./desktop.ts";
import {
  findProject,
  hitLines,
  importLines,
  params,
  parseTarget,
  projectLine,
  runLines,
  sessionLine,
  statusLine,
  usageLines,
  wikiLines,
} from "./format.ts";
import { loadConfig, localOnly, pairLink, paths, reachUrl, readToken, resolvePath, type Paths } from "./home.ts";
import { serveMcp, watchClient } from "./mcp.ts";
import { packageCommand, providerCommand } from "./packages.ts";
import { profileCommand } from "./profile.ts";
import { RpcClient } from "./rpc.ts";
import { usageQuery } from "./usage.ts";
import { workflowCommand } from "./workflows.ts";

export const HELP = `saturn — terminal-first workspace

usage:
  saturn desktop [--rune | --legacy]      launch the preferred desktop
  saturn desktop --status | --check | --set-default rune|legacy
  saturn daemon [--host H] [--port P] [--no-rune]
                                         run saturnd in the foreground
  saturn rune status|list|reload|check|help         inspect or reload personal scripts
  saturn rune run <id> --session <id>    run a command in a specific session
  saturn package list|inspect <id>       inspect Rune packages on this machine
  saturn package install|upgrade|enable|disable|uninstall <id> [--approve HASH]
  saturn package profile standard|minimal [--approve HASH]
  saturn package run <id> <command> [--workspace ID] [--args JSON]
  saturn package storage list           inspect managed stores and backups
  saturn provider list [--refresh]       list agents and their available models
  saturn provider check <id> [--cases FILE]  test a Rune adapter without launching its CLI
  saturn workflow list|reload           inspect orchestration packages
  saturn workflow run|preview <id> --session <id> --prompt <text> [--worktree]
  saturn workflow get|cancel|resume <run-id> or runs --session <id>
  saturn status                          daemon, machine and plan usage
  saturn projects                        list projects
  saturn add <dir...> [--name N]         add a project with one or more repos
  saturn ls [--archived]                 list sessions
  saturn search <words> [-p project]     search all sessions, including settled ones
  saturn settle [id] [--notes TEXT] [--dry-run]
                                         preview or save a wiki summary and archive this session
  saturn import t3 [--dry-run] [--from FILE]
                                         bring over T3 Code's threads; T3 itself is only read
  saturn new [-a agent] [-m model] [-p project] [-b branch] <prompt>
  saturn shell [-p project] [-b branch]  open a shell session
  saturn open <file[:line]>              open a file in the editor (inside a session)
  saturn test [name]                     run a test from saturn.toml (inside a session)
  saturn config suggest [-p project]     print a suggested saturn.toml
  saturn usage                           plan limits and machine stats
  saturn usage limits                    JSON plan windows and remaining percentages
  saturn usage tokens|cost [--since YYYY-MM-DD] [--until YYYY-MM-DD]
                                         daily JSON by provider and model (UTC)
  saturn wiki status|sync|maintain
  saturn wiki setup <dir> [--remote URL] [--sync-at HH:MM] [--maintainer CMD] [--maintainer-at HH:MM]
  saturn token                           print the URL and token for remote clients
  saturn pair [--url URL]                QR code that pairs the phone app with this saturnd
  saturn update                          which build runs, and what is new on its channel
  saturn update <channel>                install nightly, stable, main, pr <n> or branch <name>, then restart saturnd
  saturn update --local [dir]           build a trusted local Saturn checkout and restart saturnd
  saturn update --rollback               go back to the install before the last one
  saturn update --agent <name>           update an agent CLI (claude, codex, pi, gemini, opencode)
  saturn mcp [--parent id]               serve this session's selected MCP profile over stdio
  saturn mcp profile inspect|set|reset|role|reset-role|decide [--parent id]

env: SATURN_URL and SATURN_TOKEN point the CLI at another machine.`;

export type Ctx = {
  paths: Paths;
  url: string | null;
  token: string | null;
  session: string | null;
  cwd: string;
};

export type Out = { write(s: string): void };

export function ctxFromEnv(): Ctx {
  return {
    paths: paths(),
    url: process.env.SATURN_URL ?? null,
    token: process.env.SATURN_TOKEN ?? null,
    session: process.env.SATURN_SESSION ?? null,
    cwd: process.cwd() || "/",
  };
}

function needSession(ctx: Ctx): string {
  if (!ctx.session) throw new Error("run this inside a Saturn session (SATURN_SESSION is not set)");
  return ctx.session;
}

function say(out: Out, line: string): void {
  out.write(`${line}\n`);
}

function sayAll(out: Out, lines: string[]): void {
  for (const l of lines) say(out, l);
}

async function connect(ctx: Ctx): Promise<RpcClient> {
  const url = ctx.url ?? `ws://127.0.0.1:${loadConfig(ctx.paths.config).port}`;
  const token = ctx.token ?? readToken(ctx.paths);
  const c = new RpcClient(url, token);
  try {
    await c.connect();
  } catch {
    throw new Error(`saturnd is not running at ${url}. Start it with: saturn daemon`);
  }
  return c;
}

function remote(ctx: Ctx): { url: string; token: string } {
  const cfg = loadConfig(ctx.paths.config);
  const token = readToken(ctx.paths);
  if (!token) throw new Error("no token yet. Start saturnd once first.");
  return { url: reachUrl(cfg.host, cfg.port), token };
}

function daemonBin(): string {
  const beside = process.argv[1] ? join(dirname(process.argv[1]), "saturnd") : "";
  if (beside && existsSync(beside)) return beside;
  const bunBeside = join(dirname(process.execPath), "saturnd");
  if (existsSync(bunBeside)) return bunBeside;
  return "saturnd";
}

async function daemon(args: string[]): Promise<number> {
  const bin = daemonBin();
  const child = spawn(bin, args, { stdio: "inherit" });
  return await new Promise((resolve, reject) => {
    child.on("error", (err) => reject(new Error(`could not start ${bin}: ${err.message}`)));
    child.on("exit", (code, signal) => resolve(signal ? 1 : (code ?? 1)));
  });
}

function channelArg(words: string[]): string | undefined {
  if (!words.length) return undefined;
  if (words.length === 2 && words[0] === "pr") return `pr:${words[1]}`;
  if (words.length === 2 && words[0] === "branch") return `branch:${words[1]}`;
  return words.join(" ");
}

function short(commit: string): string {
  return commit.slice(0, 9);
}

function buildLine(b: { commit: string; dirty: boolean; channel: string | null }): string {
  const dirty = b.dirty ? " (with uncommitted changes)" : "";
  return b.channel ? `${short(b.commit)}${dirty} from ${b.channel}` : `${short(b.commit)}${dirty}`;
}

export function updateLines(s: UpdateStatus): string[] {
  const out = [
    `Saturn ${s.current ? buildLine(s.current) : "(not an installed build)"} · channel ${s.channel}`,
  ];
  if (s.error) out.push(`  ${s.error}`);
  else if (s.latest) {
    if (s.available) {
      out.push(`  update: ${short(s.latest.commit)} (${s.changes.length} new commits)`);
      for (const c of s.changes.slice(0, 10)) out.push(`    ${short(c.commit)} ${c.subject}`);
    } else out.push("  up to date");
  }
  if (s.job) {
    const what = s.job.rollback ? "rollback" : (s.job.channel ?? "");
    const state =
      s.job.state === "running"
        ? "running"
        : s.job.state === "installed" && s.job.restarted
          ? "installed"
          : s.job.state === "installed"
            ? "installed; restart saturnd to switch"
            : `failed: ${s.job.error ?? ""}`;
    out.push(`  last update (${what}): ${state}`);
  }
  if (s.previous) out.push(`  --rollback goes back to ${buildLine(s.previous)}`);
  for (const a of s.agents) {
    const have = a.current ?? "?";
    let line = have;
    if (a.latest && a.available && a.method === "nix") line = `${have} → ${a.latest} (from Nix; update it in your Nix config)`;
    else if (a.latest && a.available) line = `${have} → ${a.latest}: saturn update --agent ${a.name}`;
    out.push(`${a.name.padEnd(10)} ${line}`);
  }
  return out;
}

async function update(args: Args, ctx: Ctx, out: Out): Promise<number> {
  const rollback = args.has("--rollback");
  const agent = args.opt(["--agent"]);
  const channel = channelArg(args.items);
  const c = await connect(ctx);
  try {
    if (agent) {
      await c.call("update.agent", { name: agent });
      say(out, `Updating ${agent}…`);
      for (;;) {
        await Bun.sleep(1000);
        const s = (await c.call("update.status", {})) as UpdateStatus;
        const a = s.agents.find((x) => x.name === agent);
        if (!a) break;
        if (!a.updating) {
          if (a.error) throw new Error(a.error);
          say(out, `${agent} is at ${a.current ?? "?"}`);
          break;
        }
      }
      return 0;
    }
    if (!rollback && !channel) {
      const s = (await c.call("update.status", { check: true })) as UpdateStatus;
      sayAll(out, updateLines(s));
      return 0;
    }
    if (rollback) await c.call("update.rollback", {});
    else await c.call("update.run", { channel });
    say(out, rollback ? "Going back to the previous build…" : "Updating…");
    let last = "";
    for (;;) {
      await Bun.sleep(1000);
      let s: UpdateStatus;
      try {
        s = (await c.call("update.status", {})) as UpdateStatus;
      } catch {
        say(out, "saturnd is restarting; `saturn update` shows the result.");
        break;
      }
      const line = s.log.at(-1);
      if (line && line !== last) {
        say(out, line);
        last = line;
      }
      const state = s.job?.state;
      if (state === "failed") throw new Error("the update failed; see the log above");
      if (state === "installed") break;
    }
    return 0;
  } finally {
    c.close();
  }
}

async function* stdinBytes(): AsyncIterable<Uint8Array> {
  const stream = Bun.stdin.stream();
  const reader = stream.getReader();
  try {
    for (;;) {
      const { done, value } = await reader.read();
      if (done) return;
      if (value) yield value;
    }
  } finally {
    reader.releaseLock();
  }
}

export async function run(argv: string[], ctx: Ctx, out: Out): Promise<number> {
  const args = new Args([...argv]);
  const cmd = args.shift();
  if (!cmd || cmd === "help" || cmd === "-h" || cmd === "--help") {
    say(out, HELP);
    return 0;
  }
  if (cmd === "daemon") return daemon(args.items);
  if (cmd === "package" && args.first() === "new") {
    throw new Error("saturn package new is not ported yet; use the Rust saturn binary");
  }
  if (cmd === "desktop") return desktopRun(args.items, ctx, out);
  if (cmd === "token") {
    const { url, token } = remote(ctx);
    say(out, `url   ${url}\ntoken ${token}`);
    return 0;
  }
  if (cmd === "pair") {
    const def = remote(ctx);
    const url = args.opt(["--url"]) ?? def.url;
    const link = pairLink(url, def.token);
    say(out, `Scan it with the Saturn app, or open this on the phone:\n${link}`);
    if (localOnly(url)) {
      say(
        out,
        `\nnote: ${url} only works on this machine. Set host under [daemon] in config.toml to an address the phone reaches, such as this machine's Tailscale address, or pass --url.`,
      );
    }
    return 0;
  }
  if (cmd === "update" && ["--apply", "--apply-rollback", "--local"].includes(args.first() ?? "")) {
    const helper = join(import.meta.dir, "../../daemon/src/update-apply.ts");
    const child = Bun.spawn([process.execPath, helper, "update", ...args.items], {
      cwd: ctx.cwd, stdout: "inherit", stderr: "inherit",
    });
    return child.exited;
  }
  if (cmd === "update") return update(args, ctx, out);
  if (cmd === "mcp") {
    const parent = args.opt(["--parent"]) ?? ctx.session ?? "";
    if (!parent) throw new Error("saturn mcp runs inside a session, or with --parent <id>");
    const c = await connect(ctx);
    try {
      if (args.first() === "profile") {
        args.shift();
        return await profileCommand(args.items, parent, c, out);
      }
      await serveMcp(
        {
          call: (method, params) => c.call(method, params),
          watch: (signal) => watchClient(c, signal),
        },
        parent,
        stdinBytes(),
        { write: (s) => void process.stdout.write(s) },
      );
      return 0;
    } finally {
      c.close();
    }
  }

  const c = await connect(ctx);
  try {
    return await command(cmd, args, ctx, c, out);
  } finally {
    c.close();
  }
}

async function projects(c: RpcClient): Promise<Project[]> {
  return (await c.call("projects.list", {})) as Project[];
}

function names(list: Project[]): Map<string, string> {
  return new Map(list.map((p) => [p.id, p.name]));
}

async function command(cmd: string, args: Args, ctx: Ctx, c: RpcClient, out: Out): Promise<number> {
  const now = Date.now();
  switch (cmd) {
    case "package":
      return packageCommand(args.items, c, out);
    case "provider":
      return providerCommand(args.items, c, out);
    case "workflow":
      return workflowCommand(args.items, c, out);
    case "rune": {
      const session = args.opt(["--session"]);
      let method: string;
      let body: unknown;
      if (args.items.length === 1 && !session && args.items[0] === "status") {
        method = "rune.status";
        body = {};
      } else if (args.items.length === 1 && !session && args.items[0] === "list") {
        method = "rune.commands";
        body = {};
      } else if (args.items.length === 1 && !session && args.items[0] === "reload") {
        method = "rune.reload";
        body = {};
      } else if (args.items.length === 1 && !session && args.items[0] === "check") {
        method = "rune.check";
        body = {};
      } else if (args.items.length === 1 && !session && args.items[0] === "help") {
        method = "rune.help";
        body = {};
      } else if (args.items.length === 2 && session && args.items[0] === "run") {
        method = "rune.run";
        body = { desktop: false, id: args.items[1], sessionId: session, revision: null };
      } else {
        throw new Error("usage: saturn rune status|list|reload|check|help or saturn rune run <id> --session <id>");
      }
      const result = (await c.call(method, body)) as Record<string, unknown>;
      say(out, JSON.stringify(result, null, 2));
      if (method === "rune.reload" && typeof result.error === "string") return 1;
      return 0;
    }
    case "status": {
      const h = (await c.call("hello", {})) as Hello;
      say(out, statusLine(h));
      const u = (await c.call("usage.get", {})) as Usage;
      sayAll(out, usageLines(u, now));
      return 0;
    }
    case "usage": {
      if (args.items.length && args.items[0] !== "--refresh") {
        say(out, JSON.stringify(await usageQuery(c, args.items)));
        return 0;
      }
      const u = (await c.call("usage.get", { refresh: args.has("--refresh") })) as Usage;
      sayAll(out, usageLines(u, now));
      return 0;
    }
    case "projects": {
      for (const p of await projects(c)) say(out, projectLine(p));
      return 0;
    }
    case "add": {
      const name = args.opt(["--name", "-n"]);
      const dirs = args.items.length ? args.items.map((d) => resolvePath(ctx.cwd, d)) : [ctx.cwd];
      const p = (await c.call("projects.add", params([["name", name], ["paths", dirs]]))) as Project;
      say(out, `added ${p.name} (${p.id})`);
      return 0;
    }
    case "ls": {
      const archived = args.has("--archived");
      const n = names(await projects(c));
      const list = (await c.call("sessions.list", { archived })) as Session[];
      for (const s of list) say(out, sessionLine(n, s));
      return 0;
    }
    case "search": {
      const pname = args.opt(["--project", "-p"]);
      const list = await projects(c);
      const pid = pname ? findProject(list, pname, ctx.cwd).id : undefined;
      const n = names(list);
      const hits = (await c.call(
        "sessions.search",
        params([
          ["query", args.joined()],
          ["projectId", pid],
          ["limit", 50],
        ]),
      )) as SessionHit[];
      for (const h of hits) sayAll(out, hitLines(n, h));
      return 0;
    }
    case "settle": {
      const dryRun = args.has("--dry-run");
      const hasNotes = args.items.includes("--notes");
      const notes = args.opt(["--notes"]);
      if (hasNotes && notes === undefined) throw new Error("--notes requires text");
      let sid: string;
      if (args.items.length === 1 && !args.items[0]!.startsWith("-")) sid = args.items[0]!;
      else if (args.items.length === 0) sid = needSession(ctx);
      else throw new Error("usage: saturn settle [id] [--notes TEXT] [--dry-run]");
      const r = (await c.call(
        "sessions.settle",
        params([
          ["id", sid],
          ["notes", notes],
          ["dryRun", dryRun ? true : undefined],
        ]),
      )) as { path: string; summarizer: string | null };
      const writing = r.summarizer ? " (summary is being written)" : "";
      say(out, dryRun ? `would settle to ${r.path}` : `settled to ${r.path}${writing}`);
      return 0;
    }
    case "import": {
      if (args.shift() !== "t3") throw new Error("import from where? e.g. saturn import t3 --dry-run");
      const dryRun = args.has("--dry-run");
      let path: string | undefined;
      if (args.items.length === 2 && args.items[0] === "--from" && args.items[1] && !args.items[1].startsWith("-")) {
        path = resolvePath(ctx.cwd, args.items[1]);
      } else if (args.items.length !== 0) {
        throw new Error("usage: saturn import t3 [--dry-run] [--from FILE]");
      }
      const r = (await c.call("import.t3", params([["path", path], ["dryRun", dryRun]]))) as ImportResult;
      sayAll(out, importLines(r));
      return 0;
    }
    case "new": {
      const agent = args.opt(["--agent", "-a"]) ?? "claude";
      const model = args.opt(["--model", "-m"]) ?? "";
      const list = await projects(c);
      const project = findProject(list, args.opt(["--project", "-p"]), ctx.cwd);
      const branch = args.opt(["--branch", "-b"]);
      const prompt = args.joined();
      if (!prompt) throw new Error("write a prompt");
      const s = (await c.call(
        "compose.start",
        params([
          ["projectId", project.id],
          ["branch", branch],
          ["agent", agent],
          ["model", model],
          ["prompt", prompt],
        ]),
      )) as Session;
      say(out, `started ${s.title} (${s.id})`);
      return 0;
    }
    case "shell": {
      const list = await projects(c);
      const project = findProject(list, args.opt(["--project", "-p"]), ctx.cwd);
      const s = (await c.call(
        "sessions.create",
        params([
          ["projectId", project.id],
          ["branch", args.opt(["--branch", "-b"])],
          ["kind", "shell"],
        ]),
      )) as Session;
      say(out, `opened shell ${s.id} in ${s.cwd}`);
      return 0;
    }
    case "open": {
      const target = args.first();
      if (!target) throw new Error("which file?");
      const { file, line } = parseTarget(target);
      const s = (await c.call("editor.open", {
        sessionId: needSession(ctx),
        file: resolvePath(ctx.cwd, file),
        line,
      })) as Session;
      say(out, `opened ${s.title}`);
      return 0;
    }
    case "test": {
      const sid = needSession(ctx);
      const name = args.first() ?? "unit";
      let resolveRun: (r: TestRun | null) => void = () => {};
      const done = new Promise<TestRun | null>((resolve) => {
        resolveRun = resolve;
      });
      let startedId = "";
      const queued: TestRun[] = [];
      const consider = (r: TestRun) => {
        if (!startedId) queued.push(r);
        else if (r.id === startedId && r.status !== "running") resolveRun(r);
      };
      const off = c.on("test.changed", (d) => consider(d as TestRun));
      const offState = c.onState((s) => {
        if (s === "closed") resolveRun(null);
      });
      const started = (await c.call("tests.run", { sessionId: sid, name })) as TestRun;
      startedId = started.id;
      say(out, `running ${name}: ${started.command}`);
      if (started.status !== "running") resolveRun(started);
      for (const r of queued) consider(r);
      const finished = await done;
      off();
      offState();
      if (!finished) throw new Error("connection closed");
      sayAll(out, runLines(finished));
      return finished.status === "passed" ? 0 : 1;
    }
    case "config": {
      if (args.first() !== "suggest") throw new Error("usage: saturn config suggest [-p project]");
      const list = await projects(c);
      const project = findProject(list, args.opt(["--project", "-p"]), ctx.cwd);
      const s = (await c.call("config.suggest", { projectId: project.id })) as { path?: string; content?: string };
      say(out, `# ${s.path ?? ""}\n${s.content ?? ""}`);
      return 0;
    }
    case "wiki": {
      const sub = args.shift() ?? "status";
      if (sub === "status" || sub === "sync") {
        const w = (await c.call(`wiki.${sub}`, {})) as WikiStatus;
        sayAll(out, wikiLines(w, now));
        return 0;
      }
      if (sub === "maintain") {
        const s = (await c.call("wiki.maintain", {})) as Session;
        say(out, `started ${s.title}`);
        return 0;
      }
      if (sub === "setup") {
        const remoteUrl = args.opt(["--remote"]);
        const syncAt = args.opt(["--sync-at"]);
        const runCmd = args.opt(["--maintainer"]);
        const at = args.opt(["--maintainer-at"]);
        const dir = args.first();
        if (!dir) throw new Error("which folder? e.g. saturn wiki setup ~/wiki");
        const w = (await c.call(
          "wiki.setup",
          params([
            ["path", resolvePath(ctx.cwd, dir)],
            ["remote", remoteUrl],
            ["syncAt", syncAt],
            ["maintainerRun", runCmd],
            ["maintainerAt", at],
          ]),
        )) as WikiStatus;
        sayAll(out, wikiLines(w, now));
        return 0;
      }
      throw new Error(`unknown wiki command ${sub}`);
    }
    default:
      throw new Error(`unknown command ${cmd}. Try: saturn help`);
  }
}
