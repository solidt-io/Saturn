import { homedir } from "node:os";
import { join, resolve } from "node:path";
import { mkdirSync } from "node:fs";

function xdg(name: string, fallback: string): string {
  const v = process.env[name];
  return v && v.startsWith("/") ? v : join(homedir(), fallback);
}

export interface Paths {
  config: string;
  state: string;
  data: string;
}

export function paths(): Paths {
  const root = process.env.SATURN_HOME;
  if (root) {
    return { config: join(root, "config"), state: join(root, "state"), data: join(root, "data") };
  }
  return {
    config: join(xdg("XDG_CONFIG_HOME", ".config"), "saturn"),
    state: join(xdg("XDG_STATE_HOME", ".local/state"), "saturn"),
    data: join(xdg("XDG_DATA_HOME", ".local/share"), "saturn"),
  };
}

export function ensureDirs(p: Paths): void {
  for (const d of [p.config, p.state, p.data, join(p.state, "scrollback"), join(p.data, "worktrees")]) {
    mkdirSync(d, { recursive: true });
  }
}

export function expandHome(p: string): string {
  if (p === "~") return homedir();
  if (p.startsWith("~/")) return join(homedir(), p.slice(2));
  return resolve(p);
}

export function tildify(p: string): string {
  const h = homedir();
  return p === h ? "~" : p.startsWith(h + "/") ? "~" + p.slice(h.length) : p;
}
