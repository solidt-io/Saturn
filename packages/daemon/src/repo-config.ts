import { existsSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { parse } from "smol-toml";
import type { CommandDef, RepoConfig, TestDef } from "@saturn/protocol";

type Table = Record<string, unknown>;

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

function runOf(v: unknown): string | null {
  if (typeof v === "string") return v;
  const t = table(v);
  if (typeof t.run === "string") return t.run;
  if (Array.isArray(t.run)) return t.run.filter((x) => typeof x === "string").join(" && ");
  return null;
}

function setupOf(v: unknown): string[] {
  if (typeof v === "string") return [v];
  if (Array.isArray(v)) return v.filter((x): x is string => typeof x === "string");
  const t = table(v);
  if (typeof t.run === "string") return [t.run];
  if (Array.isArray(t.run)) return t.run.filter((x): x is string => typeof x === "string");
  return [];
}

function merge(cfg: RepoConfig, raw: Table, source: CommandDef["source"]): void {
  const setup = setupOf(raw.setup);
  if (setup.length) cfg.setup = setup;
  for (const [name, v] of Object.entries(table(raw.commands))) {
    const run = runOf(v);
    if (!run) continue;
    cfg.commands = cfg.commands.filter((c) => c.name !== name);
    cfg.commands.push({ name, run, source });
  }
  for (const [name, v] of Object.entries(table(raw.tests))) {
    const run = runOf(v);
    if (!run) continue;
    const report = typeof table(v).report === "string" ? (table(v).report as string) : null;
    cfg.tests = cfg.tests.filter((t) => t.name !== name);
    cfg.tests.push({ name, run, report });
  }
  const services = table(raw.services);
  if (typeof services.compose === "string") cfg.services.compose = services.compose;
  for (const [name, v] of Object.entries(table(services.ports))) {
    if (typeof v === "number" && Number.isInteger(v) && v > 0 && v < 65536 && /^[A-Za-z_]\w*$/.test(name)) cfg.services.ports[name] = v;
  }
}

export function loadRepoConfig(path: string): RepoConfig {
  const cfg: RepoConfig = {
    path,
    hasConfig: false,
    setup: [],
    commands: [],
    tests: [],
    services: { compose: null, ports: {} },
    errors: [],
  };
  const main = readToml(join(path, "saturn.toml"), cfg.errors);
  const local = readToml(join(path, "saturn.local.toml"), cfg.errors);
  if (main) merge(cfg, main, "saturn.toml");
  if (local) merge(cfg, local, "saturn.local.toml");
  cfg.hasConfig = !!(main || local);
  if (!cfg.hasConfig) cfg.commands = detectCommands(path);
  return cfg;
}

function packageManager(path: string): string {
  if (existsSync(join(path, "pnpm-lock.yaml"))) return "pnpm";
  if (existsSync(join(path, "bun.lock")) || existsSync(join(path, "bun.lockb"))) return "bun";
  if (existsSync(join(path, "yarn.lock"))) return "yarn";
  return "npm run";
}

function readJson(file: string): Table {
  try {
    return table(JSON.parse(readFileSync(file, "utf8")));
  } catch {
    return {};
  }
}

export function detectCommands(path: string): CommandDef[] {
  const out: CommandDef[] = [];
  const pkg = join(path, "package.json");
  if (existsSync(pkg)) {
    const pm = packageManager(path);
    for (const name of Object.keys(table(readJson(pkg).scripts))) {
      out.push({ name, run: `${pm} ${name}`, source: "package.json" });
    }
  }
  const just = ["justfile", "Justfile", ".justfile"].map((f) => join(path, f)).find((f) => existsSync(f));
  if (just) {
    for (const m of readFileSync(just, "utf8").matchAll(/^([A-Za-z][\w-]*)(?:\s[^:=]*)?:(?!=)/gm)) {
      out.push({ name: m[1], run: `just ${m[1]}`, source: "justfile" });
    }
  }
  const make = join(path, "Makefile");
  if (existsSync(make)) {
    for (const m of readFileSync(make, "utf8").matchAll(/^([A-Za-z][\w-]*):(?!=)/gm)) {
      out.push({ name: m[1], run: `make ${m[1]}`, source: "Makefile" });
    }
  }
  const composer = join(path, "composer.json");
  if (existsSync(composer)) {
    for (const name of Object.keys(table(readJson(composer).scripts))) {
      out.push({ name, run: `composer ${name}`, source: "composer.json" });
    }
  }
  const seen = new Set<string>();
  return out.filter((c) => (seen.has(c.name) ? false : (seen.add(c.name), true)));
}

function detectTests(path: string): TestDef[] {
  const pkg = join(path, "package.json");
  if (existsSync(pkg)) {
    const j = readJson(pkg);
    const scripts = table(j.scripts);
    const deps = { ...table(j.dependencies), ...table(j.devDependencies) };
    const pm = packageManager(path);
    if ("vitest" in deps) {
      return [{ name: "unit", run: `${pm === "npm run" ? "npx" : pm} vitest run --reporter=default --reporter=junit --outputFile.junit=.saturn/junit.xml`, report: ".saturn/junit.xml" }];
    }
    if ("jest" in deps) {
      return [{ name: "unit", run: `${pm === "npm run" ? "npx" : pm} jest --ci --reporters=default --reporters=jest-junit`, report: "junit.xml" }];
    }
    if (typeof scripts.test === "string") return [{ name: "unit", run: `${pm} test`, report: null }];
  }
  if (existsSync(join(path, "Cargo.toml"))) return [{ name: "unit", run: "cargo test", report: null }];
  if (existsSync(join(path, "pyproject.toml")) || existsSync(join(path, "pytest.ini"))) {
    return [{ name: "unit", run: "pytest --junitxml=.saturn/junit.xml", report: ".saturn/junit.xml" }];
  }
  if (existsSync(join(path, "phpunit.xml")) || existsSync(join(path, "phpunit.xml.dist"))) {
    return [{ name: "unit", run: "vendor/bin/phpunit --log-junit .saturn/junit.xml", report: ".saturn/junit.xml" }];
  }
  if (existsSync(join(path, "go.mod"))) return [{ name: "unit", run: "go test ./...", report: null }];
  return [];
}

function tomlString(s: string): string {
  return JSON.stringify(s);
}

export function suggestRepoConfig(path: string): string {
  const lines: string[] = ["# Saturn config for this repo. Commit it so every branch gets the same tools.", ""];
  const setup: string[] = [];
  if (existsSync(join(path, "pnpm-lock.yaml"))) setup.push("pnpm install");
  else if (existsSync(join(path, "package-lock.json"))) setup.push("npm ci");
  if (existsSync(join(path, "composer.json"))) setup.push("composer install");
  if (existsSync(join(path, ".env.example"))) setup.push("cp -n .env.example .env");
  if (setup.length) {
    lines.push("[setup]", `run = [${setup.map(tomlString).join(", ")}]`, "");
  }
  const cmds = detectCommands(path).filter((c) => !/^(test|pre|post)/.test(c.name)).slice(0, 12);
  if (cmds.length) {
    lines.push("[commands]");
    for (const c of cmds) lines.push(`${/^[\w-]+$/.test(c.name) ? c.name : tomlString(c.name)} = ${tomlString(c.run)}`);
    lines.push("");
  }
  for (const t of detectTests(path)) {
    lines.push(`[tests.${t.name}]`, `run = ${tomlString(t.run)}`);
    if (t.report) lines.push(`report = ${tomlString(t.report)}`);
    lines.push("");
  }
  const compose = ["compose.yaml", "compose.yml", "docker-compose.yml", "docker-compose.yaml"].find((f) => existsSync(join(path, f)));
  if (compose) lines.push("[services]", `compose = ${tomlString(compose)}`, "# ports = { API_PORT = 3000 }  # shifted by 100 per worktree; use ${API_PORT:-3000} in the compose file", "");
  return lines.join("\n");
}
