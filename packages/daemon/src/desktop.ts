import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { hostname, platform, cpus, totalmem, freemem, loadavg, uptime } from "node:os";
import type { AppConfig, KeyConfig, Usage } from "@saturn/protocol";
import { agentsFromConfig, fillModels, withInstalled } from "./drivers/models.ts";
import { saturnPaths, type SaturnPaths } from "./home.ts";
import { loadKeys, saveChecked } from "./keys.ts";
import { createPluginState, pluginState, setPlugin } from "./plugins.ts";

type Emit = (event: string, data: unknown) => void;

function read(path: string): string {
  return existsSync(path) ? readFileSync(path, "utf8") : "";
}

function isTable(value: unknown): value is Record<string, unknown> {
  if (!value || typeof value !== "object" || Array.isArray(value)) return false;
  const proto = Object.getPrototypeOf(value);
  return proto === Object.prototype || proto === null;
}

function readConfigTable(path: string): Record<string, unknown> {
  const text = read(path);
  if (!text.trim()) return {};
  try {
    const parsed = Bun.TOML.parse(text);
    return isTable(parsed) ? parsed : {};
  } catch {
    return {};
  }
}

/** Desktop bootstrap methods that do not need the full Rust runtime yet. */
export class DesktopService {
  private readonly paths: SaturnPaths;
  private emit: Emit;

  constructor(paths = saturnPaths(), emit: Emit = () => {}) {
    this.paths = paths;
    this.emit = emit;
  }

  supports(method: string): boolean {
    return (
      method === "agents.list" ||
      method === "keys.get" ||
      method === "keys.set" ||
      method === "app.get" ||
      method === "app.set" ||
      method === "plugins.get" ||
      method === "plugins.set" ||
      method === "plugins.create" ||
      method === "usage.get"
    );
  }

  setKeys(params: Record<string, unknown>): KeyConfig {
    const keys = saveChecked(
      this.paths.config,
      params.bindings,
      params.custom,
      params.expected,
    );
    this.emit("keys.changed", keys);
    return keys;
  }

  async handle(method: string, params: Record<string, unknown> = {}): Promise<unknown> {
    switch (method) {
      case "agents.list": {
        const list = withInstalled(
          agentsFromConfig(read(join(this.paths.config, "config.toml"))),
        );
        if (params.metadataOnly !== true) await fillModels(list);
        return list;
      }
      case "keys.get":
        return loadKeys(this.paths.config) satisfies KeyConfig;
      case "keys.set":
        return this.setKeys(params);
      case "app.get":
        return this.app();
      case "app.set":
        return this.setApp((params.patch ?? {}) as Record<string, unknown>);
      case "plugins.get":
        return pluginState(this.paths);
      case "plugins.set": {
        const state = setPlugin(this.paths, params);
        this.emit("plugins.changed", state);
        return state;
      }
      case "plugins.create": {
        const state = createPluginState(this.paths, params);
        this.emit("plugins.changed", state);
        return state;
      }
      case "usage.get":
        return {
          plans: [],
          machine: {
            name: hostname(),
            platform: platform(),
            cpu: cpus().length,
            memUsed: totalmem() - freemem(),
            memTotal: totalmem(),
            load: loadavg() as [number, number, number],
            agents: 0,
            sessions: 0,
            uptime: uptime(),
            pressure: {
              memory: false,
              cpu: false,
              io: false,
              disk: false,
              threads: [],
            },
          },
        } satisfies Usage;
      default:
        throw new Error(`Unknown desktop method: ${method}`);
    }
  }

  private app(): AppConfig {
    const parsed = readConfigTable(join(this.paths.config, "config.toml"));
    return isTable(parsed.app) ? (structuredClone(parsed.app) as AppConfig) : {};
  }

  private setApp(patch: Record<string, unknown>): AppConfig {
    const path = join(this.paths.config, "config.toml");
    const parsed = readConfigTable(path);
    const current: AppConfig = isTable(parsed.app)
      ? (structuredClone(parsed.app) as AppConfig)
      : {};
    let changed = false;
    for (const [key, value] of Object.entries(patch)) {
      if (!/^[A-Za-z0-9_]+$/.test(key)) throw new Error(`bad setting name ${JSON.stringify(key)}`);
      if (value === null) {
        if (key in current) {
          delete current[key];
          changed = true;
        }
        continue;
      }
      if (JSON.stringify(current[key]) !== JSON.stringify(value)) {
        current[key] = value;
        changed = true;
      }
    }
    if (changed) {
      parsed.app = current;
      mkdirSync(this.paths.config, { recursive: true });
      writeFileSync(path, `${Bun.TOML.stringify(parsed)}\n`);
      this.emit("app.changed", current);
    }
    return current;
  }
}
