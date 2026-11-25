import { existsSync, readdirSync, readFileSync, statSync } from "node:fs";
import { basename, join } from "node:path";
import { parse } from "smol-toml";
import type { CommandDef, ConfigSource, RepoConfig, Reporter, TestDef } from "@saturn/protocol";

type Table = Record<string, unknown>;

export const COMPOSE_FILES = ["compose.yaml", "compose.yml", "docker-compose.yml", "docker-compose.yaml"];
const SKIP = new Set(["node_modules", "vendor", "dist", "build", "target", "out", "coverage", "tmp"]);
const MARKERS = ["package.json", "composer.json", "deno.json", "justfile", "Justfile", "Makefile", "Cargo.toml", "pyproject.toml", "go.mod"];
const MAX_DIRS = 40;
const TEST_NAME = /^(test|tests|e2e|spec)(:|$)|:(test|e2e)$/;
const INTERACTIVE = /(^|:)(ui|debug|watch|dev|headed|open|serve|report)$/;

function table(v: unknown): Table {
  return v && typeof v === "object" && !Array.isArray(v) ? (v as Table) : {};
}

function readToml(file: string, errors: string[]): Table | null {
  if (!existsSync(file)) return null;
  try {
    return parse(readFileSync(file, "utf8")) as Table;
  } catch (e) {
    errors.push(`${file}: ${(e as Error).message}`);
    return null;
  }
}

function readJson(file: string): Table {
  try {
    return table(JSON.parse(readFileSync(file, "utf8")));
  } catch {
    return {};
  }
}

function readText(file: string): string {
  try {
    return readFileSync(file, "utf8");
  } catch {
    return "";
  }
}

function isDir(p: string): boolean {
  try {
    return statSync(p).isDirectory();
  } catch {
    return false;
  }
}

function subdirs(p: string): string[] {
  try {
    return readdirSync(p, { withFileTypes: true })
      .filter((d) => d.isDirectory() && !d.name.startsWith(".") && !SKIP.has(d.name))
      .map((d) => d.name)
      .sort();
  } catch {
    return [];
  }
}

function strings(v: unknown): string[] {
  return Array.isArray(v) ? v.filter((x): x is string => typeof x === "string") : [];
}

export function workspaceGlobs(root: string): string[] {
  const pkg = readJson(join(root, "package.json"));
  const globs = [...strings(pkg.workspaces), ...strings(table(pkg.workspaces).packages)];
  const yaml = readText(join(root, "pnpm-workspace.yaml"));
  const block = /^packages:\s*\n((?:[ \t]+-.*\n?|[ \t]*#.*\n?|\s*\n)*)/m.exec(yaml);
  if (block) for (const m of block[1].matchAll(/^[ \t]+-\s*["']?([^"'#\n]+?)["']?\s*$/gm)) globs.push(m[1]);
  return globs;
}

function expand(root: string, glob: string): string[] {
  if (glob.startsWith("!")) return [];
  const clean = glob.replace(/^\.\//, "").replace(/\/$/, "");
  const star = /^(.*?)\/?\*\*?$/.exec(clean);
  if (!star) return isDir(join(root, clean)) ? [clean] : [];
  return subdirs(join(root, star[1])).map((d) => (star[1] ? `${star[1]}/${d}` : d));
}

/** Folders below the repo root with their own scripts: workspace members first, then folders with a manifest one or two levels down (e2e/, apps/web/). */
export function packageDirs(root: string): { dirs: string[]; members: Set<string> } {
  const members = new Set(workspaceGlobs(root).flatMap((g) => expand(root, g)));
  const dirs = [...members];
  const has = (d: string): boolean => MARKERS.some((m) => existsSync(join(root, d, m)));
  for (const d of subdirs(root)) {
    if (members.has(d)) continue;
    if (has(d)) dirs.push(d);
    else for (const sub of subdirs(join(root, d))) if (!members.has(`${d}/${sub}`) && has(`${d}/${sub}`)) dirs.push(`${d}/${sub}`);
  }
  return { dirs: dirs.filter(has).slice(0, MAX_DIRS), members };
}

function packageManager(root: string, dir: string): string {
  for (let d = dir; ; d = d.includes("/") ? d.slice(0, d.lastIndexOf("/")) : "") {
    const p = join(root, d);
    if (existsSync(join(p, "pnpm-lock.yaml"))) return "pnpm";
    if (existsSync(join(p, "bun.lock")) || existsSync(join(p, "bun.lockb"))) return "bun";
    if (existsSync(join(p, "yarn.lock"))) return "yarn";
    if (existsSync(join(p, "package-lock.json"))) return "npm";
    if (!d) return "npm";
  }
}

function compound(body: string): boolean {
  return /[;&|]/.test(body.replace(/"[^"]*"|'[^']*'/g, ""));
}

/** Only a script that is a single runner call can take extra args; a chain like `a && b` would hand them to the last command only. */
export function reporterFor(body: string, pm: string | null): Reporter | null {
  if (compound(body)) return null;
  const sep = pm && pm !== "bun" ? ["--"] : [];
  if (/(^|\s|\/)vitest(\s|$)/.test(body)) return { args: [...sep, "--reporter=default", "--reporter=junit", "--outputFile.junit={report}"], env: {} };
  if (/(^|\s|\/)playwright\s+test(\s|$)/.test(body)) return { args: [...sep, "--reporter=list,junit"], env: { PLAYWRIGHT_JUNIT_OUTPUT_FILE: "{report}" } };
  if (/(^|\s|\/)(pytest|py\.test)(\s|$)/.test(body)) return { args: [...sep, "--junitxml={report}"], env: {} };
  if (/(^|\s|\/)phpunit(\s|$)/.test(body)) return { args: [...sep, "--log-junit", "{report}"], env: {} };
  return null;
}

interface Found {
  commands: CommandDef[];
  tests: TestDef[];
}

function scripts(file: string, key: string): [string, string][] {
  return Object.entries(table(readJson(file)[key])).flatMap(([k, v]): [string, string][] => {
    if (typeof v === "string") return [[k, v]];
    if (Array.isArray(v)) return [[k, strings(v).join(" && ")]];
    return [];
  });
}

function detectIn(root: string, dir: string): Found {
  const p = join(root, dir);
  const d = dir || null;
  const out: Found = { commands: [], tests: [] };
  const add = (name: string, run: string, source: ConfigSource, body: string, pm: string | null): void => {
    if (out.commands.some((c) => c.name === name) || out.tests.some((t) => t.name === name)) return;
    if (TEST_NAME.test(name) && !INTERACTIVE.test(name)) out.tests.push({ name, run, dir: d, source, report: null, reporter: reporterFor(body, pm) });
    else out.commands.push({ name, run, dir: d, source });
  };

  if (existsSync(join(p, "package.json"))) {
    const pm = packageManager(root, dir);
    const list = scripts(join(p, "package.json"), "scripts");
    const names = new Set(list.map(([n]) => n));
    for (const [name, body] of list) {
      if (!/^(pre|post)./.test(name) || !names.has(name.replace(/^(pre|post)/, ""))) add(name, `${pm} run ${name}`, "package.json", body, pm);
    }
  }
  for (const f of ["deno.json", "deno.jsonc"]) {
    if (existsSync(join(p, f))) for (const [name, body] of scripts(join(p, f), "tasks")) add(name, `deno task ${name}`, "deno.json", body, null);
  }
  const just = ["justfile", "Justfile", ".justfile"].find((f) => existsSync(join(p, f)));
  if (just) {
    for (const m of readText(join(p, just)).matchAll(/^@?([A-Za-z][\w-]*)(?:\s[^:=]*)?:(?!=)/gm)) add(m[1], `just ${m[1]}`, "justfile", "", null);
  }
  if (existsSync(join(p, "Makefile"))) {
    for (const m of readText(join(p, "Makefile")).matchAll(/^([A-Za-z][\w-]*):(?!=)/gm)) add(m[1], `make ${m[1]}`, "Makefile", "", null);
  }
  if (existsSync(join(p, "composer.json"))) {
    for (const [name, body] of scripts(join(p, "composer.json"), "scripts")) add(name, `composer run-script ${name}`, "composer.json", body, "composer");
    if (!out.tests.length && (existsSync(join(p, "phpunit.xml")) || existsSync(join(p, "phpunit.xml.dist")))) {
      add("phpunit", "vendor/bin/phpunit", "phpunit.xml", "phpunit", null);
    }
  }
  if (!out.tests.length && existsSync(join(p, "Cargo.toml"))) add("cargo test", "cargo test", "Cargo.toml", "", null);
  if (!out.tests.length && existsSync(join(p, "go.mod"))) add("go test", "go test ./...", "go.mod", "", null);
  if (!out.tests.length && (existsSync(join(p, "pytest.ini")) || /\[tool\.pytest/.test(readText(join(p, "pyproject.toml"))))) {
    add("pytest", "pytest", "pyproject.toml", "pytest", null);
  }
  return out;
}

function installFor(p: string): string | null {
  if (existsSync(join(p, "pnpm-lock.yaml"))) return "pnpm install --frozen-lockfile";
  if (existsSync(join(p, "bun.lock")) || existsSync(join(p, "bun.lockb"))) return "bun install --frozen-lockfile";
  if (existsSync(join(p, "yarn.lock"))) return "yarn install";
  if (existsSync(join(p, "package-lock.json"))) return "npm ci";
  if (existsSync(join(p, "composer.lock"))) return "composer install";
  if (existsSync(join(p, "uv.lock"))) return "uv sync";
  return null;
}

export function detectSetup(root: string, dirs: string[], members: Set<string>): string[] {
  const out: string[] = [];
  for (const dir of ["", ...dirs.filter((d) => !members.has(d))]) {
    const cmd = installFor(join(root, dir));
    if (cmd) out.push(dir ? `(cd ${JSON.stringify(dir)} && ${cmd})` : cmd);
  }
  if (existsSync(join(root, ".env.example")) && !existsSync(join(root, ".env"))) out.push("cp -n .env.example .env");
  return out;
}

export function detectCompose(root: string, dirs: string[]): string | null {
  for (const dir of ["", ...dirs]) {
    const p = join(root, dir);
    const named = COMPOSE_FILES.find((f) => existsSync(join(p, f)));
    let files: string[] = [];
    try {
      files = readdirSync(p);
    } catch {}
    const other = named ?? files.filter((f) => /^(docker-)?compose\.[\w.-]+\.ya?ml$/.test(f) && !/\.override\./.test(f)).sort()[0];
    if (other) return dir ? `${dir}/${other}` : other;
  }
  return null;
}

/** Ports written as ${API_PORT:-3000} in the compose file are the ones a second checkout has to move. */
export function composePorts(text: string): Record<string, number> {
  const out: Record<string, number> = {};
  for (const m of text.matchAll(/\$\{([A-Za-z_]\w*?PORT\w*):?-(\d{2,5})\}/gi)) {
    const n = Number(m[2]);
    if (n > 0 && n < 65536 && !(m[1] in out)) out[m[1]] = n;
  }
  return out;
}

function label(dir: string, taken: Set<string>): string {
  const short = basename(dir);
  if (!taken.has(short)) {
    taken.add(short);
    return short;
  }
  return dir;
}

export function detect(root: string): Pick<RepoConfig, "setup" | "commands" | "tests" | "services"> {
  const { dirs, members } = packageDirs(root);
  const commands: CommandDef[] = [];
  const tests: TestDef[] = [];
  const taken = new Set<string>();
  for (const dir of ["", ...dirs]) {
    const f = detectIn(root, dir);
    const prefix = dir ? `${label(dir, taken)}/` : "";
    commands.push(...f.commands.map((c) => ({ ...c, name: prefix + c.name })));
    tests.push(...f.tests.map((t) => ({ ...t, name: prefix + t.name })));
  }
  const compose = detectCompose(root, dirs);
  const ports: Record<string, number> = {};
  if (compose) {
    const file = join(root, compose);
    const override = file.replace(/(\.ya?ml)$/, ".override$1");
    Object.assign(ports, composePorts(readText(override)), composePorts(readText(file)));
  }
  return { setup: detectSetup(root, dirs, members), commands, tests, services: { compose, ports } };
}

function runOf(v: unknown): string | null {
  if (typeof v === "string") return v;
  const t = table(v);
  if (typeof t.run === "string") return t.run;
  if (Array.isArray(t.run)) return strings(t.run).join(" && ");
  return null;
}

function setupOf(v: unknown): string[] {
  if (typeof v === "string") return [v];
  if (Array.isArray(v)) return strings(v);
  const t = table(v);
  if (typeof t.run === "string") return [t.run];
  return strings(t.run);
}

function dirOf(v: unknown): string | null {
  const d = table(v).dir;
  return typeof d === "string" && d && d !== "." ? d.replace(/^\.\//, "").replace(/\/$/, "") : null;
}

function merge(cfg: RepoConfig, raw: Table, source: ConfigSource): void {
  if (raw.setup !== undefined) cfg.setup = setupOf(raw.setup);
  for (const [name, v] of Object.entries(table(raw.commands))) {
    const run = runOf(v);
    cfg.commands = cfg.commands.filter((c) => c.name !== name);
    if (run) cfg.commands.push({ name, run, dir: dirOf(v), source });
  }
  for (const [name, v] of Object.entries(table(raw.tests))) {
    const run = runOf(v);
    cfg.tests = cfg.tests.filter((t) => t.name !== name);
    if (!run) continue;
    const report = typeof table(v).report === "string" ? (table(v).report as string) : null;
    cfg.tests.push({ name, run, dir: dirOf(v), source, report, reporter: report ? null : reporterFor(run, null) });
  }
  for (const name of strings(raw.hide)) {
    cfg.commands = cfg.commands.filter((c) => c.name !== name);
    cfg.tests = cfg.tests.filter((t) => t.name !== name);
  }
  const services = table(raw.services);
  if (typeof services.compose === "string") cfg.services.compose = services.compose;
  for (const [name, v] of Object.entries(table(services.ports))) {
    if (typeof v === "number" && Number.isInteger(v) && v > 0 && v < 65536 && /^[A-Za-z_]\w*$/.test(name)) cfg.services.ports[name] = v;
  }
}

export function loadRepoConfig(path: string): RepoConfig {
  const cfg: RepoConfig = { path, hasConfig: false, ...detect(path), errors: [] };
  const main = readToml(join(path, "saturn.toml"), cfg.errors);
  const local = readToml(join(path, "saturn.local.toml"), cfg.errors);
  if (main) merge(cfg, main, "saturn.toml");
  if (local) merge(cfg, local, "saturn.local.toml");
  cfg.hasConfig = !!(main || local);
  return cfg;
}

export function detectCommands(path: string): CommandDef[] {
  return detect(path).commands;
}

export function suggestRepoConfig(path: string): string {
  const d = detect(path);
  const first = d.commands[0]?.name ?? "dev";
  const test = d.tests[0];
  return [
    "# Optional. Saturn already reads package.json, justfile, Makefile, composer.json, deno.json",
    "# and your compose file; only put things here that it gets wrong or cannot know.",
    "# Use saturn.local.toml (gitignored) for changes that are only yours.",
    "",
    "# Runs once in every new worktree. Detected:",
    ...(d.setup.length ? d.setup.map((s) => `#   ${s}`) : ["#   (nothing)"]),
    "# setup = []",
    "",
    "# Hide detected scripts you never run from Saturn.",
    "# hide = []",
    "",
    "# [commands]",
    `# ${/^[\w-]+$/.test(first) ? first : JSON.stringify(first)} = "…"   # override or add; use { run = "…", dir = "sub/dir" } for a subfolder`,
    "",
    "# [tests.smoke]",
    `# run = ${JSON.stringify(test?.run ?? "pnpm test")}`,
    '# report = "junit.xml"   # only if the runner writes JUnit somewhere Saturn cannot guess',
    "",
    "# [services]",
    `# compose = ${JSON.stringify(d.services.compose ?? "compose.yaml")}`,
    `# ports = { ${Object.entries(d.services.ports).map(([k, v]) => `${k} = ${v}`).join(", ") || "API_PORT = 3000"} }   # moved by 100 per worktree`,
    "",
  ].join("\n");
}
