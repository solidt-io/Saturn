//! Saturn's own updates and those of the agent CLIs: checks in the background, installs on request.
//! Installing Saturn runs `saturn update --apply` outside saturnd, since it ends by restarting saturnd.

import { execFile, execFileSync, spawn, spawnSync } from "node:child_process";
import {
  existsSync,
  mkdirSync,
  openSync,
  closeSync,
  readFileSync,
  realpathSync,
  renameSync,
  statSync,
  writeFileSync,
  writeSync,
  lstatSync,
} from "node:fs";
import { basename, dirname, join } from "node:path";
import { promisify } from "node:util";
import type {
  AgentUpdate,
  Build,
  Change,
  InstallMethod,
  UpdateJob,
  UpdateStatus,
} from "@saturn/protocol";
import { readConfig, setTable, tableBool, tableString, writeConfig } from "./config.ts";
import type { SaturnPaths } from "./home.ts";

const execFileAsync = promisify(execFile);

export const DEFAULT_REPO = "https://github.com/solidt-io/Saturn.git";
const LATEST = "refs/saturn/latest";
const CHECK_EVERY_MS = 3600_000;
const VERSION_RE = /\d+\.\d+\.\d+[\w.+-]*/;
const MARKER_RE =
  /^(CLAUDECODE|CLAUDE_CODE_(ENTRYPOINT|SESSION_ID|SESSION_ATTENDED|CHILD_.*|MESSAGING_.*|EXECPATH)|CLAUDE_PID|CLAUDE_AGENT_SDK_VERSION|CODEX_THREAD_ID|CODEX_SANDBOX.*)$/;

type Emit = (event: string, data: unknown) => void;

export type Channel =
  | { kind: "stable" }
  | { kind: "nightly" }
  | { kind: "main" }
  | { kind: "branch"; name: string }
  | { kind: "pr"; n: number };

type Spec = {
  bin: string;
  npm: string | null;
  update: string[];
};

export const SPECS: Spec[] = [
  { bin: "claude", npm: "@anthropic-ai/claude-code", update: ["update"] },
  { bin: "codex", npm: "@openai/codex", update: ["update"] },
  { bin: "pi", npm: "@earendil-works/pi-coding-agent", update: ["update", "self"] },
  { bin: "gemini", npm: "@google/gemini-cli", update: [] },
  { bin: "opencode", npm: "opencode-ai", update: ["upgrade"] },
];

const DEFAULT_AGENTS: { name: string; run: string }[] = [
  { name: "claude", run: "claude --model {model} {prompt}" },
  { name: "codex", run: "codex -m {model} {prompt}" },
  { name: "pi", run: "pi --model {model} {prompt}" },
  { name: "antigravity", run: "agy --model {model} -i {prompt}" },
  { name: "vibe", run: "env VIBE_ACTIVE_MODEL={model} vibe {prompt}" },
  { name: "cursor", run: "cursor-agent --model {model} {prompt}" },
  { name: "gemini", run: "gemini -m {model} -i {prompt}" },
  { name: "opencode", run: "opencode --model {model} --prompt {prompt}" },
];

type UpdateState = {
  latest: Build | null;
  changes: Change[];
  checked: number | null;
  checking: boolean;
  error: string | null;
  agents: AgentUpdate[];
};

export function parseChannel(raw: string): Channel {
  const s = raw.trim();
  if (s === "stable") return { kind: "stable" };
  if (s === "nightly") return { kind: "nightly" };
  if (s === "main") return { kind: "main" };
  if (!s) throw new Error("No channel given");
  const pr = s.startsWith("pr:") ? s.slice(3) : s.startsWith("#") ? s.slice(1) : null;
  if (pr !== null) {
    if (!/^\d+$/.test(pr)) throw new Error(`Not a PR number: ${pr}`);
    return { kind: "pr", n: Number(pr) };
  }
  const b = s.startsWith("branch:") ? s.slice(7) : s;
  if (!b || b.startsWith("-") || b.includes("..") || b.includes(" ")) {
    throw new Error(`Not a branch name: ${b}`);
  }
  return { kind: "branch", name: b };
}

export function channelKey(channel: Channel): string {
  switch (channel.kind) {
    case "stable":
      return "stable";
    case "nightly":
      return "nightly";
    case "main":
      return "main";
    case "pr":
      return `pr:${channel.n}`;
    case "branch":
      return `branch:${channel.name}`;
  }
}

function refspec(channel: Channel): string | null {
  switch (channel.kind) {
    case "stable":
      return null;
    case "nightly":
      return "refs/tags/nightly";
    case "main":
      return "refs/heads/main";
    case "branch":
      return `refs/heads/${channel.name}`;
    case "pr":
      return `refs/pull/${channel.n}/head`;
  }
}

export function updateSettings(config: string): {
  channel: Channel;
  repo: string;
  agents: boolean;
} {
  const raw = tableString(config, "update", "channel");
  let channel: Channel = { kind: "nightly" };
  if (raw) {
    try {
      channel = parseChannel(raw);
    } catch {
      channel = { kind: "nightly" };
    }
  }
  return {
    channel,
    repo: tableString(config, "update", "repo") ?? DEFAULT_REPO,
    agents: tableBool(config, "update", "agents") ?? true,
  };
}

export function saveChannel(paths: SaturnPaths, channel: Channel): void {
  writeConfig(paths, setTable(readConfig(paths), "update", { channel: channelKey(channel) }));
}

function readAppJson(file: string): Build | null {
  try {
    const raw = JSON.parse(readFileSync(file, "utf8")) as {
      commit?: string;
      time?: number;
      dirty?: boolean;
      ref?: string;
    };
    if (!raw.commit) return null;
    return {
      commit: raw.commit,
      time: typeof raw.time === "number" ? raw.time : null,
      dirty: !!raw.dirty,
      channel: raw.ref ? raw.ref : null,
    };
  } catch {
    return null;
  }
}

function canon(path: string): string | null {
  try {
    return realpathSync(path);
  } catch {
    return null;
  }
}

/** This process runs from `<data>/app/bin`. */
export function runsFromInstall(paths: SaturnPaths): boolean {
  const exe = canon(process.execPath) ?? process.execPath;
  const dir = dirname(exe);
  const install = canon(join(paths.data, "app/bin"));
  return !!install && install === dir;
}

export function runningBuild(paths: SaturnPaths): Build | null {
  if (!runsFromInstall(paths)) return null;
  return readAppJson(join(paths.data, "app.json"));
}

export function previousBuild(paths: SaturnPaths): Build | null {
  if (!existsSync(join(paths.data, "app.prev"))) return null;
  return readAppJson(join(paths.data, "app.prev.json"));
}

export function checkoutDir(paths: SaturnPaths): string {
  return join(paths.data, "src");
}

function gitError(args: string[], cause: unknown): Error {
  const err = cause as { stderr?: string; message?: string };
  const detail = (err.stderr ?? err.message ?? String(cause)).trim();
  return new Error(`Command failed: git ${args.join(" ")}\n${detail}`);
}

function git(cwd: string, args: string[]): string {
  try {
    return execFileSync("git", args, {
      cwd,
      encoding: "utf8",
      stdio: ["ignore", "pipe", "pipe"],
    }).trim();
  } catch (cause) {
    throw gitError(args, cause);
  }
}

function tryGit(cwd: string, args: string[]): string | null {
  try {
    return git(cwd, args);
  } catch {
    return null;
  }
}

async function gitAsync(cwd: string, args: string[]): Promise<string> {
  try {
    const { stdout } = await execFileAsync("git", args, {
      cwd,
      encoding: "utf8",
    });
    return stdout.trim();
  } catch (cause) {
    throw gitError(args, cause);
  }
}

async function tryGitAsync(cwd: string, args: string[]): Promise<string | null> {
  try {
    return await gitAsync(cwd, args);
  } catch {
    return null;
  }
}

function ensureCheckout(paths: SaturnPaths, repo: string): string {
  const dir = checkoutDir(paths);
  if (!existsSync(join(dir, ".git"))) {
    mkdirSync(paths.data, { recursive: true });
    git(paths.data, ["clone", "--quiet", "--no-checkout", repo, dir]);
  } else if (tryGit(dir, ["remote", "get-url", "origin"]) !== repo) {
    git(dir, ["remote", "set-url", "origin", repo]);
  }
  return dir;
}

async function ensureCheckoutAsync(paths: SaturnPaths, repo: string): Promise<string> {
  const dir = checkoutDir(paths);
  if (!existsSync(join(dir, ".git"))) {
    mkdirSync(paths.data, { recursive: true });
    await gitAsync(paths.data, ["clone", "--quiet", "--no-checkout", repo, dir]);
  } else if ((await tryGitAsync(dir, ["remote", "get-url", "origin"])) !== repo) {
    await gitAsync(dir, ["remote", "set-url", "origin", repo]);
  }
  return dir;
}

export function versionOf(s: string): number[] | null {
  const core = s.split(/[-+ ]/)[0] ?? "";
  if (!core) return null;
  const parts = core.split(".").map((p) => (/^\d+$/.test(p) ? Number(p) : NaN));
  if (!parts.length || parts.some((n) => !Number.isFinite(n))) return null;
  return parts;
}

function cmpVersion(a: number[], b: number[]): number {
  const n = Math.max(a.length, b.length);
  for (let i = 0; i < n; i++) {
    const d = (a[i] ?? 0) - (b[i] ?? 0);
    if (d) return d;
  }
  return 0;
}

/** The newest v<major>.<minor>.<patch> tag of a list. */
export function newestTag(tags: string): string | null {
  let best: { tag: string; ver: number[] } | null = null;
  for (const line of tags.split("\n")) {
    const tag = line.trim();
    if (!tag.startsWith("v")) continue;
    const version = tag.slice(1);
    if (/[-+ ]/.test(version)) continue;
    const ver = versionOf(version);
    if (!ver || ver.length !== 3) continue;
    if (!best || cmpVersion(ver, best.ver) > 0) best = { tag, ver };
  }
  return best?.tag ?? null;
}

export type Latest = { commit: string; time: number | null; gitRef: string };

function missingRef(repo: string, gitRef: string, cause: unknown): never {
  const msg = cause instanceof Error ? cause.message : String(cause);
  if (msg.includes("couldn't find remote ref")) {
    throw new Error(`${repo} has no ${gitRef}`);
  }
  throw cause;
}

function latestFrom(commit: string, timeRaw: string | null, gitRef: string): Latest {
  const time = timeRaw && /^\d+$/.test(timeRaw) ? Number(timeRaw) : null;
  return { commit, time, gitRef };
}

export function fetchLatest(paths: SaturnPaths, repo: string, channel: Channel): Latest {
  const dir = ensureCheckout(paths, repo);
  let gitRef = refspec(channel);
  if (!gitRef) {
    git(dir, ["fetch", "--quiet", "--force", "--prune", "origin", "+refs/tags/v*:refs/tags/v*"]);
    const tag = newestTag(git(dir, ["tag", "--list", "v*"]));
    if (!tag) throw new Error("The repo has no v* release tags yet");
    gitRef = `refs/tags/${tag}`;
  }
  try {
    git(dir, ["fetch", "--quiet", "--force", "--no-tags", "origin", `+${gitRef}:${LATEST}`]);
  } catch (cause) {
    missingRef(repo, gitRef, cause);
  }
  const commit = git(dir, ["rev-parse", `${LATEST}^{commit}`]);
  return latestFrom(commit, tryGit(dir, ["log", "-1", "--format=%ct", commit]), gitRef);
}

/** Same as `fetchLatest`, without blocking the daemon while git talks to the remote. */
export async function fetchLatestAsync(
  paths: SaturnPaths,
  repo: string,
  channel: Channel,
): Promise<Latest> {
  const dir = await ensureCheckoutAsync(paths, repo);
  let gitRef = refspec(channel);
  if (!gitRef) {
    await gitAsync(dir, [
      "fetch",
      "--quiet",
      "--force",
      "--prune",
      "origin",
      "+refs/tags/v*:refs/tags/v*",
    ]);
    const tag = newestTag(await gitAsync(dir, ["tag", "--list", "v*"]));
    if (!tag) throw new Error("The repo has no v* release tags yet");
    gitRef = `refs/tags/${tag}`;
  }
  try {
    await gitAsync(dir, ["fetch", "--quiet", "--force", "--no-tags", "origin", `+${gitRef}:${LATEST}`]);
  } catch (cause) {
    missingRef(repo, gitRef, cause);
  }
  const commit = await gitAsync(dir, ["rev-parse", `${LATEST}^{commit}`]);
  return latestFrom(commit, await tryGitAsync(dir, ["log", "-1", "--format=%ct", commit]), gitRef);
}

function parseChanges(out: string | null): Change[] {
  if (!out) return [];
  const list: Change[] = [];
  for (const line of out.split("\n")) {
    const [commit, time, subject] = line.split("\t");
    if (!commit || !time || subject === undefined) continue;
    const n = Number(time);
    if (!Number.isFinite(n)) continue;
    list.push({ commit, time: n, subject });
  }
  return list;
}

function changeLogArgs(current: string, latest: string, max: number): string[] {
  return ["log", "--no-merges", `--max-count=${max}`, "--format=%H%x09%ct%x09%s", `${current}..${latest}`];
}

export function changes(paths: SaturnPaths, current: string, latest: string, max: number): Change[] {
  return parseChanges(tryGit(checkoutDir(paths), changeLogArgs(current, latest, max)));
}

export async function changesAsync(
  paths: SaturnPaths,
  current: string,
  latest: string,
  max: number,
): Promise<Change[]> {
  return parseChanges(await tryGitAsync(checkoutDir(paths), changeLogArgs(current, latest, max)));
}

export function jobFile(paths: SaturnPaths): string {
  return join(paths.state, "update.json");
}

export function logFile(paths: SaturnPaths): string {
  return join(paths.state, "update.log");
}

export function readJob(paths: SaturnPaths): UpdateJob | null {
  try {
    return JSON.parse(readFileSync(jobFile(paths), "utf8")) as UpdateJob;
  } catch {
    return null;
  }
}

function writeJob(paths: SaturnPaths, job: UpdateJob): void {
  mkdirSync(paths.state, { recursive: true });
  const tmp = join(paths.state, "update.json.tmp");
  writeFileSync(tmp, JSON.stringify(job));
  renameSync(tmp, jobFile(paths));
}

export function logTail(paths: SaturnPaths, lines: number): string[] {
  let raw = "";
  try {
    raw = readFileSync(logFile(paths), "utf8");
  } catch {
    raw = "";
  }
  const all = raw.split("\n").filter((line, i, arr) => !(i === arr.length - 1 && line === ""));
  return all.slice(Math.max(0, all.length - lines));
}

function nowSecs(): number {
  return Math.floor(Date.now() / 1000);
}

function nowMs(): number {
  return Date.now();
}

function logLine(fd: number, line: string): void {
  writeSync(fd, `${line}\n`);
}

function runLogged(argv: string[], cwd: string | undefined, env: NodeJS.ProcessEnv, fd: number): void {
  const result = spawnSync(argv[0]!, argv.slice(1), {
    cwd,
    env,
    stdio: ["ignore", fd, fd],
  });
  if (result.status !== 0) {
    throw new Error(`${argv[0]} failed with ${result.status ?? result.signal}`);
  }
}

function restartDaemon(paths: SaturnPaths, fd: number): boolean {
  const ours = join(paths.data, "app/bin/saturnd");
  const shown = spawnSync("systemctl", ["--user", "show", "--property=ExecStart", "--value", "saturnd"], {
    encoding: "utf8",
  });
  const unit = shown.stdout ?? "";
  if (!unit.includes(ours)) return false;
  const active = spawnSync("systemctl", ["--user", "is-active", "--quiet", "saturnd"]);
  if (active.status !== 0) return false;
  runLogged(["systemctl", "--user", "restart", "saturnd"], undefined, process.env, fd);
  return true;
}

function finish(
  paths: SaturnPaths,
  job: UpdateJob,
  res: { ok: true; restarted: boolean } | { ok: false; error: string },
  fd: number,
): void {
  job.finished = nowSecs();
  if (res.ok) {
    job.state = "installed";
    job.restarted = res.restarted;
    logLine(fd, res.restarted ? "Installed; saturnd restarted." : "Installed; restart saturnd to switch.");
    writeJob(paths, job);
    return;
  }
  logLine(fd, `Update failed: ${res.error}`);
  job.state = "failed";
  job.error = res.error;
  writeJob(paths, job);
  throw new Error(res.error);
}

function startJob(
  paths: SaturnPaths,
  channel: Channel | null,
  rollback: boolean,
): { job: UpdateJob; fd: number } {
  mkdirSync(paths.state, { recursive: true });
  const fd = openSync(logFile(paths), "w");
  const job: UpdateJob = {
    state: "running",
    channel: channel ? channelKey(channel) : null,
    commit: null,
    rollback,
    started: nowSecs(),
    finished: null,
    restarted: false,
    error: null,
  };
  writeJob(paths, job);
  return { job, fd };
}

function prevName(name: string): string {
  return name.endsWith(".json") ? `${name.slice(0, -5)}.prev.json` : `${name}.prev`;
}

function swap(a: string, b: string): void {
  const tmp = `${a}.swap`;
  const ea = existsSync(a) || isLink(a);
  const eb = existsSync(b) || isLink(b);
  if (ea) renameSync(a, tmp);
  if (eb) renameSync(b, a);
  if (ea) renameSync(tmp, b);
}

function isLink(path: string): boolean {
  try {
    lstatSync(path);
    return true;
  } catch {
    return false;
  }
}

/** Install the working tree as-is, including edits, without changing its branch or the update channel. */
export function applyLocal(paths: SaturnPaths, cwd: string): boolean {
  const dir = git(cwd, ["rev-parse", "--show-toplevel"]);
  if (!existsSync(join(dir, "packages/daemon/src/main.ts")) || !executable(join(dir, "scripts/install.sh"))) {
    throw new Error("Expected a Saturn checkout with scripts/install.sh");
  }
  const ref = tryGit(dir, ["symbolic-ref", "--short", "-q", "HEAD"]) || "detached";
  return installBuild(paths, null, () => ({ dir, ref, commit: git(dir, ["rev-parse", "HEAD"]) }));
}

/** Only the updater's private checkout can be reset and cleaned. */
export function apply(paths: SaturnPaths, repo: string, channel: Channel): void {
  installBuild(paths, channel, (fd) => {
    logLine(fd, `Updating Saturn to ${channelKey(channel)} from ${repo}`);
    const latest = fetchLatest(paths, repo, channel);
    logLine(fd, `${latest.gitRef} is ${latest.commit}`);
    const dir = checkoutDir(paths);
    git(dir, ["checkout", "--quiet", "--force", "--detach", latest.commit]);
    git(dir, ["clean", "--quiet", "-fd"]);
    return { dir, ref: channelKey(channel), commit: latest.commit };
  });
}

function installBuild(
  paths: SaturnPaths,
  channel: Channel | null,
  prepare: (fd: number) => { dir: string; ref: string; commit: string },
): boolean {
  const running = readJob(paths);
  if (running?.state === "running" && nowSecs() - running.started < 3600) throw new Error("An update is already running");
  const { job, fd } = startJob(paths, channel, false);
  try {
    const { dir, ref, commit } = prepare(fd);
    job.commit = commit;
    if (!channel) job.channel = `local:${ref}`;
    writeJob(paths, job);
    logLine(fd, `Installing ${ref} from ${dir}`);
    runLogged([join(dir, "scripts/install.sh")], dir, { ...process.env, SATURN_UPDATE_REF: ref }, fd);
    const restarted = restartDaemon(paths, fd);
    finish(paths, job, { ok: true, restarted }, fd);
    return restarted;
  } catch (cause) {
    const error = cause instanceof Error ? cause.message : String(cause);
    finish(paths, job, { ok: false, error: `${error} (see ${logFile(paths)})` }, fd);
    throw cause;
  } finally {
    closeSync(fd);
  }
}

/** Swaps the install with the one before it, and restarts saturnd. */
export function rollback(paths: SaturnPaths): void {
  const { job, fd } = startJob(paths, null, true);
  try {
    const d = paths.data;
    if (!existsSync(join(d, "app.prev"))) {
      throw new Error("There is no earlier install to go back to");
    }
    logLine(fd, "Going back to the previous install");
    for (const name of ["app", "ui", "app.json"]) {
      swap(join(d, name), join(d, prevName(name)));
    }
    const restarted = restartDaemon(paths, fd);
    finish(paths, job, { ok: true, restarted }, fd);
  } catch (cause) {
    const error = cause instanceof Error ? cause.message : String(cause);
    try {
      finish(paths, job, { ok: false, error }, fd);
    } finally {
      closeSync(fd);
    }
    throw cause;
  }
  closeSync(fd);
}

export function methodOf(spec: Spec, real: string): InstallMethod {
  if (real.startsWith("/nix/store/")) return "nix";
  if (spec.update.length) return "self";
  if (real.includes("/node_modules/") && spec.npm) return "npm";
  return "other";
}

export function commandOf(spec: Spec, path: string, method: InstallMethod): string[] | null {
  if (method === "self") return [path, ...spec.update];
  if (method === "npm" && spec.npm) return ["npm", "install", "-g", `${spec.npm}@latest`];
  return null;
}

function newer(latest: string, current: string): boolean {
  const l = versionOf(latest);
  const c = versionOf(current);
  return !!(l && c && cmpVersion(l, c) > 0);
}

export function inheritedEnv(): NodeJS.ProcessEnv {
  const env: NodeJS.ProcessEnv = {};
  for (const [k, v] of Object.entries(process.env)) {
    if (v !== undefined && !MARKER_RE.test(k)) env[k] = v;
  }
  return env;
}

function executable(file: string): boolean {
  try {
    const st = statSync(file);
    return st.isFile() && (st.mode & 0o111) !== 0;
  } catch {
    return false;
  }
}

export function which(bin: string, path = process.env.PATH ?? ""): string | null {
  if (bin.includes("/")) {
    const full = bin.startsWith("/") ? bin : join(process.cwd(), bin);
    return executable(full) ? full : null;
  }
  for (const dir of path.split(":")) {
    if (!dir) continue;
    const full = join(dir, bin);
    if (executable(full)) return full;
  }
  return null;
}

function agentBinary(run: string): string | null {
  const words = run.match(/(?:[^\s"]+|"[^"]*")+/g)?.map((w) => w.replaceAll('"', "")) ?? [];
  let i = 0;
  if (words[0] === "env") {
    i = 1;
    while (words[i]?.startsWith("-")) i += 1;
  }
  while (words[i] && /^\w+=/.test(words[i]!)) i += 1;
  return words[i] ?? null;
}

function configuredAgents(config: string): { name: string; run: string }[] {
  const agents = DEFAULT_AGENTS.map((a) => ({ ...a }));
  const re = /\[agents\.([^\]]+)\]([\s\S]*?)(?=\n\[|$)/g;
  let match: RegExpExecArray | null;
  while ((match = re.exec(config))) {
    const name = match[1]!;
    const body = match[2] ?? "";
    const run = /^\s*run\s*=\s*"([^"]*)"/m.exec(body)?.[1];
    const idx = agents.findIndex((a) => a.name === name);
    if (idx >= 0) {
      if (run) agents[idx] = { name, run };
    } else if (run) {
      agents.push({ name, run });
    }
  }
  const disabled = /disabled_agents\s*=\s*\[([^\]]*)\]/.exec(config)?.[1] ?? "";
  const skip = new Set(
    disabled
      .split(",")
      .map((s) => s.trim().replaceAll('"', ""))
      .filter(Boolean),
  );
  return agents.filter((a) => !skip.has(a.name));
}

async function runArgv(argv: string[], waitMs: number): Promise<string> {
  try {
    const { stdout, stderr } = await execFileAsync(argv[0]!, argv.slice(1), {
      env: inheritedEnv(),
      timeout: waitMs,
      encoding: "utf8",
    });
    return `${stdout}${stderr}`;
  } catch (cause) {
    const err = cause as { killed?: boolean; stdout?: string; stderr?: string; message?: string };
    if (err.killed) throw new Error(`${argv.join(" ")} took too long`);
    const text = `${err.stdout ?? ""}${err.stderr ?? ""}`;
    const tail = text.split("\n").filter(Boolean).slice(-6).join("\n");
    throw new Error(`${argv.join(" ")} failed: ${tail || err.message || "error"}`);
  }
}

async function installedVersion(path: string): Promise<string | null> {
  try {
    const out = await runArgv([path, "--version"], 15_000);
    return VERSION_RE.exec(out)?.[0] ?? null;
  } catch {
    return null;
  }
}

async function npmLatest(pkg: string): Promise<string> {
  const response = await fetch(`https://registry.npmjs.org/${pkg}/latest`, {
    headers: { "user-agent": "saturn" },
    signal: AbortSignal.timeout(15_000),
  });
  if (!response.ok) throw new Error(`npm registry ${response.status}`);
  const body = (await response.json()) as { version?: string };
  if (!body.version) throw new Error("npm registry returned no version");
  return body.version;
}

function saturnBinary(): string {
  const next = join(dirname(process.execPath), "saturn");
  if (existsSync(next)) return next;
  return which("saturn") ?? "saturn";
}

/** Runs `saturn <args>` where a restart of saturnd doesn't end it. */
export function spawnDetached(args: string[]): void {
  const env = inheritedEnv();
  const saturn = saturnBinary();
  if (process.env.INVOCATION_ID && which("systemd-run")) {
    const cmd = ["--user", "--collect", "--quiet", "--unit", "saturn-update"];
    for (const k of ["PATH", "SATURN_HOME", "XDG_CONFIG_HOME", "XDG_DATA_HOME", "XDG_STATE_HOME", "NIX_PATH"]) {
      if (env[k]) cmd.push(`--setenv=${k}=${env[k]}`);
    }
    const result = spawnSync("systemd-run", [...cmd, "--", saturn, ...args], {
      encoding: "utf8",
      stdio: ["ignore", "pipe", "pipe"],
    });
    if (result.status !== 0) {
      const err = (result.stderr ?? "").trim();
      if (err.includes("already")) throw new Error("An update is already running");
      throw new Error(`systemd-run failed: ${err}`);
    }
    return;
  }
  const helper = join(import.meta.dir, "update-apply.ts");
  const useCli = saturn !== "saturn" || !!which("saturn");
  const argv = useCli
    ? [saturn, ...args]
    : [process.execPath, helper, ...args];
  const child = spawn(argv[0]!, argv.slice(1), {
    env,
    detached: true,
    stdio: "ignore",
  });
  child.unref();
}

export class UpdateService {
  private readonly paths: SaturnPaths;
  private readonly emit: Emit;
  private readonly state: UpdateState = {
    latest: null,
    changes: [],
    checked: null,
    checking: false,
    error: null,
    agents: [],
  };
  private closed = false;
  private checkTimer: ReturnType<typeof setTimeout> | null = null;
  private followTimer: ReturnType<typeof setInterval> | null = null;

  constructor(paths: SaturnPaths, emit: Emit) {
    this.paths = paths;
    this.emit = emit;
  }

  startChecks(): void {
    const tick = () => {
      if (this.closed) return;
      if (this.isInstalled()) void this.checkUpdates();
      this.checkTimer = setTimeout(tick, CHECK_EVERY_MS);
    };
    this.checkTimer = setTimeout(tick, 60_000);
  }

  close(): void {
    this.closed = true;
    if (this.checkTimer) clearTimeout(this.checkTimer);
    if (this.followTimer) clearInterval(this.followTimer);
  }

  updatesUnchecked(): boolean {
    return this.state.checked === null && !this.state.checking;
  }

  isInstalled(): boolean {
    return runsFromInstall(this.paths);
  }

  status(): UpdateStatus {
    const cfg = updateSettings(readConfig(this.paths));
    const current = runningBuild(this.paths);
    const job = readJob(this.paths);
    const log = job ? logTail(this.paths, 12) : [];
    const available = this.state.latest
      ? current
        ? this.state.latest.commit !== current.commit
        : this.isInstalled()
      : false;
    return {
      channel: channelKey(cfg.channel),
      repo: cfg.repo,
      current,
      latest: this.state.latest,
      available,
      changes: available ? this.state.changes : [],
      previous: previousBuild(this.paths),
      checked: this.state.checked,
      checking: this.state.checking,
      error: this.state.error,
      job,
      log,
      agents: this.state.agents,
    };
  }

  private emitUpdate(): void {
    this.emit("update.changed", this.status());
  }

  async handleStatus(params: Record<string, unknown>): Promise<UpdateStatus> {
    if (typeof params.channel === "string") {
      saveChannel(this.paths, parseChannel(params.channel));
    }
    if (params.check === true || typeof params.channel === "string") {
      await this.checkUpdates();
    } else if (this.updatesUnchecked() && this.isInstalled()) {
      void this.checkUpdates();
    }
    return this.status();
  }

  async checkUpdates(): Promise<void> {
    if (this.state.checking) return;
    this.state.checking = true;
    this.emitUpdate();
    const cfg = updateSettings(readConfig(this.paths));
    let saturn: { build: Build; list: Change[] } | { error: string };
    try {
      const latest = await fetchLatestAsync(this.paths, cfg.repo, cfg.channel);
      const current = runningBuild(this.paths);
      const list = current ? await changesAsync(this.paths, current.commit, latest.commit, 30) : [];
      saturn = {
        build: {
          commit: latest.commit,
          time: latest.time,
          dirty: false,
          channel: channelKey(cfg.channel),
        },
        list,
      };
    } catch (cause) {
      saturn = { error: cause instanceof Error ? cause.message : String(cause) };
    }
    const raw = readConfig(this.paths);
    const agents = updateSettings(raw).agents ? await this.checkAgents() : [];
    if ("error" in saturn) {
      this.state.latest = null;
      this.state.changes = [];
      this.state.error = saturn.error;
    } else {
      this.state.latest = saturn.build;
      this.state.changes = saturn.list;
      this.state.error = null;
    }
    this.state.agents = agents;
    this.state.checked = nowMs();
    this.state.checking = false;
    this.emitUpdate();
  }

  private async checkAgents(): Promise<AgentUpdate[]> {
    const seen = new Set<string>();
    const out: AgentUpdate[] = [];
    for (const agent of configuredAgents(readConfig(this.paths))) {
      const bin = agentBinary(agent.run);
      if (!bin) continue;
      const spec = SPECS.find((s) => s.bin === bin || s.bin === basename(bin));
      if (!spec) continue;
      const path = which(bin);
      if (!path) continue;
      if (seen.has(path)) continue;
      seen.add(path);
      let real = path;
      try {
        real = realpathSync(path);
      } catch {
        real = path;
      }
      const method = methodOf(spec, real);
      const [current, latestResult] = await Promise.all([
        installedVersion(path),
        spec.npm ? npmLatest(spec.npm).then((v) => ({ ok: true as const, v })).catch((e) => ({ ok: false as const, e })) : Promise.resolve({ ok: true as const, v: null }),
      ]);
      const latest = latestResult.ok ? latestResult.v : null;
      const error = latestResult.ok
        ? null
        : `Could not look up the newest version: ${latestResult.e instanceof Error ? latestResult.e.message : String(latestResult.e)}`;
      const available = !!(latest && current && newer(latest, current));
      const updating = this.state.agents.some((x) => x.path === path && x.updating);
      out.push({
        name: agent.name,
        command: commandOf(spec, path, method)?.join(" ") ?? null,
        path,
        current,
        latest,
        available,
        method,
        updating,
        error,
      });
    }
    return out;
  }

  async updateAgent(name: string): Promise<void> {
    const found = this.state.agents.find((a) => a.name === name);
    if (!found) throw new Error(`No update known for ${name}; check first`);
    if (found.updating) throw new Error(`${name} is already updating`);
    const path = found.path;
    const method = found.method;
    const bin = basename(path);
    const spec = SPECS.find((s) => s.bin === bin);
    if (!spec) throw new Error(`Unknown agent ${name}`);
    const argv = commandOf(spec, path, method);
    if (!argv) {
      if (method === "nix") {
        throw new Error(`${name} comes from Nix; update it in your NixOS or home-manager config`);
      }
      throw new Error(`Saturn doesn't know how ${name} was installed, so it can't update it`);
    }
    this.setAgent(path, (a) => {
      a.updating = true;
      a.error = null;
    });
    let res: { ok: true } | { ok: false; error: string };
    try {
      await runArgv(argv, 600_000);
      res = { ok: true };
    } catch (cause) {
      res = { ok: false, error: cause instanceof Error ? cause.message : String(cause) };
    }
    const version = await installedVersion(path);
    this.setAgent(path, (a) => {
      a.updating = false;
      if (version) a.current = version;
      a.available = !!(a.latest && a.current && newer(a.latest, a.current));
      a.error = res.ok ? null : res.error;
    });
    if (!res.ok) throw new Error(res.error);
  }

  private setAgent(path: string, f: (a: AgentUpdate) => void): void {
    for (const agent of this.state.agents) {
      if (agent.path === path) f(agent);
    }
    this.emitUpdate();
  }

  startUpdate(channel: string | undefined, rollback: boolean): void {
    const job = readJob(this.paths);
    if (job?.state === "running" && nowSecs() - job.started < 3600) {
      throw new Error("An update is already running");
    }
    let args: string[];
    if (rollback) {
      args = ["update", "--apply-rollback"];
    } else {
      const ch = channel
        ? parseChannel(channel)
        : updateSettings(readConfig(this.paths)).channel;
      saveChannel(this.paths, ch);
      args = ["update", "--apply", channelKey(ch)];
    }
    spawnDetached(args);
    this.followJob();
  }

  private followJob(): void {
    if (this.followTimer) clearInterval(this.followTimer);
    let last = "";
    let ticks = 0;
    this.followTimer = setInterval(() => {
      if (this.closed) {
        if (this.followTimer) clearInterval(this.followTimer);
        return;
      }
      ticks += 1;
      const job = readJob(this.paths);
      const mark = `${JSON.stringify(job)}${JSON.stringify(logTail(this.paths, 1))}`;
      if (mark !== last) {
        last = mark;
        this.emitUpdate();
      }
      if ((job && job.state !== "running") || ticks >= 3600) {
        if (this.followTimer) clearInterval(this.followTimer);
        this.followTimer = null;
      }
    }, 1000);
  }
}
