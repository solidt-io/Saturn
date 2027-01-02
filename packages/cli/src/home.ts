import { existsSync, readFileSync } from "node:fs";
import { homedir, hostname as osHostname } from "node:os";
import { join, resolve as pathResolve } from "node:path";
import { DEFAULT_PORT } from "@saturn/protocol";

export type Paths = {
  config: string;
  state: string;
  data: string;
};

function xdg(name: string, fallback: string): string {
  const value = process.env[name];
  if (value?.startsWith("/")) return value;
  return join(homedir(), fallback);
}

/** Match saturnd: SATURN_HOME overrides the XDG config/state/data split. */
export function paths(): Paths {
  const home = process.env.SATURN_HOME;
  if (home) {
    return {
      config: join(home, "config"),
      state: join(home, "state"),
      data: join(home, "data"),
    };
  }
  return {
    config: join(xdg("XDG_CONFIG_HOME", ".config"), "saturn"),
    state: join(xdg("XDG_STATE_HOME", ".local/state"), "saturn"),
    data: join(xdg("XDG_DATA_HOME", ".local/share"), "saturn"),
  };
}

export function readToken(p: Paths): string | null {
  const file = join(p.state, "token");
  if (!existsSync(file)) return null;
  const token = readFileSync(file, "utf8").trim();
  return token || null;
}

export function hostname(): string {
  try {
    return osHostname() || "localhost";
  } catch {
    return "localhost";
  }
}

function tableBody(config: string, name: string): string {
  const escaped = name.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
  return new RegExp(`(?:^|\\n)\\[${escaped}\\]([\\s\\S]*?)(?=\\n\\[|$)`).exec(config)?.[1] ?? "";
}

function tableString(config: string, table: string, key: string): string | null {
  const body = tableBody(config, table);
  const match = new RegExp(`^\\s*${key}\\s*=\\s*"([^"]*)"`, "m").exec(body);
  return match?.[1] ?? null;
}

function tableInt(config: string, table: string, key: string): number | null {
  const body = tableBody(config, table);
  const match = new RegExp(`^\\s*${key}\\s*=\\s*(-?\\d+)`, "m").exec(body);
  return match ? Number(match[1]) : null;
}

export type DaemonConfig = { host: string; port: number };

export function loadConfig(configDir: string): DaemonConfig {
  const file = join(configDir, "config.toml");
  const raw = existsSync(file) ? readFileSync(file, "utf8") : "";
  return {
    host: tableString(raw, "daemon", "host") ?? "127.0.0.1",
    port: tableInt(raw, "daemon", "port") ?? DEFAULT_PORT,
  };
}

/** Like path.resolve: absolute, with "." and ".." folded, without touching the filesystem. */
export function normalize(p: string): string {
  const resolved = pathResolve("/", p);
  return resolved === "/" ? "/" : resolved.replace(/\/+$/, "") || "/";
}

export function resolvePath(cwd: string, p: string): string {
  if (p.startsWith("/")) return normalize(p);
  return normalize(join(cwd, p));
}

export function reachUrl(host: string, port: number): string {
  const name =
    host === "0.0.0.0" || host === "::"
      ? hostname()
      : host.includes(":")
        ? `[${host}]`
        : host;
  return `ws://${name}:${port}`;
}

export function localOnly(url: string): boolean {
  return url.includes("127.0.0.1") || url.includes("localhost") || url.includes("[::1]");
}

export function pairLink(url: string, token: string): string {
  return `saturn://pair?url=${encodeURIComponent(url)}&token=${encodeURIComponent(token)}`;
}
