import { codexEnv } from "./codex-home.ts";
export { sharedCodexHome } from "./codex-home.ts";
/** Plan usage for signed-in agent CLIs, plus this machine's load. Port of crates/saturn-forge/src/usage.rs. */

import { Database } from "bun:sqlite";
import { spawn } from "node:child_process";
import { createHash } from "node:crypto";
import { existsSync, mkdtempSync, readdirSync, readFileSync, rmSync } from "node:fs";
import { homedir, hostname, loadavg, platform as osPlatform, tmpdir, uptime as osUptime } from "node:os";
import { join } from "node:path";
import type { ResetOutcome, Gpu, MachineStats, PlanUsage, Sample, Usage, UsageWindow } from "@saturn/protocol";
import { agentSpec, readConfig, tableString } from "./config.ts";
import type { CatalogService } from "./catalog.ts";
import { databasePath, openSaturnDatabase, type SaturnPaths } from "./home.ts";

type Emit = (event: string, data: unknown) => void;

const CACHE_TTL = 60_000;
const LIVE_TTL = 300_000;

function now(): number {
  return Date.now();
}

function arr(value: unknown): unknown[] {
  return Array.isArray(value) ? value : [];
}

function rec(value: unknown): Record<string, unknown> {
  return value && typeof value === "object" && !Array.isArray(value) ? (value as Record<string, unknown>) : {};
}

function strOf(value: unknown): string | null {
  if (typeof value !== "string") return null;
  const trimmed = value.trim();
  return trimmed ? trimmed : null;
}

function trimmed(value: string): string | null {
  const text = value.trim();
  return text ? text : null;
}

function num(value: unknown): number | null {
  return typeof value === "number" && Number.isFinite(value) ? value : null;
}

function parseDate(value: string): number | null {
  const text = value.trim();
  if (!text) return null;
  const rfc = Date.parse(text);
  if (Number.isFinite(rfc) && /Z$|[+-]\d{2}:\d{2}$/.test(text)) return rfc;
  const local = /^(\d{4}-\d{2}-\d{2})T(\d{2}:\d{2})(?::(\d{2})(\.\d+)?)?$/.exec(text);
  if (local) {
    const ms = Date.parse(`${local[1]}T${local[2]}:${local[3] ?? "00"}${local[4] ?? ""}`);
    return Number.isFinite(ms) ? ms : null;
  }
  const day = /^(\d{4}-\d{2}-\d{2})$/.exec(text);
  if (day) {
    const ms = Date.parse(`${day[1]}T00:00:00Z`);
    return Number.isFinite(ms) ? ms : null;
  }
  return Number.isFinite(rfc) ? rfc : null;
}

function time(value: unknown): number | null {
  if (typeof value === "number") return value > 0 ? value : null;
  const text = strOf(value);
  if (!text) return null;
  const n = /^\d+$/.test(text) ? Number(text) : parseDate(text);
  return n != null && n > 0 ? n : null;
}

function clamp(n: number): number {
  return Math.min(100, Math.max(0, n));
}

function env(key: string): string | null {
  const value = process.env[key];
  return value ? value : null;
}

function home(variable: string, fallback: string): string {
  return env(variable) ?? join(homedir(), fallback);
}

function tilde(path: string): string {
  const root = homedir();
  return path.startsWith(root) ? `~${path.slice(root.length)}` : path;
}

function readText(path: string): string | null {
  try {
    return readFileSync(path, "utf8");
  } catch {
    return null;
  }
}

function parseJson(raw: string): unknown {
  return JSON.parse(raw) as unknown;
}

function onPath(bin: string): boolean {
  const path = process.env.PATH ?? "";
  for (const dir of path.split(":")) {
    if (!dir) continue;
    const file = join(dir, bin);
    try {
      if (existsSync(file)) return true;
    } catch {
      // Ignore unreadable PATH entries.
    }
  }
  return false;
}

async function secret(attrs: string[]): Promise<string | null> {
  try {
    const out = await runCapture("secret-tool", ["lookup", ...attrs], { timeoutMs: 5_000 });
    return trimmed(out);
  } catch {
    return null;
  }
}

type Resp = { status: number; body: Buffer };

async function send(url: string, headers: Record<string, string>, body?: unknown): Promise<Resp> {
  const response = await fetch(url, {
    method: body === undefined ? "GET" : "POST",
    headers: {
      "user-agent": "saturn",
      ...(body === undefined ? {} : { "content-type": "application/json" }),
      ...headers,
    },
    body: body === undefined ? undefined : JSON.stringify(body),
  });
  return { status: response.status, body: Buffer.from(await response.arrayBuffer()) };
}

function jsonOf(res: Resp, denied: string): Record<string, unknown> {
  if (res.status === 401 || res.status === 403) throw new Error(denied);
  if (res.status < 200 || res.status >= 300) throw new Error(`usage request failed (HTTP ${res.status})`);
  const value = JSON.parse(res.body.toString("utf8")) as unknown;
  return rec(value);
}

function expired(cli: string): string {
  return `login expired: start ${cli} once to refresh it`;
}

export function spanLabel(secs: number): string {
  if (secs >= 28 * 86400) return "month";
  if (secs >= 6 * 86400) return "week";
  if (secs >= 86400) return `${Math.floor(secs / 86400)}d`;
  return `${Math.floor((secs + 1800) / 3600)}h`;
}

function push(out: UsageWindow[], label: string, used: number | null, resetsAt: number | null): void {
  if (used == null) return;
  if (out.some((window) => window.label === label)) return;
  out.push({ label, used: clamp(used), resetsAt });
}

export function claudeWindows(value: unknown): UsageWindow[] {
  const v = rec(value);
  const keys: [string, string][] = [
    ["5h", "five_hour"],
    ["week", "seven_day"],
    ["week opus", "seven_day_opus"],
    ["week sonnet", "seven_day_sonnet"],
  ];
  const out: UsageWindow[] = [];
  for (const [label, key] of keys) {
    const window = rec(v[key]);
    push(out, label, num(window.utilization), time(window.resets_at));
  }
  for (const item of arr(v.model_scoped)) {
    const window = rec(item);
    const model = strOf(window.display_name);
    if (model) push(out, `week ${model.toLowerCase()}`, num(window.utilization), time(window.resets_at));
  }
  for (const item of arr(v.limits)) {
    const limit = rec(item);
    const model = strOf(rec(rec(limit.scope).model).display_name);
    if (!model || limit.kind !== "weekly_scoped") continue;
    push(out, `week ${model.toLowerCase()}`, num(limit.percent), time(limit.resets_at));
  }
  return out;
}

export function codexWindows(value: unknown): UsageWindow[] {
  const rate = rec(rec(value).rate_limit);
  const out: UsageWindow[] = [];
  for (const key of ["primary_window", "secondary_window"]) {
    const window = rec(rate[key]);
    const secs = num(window.limit_window_seconds);
    if (secs == null) continue;
    const reset = num(window.reset_at);
    push(out, spanLabel(secs), num(window.used_percent), reset == null ? null : reset * 1000);
  }
  return out;
}

function agySpan(window: string): string | null {
  if (window === "5h") return "5h";
  if (window === "weekly") return "week";
  return null;
}

function agyFamily(id: string, group: string | null): string {
  if (id.startsWith("gemini-argon-")) return group ?? "Gemini Argon";
  if (id.startsWith("gemini-carbon-")) return group ?? "Gemini Carbon";
  if (id.startsWith("gemini-")) return "Gemini";
  if (id.startsWith("3p-")) return "Claude & GPT";
  return group ?? id;
}

export function antigravityWindows(value: unknown): UsageWindow[] {
  const out: UsageWindow[] = [];
  for (const group of arr(rec(value).groups)) {
    const g = rec(group);
    for (const bucket of arr(g.buckets)) {
      const b = rec(bucket);
      const id = strOf(b.id);
      const left = num(b.remaining_fraction);
      if (!id || left == null || b.disabled === true) continue;
      const kind = agySpan(strOf(b.window) ?? "") ?? strOf(b.name) ?? "quota";
      push(out, `${kind} ${agyFamily(id, strOf(g.name))}`, (1 - Math.min(1, Math.max(0, left))) * 100, time(b.reset_time));
    }
  }
  return out;
}

export function agyUsage(line: string): UsageWindow[] {
  const value = rec(parseJson(line));
  if (value.status !== "SUCCESS") {
    const err = strOf(value.error) ?? "agy /usage failed";
    throw new Error(err.includes("authentication") ? "not signed in: start agy once to sign in" : err);
  }
  return antigravityWindows(rec(value.command).data);
}

const GROK_KEYS = ["https://auth.x.ai::b1a00492-073a-47ea-816f-4c329264a828", "https://accounts.x.ai/sign-in"];

export function grokToken(value: unknown): string | null {
  const v = rec(value);
  for (const key of GROK_KEYS) {
    const creds = rec(v[key]);
    if (Object.keys(creds).length === 0) continue;
    return creds.auth_mode === "api_key" ? null : strOf(creds.key);
  }
  return null;
}

export function grokWindows(value: unknown): UsageWindow[] {
  const config = rec(rec(value).config);
  const period = rec(config.currentPeriod);
  let kind = strOf(period.type) ?? "";
  if (kind.startsWith("USAGE_PERIOD_TYPE_")) kind = kind.slice("USAGE_PERIOD_TYPE_".length);
  const label = kind === "WEEKLY" ? "week" : kind === "MONTHLY" ? "month" : "credits";
  const start = time(period.start);
  const end = time(period.end);
  let used = num(config.creditUsagePercent);
  if (used == null && start != null && end != null && label !== "credits" && start < end) used = 0;
  const out: UsageWindow[] = [];
  push(out, label, used, end);
  return out;
}

const CURSOR_KEYS: [string, string][] = [
  ["totalPercentUsed", "month"],
  ["autoPercentUsed", "month cursor models"],
  ["apiPercentUsed", "month other models"],
];

export function cursorWindows(value: unknown): UsageWindow[] {
  const v = rec(value);
  const plan = rec(v.planUsage);
  const out: UsageWindow[] = [];
  for (const [key, label] of CURSOR_KEYS) push(out, label, num(plan[key]), time(v.billingCycleEnd));
  return out;
}

export function opencodeWindows(value: unknown): UsageWindow[] {
  const usage = rec(rec(value).usage);
  const out: UsageWindow[] = [];
  for (const [key, label] of [
    ["rolling", "5h"],
    ["weekly", "week"],
    ["monthly", "month"],
  ] as const) {
    const window = rec(usage[key]);
    push(out, label, num(window.percent), time(window.resetsAt));
  }
  return out;
}

export function mistralWindows(value: unknown): UsageWindow[] {
  const v = rec(value);
  const out: UsageWindow[] = [];
  for (const [key, label] of [
    ["vibe_budget", "month"],
    ["api_budget", "month API"],
  ] as const) {
    const budget = rec(v[key]);
    push(out, label, num(budget.usage_percentage), time(budget.reset_at));
  }
  return out;
}

const ENV_LINE = /^\s*(?:export\s+)?([A-Za-z0-9_]+)\s*=\s*(.*?)\s*$/;

export function envValue(raw: string, key: string): string | null {
  for (const line of raw.split("\n")) {
    const match = ENV_LINE.exec(line);
    if (!match || match[1] !== key) continue;
    const value = match[2] ?? "";
    const quote = value[0];
    const unquoted =
      (quote === "'" || quote === '"') && value.length >= 2 && value.endsWith(quote) ? value.slice(1, -1) : value;
    return trimmed(unquoted);
  }
  return null;
}

function bearer(token: string): string {
  return `Bearer ${token}`;
}

function accountKey(provider: string, workspace: string, subscriber: string): string | null {
  if (!workspace.trim() || !subscriber.trim()) return null;
  const identity = [provider, workspace.trim(), subscriber.trim().toLowerCase()];
  return createHash("sha256").update(JSON.stringify(identity)).digest("hex");
}

function localIdentity(profile: string | null, cli: string, email: string | null): string | null {
  if (cli === "codex") {
    const path = join(profile ?? home("CODEX_HOME", ".codex"), "auth.json");
    const raw = readText(path);
    if (!raw || !email) return null;
    try {
      const auth = rec(parseJson(raw));
      const accountId = rec(auth.tokens).account_id;
      return typeof accountId === "string" ? accountKey(cli, accountId, email) : null;
    } catch {
      return null;
    }
  }
  if (cli === "claude" && !env("ANTHROPIC_API_KEY") && !env("CLAUDE_CODE_OAUTH_TOKEN")) {
    const raw = readText(join(home("CLAUDE_CONFIG_DIR", ""), ".claude.json"));
    if (!raw) return null;
    try {
      const profileJson = rec(rec(parseJson(raw)).oauthAccount);
      const org = profileJson.organizationUuid;
      const account = profileJson.accountUuid;
      return typeof org === "string" && typeof account === "string" ? accountKey(cli, org, account) : null;
    } catch {
      return null;
    }
  }
  return null;
}

export function codexAppWindows(value: unknown): UsageWindow[] {
  const v = rec(value);
  const byId = rec(rec(v.rateLimitsByLimitId).codex);
  const limits = Object.keys(byId).length ? byId : rec(v.rateLimits);
  const out: UsageWindow[] = [];
  for (const key of ["primary", "secondary"]) {
    const window = rec(limits[key]);
    const minutes = num(window.windowDurationMins);
    if (minutes == null) continue;
    const reset = num(window.resetsAt);
    push(out, spanLabel(minutes * 60), num(window.usedPercent), reset == null ? null : reset * 1000);
  }
  return out;
}

export function claudeLiveWindows(info: unknown): UsageWindow[] {
  const v = rec(info);
  const unified = rec(v.unifiedWindows);
  const out: UsageWindow[] = [];
  for (const [key, label] of [
    ["five_hour", "5h"],
    ["seven_day", "week"],
    ["seven_day_opus", "week opus"],
    ["seven_day_sonnet", "week sonnet"],
  ] as const) {
    const nested = rec(unified[key]);
    const window = typeof nested.utilization === "number" ? nested : v.rateLimitType === key ? v : null;
    if (!window) continue;
    const used = num(window.utilization);
    const reset = num(window.resetsAt);
    push(out, label, used == null ? null : used * 100, reset == null ? null : reset * 1000);
  }
  return out;
}

type Probe = {
  account: { value: string | null; credits?: PlanUsage["resetCredits"] };
  source: string;
  windows: () => Promise<UsageWindow[]>;
};

async function runCapture(
  cmd: string,
  args: string[],
  options: { timeoutMs?: number; cwd?: string; env?: Record<string, string>; input?: string } = {},
): Promise<string> {
  return await new Promise((resolve, reject) => {
    const child = spawn(cmd, args, {
      cwd: options.cwd,
      env: options.env ? { ...process.env, ...options.env } : process.env,
      stdio: ["pipe", "pipe", "pipe"],
    });
    const stdout: Buffer[] = [];
    const stderr: Buffer[] = [];
    const timer = setTimeout(() => {
      child.kill("SIGKILL");
      reject(new Error(`${cmd} timed out`));
    }, options.timeoutMs ?? 30_000);
    child.stdout.on("data", (chunk) => stdout.push(chunk as Buffer));
    child.stderr.on("data", (chunk) => stderr.push(chunk as Buffer));
    child.on("error", (error) => {
      clearTimeout(timer);
      reject(error);
    });
    child.on("close", (code) => {
      clearTimeout(timer);
      if (code === 0) resolve(Buffer.concat(stdout).toString("utf8"));
      else reject(new Error(Buffer.concat(stderr).toString("utf8").trim() || `${cmd} exited ${code}`));
    });
    if (options.input) child.stdin.end(options.input);
    else child.stdin.end();
  });
}

async function readLines(
  child: ReturnType<typeof spawn>,
  onLine: (line: string) => Promise<"continue" | "stop"> | "continue" | "stop",
  timeoutMs: number,
): Promise<void> {
  const stdout = child.stdout;
  if (!stdout) throw new Error("no stdout");
  let buf = "";
  const decoder = new TextDecoder();
  await new Promise<void>((resolve, reject) => {
    const timer = setTimeout(() => {
      child.kill("SIGKILL");
      reject(new Error("timed out"));
    }, timeoutMs);
    stdout.on("data", (chunk) => {
      buf += decoder.decode(chunk as Buffer, { stream: true });
      void (async () => {
        let index: number;
        while ((index = buf.indexOf("\n")) >= 0) {
          const line = buf.slice(0, index);
          buf = buf.slice(index + 1);
          try {
            if ((await onLine(line)) === "stop") {
              clearTimeout(timer);
              resolve();
              return;
            }
          } catch (error) {
            clearTimeout(timer);
            reject(error);
            return;
          }
        }
      })();
    });
    child.on("error", (error) => {
      clearTimeout(timer);
      reject(error);
    });
    child.on("close", () => {
      clearTimeout(timer);
      resolve();
    });
  });
}

export function resetCredits(result: unknown): PlanUsage["resetCredits"] {
  const summary = rec(rec(result).rateLimitResetCredits);
  const count = summary.availableCount;
  if (typeof count !== "number" || !Number.isSafeInteger(count) || count < 0) return;
  const dates = arr(summary.credits).map(rec)
    .filter(c => c.status === "available" && typeof c.expiresAt === "number")
    .map(c => Number(c.expiresAt) * 1000);
  return { count, expiresAt: dates.length ? Math.min(...dates) : null };
}

// Verify the profile and balance in the same app-server process that will consume the credit.
export async function redeemCodex(homeDir: string | null, expected: string, count: number, idempotencyKey: string): Promise<ResetOutcome> {
  const child = spawn("codex", ["app-server"], {
    cwd: tmpdir(), env: { ...process.env, ...(homeDir ? codexEnv(homeDir) : {}) },
    stdio: ["pipe", "pipe", "ignore"],
  });
  let step = 0;
  let outcome: ResetOutcome | undefined;
  const send = (method: string, params: object) => child.stdin.write(JSON.stringify({method,id:++step,params})+"\n");
  child.stdin.on("error", () => child.kill());
  try {
    send("initialize", {clientInfo:{name:"saturn",version:"0.1.0"}});
    await readLines(child, line => {
      const msg = rec(JSON.parse(line));
      if (msg.id !== step) return "continue";
      if (msg.error) throw new Error("Codex could not confirm the reset. Refresh limits before retrying.");
      const result = rec(msg.result);
      if (step === 1) {
        child.stdin.write('{"method":"initialized"}\n');
        send("account/read",{refreshToken:false});
      } else if (step === 2) {
        const email = strOf(rec(result.account).email);
        if (!email || localIdentity(homeDir,"codex",email) !== expected) throw new Error("Codex account changed. Refresh limits.");
        send("account/rateLimits/read",{});
      } else if (step === 3) {
        if (resetCredits(result)?.count !== count) throw new Error("Reset balance changed. Refresh limits.");
        send("account/rateLimitResetCredit/consume",{idempotencyKey});
      } else {
        const value = result.outcome;
        if (value === "reset" || value === "nothingToReset" || value === "noCredit" || value === "alreadyRedeemed") outcome = value;
        return "stop";
      }
      return "continue";
    }, 20_000);
    if (!outcome) throw new Error("Reset not confirmed. Refresh limits before retrying.");
    return outcome;
  } finally {
    child.kill("SIGKILL");
  }
}

async function cliLimits(homeDir: string | null, cli: "claude" | "codex", account: Probe["account"]): Promise<UsageWindow[]> {
  const temp = mkdtempSync(join(tmpdir(), "saturn-usage-"));
  const args =
    cli === "claude"
      ? [
          "-p",
          "--input-format",
          "stream-json",
          "--output-format",
          "stream-json",
          "--verbose",
          "--no-session-persistence",
          "--strict-mcp-config",
          "--tools",
          "",
          "--settings",
          '{"disableAllHooks":true}',
          "--setting-sources",
          "user",
        ]
      : ["app-server"];
  const child = spawn(cli, args, {
    cwd: temp,
    env: { ...process.env, ...(homeDir ? codexEnv(homeDir) : {}) },
    stdio: ["pipe", "pipe", "ignore"],
  });
  const stdin = child.stdin;
  if (!stdin) {
    rmSync(temp, { recursive: true, force: true });
    throw new Error(`${cli} did not report plan limits. Check your login in the CLI.`);
  }
  if (cli === "claude") {
    stdin.write(
      '{"type":"control_request","request_id":"limits","request":{"subtype":"get_usage","skip_behaviors":true}}\n',
    );
    stdin.end();
  } else {
    stdin.write('{"method":"initialize","id":1,"params":{"clientInfo":{"name":"saturn","version":"0.1.0"}}}\n');
  }
  const collected: { pending: UsageWindow[] | null; result: UsageWindow[] | null } = { pending: null, result: null };
  let identityReceived = false;
  let identityWait: ReturnType<typeof setTimeout> | null = null;
  try {
    await readLines(
      child,
      async (line) => {
        let message: Record<string, unknown>;
        try {
          message = rec(JSON.parse(line));
        } catch {
          return "continue";
        }
        if (cli === "codex" && message.id === 1 && rec(message.result) && Object.keys(rec(message.result)).length) {
          stdin.write(
            '{"method":"initialized"}\n{"method":"account/read","id":3,"params":{"refreshToken":false}}\n{"method":"account/rateLimits/read","id":2}\n',
          );
          return "continue";
        }
        if (cli === "codex" && message.id === 3) {
          const email = rec(rec(message.result).account).email;
          const key = localIdentity(homeDir, cli, typeof email === "string" ? email : null);
          if (key) account.value = key;
          identityReceived = true;
          if (identityWait) {
            clearTimeout(identityWait);
            identityWait = null;
          }
          return collected.pending ? "stop" : "continue";
        }
        let windows: UsageWindow[] | null = null;
        if (cli === "claude" && rec(message.response).request_id === "limits") {
          const key = localIdentity(null, cli, null);
          if (key) account.value = key;
          windows = claudeWindows(rec(rec(message.response).response).rate_limits);
        } else if (cli === "codex" && message.id === 2) {
          account.credits = resetCredits(message.result);
          windows = codexAppWindows(message.result);
          if (!identityReceived && (windows.length || account.credits?.count)) {
            collected.pending = windows;
            identityWait = setTimeout(() => child.kill("SIGKILL"), 2_000);
            return "continue";
          }
        }
        if (!windows) return "continue";
        stdin.end();
        collected.result = windows;
        return "stop";
      },
      10_000,
    );
  } finally {
    if (identityWait) clearTimeout(identityWait);
    child.kill("SIGKILL");
    rmSync(temp, { recursive: true, force: true });
  }
  if (collected.result?.length) return collected.result;
  if (collected.pending?.length) return collected.pending;
  if (account.credits?.count) return [];
  throw new Error(`${cli} did not report plan limits. Check your login in the CLI.`);
}

async function cliProbe(cli: "claude" | "codex", homeDir: string | null): Promise<Probe | null> {
  if (!onPath(cli)) return null;
  const account = { value: null as string | null };
  return {
    account,
    source: cli === "claude" ? "Claude Code" : "Codex app-server",
    windows: () => cliLimits(homeDir, cli, account),
  };
}

async function antigravity(): Promise<Probe | null> {
  if (!onPath("agy")) return null;
  return {
    account: { value: null },
    source: "agy /usage",
    windows: async () => {
      const child = spawn("agy", ["-p", "/usage", "--output-format", "json"], {
        cwd: tmpdir(),
        env: { ...process.env, BROWSER: "true" },
        stdio: ["ignore", "pipe", "ignore"],
      });
      let line = "";
      try {
        await readLines(
          child,
          (text) => {
            line = text;
            return "stop";
          },
          30_000,
        );
      } finally {
        child.kill("SIGKILL");
      }
      if (!line) throw new Error("agy /usage printed nothing");
      return agyUsage(line);
    },
  };
}

async function grok(): Promise<Probe | null> {
  if (env("XAI_API_KEY")) return null;
  const file = join(home("GROK_HOME", ".grok"), "auth.json");
  const fromEnv = env("GROK_AUTH");
  const raw = fromEnv ?? readText(file);
  if (!raw) return null;
  let token: string | null = null;
  try {
    token = grokToken(parseJson(raw));
  } catch {
    throw new Error("unreadable credentials");
  }
  if (!token) return null;
  return {
    account: { value: null },
    source: fromEnv ? "GROK_AUTH" : tilde(file),
    windows: async () => {
      const res = await send("https://cli-chat-proxy.grok.com/v1/billing?format=credits", {
        Authorization: bearer(token!),
      });
      if (res.status === 403 && res.body.toString("utf8").includes("WKE=privacy-mode:")) {
        throw new Error("switch your xAI account to Privacy Mode to show Grok usage");
      }
      return grokWindows(jsonOf(res, expired("grok")));
    },
  };
}

const CURSOR_API = "https://api2.cursor.sh";

async function cursor(): Promise<Probe | null> {
  const token = trimmed(process.env.CURSOR_AUTH_TOKEN ?? "");
  const key = trimmed(process.env.CURSOR_API_KEY ?? "");
  if (!token && !key) return null;
  const endpoint = (trimmed(process.env.CURSOR_API_ENDPOINT ?? "") ?? CURSOR_API).replace(/\/+$/, "");
  return {
    account: { value: null },
    source: token ? "CURSOR_AUTH_TOKEN" : "CURSOR_API_KEY",
    windows: async () => {
      let access = token;
      if (!access) {
        if (endpoint !== CURSOR_API) throw new Error("Cursor usage with an API key needs the default Cursor endpoint");
        const res = await send(
          `${CURSOR_API}/auth/exchange_user_api_key`,
          { Authorization: bearer(key ?? "") },
          {},
        );
        const exchanged = jsonOf(res, "CURSOR_API_KEY was rejected");
        access = strOf(exchanged.accessToken);
        if (!access) throw new Error("Cursor did not return an access token for CURSOR_API_KEY");
      }
      const res = await send(
        `${endpoint}/aiserver.v1.DashboardService/GetCurrentPeriodUsage`,
        {
          Authorization: bearer(access),
          "connect-protocol-version": "1",
          "x-cursor-client-type": "cli",
        },
        {},
      );
      return cursorWindows(jsonOf(res, expired("cursor-agent")));
    },
  };
}

async function opencode(): Promise<Probe | null> {
  const data = env("XDG_DATA_HOME") ?? join(homedir(), ".local/share");
  const file = join(data, "opencode", "auth.json");
  const raw = readText(file);
  let fromFile: string | null = null;
  if (raw) {
    try {
      const go = rec(rec(parseJson(raw))["opencode-go"]);
      if (go.type === "api") fromFile = strOf(go.key);
    } catch {
      throw new Error("unreadable credentials");
    }
  }
  const key = fromFile ?? trimmed(process.env.OPENCODE_API_KEY ?? "");
  if (!key) return null;
  return {
    account: { value: null },
    source: fromFile ? tilde(file) : "OPENCODE_API_KEY",
    windows: async () => {
      const res = await send("https://opencode.ai/zen/go/v1/usage", { Authorization: bearer(key) });
      return opencodeWindows(jsonOf(res, "OpenCode Go rejected the key: run opencode auth login"));
    },
  };
}

async function vibeKey(): Promise<{ key: string; source: string } | null> {
  const fromEnv = trimmed(process.env.MISTRAL_API_KEY ?? "");
  if (fromEnv) return { key: fromEnv, source: "MISTRAL_API_KEY" };
  const file = join(home("VIBE_HOME", ".vibe"), ".env");
  const fromFile = envValue(readText(file) ?? "", "MISTRAL_API_KEY");
  if (fromFile) return { key: fromFile, source: tilde(file) };
  const stored = await secret(["service", "ai.mistral.vibe", "username", "MISTRAL_API_KEY"]);
  return stored ? { key: stored, source: "keyring ai.mistral.vibe" } : null;
}

async function vibe(): Promise<Probe | null> {
  const found = await vibeKey();
  if (!found) return null;
  return {
    account: { value: null },
    source: found.source,
    windows: async () => {
      const res = await send("https://api.mistral.ai/v1/billing/budget", { Authorization: bearer(found.key) });
      if (res.status === 403) throw new Error("this Mistral key may not read usage (needs see_org_inference_usage)");
      return mistralWindows(jsonOf(res, "Mistral rejected the API key: run vibe --setup"));
    },
  };
}

async function plan(id: string, label: string, probe: Promise<Probe | null>): Promise<PlanUsage | null> {
  const base = (source: string, windows: UsageWindow[], error: string | null): PlanUsage => ({
    provider: id,
    label,
    source,
    windows,
    error,
    fetchedAt: now(),
  });
  let found: Probe | null;
  try {
    found = await probe;
  } catch (error) {
    return base("", [], `unreadable credentials: ${error instanceof Error ? error.message : String(error)}`);
  }
  if (!found) return null;
  try {
    const windows = await Promise.race([
      found.windows(),
      new Promise<UsageWindow[]>((_, reject) => setTimeout(() => reject(new Error("usage request timed out")), 10_000)),
    ]);
    return { ...base(found.source, windows, null), accountKey: found.account.value ?? undefined, resetCredits: found.account.credits };
  } catch (error) {
    const message = error instanceof Error ? error.message : String(error);
    return base(found.source, [], message === "usage request timed out" ? message : message);
  }
}

function agentHomes(config: string): [string, string][] {
  const homes: [string, string][] = [];
  const re = /\[agents\.([^\]]+)\]([\s\S]*?)(?=\n\[|$)/g;
  let match: RegExpExecArray | null;
  while ((match = re.exec(config))) {
    const homeDir = /^\s*home\s*=\s*"([^"]*)"/m.exec(match[2] ?? "")?.[1];
    if (!homeDir) continue;
    const profile = agentSpec(config, match[1]!);
    if (profile.chat === "codex" && profile.home) homes.push([match[1]!, profile.home]);
  }
  return homes;
}

export async function plans(codexHomes: [string, string][] = []): Promise<PlanUsage[]> {
  const providers: { id: string; label: string; probe: () => Promise<Probe | null> }[] = [
    { id: "claude", label: "Claude", probe: () => cliProbe("claude", null) },
    { id: "codex", label: "Codex", probe: () => cliProbe("codex", null) },
    { id: "antigravity", label: "Antigravity", probe: antigravity },
    { id: "vibe", label: "Mistral Vibe", probe: vibe },
    { id: "cursor", label: "Cursor", probe: cursor },
    { id: "grok", label: "Grok", probe: grok },
    { id: "opencode", label: "OpenCode Go", probe: opencode },
  ];
  const jobs: Promise<PlanUsage | null>[] = [];
  for (const provider of providers) {
    const own = codexHomes.some(([name]) => name === provider.id);
    if (!own) jobs.push(plan(provider.id, provider.label, provider.probe()));
    if (provider.id === "codex") {
      for (const [name, homeDir] of codexHomes) {
        jobs.push(plan(name, name === provider.id ? provider.label : name, cliProbe("codex", homeDir)));
      }
    }
  }
  return (await Promise.all(jobs)).filter((item): item is PlanUsage => item != null);
}

type CpuTimes = { idle: number; total: number };

let lastCpu: CpuTimes = { idle: 0, total: 0 };
let latestGpus: Gpu[] = [];
let latestPower: number | null = null;
let workerPrev: { cpu: CpuTimes; at: number; value: number | null } | null = null;

function cpuTimes(): CpuTimes {
  const stat = readText("/proc/stat") ?? "";
  const line = stat.split("\n").find((entry) => entry.startsWith("cpu "));
  if (!line) return { idle: 0, total: 0 };
  const fields = line.split(/\s+/).slice(1).map((item) => Number(item) || 0);
  const at = (index: number) => fields[index] ?? 0;
  return { idle: at(3), total: at(0) + at(1) + at(2) + at(3) + at(5) };
}

function meminfo(key: string): number | null {
  const text = readText("/proc/meminfo");
  if (!text) return null;
  const line = text.split("\n").find((entry) => entry.startsWith(`${key}:`));
  if (!line) return null;
  const kb = Number(line.slice(key.length + 1).trim().replace(/kB$/, "").trim());
  return Number.isFinite(kb) ? kb * 1024 : null;
}

function totalmem(): number {
  return meminfo("MemTotal") ?? 0;
}

function memAvailable(total: number): number {
  return meminfo("MemAvailable") ?? meminfo("MemFree") ?? total;
}

function platformName(): string {
  const value = osPlatform();
  if (value === "darwin") return "darwin";
  if (value === "win32") return "win32";
  return value;
}

export function workerResources(): { cpu: number | null; freeMiB: number | null } {
  const current = cpuTimes();
  let cpu: number | null = workerPrev?.value ?? null;
  if (!workerPrev || Date.now() - workerPrev.at >= 1000) {
    if (workerPrev) {
      const elapsed = current.total - workerPrev.cpu.total;
      const idle = current.idle - workerPrev.cpu.idle;
      cpu = elapsed > 0 && idle <= elapsed ? (100 * (elapsed - idle)) / elapsed : null;
    } else {
      cpu = null;
    }
    workerPrev = { cpu: current, at: Date.now(), value: cpu };
  }
  const free = meminfo("MemAvailable") ?? meminfo("MemFree");
  return { cpu, freeMiB: free == null ? null : Math.floor(free / 1_048_576) };
}

export function machine(name: string, agents: number, sessions: number): MachineStats {
  const current = cpuTimes();
  const dt = current.total - lastCpu.total;
  const cpu = dt > 0 ? 1 - Math.max(0, current.idle - lastCpu.idle) / dt : 0;
  lastCpu = current;
  const total = totalmem();
  return {
    name,
    platform: platformName(),
    cpu: Math.round(cpu * 1000) / 10,
    memUsed: Math.max(0, total - memAvailable(total)),
    memTotal: total,
    load: loadavg() as [number, number, number],
    agents,
    sessions,
    uptime: Number((readText("/proc/uptime") ?? "").split(/\s+/)[0]) || osUptime(),
    gpus: latestGpus,
    power: latestPower,
    pressure: { memory: false, cpu: false, io: false, disk: false, threads: [] },
  };
}

export function parseNvidia(out: string): Gpu[] {
  return out
    .split("\n")
    .map((line) => line.split(",").map((part) => part.trim()))
    .flatMap((fields) => {
      const name = fields[0];
      const util = Number(fields[1]);
      const used = Number(fields[2]);
      const total = Number(fields[3]);
      if (!name || !Number.isFinite(util) || !Number.isFinite(used) || !Number.isFinite(total)) return [];
      const power = Number(fields[4]);
      return [
        {
          name,
          util,
          memUsed: used * 1_048_576,
          memTotal: total * 1_048_576,
          power: Number.isFinite(power) ? power : null,
        },
      ];
    });
}

async function nvidia(): Promise<Gpu[]> {
  try {
    const out = await runCapture(
      "nvidia-smi",
      ["--query-gpu=name,utilization.gpu,memory.used,memory.total,power.draw", "--format=csv,noheader,nounits"],
      { timeoutMs: 5_000 },
    );
    return parseNvidia(out);
  } catch {
    return [];
  }
}

function readNum(path: string): number | null {
  const text = readText(path);
  if (text == null) return null;
  const value = Number(text.trim());
  return Number.isFinite(value) ? value : null;
}

function amd(): Gpu[] {
  let cards: string[] = [];
  try {
    cards = readdirSync("/sys/class/drm");
  } catch {
    return [];
  }
  return cards.flatMap((name) => {
    if (!name.startsWith("card") || name.includes("-")) return [];
    const dev = join("/sys/class/drm", name, "device");
    const util = readNum(join(dev, "gpu_busy_percent"));
    if (util == null) return [];
    let power: number | null = null;
    try {
      const hwmon = readdirSync(join(dev, "hwmon"))[0];
      if (hwmon) {
        const microwatts = readNum(join(dev, "hwmon", hwmon, "power1_average")) ?? readNum(join(dev, "hwmon", hwmon, "power1_input"));
        if (microwatts != null) power = microwatts / 1e6;
      }
    } catch {
      power = null;
    }
    return [
      {
        name: "AMD GPU",
        util,
        memUsed: readNum(join(dev, "mem_info_vram_used")) ?? 0,
        memTotal: readNum(join(dev, "mem_info_vram_total")) ?? 0,
        power,
      },
    ];
  });
}

async function gpus(): Promise<Gpu[]> {
  return [...(await nvidia()), ...amd()];
}

export function psuPower(root: string): number | null {
  let entries: string[] = [];
  try {
    entries = readdirSync(root);
  } catch {
    return null;
  }
  for (const name of entries) {
    for (let i = 1; i <= 8; i++) {
      const label = readText(join(root, name, `power${i}_label`));
      if (label && label.trim().toLowerCase() === "power total") {
        const input = readNum(join(root, name, `power${i}_input`));
        return input == null ? null : input / 1e6;
      }
    }
  }
  return null;
}

export function batteryPower(root: string): number | null {
  let entries: string[] = [];
  try {
    entries = readdirSync(root);
  } catch {
    return null;
  }
  let sum: number | null = null;
  for (const name of entries) {
    const dir = join(root, name);
    if ((readText(join(dir, "type")) ?? "").trim() !== "Battery") continue;
    if ((readText(join(dir, "status")) ?? "").trim() !== "Discharging") continue;
    const watts =
      (readNum(join(dir, "power_now")) != null ? readNum(join(dir, "power_now"))! / 1e6 : null) ??
      (() => {
        const current = readNum(join(dir, "current_now"));
        const voltage = readNum(join(dir, "voltage_now"));
        return current != null && voltage != null ? (current * voltage) / 1e12 : null;
      })();
    if (watts != null) sum = (sum ?? 0) + watts;
  }
  return sum;
}

function power(): number | null {
  return psuPower("/sys/class/hwmon") ?? batteryPower("/sys/class/power_supply");
}

export class Sampler {
  private cpu = cpuTimes();

  async sample(): Promise<Sample> {
    const current = cpuTimes();
    const dt = current.total - this.cpu.total;
    const cpu = dt > 0 ? 1 - Math.max(0, current.idle - this.cpu.idle) / dt : 0;
    this.cpu = current;
    const cards = await gpus();
    const watts = power();
    latestGpus = cards;
    latestPower = watts;
    const total = totalmem();
    const gpuWatts = cards.map((gpu) => gpu.power).filter((value): value is number => value != null);
    return {
      at: now(),
      cpu: Math.round(cpu * 1000) / 10,
      memUsed: Math.max(0, total - memAvailable(total)),
      memTotal: total,
      gpu: cards.length ? cards.reduce((sum, gpu) => sum + gpu.util, 0) / cards.length : null,
      gpuMem: cards.length ? cards.reduce((sum, gpu) => sum + gpu.memUsed, 0) : null,
      gpuMemTotal: cards.length ? cards.reduce((sum, gpu) => sum + gpu.memTotal, 0) : null,
      power: watts,
      gpuPower: gpuWatts.length ? gpuWatts.reduce((sum, value) => sum + value, 0) : null,
    };
  }
}

export class UsageService {
  private readonly catalog: CatalogService;
  private readonly paths: SaturnPaths;
  private readonly emit: Emit;
  private cached: { usage: Usage; at: number } | null = null;
  private live = new Map<string, { window: UsageWindow; at: number }>();
  private poll: Promise<Usage> | null = null;
  private sampler = new Sampler();
  private samples: Sample[] = [];
  private timer: ReturnType<typeof setInterval> | null = null;
  private readonly db: Database;

  constructor(catalog: CatalogService, paths: SaturnPaths, emit: Emit, db?: Database) {
    this.catalog = catalog;
    this.paths = paths;
    this.emit = emit;
    this.db = db ?? openSaturnDatabase(databasePath(paths));
    this.db.run(`create table if not exists spend (
      at integer not null,
      session_id text not null,
      agent text not null,
      model text not null,
      input integer not null,
      output integer not null,
      cache_read integer not null,
      cache_write integer not null,
      cost real
    )`);
    this.db.run(`create table if not exists samples (
      at integer primary key,
      cpu real not null,
      mem_used integer not null,
      mem_total integer not null,
      gpu real,
      gpu_mem integer,
      gpu_mem_total integer,
      power real,
      gpu_power real
    )`);
    this.timer = setInterval(() => {
      void this.sampler.sample().then((sample) => {
        this.samples.push(sample);
        if (this.samples.length > 2_000) this.samples.splice(0, this.samples.length - 2_000);
        try {
          this.db
            .prepare(
              "insert or replace into samples (at, cpu, mem_used, mem_total, gpu, gpu_mem, gpu_mem_total, power, gpu_power) values (?, ?, ?, ?, ?, ?, ?, ?, ?)",
            )
            .run(
              sample.at,
              sample.cpu,
              sample.memUsed,
              sample.memTotal,
              sample.gpu,
              sample.gpuMem,
              sample.gpuMemTotal,
              sample.power,
              sample.gpuPower,
            );
        } catch {
          if (this.timer) {
            clearInterval(this.timer);
            this.timer = null;
          }
        }
      });
    }, 15_000);
    this.timer.unref?.();
  }

  close(): void {
    if (this.timer) {
      clearInterval(this.timer);
      this.timer = null;
    }
  }

  private readonly redeeming = new Set<string>();

  private async redeem(params: Record<string, unknown>) {
    const plan = this.cached?.usage.plans.find(p => p.provider === params.provider);
    const key = plan?.accountKey;
    const count = plan?.resetCredits?.count;
    if (!key || params.accountKey !== key || !count || count !== params.count || plan.error) {
      throw new Error("Refresh limits to confirm your Codex account and reset balance.");
    }
    const profile = agentSpec(readConfig(this.paths),plan.provider);
    if (profile.chat !== "codex" || (!profile.home && plan.provider !== "codex")) throw new Error("Codex profile unavailable.");
    if (this.redeeming.has(key)) throw new Error("A reset is already in progress.");
    this.redeeming.add(key);
    const pending = "usage-reset:" + key;
    try {
      // Preserve the key across timeouts and daemon restarts. Never retry a spend automatically.
      const id = this.catalog.kv(pending) ?? crypto.randomUUID();
      this.catalog.setKv(pending,id);
      const outcome = await redeemCodex(profile.home ?? null,key,count,id);
      this.catalog.delKv(pending);
      await this.poll?.catch(() => {});
      this.cached = null;
      const fresh = await this.get(true,false).catch(() => null);
      const next = fresh?.plans.find(p => p.provider === plan.provider && p.accountKey === key);
      const refreshed = !!next && !next.error && (outcome !== "reset" || (next.resetCredits?.count ?? Infinity) < count);
      return {outcome,refreshed};
    } finally {
      this.redeeming.delete(key);
    }
  }

  supports(method: string): boolean {
    return method === "usage.redeem" || method === "usage.get" || method === "usage.history" || method === "usage.spend";
  }

  async handle(method: string, params: Record<string, unknown>): Promise<unknown> {
    if (method === "usage.redeem") return this.redeem(params);
    if (method === "usage.get") return this.get(params.refresh === true, params.cachedOnly === true);
    if (method === "usage.history") return this.history(Number(params.since ?? 0), Number(params.points ?? 240));
    if (method === "usage.spend") return this.spend(Number(params.since ?? 0), params.bySession === true);
    throw new Error(`Unknown usage method: ${method}`);
  }

  addSpend(
    sessionId: string,
    agent: string,
    model: string,
    usage: { input: number; output: number; cacheRead: number; cacheWrite: number; cost: number | null },
  ): void {
    this.db
      .prepare(
        "insert into spend (at, session_id, agent, model, input, output, cache_read, cache_write, cost) values (?, ?, ?, ?, ?, ?, ?, ?, ?)",
      )
      .run(Date.now(), sessionId, agent, model, usage.input, usage.output, usage.cacheRead, usage.cacheWrite, usage.cost);
  }

  spend(since: number, bySession: boolean) {
    const rows = this.db
      .prepare(
        `select agent, model, (at / 3600000) * 3600000 as hour, count(*) as turns,
                sum(input) as input, sum(output) as output, sum(cache_read) as cache_read,
                sum(cache_write) as cache_write, sum(cost) as cost,
                count(*) - count(cost) as unpriced,
                case when ? then session_id end as session_id
         from spend where at >= ? group by agent, model, hour, case when ? then session_id end order by hour`,
      )
      .all(bySession ? 1 : 0, since, bySession ? 1 : 0) as Record<string, unknown>[];
    return rows.map((row) => ({
      ...(bySession && row.session_id ? { sessionId: String(row.session_id) } : {}),
      unpriced: Number(row.unpriced ?? 0),
      agent: String(row.agent),
      model: String(row.model),
      hour: Number(row.hour),
      turns: Number(row.turns),
      input: Number(row.input),
      output: Number(row.output),
      cacheRead: Number(row.cache_read),
      cacheWrite: Number(row.cache_write),
      cost: row.cost == null ? null : Number(row.cost),
    }));
  }

  updateLimits(provider: string, windows: UsageWindow[]): void {
    if (!windows.length) return;
    const at = now();
    for (const window of windows) this.live.set(`${provider}\0${window.label}`, { window, at });
    this.emit("usage.changed", this.cachedUsage());
  }

  cachedUsage(): Usage {
    if (this.cached && now() - this.cached.at < CACHE_TTL) {
      const usage = structuredClone(this.cached.usage);
      this.overlay(usage, now());
      return usage;
    }
    const usage: Usage = { plans: [], machine: this.machineSample() };
    this.overlay(usage, now());
    return usage;
  }

  async get(refresh: boolean, cachedOnly: boolean): Promise<Usage> {
    if (cachedOnly) return this.cachedUsage();
    if (this.poll) return this.poll;
    this.poll = this.pollUsage(refresh).finally(() => {
      this.poll = null;
    });
    return this.poll;
  }

  history(since: number, points: number): Sample[] {
    const count = Math.min(2000, Math.max(10, Number.isFinite(points) ? points : 240));
    const bucket = Math.max(60_000, (now() - since) / count);
    const grouped = new Map<number, Sample[]>();
    const stored = this.db
      .prepare(
        "select at, cpu, mem_used, mem_total, gpu, gpu_mem, gpu_mem_total, power, gpu_power from samples where at >= ? order by at",
      )
      .all(since) as {
      at: number;
      cpu: number;
      mem_used: number;
      mem_total: number;
      gpu: number | null;
      gpu_mem: number | null;
      gpu_mem_total: number | null;
      power: number | null;
      gpu_power: number | null;
    }[];
    const samples = stored.length
      ? stored.map((row) => ({
          at: row.at,
          cpu: row.cpu,
          memUsed: row.mem_used,
          memTotal: row.mem_total,
          gpu: row.gpu,
          gpuMem: row.gpu_mem,
          gpuMemTotal: row.gpu_mem_total,
          power: row.power,
          gpuPower: row.gpu_power,
        }))
      : this.samples;
    for (const sample of samples) {
      if (sample.at < since) continue;
      const key = Math.floor(sample.at / bucket);
      const list = grouped.get(key) ?? [];
      list.push(sample);
      grouped.set(key, list);
    }
    return [...grouped.values()].map((list) => {
      const avg = (pick: (sample: Sample) => number | null) => {
        const values = list.map(pick).filter((value): value is number => value != null);
        return values.length ? values.reduce((sum, value) => sum + value, 0) / values.length : null;
      };
      return {
        at: list[0]!.at,
        cpu: avg((sample) => sample.cpu) ?? 0,
        memUsed: avg((sample) => sample.memUsed) ?? 0,
        memTotal: list[0]!.memTotal,
        gpu: avg((sample) => sample.gpu),
        gpuMem: avg((sample) => sample.gpuMem),
        gpuMemTotal: avg((sample) => sample.gpuMemTotal),
        power: avg((sample) => sample.power),
        gpuPower: avg((sample) => sample.gpuPower),
      };
    });
  }

  private machineSample(): MachineStats {
    const live = this.catalog.allSessions().filter((session) => !session.archived && session.status !== "exited");
    const agents = live.filter((session) => session.kind === "agent").length;
    const name = tableString(readConfig(this.paths), "daemon", "name") ?? hostname();
    return machine(name, agents, live.length);
  }

  private overlay(usage: Usage, at: number): void {
    for (const [key, entry] of this.live) {
      if (at - entry.at >= LIVE_TTL) {
        this.live.delete(key);
        continue;
      }
      if (entry.window.resetsAt != null && entry.window.resetsAt <= at) {
        this.live.delete(key);
        continue;
      }
      const [provider, label] = key.split("\0");
      let plan = usage.plans.find((item) => item.provider === provider);
      if (!plan) {
        plan = {
          provider: provider!,
          label: provider!,
          source: "Last CLI update",
          windows: [],
          error: null,
          fetchedAt: entry.at,
        };
        usage.plans.push(plan);
      }
      const existing = plan.windows.find((window) => window.label === label);
      if (existing) Object.assign(existing, entry.window);
      else plan.windows.push(entry.window);
      plan.error = null;
      plan.source = "Last CLI update";
      plan.fetchedAt = Math.max(plan.fetchedAt, entry.at);
    }
  }

  private async pollUsage(refresh: boolean): Promise<Usage> {
    const machineStats = this.machineSample();
    if (!refresh && this.cached && now() - this.cached.at < CACHE_TTL) {
      const usage = structuredClone(this.cached.usage);
      usage.machine = machineStats;
      this.overlay(usage, now());
      return usage;
    }
    const started = now();
    const found = await plans(agentHomes(readConfig(this.paths)));
    const usage: Usage = { plans: found, machine: machineStats };
    for (const [key, entry] of this.live) {
      const [provider, label] = key.split("\0");
      if (
        entry.at < started &&
        usage.plans.some((plan) => plan.provider === provider && plan.windows.some((window) => window.label === label))
      ) {
        this.live.delete(key);
      }
    }
    this.cached = { usage: structuredClone(usage), at: now() };
    this.overlay(usage, now());
    this.emit("usage.changed", usage);
    return usage;
  }
}
