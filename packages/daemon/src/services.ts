import { execFileSync, spawn } from "node:child_process";
import { existsSync, mkdirSync, readdirSync, readFileSync, unlinkSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { groupLogs } from "@saturn/protocol";
import type {
  Project,
  ServiceAction,
  ServiceInfo,
  ServiceState,
  ServicesState,
  Session,
} from "@saturn/protocol";
import type { CatalogService } from "./catalog.ts";

export const PORT_STEP = 100;
export const DEFAULT_TIMEOUT = 30_000;
const MAX_BUFFER = 64 * 1024 * 1024;
const COMPOSE_FILES = ["compose.yaml", "compose.yml", "docker-compose.yml", "docker-compose.yaml"];
const COMPOSE_OTHER = /^(docker-)?compose\.[\w.-]+\.ya?ml$/;
const OVERRIDE = /\.override\./;
const YAML_EXT = /(\.ya?ml)$/;
const COMPOSE_PORT = /\$\{([A-Za-z_]\w*?PORT\w*):?-(\d{2,5})\}/gi;
const NON_ALNUM = /[^a-z0-9]+/g;
const EDGE_DASHES = /^-+|-+$/g;
const TRAILING_DASHES = /-+$/;
const ERRORISH = /error|cannot|denied|not found|invalid/i;
const BYTES = /^\s*([\d.]+)\s*([a-z]+)/i;
const PREFIXED = /^(\S+?)(?:-\d+)?\s+\| ([^\r\n]*)$/;
const DIGITS = /\d+/g;
const SAFE_ARG = /^[\w@%+=:,./-]+$/;

export type ComposeTarget = {
  cwd: string;
  files: string[];
  project: string;
  env: Record<string, string>;
};

export type Target = {
  target: ComposeTarget | null;
  slot: number;
  project: string;
  cwd: string;
  env: Record<string, string>;
};

export type Stat = { cpu: number | null; mem: number | null };

export type ServicesView = {
  busy?: string | null;
  error?: string | null;
  stateDir?: string;
};

function part(s: string): string {
  return s.toLowerCase().replace(NON_ALNUM, "-").replace(EDGE_DASHES, "");
}

export function composeProject(project: string, branch: string | null, slot: number): string {
  let b = part(branch ?? "");
  if (!b) b = slot !== 0 ? `slot${slot}` : "main";
  const p = part(project);
  const name = ["saturn", p || "project", b].join("-");
  return name.slice(0, 63).replace(TRAILING_DASHES, "");
}

export function portEnv(ports: Record<string, number>, slot: number): Record<string, string> {
  const env: Record<string, string> = { SATURN_SLOT: String(slot) };
  for (const [name, base] of Object.entries(ports)) {
    env[name] = String(base + slot * PORT_STEP);
  }
  return env;
}

export function detectCompose(root: string): string | null {
  for (const file of COMPOSE_FILES) {
    if (existsSync(join(root, file))) return file;
  }
  try {
    const other = readdirSync(root)
      .filter((f) => COMPOSE_OTHER.test(f) && !OVERRIDE.test(f))
      .sort()[0];
    return other ?? null;
  } catch {
    return null;
  }
}

export function composePorts(text: string): Record<string, number> {
  const out: Record<string, number> = {};
  for (const match of text.matchAll(COMPOSE_PORT)) {
    const n = Number(match[2]);
    if (n > 0 && n < 65536 && out[match[1]!] == null) out[match[1]!] = n;
  }
  return out;
}

function overrideFile(file: string): string {
  return file.replace(YAML_EXT, ".override$1");
}

export function composeFiles(cwd: string, compose: string | null): string[] {
  if (!compose) return [];
  const file = compose.startsWith("/") ? compose : resolve(join(cwd, compose));
  const over = overrideFile(file);
  return over !== file && existsSync(over) ? [file, over] : [file];
}

function tryGit(cwd: string, args: string[]): string | null {
  try {
    return execFileSync("git", args, { cwd, encoding: "utf8", stdio: ["ignore", "pipe", "ignore"] }).trim();
  } catch {
    return null;
  }
}

function isRepo(path: string): boolean {
  return tryGit(path, ["rev-parse", "--is-inside-work-tree"]) === "true";
}

function currentBranch(path: string): string | null {
  return tryGit(path, ["symbolic-ref", "--quiet", "--short", "HEAD"]);
}

export function slotFor(catalog: CatalogService, cwd: string, main: string | undefined): number {
  if (!main) return 0;
  if (resolve(cwd) === resolve(main)) return 0;
  const saved = catalog.kv(`slot:${cwd}`);
  if (saved != null) return Number(saved) || 0;
  const used = new Set<number>();
  for (const [key, value] of catalog.kvPrefix("slot:")) {
    const path = key.slice(5);
    if (existsSync(path)) used.add(Number(value) || 0);
    else catalog.delKv(key);
  }
  let n = 1;
  while (used.has(n)) n += 1;
  catalog.setKv(`slot:${cwd}`, String(n));
  return n;
}

export function slotEnv(catalog: CatalogService, session: Session): Record<string, string> {
  if (!existsSync(session.cwd)) return {};
  const ports = loadServices(session.cwd).ports;
  if (!Object.keys(ports).length) return {};
  let project: Project;
  try {
    project = catalog.project(session.projectId);
  } catch {
    return {};
  }
  const main = project.repos.find((repo) => repo.name === session.repo)?.path;
  return portEnv(ports, slotFor(catalog, session.cwd, main));
}

export function slotFile(stateDir: string, project: string): string {
  return join(stateDir, "compose", `${project}.yml`);
}

export function composeTarget(catalog: CatalogService, sessionId: string, stateDir?: string): Target {
  const session = catalog.session(sessionId);
  if (!existsSync(session.cwd)) throw new Error(`${session.cwd} no longer exists`);
  const project = catalog.project(session.projectId);
  const cfg = { services: loadServices(session.cwd) };
  const main = project.repos.find((repo) => repo.name === session.repo)?.path;
  const slot = slotFor(catalog, session.cwd, main);
  const branch = isRepo(session.cwd) ? currentBranch(session.cwd) : null;
  const name = project.repos.length > 1 ? `${project.name}-${session.repo}` : project.name;
  const composeName = composeProject(name, branch, slot);
  const env = portEnv(cfg.services.ports, slot);
  const files = composeFiles(session.cwd, cfg.services.compose);
  if (stateDir && files.length && slot > 0) {
    const moved = slotFile(stateDir, composeName);
    if (existsSync(moved)) files.push(moved);
  }
  const target = files.length ? { cwd: session.cwd, files, project: composeName, env } : null;
  return { target, slot, project: composeName, cwd: session.cwd, env };
}

export function actionArgs(action: ServiceAction, service?: string | null): string[] {
  const svc = service ? [service] : [];
  if (action === "up") return ["up", "-d", ...svc];
  if (action === "build") return ["up", "-d", "--build", ...svc];
  if (action === "down") return service ? ["rm", "-s", "-f", service] : ["down"];
  return [action, ...svc];
}

export function composeArgs(target: ComposeTarget, args: string[]): string[] {
  const out = ["compose", "-p", target.project];
  for (const file of target.files) out.push("-f", file);
  out.push(...args);
  return out;
}

function composeError(stderr: string, fallback: string): string {
  const lines = stderr
    .trim()
    .split("\n")
    .filter(Boolean);
  const line = lines.find((item) => ERRORISH.test(item)) ?? lines.at(-1) ?? fallback;
  return line.trim().slice(0, 400);
}

function collect(stream: NodeJS.ReadableStream | null): Promise<Buffer> {
  return new Promise((resolve) => {
    if (!stream) {
      resolve(Buffer.alloc(0));
      return;
    }
    const chunks: Buffer[] = [];
    let size = 0;
    stream.on("data", (chunk: Buffer | string) => {
      if (size >= MAX_BUFFER) return;
      const buf = Buffer.isBuffer(chunk) ? chunk : Buffer.from(chunk);
      const take = buf.subarray(0, MAX_BUFFER - size);
      chunks.push(take);
      size += take.length;
    });
    stream.on("end", () => resolve(Buffer.concat(chunks)));
    stream.on("error", () => resolve(Buffer.concat(chunks)));
  });
}

function run(
  bin: string,
  argv: string[],
  opts: { cwd?: string; env?: Record<string, string>; timeout: number },
): Promise<string> {
  return new Promise((resolve, reject) => {
    const child = spawn(bin, argv, {
      cwd: opts.cwd,
      env: opts.env,
      stdio: ["ignore", "pipe", "pipe"],
    });
    let settled = false;
    const finish = (error: Error | null, stdout = "") => {
      if (settled) return;
      settled = true;
      clearTimeout(timer);
      if (error) reject(error);
      else resolve(stdout);
    };
    const timer = setTimeout(() => {
      child.kill("SIGKILL");
    }, opts.timeout);
    const stdoutP = collect(child.stdout);
    const stderrP = collect(child.stderr);
    child.on("error", (err: NodeJS.ErrnoException) => {
      if (err.code === "ENOENT") finish(new Error(`${bin} is not installed or not on PATH`));
      else finish(new Error(composeError("", err.message)));
    });
    child.on("close", (code) => {
      void Promise.all([stdoutP, stderrP]).then(([stdoutBuf, stderrBuf]) => {
        const stdout = stdoutBuf.toString("utf8");
        const stderr = stderrBuf.toString("utf8");
        if (code === 0) finish(null, stdout);
        else {
          finish(
            new Error(composeError(stderr, `Command failed: ${bin} ${argv.join(" ")}`)),
          );
        }
      });
    });
  });
}

export async function compose(
  target: ComposeTarget,
  args: string[],
  timeout = DEFAULT_TIMEOUT,
): Promise<string> {
  const argv = composeArgs(target, args);
  const env: Record<string, string> = {};
  for (const [key, value] of Object.entries(process.env)) {
    if (value != null) env[key] = value;
  }
  Object.assign(env, target.env);
  return await run("docker", argv, {
    cwd: target.cwd,
    env,
    timeout,
  });
}

function rows(out: string): Record<string, unknown>[] {
  const text = out.trim();
  if (!text) return [];
  const keep = (value: unknown): value is Record<string, unknown> =>
    !!value && typeof value === "object";
  if (text.startsWith("[")) {
    try {
      const parsed = JSON.parse(text) as unknown;
      return Array.isArray(parsed) ? parsed.filter(keep) : [];
    } catch {
      return [];
    }
  }
  return text
    .split("\n")
    .flatMap((line) => {
      try {
        const parsed = JSON.parse(line) as unknown;
        return keep(parsed) ? [parsed] : [];
      } catch {
        return [];
      }
    });
}

function stateOf(state: string): ServiceState {
  if (state === "running" || state === "restarting" || state === "paused" || state === "created" || state === "dead") {
    return state;
  }
  return "exited";
}

type PsRow = { container: string; info: ServiceInfo };

export function parsePs(out: string): PsRow[] {
  return rows(out).flatMap((row) => {
    if (typeof row.Service !== "string") return [];
    const state = String(row.State ?? "").toLowerCase();
    const ports: string[] = [];
    const publishers = Array.isArray(row.Publishers) ? row.Publishers : [];
    for (const publisher of publishers) {
      if (!publisher || typeof publisher !== "object") continue;
      const published = Number((publisher as { PublishedPort?: unknown }).PublishedPort);
      if (published > 0) {
        const port = `:${published}`;
        if (!ports.includes(port)) ports.push(port);
      }
    }
    const health = typeof row.Health === "string" && row.Health ? row.Health : null;
    return [
      {
        container: String(row.Name ?? row.Names ?? ""),
        info: {
          name: row.Service,
          state: stateOf(state),
          status: String(row.Status ?? ""),
          health,
          image: typeof row.Image === "string" ? row.Image : null,
          ports,
          cpu: null,
          mem: null,
          errors: 0,
        },
      },
    ];
  });
}

function unit(u: string): number | null {
  if (u === "b") return 1;
  if (u === "kb") return 1e3;
  if (u === "mb") return 1e6;
  if (u === "gb") return 1e9;
  if (u === "kib") return 1024;
  if (u === "mib") return 1024 ** 2;
  if (u === "gib") return 1024 ** 3;
  if (u === "tib") return 1024 ** 4;
  return null;
}

export function bytes(text: string): number | null {
  const match = BYTES.exec(text);
  if (!match) return null;
  const scale = unit(match[2]!.toLowerCase());
  if (scale == null) return null;
  const n = Number(match[1]);
  if (!Number.isFinite(n)) return null;
  return Math.round(n * scale);
}

export function parseStats(out: string): Record<string, Stat> {
  const map: Record<string, Stat> = {};
  for (const row of rows(out)) {
    const cpuRaw = Number.parseFloat(String(row.CPUPerc ?? ""));
    const cpu = Number.isFinite(cpuRaw) ? cpuRaw : null;
    map[String(row.Name ?? "")] = { cpu, mem: bytes(String(row.MemUsage ?? "")) };
  }
  return map;
}

export function errorCounts(out: string): Record<string, number> {
  const order: string[] = [];
  const byService = new Map<string, string[]>();
  for (const line of out.split("\n")) {
    const match = PREFIXED.exec(line);
    if (!match) continue;
    const svc = match[1]!;
    if (!byService.has(svc)) order.push(svc);
    const list = byService.get(svc) ?? [];
    list.push(match[2]!);
    byService.set(svc, list);
  }
  const counts: Record<string, number> = {};
  for (const svc of order) {
    counts[svc] = groupLogs(byService.get(svc) ?? [], 0).filter((entry) => entry.level === "error").length;
  }
  return counts;
}

export function mergeServices(
  names: string[],
  ps: PsRow[],
  stats: Record<string, Stat> = {},
  errors: Record<string, number> = {},
): ServiceInfo[] {
  const all = [...names];
  for (const row of ps) {
    if (!names.includes(row.info.name)) all.push(row.info.name);
  }
  return all.map((name) => {
    const row =
      ps.find((item) => item.info.name === name && item.info.state === "running") ??
      ps.find((item) => item.info.name === name);
    const base =
      row?.info ?? {
        name,
        state: "missing" as const,
        status: "not created",
        health: null,
        image: null,
        ports: [],
        cpu: null,
        mem: null,
        errors: 0,
      };
    const st = row ? stats[row.container] : undefined;
    return {
      ...base,
      cpu: st?.cpu ?? null,
      mem: st?.mem ?? null,
      errors: errors[name] ?? 0,
    };
  });
}

function jsNumber(n: number): string {
  if (!Number.isFinite(n)) return String(n);
  if (Number.isInteger(n) && Math.abs(n) < 1e21) return String(n);
  return String(n);
}

function shiftPort(value: string, by: number): string {
  return value.replace(DIGITS, (digits) => {
    const n = Number(digits);
    return Number.isFinite(n) ? jsNumber(n + by) : digits;
  });
}

function published(port: unknown): unknown {
  if (!port || typeof port !== "object") return undefined;
  const value = (port as { published?: unknown }).published;
  return value === "" ? undefined : value;
}

function jsString(value: unknown): string {
  if (value == null) return value === null ? "null" : "";
  if (typeof value === "string") return value;
  if (typeof value === "number") return jsNumber(value);
  if (typeof value === "boolean") return String(value);
  if (Array.isArray(value)) return value.map((item) => (item == null ? "" : jsString(item))).join(",");
  return "[object Object]";
}

/** Rendered with the main checkout's env, so ports written as 80:80 and as ${API_PORT:-3000} both end up moved by the same step and fixed container names stop clashing. */
export function slotOverride(config: string, slot: number): string | null {
  let doc: unknown;
  try {
    doc = JSON.parse(config) as unknown;
  } catch {
    return null;
  }
  if (!doc || typeof doc !== "object") return null;
  const services = (doc as { services?: unknown }).services;
  if (!services || typeof services !== "object" || Array.isArray(services)) {
    return null;
  }
  const out: string[] = [];
  for (const [name, svc] of Object.entries(services as Record<string, unknown>)) {
    if (!svc || typeof svc !== "object") continue;
    const lines: string[] = [];
    if (typeof (svc as { container_name?: unknown }).container_name === "string") {
      lines.push("    container_name: !reset null");
    }
    const ports = Array.isArray((svc as { ports?: unknown }).ports)
      ? ((svc as { ports: unknown[] }).ports)
      : [];
    if (ports.some((port) => published(port) != null)) {
      lines.push("    ports: !override");
      for (const port of ports) {
        const moved =
          published(port) != null && port && typeof port === "object"
            ? {
                ...(port as Record<string, unknown>),
                published: shiftPort(jsString(published(port)), slot * PORT_STEP),
              }
            : port;
        lines.push(`      - ${JSON.stringify(moved)}`);
      }
    }
    if (lines.length) {
      out.push(`  ${JSON.stringify(name)}:`);
      out.push(...lines);
    }
  }
  if (!out.length) return null;
  return ["services:", ...out, ""].join("\n");
}

export async function prepareSlot(
  target: ComposeTarget,
  slot: number,
  stateDir: string,
): Promise<ComposeTarget> {
  const file = slotFile(stateDir, target.project);
  const base: ComposeTarget = {
    ...target,
    files: target.files.filter((item) => item !== file),
  };
  if (slot === 0) return base;
  const unmoved: Record<string, string> = {};
  for (const [key, value] of Object.entries(target.env)) {
    unmoved[key] =
      key === "SATURN_SLOT" ? "0" : String((Number.parseInt(value, 10) || 0) - slot * PORT_STEP);
  }
  const cfg = await compose({ ...base, env: unmoved }, ["config", "--format", "json"]);
  const text = slotOverride(cfg, slot);
  if (!text) {
    try {
      unlinkSync(file);
    } catch {
      // No previous override to remove.
    }
    return base;
  }
  mkdirSync(dirname(file), { recursive: true });
  writeFileSync(file, text);
  return { ...base, files: [...base.files, file] };
}

function quoteArg(arg: string): string {
  if (!arg) return "''";
  if (SAFE_ARG.test(arg)) return arg;
  return `'${arg.replaceAll("'", "'\\''")}'`;
}

export function displayArgv(argv: string[]): string {
  return argv.map(quoteArg).join(" ");
}

export function shellCommand(shell: string, inner: string[]): string[] {
  return [shell, "-lc", `${displayArgv(inner)}; exec ${quoteArg(shell)} -l`];
}

export async function servicesGet(
  catalog: CatalogService,
  sessionId: string,
  view: ServicesView = {},
): Promise<ServicesState> {
  const t = composeTarget(catalog, sessionId, view.stateDir);
  const state: ServicesState = {
    sessionId,
    cwd: t.cwd,
    compose: t.target?.files[0] ?? null,
    project: t.project,
    slot: t.slot,
    env: t.env,
    services: [],
    busy: view.busy ?? null,
    error: view.error ?? null,
  };
  if (!t.target) return state;
  if (!existsSync(t.target.files[0]!)) {
    state.error = `${t.target.files[0]} does not exist`;
    return state;
  }
  try {
    const [names, ps, logs] = await Promise.all([
      compose(t.target, ["config", "--services"]),
      compose(t.target, ["ps", "-a", "--format", "json"]),
      compose(t.target, ["logs", "--since", "10m", "--timestamps", "--no-color", "--tail", "2000"]).catch(
        () => "",
      ),
    ]);
    const parsed = parsePs(ps);
    const running = parsed.filter((row) => row.info.state === "running").map((row) => row.container);
    let stats = "";
    if (running.length) {
      stats = await run("docker", ["stats", "--no-stream", "--format", "json", ...running], {
        timeout: DEFAULT_TIMEOUT,
      }).catch(() => "");
    }
    const list = names
      .split("\n")
      .map((line) => line.trim())
      .filter(Boolean);
    state.services = mergeServices(list, parsed, parseStats(stats), errorCounts(logs));
  } catch (error) {
    state.error = error instanceof Error ? error.message : String(error);
  }
  return state;
}

export async function servicesLogs(
  catalog: CatalogService,
  sessionId: string,
  service: string,
  since: string | null | undefined,
  tail: number,
  stateDir?: string,
): Promise<string[]> {
  const t = composeTarget(catalog, sessionId, stateDir);
  if (!t.target) throw new Error("no compose file in this checkout");
  const args = ["logs", "--timestamps", "--no-color", "--no-log-prefix"];
  if (since != null) args.push("--since", since, "--tail", "5000");
  else args.push("--tail", String(Math.min(5000, Math.max(1, tail))));
  args.push(service);
  const out = await compose(t.target, args);
  return out
    .split("\n")
    .map((line) => line.replace(/\r$/, ""))
    .filter(Boolean);
}

export function detectedServices(root: string): { compose: string | null; ports: Record<string, number> } {
  const compose = detectCompose(root);
  const ports: Record<string, number> = {};
  if (compose) {
    const file = resolve(join(root, compose));
    const over = overrideFile(file);
    if (existsSync(over)) Object.assign(ports, composePorts(readFileSync(over, "utf8")));
    if (existsSync(file)) Object.assign(ports, composePorts(readFileSync(file, "utf8")));
  }
  return { compose, ports };
}

function parseServiceTable(text: string): { compose: string | null; ports: Record<string, number> } {
  const block = /\[services\]([\s\S]*?)(?=\n\[|$)/.exec(text)?.[1] ?? "";
  const compose = /^\s*compose\s*=\s*"([^"]*)"/m.exec(block)?.[1] ?? null;
  const ports: Record<string, number> = {};
  const inline = /(?:^|\n)\s*ports\s*=\s*\{([^}]*)\}/.exec(block)?.[1];
  if (inline) {
    for (const match of inline.matchAll(/([A-Za-z_]\w*)\s*=\s*(\d+)/g)) {
      ports[match[1]!] = Number(match[2]);
    }
  }
  const nested = /\[services\.ports\]([\s\S]*?)(?=\n\[|$)/.exec(text)?.[1] ?? "";
  for (const match of nested.matchAll(/^\s*([A-Za-z_]\w*)\s*=\s*(\d+)/gm)) {
    ports[match[1]!] = Number(match[2]);
  }
  return { compose, ports };
}

/** Compose file and host ports for a checkout: detection, then saturn.toml, then saturn.local.toml. */
export function loadServices(root: string): { compose: string | null; ports: Record<string, number> } {
  const detected = detectedServices(root);
  const read = (name: string) => {
    const file = join(root, name);
    return existsSync(file) ? readFileSync(file, "utf8") : "";
  };
  const main = parseServiceTable(read("saturn.toml"));
  const local = parseServiceTable(read("saturn.local.toml"));
  return {
    compose: local.compose ?? main.compose ?? detected.compose,
    ports: { ...detected.ports, ...main.ports, ...local.ports },
  };
}
