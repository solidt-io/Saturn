import { spawnSync } from "node:child_process";
import { chmodSync, existsSync, mkdirSync, readFileSync, renameSync, statSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import type { Ctx } from "./cli.ts";

const HELP = `saturn desktop [--rune | --legacy]
saturn desktop --set-default rune|legacy
saturn desktop --status
saturn desktop --check    Inspect local classic plugins and keys without starting either client
saturn desktop --rune [--live | --sample] [--bundled | --ui FILE | --profile NAME] [--window-id NAME]

Rune opens an existing daemon connection by default. Use --sample for an isolated
session. The client preference affects 'saturn desktop' only. --legacy opens the
shipping client, and --bundled bypasses a broken personal desktop layout.`;

type Client = "legacy" | "rune";

function parseClient(name: string): Client {
  if (name === "legacy" || name === "rune") return name;
  throw new Error("expected a desktop client named rune or legacy");
}

function preference(path: string): Client {
  if (!existsSync(path)) return "legacy";
  return parseClient(readFileSync(path, "utf8").trim());
}

function store(client: Client, path: string): void {
  const config = dirname(path);
  mkdirSync(config, { recursive: true });
  const tmp = join(config, `.desktop-client.${process.pid}.tmp`);
  writeFileSync(tmp, `${client}\n`, { mode: 0o600 });
  try {
    chmodSync(tmp, 0o600);
    renameSync(tmp, path);
  } catch (e) {
    try {
      writeFileSync(tmp, "");
    } catch {
      /* ignore */
    }
    throw e;
  }
}

function installed(path: string): boolean {
  try {
    const m = statSync(path);
    return m.isFile() && (m.mode & 0o111) !== 0;
  } catch {
    return false;
  }
}

function onPath(name: string): string | undefined {
  for (const dir of (process.env.PATH ?? "").split(":")) {
    if (!dir.startsWith("/")) continue;
    const p = join(dir, name);
    if (installed(p)) return p;
  }
  return undefined;
}

function executable(client: Client, ctx: Ctx): string | undefined {
  const name = client === "rune" ? "saturn-rune" : "saturn-desktop";
  const beside = process.execPath ? join(dirname(process.argv[1] ?? process.execPath), name) : undefined;
  const adjacent = beside && installed(beside) ? beside : undefined;
  if (client === "legacy") return onPath(name) ?? adjacent;
  const native = join(ctx.paths.data, "native/current/bin", name);
  return adjacent ?? (installed(native) ? native : undefined) ?? onPath(name);
}

function nameOk(value: string): boolean {
  return (
    value.length > 0 &&
    value.length <= 80 &&
    /^[a-z0-9]/.test(value) &&
    !value.includes("..") &&
    /^[a-z0-9._-]+$/.test(value)
  );
}

export function desktopOptions(args: string[]): { selected: Client | null; flags: string[] } {
  let selected: Client | null = null;
  const flags: string[] = [];
  let mode: string | null = null;
  let layout = false;
  for (let i = 0; i < args.length; i++) {
    const flag = args[i]!;
    if ((flag === "--rune" || flag === "--legacy") && selected === null) {
      selected = parseClient(flag.slice(2));
    } else if ((flag === "--live" || flag === "--sample") && mode === null) {
      mode = flag;
    } else if ((flag === "--profile" || flag === "--window-id") && !flags.includes(flag) && (flag !== "--profile" || !layout)) {
      const name = args[++i];
      if (!name || !nameOk(name) || (flag === "--profile" && name === "startup")) {
        throw new Error(`${flag} needs a lowercase name`);
      }
      layout = layout || flag === "--profile";
      flags.push(flag, name);
    } else if (flag === "--bundled" && !layout) {
      layout = true;
      flags.push(flag);
    } else if (flag === "--ui" && !layout) {
      layout = true;
      const path = args[++i];
      if (!path || path.startsWith("--")) throw new Error("--ui needs a file name");
      flags.push(flag, path);
    } else {
      throw new Error(HELP);
    }
  }
  if (flags.length || mode) {
    if (selected === "legacy") throw new Error("Rune options cannot be used with --legacy");
    selected = "rune";
  }
  if (selected !== "legacy") flags.unshift(mode ?? "--live");
  return { selected, flags };
}

export function desktopRun(args: string[], ctx: Ctx, out: { write(s: string): void }): number {
  const path = join(ctx.paths.config, "desktop-client");
  if (args.length === 1 && (args[0] === "--help" || args[0] === "-h" || args[0] === "help")) {
    out.write(`${HELP}\n`);
    return 0;
  }
  if (args.length === 1 && args[0] === "--check") {
    out.write(`${JSON.stringify({ classicOnly: 0, review: 0, plugins: [], note: "plugin migration report is not ported yet" }, null, 2)}\n`);
    return 0;
  }
  if (args.length === 2 && args[0] === "--set-default") {
    const client = parseClient(args[1]!);
    store(client, path);
    out.write(`${client}\n`);
    return 0;
  }
  if (args.length === 1 && args[0] === "--status") {
    out.write(
      `${JSON.stringify({
        default: preference(path),
        rune: executable("rune", ctx) ?? null,
        legacy: executable("legacy", ctx) ?? null,
      })}\n`,
    );
    return 0;
  }
  const { selected, flags } = desktopOptions(args);
  let client = selected ?? preference(path);
  let exe = executable(client, ctx);
  if (client === "rune" && selected === null && !exe) {
    console.error("saturn: the selected Rune client is unavailable, trying saturn-desktop");
    client = "legacy";
    exe = executable(client, ctx);
  }
  if (!exe) {
    throw new Error(
      client === "legacy"
        ? "saturn-desktop is unavailable. Install the shipping client or use saturn desktop --rune."
        : "saturn-rune is unavailable. Install the native package or use saturn desktop --legacy.",
    );
  }
  const result = spawnSync(exe, client === "rune" ? flags : [], { stdio: "inherit" });
  if (result.error) throw new Error(`could not launch ${exe}: ${result.error.message}`);
  return result.status ?? 1;
}
