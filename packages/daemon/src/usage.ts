import { readFileSync } from "node:fs";
import { cpus, freemem, homedir, loadavg, platform, totalmem, uptime } from "node:os";
import { join } from "node:path";
import type { MachineStats, PlanUsage, UsageWindow } from "@saturn/protocol";

type Json = Record<string, unknown>;

function obj(v: unknown): Json {
  return v && typeof v === "object" ? (v as Json) : {};
}

function home(env: string, fallback: string): string {
  return process.env[env] ?? join(homedir(), fallback);
}

async function getJson(url: string, headers: Record<string, string>, cli: string): Promise<Json> {
  const res = await fetch(url, { headers: { "User-Agent": "saturn", ...headers }, signal: AbortSignal.timeout(10_000) });
  if (res.status === 401 || res.status === 403) throw new Error(`login expired: start ${cli} once to refresh it`);
  if (!res.ok) throw new Error(`usage request failed (HTTP ${res.status})`);
  return obj(await res.json());
}

export function spanLabel(secs: number): string {
  if (secs >= 6 * 86400) return "week";
  if (secs >= 86400) return `${Math.floor(secs / 86400)}d`;
  return `${Math.floor((secs + 1800) / 3600)}h`;
}

export function claudeWindows(v: Json): UsageWindow[] {
  const keys: [string, string][] = [
    ["5h", "five_hour"],
    ["week", "seven_day"],
    ["week opus", "seven_day_opus"],
    ["week sonnet", "seven_day_sonnet"],
  ];
  const out: UsageWindow[] = [];
  for (const [label, key] of keys) {
    const w = obj(v[key]);
    if (typeof w.utilization !== "number") continue;
    const t = typeof w.resets_at === "string" ? Date.parse(w.resets_at) : NaN;
    out.push({ label, used: w.utilization, resetsAt: Number.isNaN(t) ? null : t });
  }
  return out;
}

export function codexWindows(v: Json): UsageWindow[] {
  const rl = obj(v.rate_limit);
  const out: UsageWindow[] = [];
  for (const key of ["primary_window", "secondary_window"]) {
    const w = obj(rl[key]);
    if (typeof w.used_percent !== "number" || typeof w.limit_window_seconds !== "number") continue;
    out.push({
      label: spanLabel(w.limit_window_seconds),
      used: w.used_percent,
      resetsAt: typeof w.reset_at === "number" ? w.reset_at * 1000 : null,
    });
  }
  return out;
}

async function claude(): Promise<UsageWindow[]> {
  let raw: string;
  try {
    raw = readFileSync(join(home("CLAUDE_CONFIG_DIR", ".claude"), ".credentials.json"), "utf8");
  } catch {
    throw new Error("Claude Code is not logged in");
  }
  const creds = obj(obj(JSON.parse(raw)).claudeAiOauth);
  if (typeof creds.expiresAt === "number" && creds.expiresAt < Date.now()) {
    throw new Error("login expired: start claude once to refresh it");
  }
  if (typeof creds.accessToken !== "string") throw new Error("Claude Code is not logged in with a subscription");
  const v = await getJson(
    "https://api.anthropic.com/api/oauth/usage",
    { Authorization: `Bearer ${creds.accessToken}`, "anthropic-beta": "oauth-2025-04-20" },
    "claude",
  );
  return claudeWindows(v);
}

async function codex(): Promise<UsageWindow[]> {
  let raw: string;
  try {
    raw = readFileSync(join(home("CODEX_HOME", ".codex"), "auth.json"), "utf8");
  } catch {
    throw new Error("Codex is not logged in");
  }
  const tokens = obj(obj(JSON.parse(raw)).tokens);
  if (typeof tokens.access_token !== "string") throw new Error("Codex is not logged in with ChatGPT");
  const headers: Record<string, string> = { Authorization: `Bearer ${tokens.access_token}` };
  if (typeof tokens.account_id === "string") headers["chatgpt-account-id"] = tokens.account_id;
  return codexWindows(await getJson("https://chatgpt.com/backend-api/wham/usage", headers, "codex"));
}

export async function plans(): Promise<PlanUsage[]> {
  const providers = [
    ["claude", claude],
    ["codex", codex],
  ] as const;
  return Promise.all(
    providers.map(async ([provider, fn]): Promise<PlanUsage> => {
      try {
        return { provider, windows: await fn(), error: null, fetchedAt: Date.now() };
      } catch (e) {
        return { provider, windows: [], error: (e as Error).message, fetchedAt: Date.now() };
      }
    }),
  );
}

let lastCpu = cpuTimes();

function cpuTimes(): { idle: number; total: number } {
  let idle = 0;
  let total = 0;
  for (const c of cpus()) {
    idle += c.times.idle;
    total += c.times.user + c.times.nice + c.times.sys + c.times.idle + c.times.irq;
  }
  return { idle, total };
}

function memAvailable(): number {
  try {
    const m = /MemAvailable:\s+(\d+) kB/.exec(readFileSync("/proc/meminfo", "utf8"));
    if (m) return Number(m[1]) * 1024;
  } catch {}
  return freemem();
}

export function machine(name: string, agents: number, sessions: number): MachineStats {
  const now = cpuTimes();
  const dt = now.total - lastCpu.total;
  const cpu = dt > 0 ? 1 - (now.idle - lastCpu.idle) / dt : 0;
  lastCpu = now;
  const [a, b, c] = loadavg();
  return {
    name,
    platform: platform(),
    cpu: Math.round(cpu * 1000) / 10,
    memUsed: totalmem() - memAvailable(),
    memTotal: totalmem(),
    load: [a, b, c],
    agents,
    sessions,
    uptime: uptime(),
  };
}
