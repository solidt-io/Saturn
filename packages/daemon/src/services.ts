import { execFile } from "node:child_process";
import { existsSync } from "node:fs";
import { isAbsolute, resolve } from "node:path";
import { groupLogs } from "@saturn/protocol";
import type { RepoConfig, ServiceAction, ServiceInfo, ServiceState } from "@saturn/protocol";

export const PORT_STEP = 100;
const STATES: ServiceState[] = ["running", "restarting", "paused", "exited", "created", "dead"];

export interface ComposeTarget {
  cwd: string;
  files: string[];
  project: string;
  env: Record<string, string>;
}

/** Compose only merges the .override file on its own when no -f is given, and Saturn always passes -f. */
export function composeFiles(cwd: string, cfg: RepoConfig): string[] {
  if (!cfg.services.compose) return [];
  const file = isAbsolute(cfg.services.compose) ? cfg.services.compose : resolve(cwd, cfg.services.compose);
  const override = file.replace(/(\.ya?ml)$/, ".override$1");
  return override !== file && existsSync(override) ? [file, override] : [file];
}

function part(s: string): string {
  return s
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, "-")
    .replace(/^-+|-+$/g, "");
}

export function composeProject(project: string, branch: string | null, slot: number): string {
  const b = part(branch ?? "") || (slot ? `slot${slot}` : "main");
  return ["saturn", part(project) || "project", b].join("-").slice(0, 63).replace(/-+$/, "");
}

export function portEnv(ports: Record<string, number>, slot: number): Record<string, string> {
  const env: Record<string, string> = { SATURN_SLOT: String(slot) };
  for (const [name, base] of Object.entries(ports)) env[name] = String(base + slot * PORT_STEP);
  return env;
}

export function actionArgs(action: ServiceAction, service?: string): string[] {
  const svc = service ? [service] : [];
  switch (action) {
    case "up":
      return ["up", "-d", ...svc];
    case "build":
      return ["up", "-d", "--build", ...svc];
    case "down":
      return service ? ["rm", "-s", "-f", service] : ["down"];
    default:
      return [action, ...svc];
  }
}

export function composeArgs(t: ComposeTarget, args: string[]): string[] {
  return ["compose", "-p", t.project, ...t.files.flatMap((f) => ["-f", f]), ...args];
}

export function compose(t: ComposeTarget, args: string[], timeout = 30_000): Promise<string> {
  return new Promise((done, fail) => {
    execFile("docker", composeArgs(t, args), { cwd: t.cwd, env: { ...process.env, ...t.env }, timeout, maxBuffer: 64 * 1024 * 1024 }, (err, stdout, stderr) => {
      if (!err) return done(stdout);
      const code = (err as NodeJS.ErrnoException).code;
      if (code === "ENOENT") return fail(new Error("docker is not installed or not on PATH"));
      const lines = String(stderr).trim().split("\n").filter(Boolean);
      fail(new Error((lines.find((l) => /error|cannot|denied|not found|invalid/i.test(l)) ?? lines.pop() ?? err.message).trim().slice(0, 400)));
    });
  });
}

type J = Record<string, unknown>;

function rows(out: string): J[] {
  const text = out.trim();
  if (!text) return [];
  if (text.startsWith("[")) {
    try {
      return (JSON.parse(text) as unknown[]).filter((x): x is J => !!x && typeof x === "object");
    } catch {
      return [];
    }
  }
  const list: J[] = [];
  for (const line of text.split("\n")) {
    try {
      const v = JSON.parse(line) as unknown;
      if (v && typeof v === "object") list.push(v as J);
    } catch {}
  }
  return list;
}

export interface PsRow {
  container: string;
  info: ServiceInfo;
}

export function parsePs(out: string): PsRow[] {
  return rows(out)
    .filter((r) => typeof r.Service === "string")
    .map((r) => {
      const state = String(r.State ?? "").toLowerCase();
      const ports = new Set<string>();
      for (const p of Array.isArray(r.Publishers) ? (r.Publishers as J[]) : []) {
        if (typeof p.PublishedPort === "number" && p.PublishedPort > 0) ports.add(`:${p.PublishedPort}`);
      }
      return {
        container: String(r.Name ?? r.Names ?? ""),
        info: {
          name: String(r.Service),
          state: (STATES as string[]).includes(state) ? (state as ServiceState) : "exited",
          status: String(r.Status ?? ""),
          health: typeof r.Health === "string" && r.Health ? r.Health : null,
          image: typeof r.Image === "string" ? r.Image : null,
          ports: [...ports],
          cpu: null,
          mem: null,
          errors: 0,
        },
      };
    });
}

const UNITS: Record<string, number> = { b: 1, kb: 1e3, mb: 1e6, gb: 1e9, kib: 1024, mib: 1024 ** 2, gib: 1024 ** 3, tib: 1024 ** 4 };

export function bytes(text: string): number | null {
  const m = /^\s*([\d.]+)\s*([a-z]+)/i.exec(text);
  if (!m) return null;
  const unit = UNITS[m[2].toLowerCase()];
  return unit ? Math.round(Number(m[1]) * unit) : null;
}

export function parseStats(out: string): Map<string, { cpu: number | null; mem: number | null }> {
  const map = new Map<string, { cpu: number | null; mem: number | null }>();
  for (const r of rows(out)) {
    const cpu = Number.parseFloat(String(r.CPUPerc ?? ""));
    map.set(String(r.Name ?? ""), { cpu: Number.isFinite(cpu) ? cpu : null, mem: bytes(String(r.MemUsage ?? "")) });
  }
  return map;
}

export function errorCounts(out: string): Map<string, number> {
  const byService = new Map<string, string[]>();
  for (const line of out.split("\n")) {
    const m = /^(\S+?)(?:-\d+)?\s+\| (.*)$/.exec(line);
    if (!m) continue;
    const list = byService.get(m[1]) ?? [];
    list.push(m[2]);
    byService.set(m[1], list);
  }
  const counts = new Map<string, number>();
  for (const [svc, lines] of byService) counts.set(svc, groupLogs(lines).filter((e) => e.level === "error").length);
  return counts;
}

export function mergeServices(names: string[], ps: PsRow[], stats: Map<string, { cpu: number | null; mem: number | null }>, errors: Map<string, number>): ServiceInfo[] {
  const out: ServiceInfo[] = [];
  const all = [...names, ...ps.map((p) => p.info.name).filter((n) => !names.includes(n))];
  for (const name of all) {
    const row = ps.find((p) => p.info.name === name && p.info.state === "running") ?? ps.find((p) => p.info.name === name);
    const base: ServiceInfo = row?.info ?? { name, state: "missing", status: "not created", health: null, image: null, ports: [], cpu: null, mem: null, errors: 0 };
    const st = row ? stats.get(row.container) : undefined;
    out.push({ ...base, cpu: st?.cpu ?? null, mem: st?.mem ?? null, errors: errors.get(name) ?? 0 });
  }
  return out;
}

function shiftPort(v: string, by: number): string {
  return v.replace(/\d+/g, (n) => String(Number(n) + by));
}

/** Rendered with the main checkout's env, so ports written as 80:80 and as ${API_PORT:-3000} both end up moved by the same step and fixed container names stop clashing. */
export function slotOverride(config: string, slot: number): string | null {
  let doc: J;
  try {
    doc = JSON.parse(config) as J;
  } catch {
    return null;
  }
  const out: string[] = [];
  for (const [name, raw] of Object.entries((doc.services as J) ?? {})) {
    const svc = raw as J;
    const lines: string[] = [];
    if (typeof svc.container_name === "string") lines.push("    container_name: !reset null");
    const ports = Array.isArray(svc.ports) ? (svc.ports as J[]) : [];
    if (ports.some((p) => p.published !== undefined && p.published !== "")) {
      lines.push("    ports: !override");
      for (const p of ports) {
        const moved = p.published !== undefined && p.published !== "" ? { ...p, published: shiftPort(String(p.published), slot * PORT_STEP) } : p;
        lines.push(`      - ${JSON.stringify(moved)}`);
      }
    }
    if (lines.length) out.push(`  ${JSON.stringify(name)}:`, ...lines);
  }
  return out.length ? ["services:", ...out, ""].join("\n") : null;
}
