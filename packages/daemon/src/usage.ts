import { execFile } from "node:child_process";
import { readFileSync, readdirSync, statSync } from "node:fs";
import { cpus, freemem, homedir, loadavg, platform, totalmem, uptime } from "node:os";
import { join } from "node:path";
import type { MachineStats, PlanUsage, UsageWindow } from "@saturn/protocol";

type Json = Record<string, unknown>;

interface Probe {
  source: string;
  windows: (signal: AbortSignal) => Promise<UsageWindow[]>;
}

interface Provider {
  id: string;
  label: string;
  probe: () => Promise<Probe | null>;
}

const HOUR = 3600_000;
const WEEK = 7 * 24 * HOUR;

function obj(v: unknown): Json {
  return v && typeof v === "object" && !Array.isArray(v) ? (v as Json) : {};
}

function arr(v: unknown): unknown[] {
  return Array.isArray(v) ? v : [];
}

function str(v: unknown): string | null {
  return typeof v === "string" && v.trim() ? v.trim() : null;
}

function num(v: unknown): number | null {
  return typeof v === "number" && Number.isFinite(v) ? v : null;
}

function time(v: unknown): number | null {
  if (typeof v === "number" && v > 0) return v;
  if (typeof v !== "string" || !v.trim()) return null;
  const n = /^\d+$/.test(v) ? Number(v) : Date.parse(v);
  return Number.isNaN(n) || n <= 0 ? null : n;
}

function clamp(n: number): number {
  return Math.max(0, Math.min(100, n));
}

function home(env: string, fallback: string): string {
  return process.env[env] || join(homedir(), fallback);
}

function tilde(path: string): string {
  return path.startsWith(homedir()) ? "~" + path.slice(homedir().length) : path;
}

function readText(path: string): string | null {
  try {
    return readFileSync(path, "utf8");
  } catch {
    return null;
  }
}

function secret(attrs: string[]): Promise<string | null> {
  return new Promise((done) => {
    execFile("secret-tool", ["lookup", ...attrs], { timeout: 5000 }, (err, stdout) => done(err ? null : str(stdout)));
  });
}

async function send(url: string, signal: AbortSignal, headers: Record<string, string>, body?: Json): Promise<Response> {
  return fetch(url, {
    method: body ? "POST" : "GET",
    headers: { "User-Agent": "saturn", ...(body ? { "Content-Type": "application/json" } : {}), ...headers },
    body: body ? JSON.stringify(body) : undefined,
    signal,
  });
}

async function json(res: Response, denied: string): Promise<Json> {
  if (res.status === 401 || res.status === 403) throw new Error(denied);
  if (!res.ok) throw new Error(`usage request failed (HTTP ${res.status})`);
  return obj(await res.json());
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
  if (used === null || out.some((w) => w.label === label)) return;
  out.push({ label, used: clamp(used), resetsAt });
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
    push(out, label, num(w.utilization), time(w.resets_at));
  }
  for (const l of arr(v.limits).map(obj)) {
    const model = str(obj(obj(l.scope).model).display_name);
    if (l.kind !== "weekly_scoped" || !model) continue;
    push(out, `week ${model.toLowerCase()}`, num(l.percent), time(l.resets_at));
  }
  return out;
}

export function codexWindows(v: Json): UsageWindow[] {
  const rl = obj(v.rate_limit);
  const out: UsageWindow[] = [];
  for (const key of ["primary_window", "secondary_window"]) {
    const w = obj(rl[key]);
    const secs = num(w.limit_window_seconds);
    if (secs === null) continue;
    const reset = num(w.reset_at);
    push(out, spanLabel(secs), num(w.used_percent), reset === null ? null : reset * 1000);
  }
  return out;
}

const AGY_SPANS: Record<string, [string, number]> = { "5h": ["5h", 5 * HOUR], weekly: ["week", WEEK] };

function agyFamily(id: string, group: string | null): string {
  if (id.startsWith("gemini-argon-")) return group ?? "Gemini Argon";
  if (id.startsWith("gemini-carbon-")) return group ?? "Gemini Carbon";
  if (id.startsWith("gemini-")) return "Gemini";
  if (id.startsWith("3p-")) return "Claude & GPT";
  return group ?? id;
}

export function antigravityWindows(v: Json, requestedAt: number): UsageWindow[] {
  const groups = arr(v.groups).map(obj);
  const list = groups.some((g) => arr(g.buckets).length) ? groups : [{ buckets: v.buckets }];
  const out: UsageWindow[] = [];
  for (const g of list) {
    for (const b of arr(g.buckets).map(obj)) {
      const id = str(b.bucketId);
      const left = num(b.remainingFraction);
      if (!id || left === null || b.disabled === true) continue;
      const span = AGY_SPANS[str(b.window) ?? ""];
      let reset = time(b.resetTime);
      // An untouched rolling window reports "now + span" as its reset; that is not a real deadline.
      if (span && left === 1 && b.description === undefined && reset !== null && Math.abs(reset - requestedAt - span[1]) <= 60_000) reset = null;
      const kind = span ? span[0] : (str(b.displayName) ?? "quota");
      push(out, `${kind} ${agyFamily(id, str(g.displayName))}`, (1 - Math.max(0, Math.min(1, left))) * 100, reset);
    }
  }
  return out;
}

export function agyToken(raw: string): { access: string; expiry: number | null } | null {
  let v: Json;
  try {
    v = obj(JSON.parse(raw));
  } catch {
    return null;
  }
  const t = obj(v.token);
  const access = str(t.access_token);
  return access ? { access, expiry: time(t.expiry) } : null;
}

export function decodeGoKeyring(s: string): string {
  if (s.startsWith("go-keyring-base64:")) return Buffer.from(s.slice(18), "base64").toString("utf8");
  if (s.startsWith("go-keyring-encoded:")) return Buffer.from(s.slice(19), "hex").toString("utf8");
  return s;
}

const GROK_KEYS = ["https://auth.x.ai::b1a00492-073a-47ea-816f-4c329264a828", "https://accounts.x.ai/sign-in"];

export function grokToken(v: Json): string | null {
  for (const k of GROK_KEYS) {
    const c = obj(v[k]);
    if (Object.keys(c).length === 0) continue;
    return c.auth_mode === "api_key" ? null : str(c.key);
  }
  return null;
}

export function grokWindows(v: Json): UsageWindow[] {
  const c = obj(v.config);
  const period = obj(c.currentPeriod);
  const type = (str(period.type) ?? "").replace(/^USAGE_PERIOD_TYPE_/, "");
  const label = type === "WEEKLY" ? "week" : type === "MONTHLY" ? "month" : "credits";
  const start = time(period.start);
  const end = time(period.end);
  let used = num(c.creditUsagePercent);
  // A fresh period omits the percentage instead of sending 0.
  if (used === null && label !== "credits" && start !== null && end !== null && start < end) used = 0;
  const out: UsageWindow[] = [];
  push(out, label, used, end);
  return out;
}

const CURSOR_KEYS: [string, string][] = [
  ["totalPercentUsed", "month"],
  ["autoPercentUsed", "month cursor models"],
  ["apiPercentUsed", "month other models"],
];

export function cursorWindows(v: Json): UsageWindow[] {
  const plan = obj(v.planUsage);
  const out: UsageWindow[] = [];
  for (const [key, label] of CURSOR_KEYS) push(out, label, num(plan[key]), time(v.billingCycleEnd));
  return out;
}

export function opencodeWindows(v: Json): UsageWindow[] {
  const u = obj(v.usage);
  const out: UsageWindow[] = [];
  for (const [key, label] of [
    ["rolling", "5h"],
    ["weekly", "week"],
    ["monthly", "month"],
  ]) {
    const w = obj(u[key]);
    push(out, label, num(w.percent), time(w.resetsAt));
  }
  return out;
}

export function mistralWindows(v: Json): UsageWindow[] {
  const out: UsageWindow[] = [];
  for (const [key, label] of [
    ["vibe_budget", "month"],
    ["api_budget", "month API"],
  ]) {
    const b = obj(v[key]);
    push(out, label, num(b.usage_percentage), time(b.reset_at));
  }
  return out;
}

export function envValue(raw: string, key: string): string | null {
  for (const line of raw.split("\n")) {
    const m = /^\s*(?:export\s+)?(\w+)\s*=\s*(.*?)\s*$/.exec(line);
    if (m && m[1] === key) return str(m[2].replace(/^(['"])(.*)\1$/, "$2"));
  }
  return null;
}

async function claude(): Promise<Probe | null> {
  const file = join(home("CLAUDE_CONFIG_DIR", ".claude"), ".credentials.json");
  const raw = readText(file);
  if (raw === null) return null;
  const creds = obj(obj(JSON.parse(raw)).claudeAiOauth);
  const token = str(creds.accessToken);
  if (!token) return null;
  return {
    source: tilde(file),
    windows: async (signal) => {
      if (typeof creds.expiresAt === "number" && creds.expiresAt < Date.now()) throw new Error(expired("claude"));
      const headers = { Authorization: `Bearer ${token}`, "anthropic-beta": "oauth-2025-04-20" };
      return claudeWindows(await json(await send("https://api.anthropic.com/api/oauth/usage", signal, headers), expired("claude")));
    },
  };
}

async function codex(): Promise<Probe | null> {
  const file = join(home("CODEX_HOME", ".codex"), "auth.json");
  const raw = readText(file);
  if (raw === null) return null;
  const tokens = obj(obj(JSON.parse(raw)).tokens);
  const token = str(tokens.access_token);
  if (!token) return null;
  return {
    source: tilde(file),
    windows: async (signal) => {
      const headers: Record<string, string> = { Authorization: `Bearer ${token}` };
      const account = str(tokens.account_id);
      if (account) headers["chatgpt-account-id"] = account;
      return codexWindows(await json(await send("https://chatgpt.com/backend-api/wham/usage", signal, headers), expired("codex")));
    },
  };
}

interface AgyLogin {
  source: string;
  raw: string;
  project: string | null;
}

// T3 Code runs agy with file storage in a private profile per provider instance; use the newest one.
function t3AgyLogin(): AgyLogin | null {
  const root = join(home("T3CODE_HOME", ".t3"), "userdata", "providers", "antigravity");
  let best: (AgyLogin & { at: number }) | null = null;
  let dirs: string[];
  try {
    dirs = readdirSync(root);
  } catch {
    return null;
  }
  for (const d of dirs) {
    const dir = join(root, d, "antigravity-acp");
    const file = join(dir, "antigravity-oauth-token");
    const raw = readText(file);
    if (raw === null) continue;
    const at = statSync(file).mtimeMs;
    if (best && best.at >= at) continue;
    const acp = readText(join(dir, "acp_token.json"));
    let project: string | null = null;
    try {
      project = acp ? str(obj(JSON.parse(acp)).project_id) : null;
    } catch {}
    best = { source: tilde(join(root, `${d.slice(0, 8)}…`, "antigravity-acp", "antigravity-oauth-token")), raw, project, at };
  }
  return best;
}

// Google's quota service identifies clients by user agent, so send the one agy itself uses.
const AGY_UA = `antigravity/hub/2.24.0 (aidev_client; os_type=${platform() === "darwin" ? "darwin" : "linux"}; arch=${process.arch}; cl=963137146)`;
const AGY_ENDPOINTS = ["https://daily-cloudcode-pa.googleapis.com", "https://cloudcode-pa.googleapis.com"];

async function antigravity(): Promise<Probe | null> {
  const stored = await secret(["service", "gemini", "username", "antigravity"]);
  const login: AgyLogin | null = stored ? { source: "keyring gemini/antigravity", raw: decodeGoKeyring(stored), project: null } : t3AgyLogin();
  if (!login) return null;
  return {
    source: login.source,
    windows: async (signal) => {
      const token = agyToken(login.raw);
      if (!token) throw new Error("Antigravity sign-in is unreadable: start agy once to sign in again");
      if (token.expiry !== null && token.expiry < Date.now() + 60_000) throw new Error(expired("agy"));
      const headers = { Authorization: `Bearer ${token.access}`, "User-Agent": AGY_UA };
      const body = login.project ? { project: login.project } : {};
      const results = await Promise.allSettled(
        AGY_ENDPOINTS.map(async (ep) => {
          const at = Date.now();
          return antigravityWindows(await json(await send(`${ep}/v1internal:retrieveUserQuotaSummary`, signal, headers, body), expired("agy")), at);
        }),
      );
      const hit = results.find((r) => r.status === "fulfilled" && r.value.length);
      if (hit?.status === "fulfilled") return hit.value;
      const fail = results.find((r) => r.status === "rejected");
      if (fail?.status === "rejected") throw fail.reason;
      throw new Error("Antigravity returned no quota information");
    },
  };
}

async function grok(): Promise<Probe | null> {
  if (process.env.XAI_API_KEY) return null;
  const file = join(home("GROK_HOME", ".grok"), "auth.json");
  const raw = process.env.GROK_AUTH || readText(file);
  if (!raw) return null;
  const token = grokToken(obj(JSON.parse(raw)));
  if (!token) return null;
  return {
    source: process.env.GROK_AUTH ? "GROK_AUTH" : tilde(file),
    windows: async (signal) => {
      const res = await send("https://cli-chat-proxy.grok.com/v1/billing?format=credits", signal, { Authorization: `Bearer ${token}` });
      if (res.status === 403 && (await res.clone().text()).includes("WKE=privacy-mode:")) {
        throw new Error("switch your xAI account to Privacy Mode to show Grok usage");
      }
      return grokWindows(await json(res, expired("grok")));
    },
  };
}

const CURSOR_API = "https://api2.cursor.sh";

async function cursor(): Promise<Probe | null> {
  const token = str(process.env.CURSOR_AUTH_TOKEN);
  const key = str(process.env.CURSOR_API_KEY);
  if (!token && !key) return null;
  const endpoint = (str(process.env.CURSOR_API_ENDPOINT) ?? CURSOR_API).replace(/\/$/, "");
  return {
    source: token ? "CURSOR_AUTH_TOKEN" : "CURSOR_API_KEY",
    windows: async (signal) => {
      let access = token;
      if (!access) {
        if (endpoint !== CURSOR_API) throw new Error("Cursor usage with an API key needs the default Cursor endpoint");
        const ex = await json(await send(`${CURSOR_API}/auth/exchange_user_api_key`, signal, { Authorization: `Bearer ${key}` }, {}), "CURSOR_API_KEY was rejected");
        access = str(ex.accessToken);
        if (!access) throw new Error("Cursor did not return an access token for CURSOR_API_KEY");
      }
      const headers = { Authorization: `Bearer ${access}`, "connect-protocol-version": "1", "x-cursor-client-type": "cli" };
      const v = await json(await send(`${endpoint}/aiserver.v1.DashboardService/GetCurrentPeriodUsage`, signal, headers, {}), expired("cursor-agent"));
      return cursorWindows(v);
    },
  };
}

async function opencode(): Promise<Probe | null> {
  const file = join(process.env.XDG_DATA_HOME || join(homedir(), ".local", "share"), "opencode", "auth.json");
  const raw = readText(file);
  const go = raw ? obj(obj(JSON.parse(raw))["opencode-go"]) : {};
  const fromFile = go.type === "api" ? str(go.key) : null;
  const key = fromFile ?? str(process.env.OPENCODE_API_KEY);
  if (!key) return null;
  return {
    source: fromFile ? tilde(file) : "OPENCODE_API_KEY",
    windows: async (signal) => {
      const res = await send("https://opencode.ai/zen/go/v1/usage", signal, { Authorization: `Bearer ${key}` });
      return opencodeWindows(await json(res, "OpenCode Go rejected the key: run opencode auth login"));
    },
  };
}

async function vibeKey(): Promise<{ key: string; source: string } | null> {
  const env = str(process.env.MISTRAL_API_KEY);
  if (env) return { key: env, source: "MISTRAL_API_KEY" };
  const file = join(home("VIBE_HOME", ".vibe"), ".env");
  const fromFile = envValue(readText(file) ?? "", "MISTRAL_API_KEY");
  if (fromFile) return { key: fromFile, source: tilde(file) };
  // vibe --setup (and T3 Code's bundled vibe-acp) store the key with Python keyring.
  const stored = await secret(["service", "ai.mistral.vibe", "username", "MISTRAL_API_KEY"]);
  return stored ? { key: stored, source: "keyring ai.mistral.vibe" } : null;
}

async function vibe(): Promise<Probe | null> {
  const found = await vibeKey();
  if (!found) return null;
  return {
    source: found.source,
    windows: async (signal) => {
      const res = await send("https://api.mistral.ai/v1/billing/budget", signal, { Authorization: `Bearer ${found.key}` });
      if (res.status === 403) throw new Error("this Mistral key may not read usage (needs see_org_inference_usage)");
      return mistralWindows(await json(res, "Mistral rejected the API key: run vibe --setup"));
    },
  };
}

const PROVIDERS: Provider[] = [
  { id: "claude", label: "Claude", probe: claude },
  { id: "codex", label: "Codex", probe: codex },
  { id: "antigravity", label: "Antigravity", probe: antigravity },
  { id: "vibe", label: "Mistral Vibe", probe: vibe },
  { id: "cursor", label: "Cursor", probe: cursor },
  { id: "grok", label: "Grok", probe: grok },
  { id: "opencode", label: "OpenCode Go", probe: opencode },
];

async function plan(p: Provider): Promise<PlanUsage | null> {
  const base = { provider: p.id, label: p.label };
  let probe: Probe | null;
  try {
    probe = await p.probe();
  } catch (e) {
    return { ...base, source: "", windows: [], error: `unreadable credentials: ${(e as Error).message}`, fetchedAt: Date.now() };
  }
  if (!probe) return null;
  try {
    const windows = await probe.windows(AbortSignal.timeout(10_000));
    return { ...base, source: probe.source, windows, error: null, fetchedAt: Date.now() };
  } catch (e) {
    const err = e as Error;
    const msg = err.name === "TimeoutError" ? "usage request timed out" : err.message;
    return { ...base, source: probe.source, windows: [], error: msg, fetchedAt: Date.now() };
  }
}

export async function plans(): Promise<PlanUsage[]> {
  const all = await Promise.all(PROVIDERS.map(plan));
  return all.filter((p): p is PlanUsage => p !== null);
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
