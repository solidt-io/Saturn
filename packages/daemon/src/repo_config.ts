import { existsSync, readdirSync, readFileSync, statSync } from "node:fs";
import { basename, join } from "node:path";
import type { CommandDef, ConfigSource, RepoConfig, Reporter, TestDef } from "@saturn/protocol";

export const COMPOSE_FILES = ["compose.yaml", "compose.yml", "docker-compose.yml", "docker-compose.yaml"];
const SKIP = new Set(["node_modules", "vendor", "dist", "build", "target", "out", "coverage", "tmp"]);
const MARKERS = [
  "package.json",
  "composer.json",
  "deno.json",
  "justfile",
  "Justfile",
  "Makefile",
  "Cargo.toml",
  "pyproject.toml",
  "go.mod",
];
const MAX_DIRS = 40;

const TEST_NAME = /^(test|tests|e2e|spec)(:|$)|:(test|e2e)$/;
const INTERACTIVE = /(^|:)(ui|debug|watch|dev|headed|open|serve|report)$/;
const PNPM_BLOCK = /^packages:\s*\n((?:[ \t]+-.*\n?|[ \t]*#.*\n?|\s*\n)*)/m;
const PNPM_ITEM = /^[ \t]+-\s*["']?([^"'#\n]+?)["']?\s*$/gm;
const STAR = /^(.*?)\/?\*\*?$/;
const QUOTED = /"[^"]*"|'[^']*'/g;
const CHAIN = /[;&|]/;
const VITEST = /(^|\s|\/)vitest(\s|$)/;
const PLAYWRIGHT = /(^|\s|\/)playwright\s+test(\s|$)/;
const PYTEST = /(^|\s|\/)(pytest|py\.test)(\s|$)/;
const PHPUNIT = /(^|\s|\/)phpunit(\s|$)/;
const PRE_POST = /^(pre|post)./;
const PRE_POST_PREFIX = /^(pre|post)/;
const JUST_RECIPE = /^@?([A-Za-z][\w-]*)(?:\s[^:=]*)?:/gm;
const MAKE_TARGET = /^([A-Za-z][\w-]*):/gm;
const PYTEST_TOOL = /\[tool\.pytest/;
const COMPOSE_OTHER = /^(docker-)?compose\.[\w.-]+\.ya?ml$/;
const OVERRIDE = /\.override\./;
const YAML_EXT = /(\.ya?ml)$/;
const COMPOSE_PORT = /\$\{([A-Za-z_]\w*?PORT\w*):?-(\d{2,5})\}/gi;
const ENV_NAME = /^[A-Za-z_]\w*$/;
const BARE_KEY = /^[\w-]+$/;

function table(value: unknown): Record<string, unknown> {
  return value && typeof value === "object" && !Array.isArray(value) ? (value as Record<string, unknown>) : {};
}

function readToml(file: string, errors: string[]): Record<string, unknown> | null {
  if (!existsSync(file)) return null;
  try {
    const parsed = Bun.TOML.parse(readFileSync(file, "utf8"));
    return table(parsed);
  } catch (error) {
    const message = error instanceof Error ? error.message.trim() : String(error);
    errors.push(`${file}: ${message}`);
    return null;
  }
}

function readJson(file: string): Record<string, unknown> {
  try {
    const parsed = JSON.parse(readFileSync(file, "utf8")) as unknown;
    return table(parsed);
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

function subdirs(path: string): string[] {
  try {
    return readdirSync(path, { withFileTypes: true })
      .filter((entry) => entry.isDirectory())
      .map((entry) => entry.name)
      .filter((name) => !name.startsWith(".") && !SKIP.has(name))
      .sort();
  } catch {
    return [];
  }
}

function strings(value: unknown): string[] {
  return Array.isArray(value) ? value.filter((item): item is string => typeof item === "string") : [];
}

function at(root: string, dir: string): string {
  return dir ? join(root, dir) : root;
}

function isDir(path: string): boolean {
  try {
    return statSync(path).isDirectory();
  } catch {
    return false;
  }
}

export function workspaceGlobs(root: string): string[] {
  const pkg = readJson(at(root, "package.json"));
  const globs = strings(pkg.workspaces);
  globs.push(...strings(table(pkg.workspaces).packages));
  const yaml = readText(at(root, "pnpm-workspace.yaml"));
  const block = PNPM_BLOCK.exec(yaml);
  if (block?.[1]) {
    for (const match of block[1].matchAll(PNPM_ITEM)) globs.push(match[1]!);
  }
  return globs;
}

function expand(root: string, glob: string): string[] {
  if (glob.startsWith("!")) return [];
  let clean = glob.startsWith("./") ? glob.slice(2) : glob;
  if (clean.endsWith("/")) clean = clean.slice(0, -1);
  const star = STAR.exec(clean);
  if (!star) return isDir(at(root, clean)) ? [clean] : [];
  const base = star[1] ?? "";
  return subdirs(at(root, base)).map((dir) => (base ? `${base}/${dir}` : dir));
}

export type PackageDirs = { dirs: string[]; members: string[] };

/** Folders below the repo root with their own scripts: workspace members first, then folders with a manifest one or two levels down. */
export function packageDirs(root: string): PackageDirs {
  const members: string[] = [];
  for (const dir of workspaceGlobs(root).flatMap((glob) => expand(root, glob))) {
    if (!members.includes(dir)) members.push(dir);
  }
  const dirs = [...members];
  const has = (dir: string) => MARKERS.some((marker) => existsSync(join(at(root, dir), marker)));
  for (const dir of subdirs(root)) {
    if (members.includes(dir)) continue;
    if (has(dir)) dirs.push(dir);
    else {
      for (const sub of subdirs(at(root, dir))) {
        const both = `${dir}/${sub}`;
        if (!members.includes(both) && has(both)) dirs.push(both);
      }
    }
  }
  return { dirs: dirs.filter((dir) => has(dir)).slice(0, MAX_DIRS), members };
}

function packageManager(root: string, dir: string): string {
  let current = dir;
  for (;;) {
    const path = at(root, current);
    if (existsSync(join(path, "pnpm-lock.yaml"))) return "pnpm";
    if (existsSync(join(path, "bun.lock")) || existsSync(join(path, "bun.lockb"))) return "bun";
    if (existsSync(join(path, "yarn.lock"))) return "yarn";
    if (existsSync(join(path, "package-lock.json"))) return "npm";
    if (!current) return "npm";
    const slash = current.lastIndexOf("/");
    current = slash >= 0 ? current.slice(0, slash) : "";
  }
}

function compound(body: string): boolean {
  return CHAIN.test(body.replace(QUOTED, ""));
}

function reporter(sep: string[], args: string[], env: Record<string, string>): Reporter {
  return { args: [...sep, ...args], env };
}

/** Only a script that is a single runner call can take extra args; a chain like `a && b` would hand them to the last command only. */
export function reporterFor(body: string, pm?: string | null): Reporter | null {
  if (compound(body)) return null;
  const sep = pm && pm !== "bun" ? ["--"] : [];
  if (VITEST.test(body)) {
    return reporter(sep, ["--reporter=default", "--reporter=junit", "--outputFile.junit={report}"], {});
  }
  if (PLAYWRIGHT.test(body)) {
    return reporter(sep, ["--reporter=list,junit"], { PLAYWRIGHT_JUNIT_OUTPUT_FILE: "{report}" });
  }
  if (PYTEST.test(body)) return reporter(sep, ["--junitxml={report}"], {});
  if (PHPUNIT.test(body)) return reporter(sep, ["--log-junit", "{report}"], {});
  return null;
}

type Found = { commands: CommandDef[]; tests: TestDef[] };

function add(
  found: Found,
  dir: string | null,
  name: string,
  run: string,
  source: ConfigSource,
  body: string,
  pm?: string | null,
): void {
  if (found.commands.some((item) => item.name === name) || found.tests.some((item) => item.name === name)) return;
  if (TEST_NAME.test(name) && !INTERACTIVE.test(name)) {
    found.tests.push({ name, run, dir, source, report: null, reporter: reporterFor(body, pm) });
  } else {
    found.commands.push({ name, run, dir, source });
  }
}

function scripts(file: string, key: string): [string, string][] {
  const json = readJson(file);
  return Object.entries(table(json[key])).flatMap(([name, value]) => {
    if (typeof value === "string") return [[name, value] as [string, string]];
    if (Array.isArray(value)) return [[name, strings(value).join(" && ")] as [string, string]];
    return [];
  });
}

function notAssignment(text: string, end: number): boolean {
  return text[end] !== "=";
}

function detectIn(root: string, dir: string): Found {
  const path = at(root, dir);
  const d = dir || null;
  const found: Found = { commands: [], tests: [] };

  if (existsSync(join(path, "package.json"))) {
    const pm = packageManager(root, dir);
    const list = scripts(join(path, "package.json"), "scripts");
    const names = new Set(list.map(([name]) => name));
    for (const [name, body] of list) {
      if (!PRE_POST.test(name) || !names.has(name.replace(PRE_POST_PREFIX, ""))) {
        add(found, d, name, `${pm} run ${name}`, "package.json", body, pm);
      }
    }
  }
  for (const file of ["deno.json", "deno.jsonc"]) {
    if (!existsSync(join(path, file))) continue;
    for (const [name, body] of scripts(join(path, file), "tasks")) {
      add(found, d, name, `deno task ${name}`, "deno.json", body, null);
    }
  }
  const just = ["justfile", "Justfile", ".justfile"].find((file) => existsSync(join(path, file)));
  if (just) {
    const text = readText(join(path, just));
    for (const match of text.matchAll(JUST_RECIPE)) {
      if (match.index != null && notAssignment(text, match.index + match[0].length)) {
        add(found, d, match[1]!, `just ${match[1]}`, "justfile", "", null);
      }
    }
  }
  if (existsSync(join(path, "Makefile"))) {
    const text = readText(join(path, "Makefile"));
    for (const match of text.matchAll(MAKE_TARGET)) {
      if (match.index != null && notAssignment(text, match.index + match[0].length)) {
        add(found, d, match[1]!, `make ${match[1]}`, "Makefile", "", null);
      }
    }
  }
  if (existsSync(join(path, "composer.json"))) {
    for (const [name, body] of scripts(join(path, "composer.json"), "scripts")) {
      add(found, d, name, `composer run-script ${name}`, "composer.json", body, "composer");
    }
    if (
      !found.tests.length &&
      (existsSync(join(path, "phpunit.xml")) || existsSync(join(path, "phpunit.xml.dist")))
    ) {
      add(found, d, "phpunit", "vendor/bin/phpunit", "phpunit.xml", "phpunit", null);
    }
  }
  if (!found.tests.length && existsSync(join(path, "Cargo.toml"))) {
    add(found, d, "cargo test", "cargo test", "Cargo.toml", "", null);
  }
  if (!found.tests.length && existsSync(join(path, "go.mod"))) {
    add(found, d, "go test", "go test ./...", "go.mod", "", null);
  }
  if (
    !found.tests.length &&
    (existsSync(join(path, "pytest.ini")) || PYTEST_TOOL.test(readText(join(path, "pyproject.toml"))))
  ) {
    add(found, d, "pytest", "pytest", "pyproject.toml", "pytest", null);
  }
  return found;
}

function installFor(path: string): string | null {
  if (existsSync(join(path, "pnpm-lock.yaml"))) return "pnpm install --frozen-lockfile";
  if (existsSync(join(path, "bun.lock")) || existsSync(join(path, "bun.lockb"))) return "bun install --frozen-lockfile";
  if (existsSync(join(path, "yarn.lock"))) return "yarn install";
  if (existsSync(join(path, "package-lock.json"))) return "npm ci";
  if (existsSync(join(path, "composer.lock"))) return "composer install";
  if (existsSync(join(path, "uv.lock"))) return "uv sync";
  return null;
}

export function detectSetup(root: string, dirs: string[], members: string[]): string[] {
  const out: string[] = [];
  const own = dirs.filter((dir) => !members.includes(dir));
  for (const dir of ["", ...own]) {
    const cmd = installFor(at(root, dir));
    if (!cmd) continue;
    out.push(dir ? `(cd ${JSON.stringify(dir)} && ${cmd})` : cmd);
  }
  if (existsSync(at(root, ".env.example")) && !existsSync(at(root, ".env"))) {
    out.push("cp -n .env.example .env");
  }
  return out;
}

export function detectCompose(root: string, dirs: string[] = []): string | null {
  for (const dir of ["", ...dirs]) {
    const path = at(root, dir);
    const named = COMPOSE_FILES.find((file) => existsSync(join(path, file))) ?? null;
    let other = named;
    if (!other) {
      try {
        other =
          readdirSync(path)
            .filter((file) => COMPOSE_OTHER.test(file) && !OVERRIDE.test(file))
            .sort()[0] ?? null;
      } catch {
        other = null;
      }
    }
    if (other) return dir ? `${dir}/${other}` : other;
  }
  return null;
}

/** Ports written as ${API_PORT:-3000} in the compose file are the ones a second checkout has to move. */
export function composePorts(text: string): Record<string, number> {
  const out: Record<string, number> = {};
  for (const match of text.matchAll(COMPOSE_PORT)) {
    const n = Number(match[2]);
    if (n > 0 && n < 65536 && out[match[1]!] == null) out[match[1]!] = n;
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

export type Detected = {
  setup: string[];
  commands: CommandDef[];
  tests: TestDef[];
  services: { compose: string | null; ports: Record<string, number> };
};

export function overrideFile(file: string): string {
  return file.replace(YAML_EXT, ".override$1");
}

export function detect(root: string): Detected {
  const { dirs, members } = packageDirs(root);
  const commands: CommandDef[] = [];
  const tests: TestDef[] = [];
  const taken = new Set<string>();
  for (const dir of ["", ...dirs]) {
    const found = detectIn(root, dir);
    const prefix = dir ? `${label(dir, taken)}/` : "";
    commands.push(...found.commands.map((item) => ({ ...item, name: `${prefix}${item.name}` })));
    tests.push(...found.tests.map((item) => ({ ...item, name: `${prefix}${item.name}` })));
  }
  const compose = detectCompose(root, dirs);
  const ports: Record<string, number> = {};
  if (compose) {
    const file = at(root, compose);
    Object.assign(ports, composePorts(readText(overrideFile(file))));
    Object.assign(ports, composePorts(readText(file)));
  }
  return {
    setup: detectSetup(root, dirs, members),
    commands,
    tests,
    services: { compose, ports },
  };
}

function runOf(value: unknown): string | null {
  if (typeof value === "string") return value;
  const run = table(value).run;
  if (typeof run === "string") return run;
  if (Array.isArray(run)) return strings(run).join(" && ");
  return null;
}

function setupOf(value: unknown): string[] {
  if (typeof value === "string") return [value];
  if (Array.isArray(value)) return strings(value);
  const run = table(value).run;
  if (typeof run === "string") return [run];
  return strings(run);
}

function dirOf(value: unknown): string | null {
  const dir = table(value).dir;
  if (typeof dir !== "string" || !dir || dir === ".") return null;
  let clean = dir.startsWith("./") ? dir.slice(2) : dir;
  if (clean.endsWith("/")) clean = clean.slice(0, -1);
  return clean;
}

function portOf(value: unknown): number | null {
  if (typeof value !== "number" || !Number.isInteger(value) || value <= 0 || value >= 65536) return null;
  return value;
}

function merge(cfg: RepoConfig, raw: Record<string, unknown>, source: ConfigSource): void {
  if ("setup" in raw) cfg.setup = setupOf(raw.setup);
  for (const [name, value] of Object.entries(table(raw.commands))) {
    const run = runOf(value);
    cfg.commands = cfg.commands.filter((item) => item.name !== name);
    if (run) cfg.commands.push({ name, run, dir: dirOf(value), source });
  }
  for (const [name, value] of Object.entries(table(raw.tests))) {
    const run = runOf(value);
    cfg.tests = cfg.tests.filter((item) => item.name !== name);
    if (!run) continue;
    const report = typeof table(value).report === "string" ? (table(value).report as string) : null;
    cfg.tests.push({
      name,
      run,
      dir: dirOf(value),
      source,
      report,
      reporter: report ? null : reporterFor(run, null),
    });
  }
  for (const name of strings(raw.hide)) {
    cfg.commands = cfg.commands.filter((item) => item.name !== name);
    cfg.tests = cfg.tests.filter((item) => item.name !== name);
  }
  const services = table(raw.services);
  if (typeof services.compose === "string") cfg.services.compose = services.compose;
  for (const [name, value] of Object.entries(table(services.ports))) {
    const port = portOf(value);
    if (port != null && ENV_NAME.test(name)) cfg.services.ports[name] = port;
  }
}

export function loadRepoConfig(path: string): RepoConfig {
  const detected = detect(path);
  const cfg: RepoConfig = {
    path,
    hasConfig: false,
    setup: detected.setup,
    commands: detected.commands,
    tests: detected.tests,
    services: detected.services,
    errors: [],
  };
  const main = readToml(at(path, "saturn.toml"), cfg.errors);
  const local = readToml(at(path, "saturn.local.toml"), cfg.errors);
  if (main) merge(cfg, main, "saturn.toml");
  if (local) merge(cfg, local, "saturn.local.toml");
  cfg.hasConfig = main != null || local != null;
  return cfg;
}

export function detectCommands(path: string): CommandDef[] {
  return detect(path).commands;
}

export function suggestRepoConfig(path: string): string {
  const detected = detect(path);
  const first = detected.commands[0]?.name ?? "dev";
  const test = detected.tests[0];
  const lines: string[] = [
    "# Optional. Saturn already reads package.json, justfile, Makefile, composer.json, deno.json",
    "# and your compose file; only put things here that it gets wrong or cannot know.",
    "# Use saturn.local.toml (gitignored) for changes that are only yours.",
    "",
    "# Runs once in every new worktree. Detected:",
  ];
  if (!detected.setup.length) lines.push("#   (nothing)");
  else lines.push(...detected.setup.map((step) => `#   ${step}`));
  const key = BARE_KEY.test(first) ? first : JSON.stringify(first);
  const ports = Object.entries(detected.services.ports)
    .map(([name, value]) => `${name} = ${value}`)
    .join(", ");
  lines.push(
    "# setup = []",
    "",
    "# Hide detected scripts you never run from Saturn.",
    "# hide = []",
    "",
    "# [commands]",
    `# ${key} = "…"   # override or add; use { run = "…", dir = "sub/dir" } for a subfolder`,
    "",
    "# [tests.smoke]",
    `# run = ${JSON.stringify(test?.run ?? "pnpm test")}`,
    '# report = "junit.xml"   # only if the runner writes JUnit somewhere Saturn cannot guess',
    "",
    "# [services]",
    `# compose = ${JSON.stringify(detected.services.compose ?? "compose.yaml")}`,
    `# ports = { ${ports || "API_PORT = 3000"} }   # moved by 100 per worktree`,
    "",
  );
  return lines.join("\n");
}
