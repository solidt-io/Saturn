import { Database } from "bun:sqlite";
import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { homedir } from "node:os";
import { join } from "node:path";

export type SaturnPaths = {
  home: string | null;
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
export function saturnPaths(home = process.env.SATURN_HOME): SaturnPaths {
  if (home) {
    return {
      home,
      config: join(home, "config"),
      state: join(home, "state"),
      data: join(home, "data"),
    };
  }
  return {
    home: null,
    config: join(xdg("XDG_CONFIG_HOME", ".config"), "saturn"),
    state: join(xdg("XDG_STATE_HOME", ".local/state"), "saturn"),
    data: join(xdg("XDG_DATA_HOME", ".local/share"), "saturn"),
  };
}

export function tokenPath(paths = saturnPaths()): string {
  return join(paths.state, "token");
}

export function databasePath(paths = saturnPaths()): string {
  return join(paths.state, "saturn.db");
}

export function readSaturnToken(paths = saturnPaths()): string {
  const path = tokenPath(paths);
  if (!existsSync(path)) throw new Error(`Saturn token missing: ${path}`);
  const token = readFileSync(path, "utf8").trim();
  if (!token) throw new Error(`Saturn token missing: ${path}`);
  return token;
}

export function ensureSaturnToken(paths = saturnPaths()): string {
  try {
    return readSaturnToken(paths);
  } catch {
    mkdirSync(paths.state, { recursive: true });
    const token = Buffer.from(crypto.getRandomValues(new Uint8Array(24))).toString(
      "base64url",
    );
    writeFileSync(tokenPath(paths), `${token}\n`, { mode: 0o600 });
    return token;
  }
}

export function openSaturnDatabase(path = databasePath()): Database {
  const db = new Database(path, { create: true, readwrite: true });
  db.run("pragma busy_timeout = 5000");
  db.run("pragma foreign_keys = ON");
  return db;
}
