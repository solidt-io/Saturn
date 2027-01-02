import {
  existsSync,
  mkdirSync,
  readdirSync,
  readFileSync,
  statSync,
  writeFileSync,
} from "node:fs";
import { hostname } from "node:os";
import { dirname, join, relative, sep } from "node:path";
import type {
  CustomAction,
  CustomBinding,
  KeyConfig,
  PluginCode,
  PluginInfo,
  PluginKind,
  PluginState,
  SyncBundle,
  SyncPart,
  SyncResult,
} from "@saturn/protocol";
import type { SaturnPaths } from "./home.ts";

const MAX_FILE = 2 << 20;
const MAX_TOTAL = 16 << 20;
const ID = /^[a-z0-9][a-z0-9_-]{0,63}$/;
const FKEY = /^F([1-9]|1[0-2])$/;
const MODS = new Set(["Ctrl", "Alt", "Shift", "Meta"]);
const ACTIONS = new Set<CustomAction>(["command", "test", "shell", "prompt", "view"]);
const PARTS = new Set<SyncPart>(["app", "keys", "plugins"]);

type TomlTable = Record<string, unknown>;
type Emit = (event: string, data: unknown) => void;

const BUILTIN: { id: string; manifest: string; css: string }[] = [
  {
    id: "nord",
    manifest: 'name = "Nord"\ndescription = "Cool arctic blues, dark and light."\nversion = "1.0.0"\nkind = "theme"\n',
    css: "",
  },
  {
    id: "paper",
    manifest: 'name = "Paper"\ndescription = "Warm paper and ink, with a serif for reading."\nversion = "1.0.0"\nkind = "theme"\n',
    css: "",
  },
];

function loadBuiltins(): void {
  const roots = [
    join(import.meta.dir, "../plugins"),
    join(import.meta.dir, "../../../crates/saturn-tools/plugins"),
    join(import.meta.dir, "../../../../crates/saturn-tools/plugins"),
  ];
  for (const root of roots) {
    if (!existsSync(join(root, "nord/style.css"))) continue;
    for (const item of BUILTIN) {
      try {
        item.manifest = readFileSync(join(root, item.id, "plugin.toml"), "utf8");
        item.css = readFileSync(join(root, item.id, "style.css"), "utf8");
      } catch {
        // Keep the fallback manifest when a checkout is missing a builtin file.
      }
    }
    return;
  }
}

loadBuiltins();

function own(key: string): boolean {
  return key.startsWith("sync_");
}

function validId(id: string): boolean {
  return ID.test(id);
}

function keysFile(config: string): string {
  return join(config, "keys.toml");
}

function pluginsDir(config: string): string {
  return join(config, "plugins");
}

function configFile(config: string): string {
  return join(config, "config.toml");
}

function isTable(value: unknown): value is TomlTable {
  if (!value || typeof value !== "object" || Array.isArray(value)) return false;
  const proto = Object.getPrototypeOf(value);
  return proto === Object.prototype || proto === null;
}

function jsonValue(value: unknown): unknown {
  if (value == null) return value;
  if (typeof value === "bigint") {
    const n = Number(value);
    return Number.isSafeInteger(n) ? n : value.toString();
  }
  if (typeof value === "object") {
    if (value instanceof Date) return value.toISOString();
    if (typeof (value as { toJSON?: () => unknown }).toJSON === "function" && !Array.isArray(value) && !isTable(value)) {
      return (value as { toJSON: () => unknown }).toJSON();
    }
    if (Array.isArray(value)) return value.map(jsonValue);
    const out: TomlTable = {};
    for (const [key, item] of Object.entries(value as TomlTable)) out[key] = jsonValue(item);
    return out;
  }
  return value;
}

function asTable(value: unknown): TomlTable {
  const json = jsonValue(value);
  return isTable(json) ? json : {};
}

function readRaw(config: string): TomlTable {
  const path = configFile(config);
  if (!existsSync(path)) return {};
  const parsed = Bun.TOML.parse(readFileSync(path, "utf8"));
  return isTable(parsed) ? parsed : {};
}

function writeRaw(config: string, raw: TomlTable): void {
  mkdirSync(config, { recursive: true });
  writeFileSync(configFile(config), `${Bun.TOML.stringify(raw)}\n`);
}

function table(raw: TomlTable, key: string): TomlTable {
  return isTable(raw[key]) ? (raw[key] as TomlTable) : {};
}

function subTable(raw: TomlTable, key: string): TomlTable {
  if (!isTable(raw[key])) raw[key] = {};
  return raw[key] as TomlTable;
}

function sharedApp(raw: TomlTable): TomlTable {
  const out: TomlTable = {};
  for (const [key, value] of Object.entries(table(raw, "app"))) {
    if (!own(key)) out[key] = jsonValue(value);
  }
  return out;
}

function sortValue(value: unknown): unknown {
  if (Array.isArray(value)) return value.map(sortValue);
  if (!isTable(value)) return value;
  const out: TomlTable = {};
  for (const key of Object.keys(value).sort()) out[key] = sortValue(value[key]);
  return out;
}

function same(a: unknown, b: unknown): boolean {
  return JSON.stringify(sortValue(jsonValue(a))) === JSON.stringify(sortValue(jsonValue(b)));
}

function toTable(value: unknown, what: string): TomlTable {
  if (!isTable(value)) throw new Error(`${what} is not a table`);
  try {
    const parsed = asTable(Bun.TOML.parse(Bun.TOML.stringify(value)));
    if (!isTable(parsed)) throw new Error(`${what} is not a table`);
    return parsed;
  } catch (error) {
    const message = error instanceof Error ? error.message : String(error);
    throw new Error(`${what} is not valid: ${message}`);
  }
}

function strOf(tableValue: TomlTable, key: string): string | null {
  const value = tableValue[key];
  return typeof value === "string" && value.trim() ? value : null;
}

function machineName(raw: TomlTable): string {
  return strOf(table(raw, "daemon"), "name") ?? hostname();
}

function appSettings(raw: TomlTable): TomlTable {
  return asTable(table(raw, "app"));
}

function walk(root: string, dir: string, out: { path: string; text: string }[], total: { n: number }): void {
  let entries;
  try {
    entries = readdirSync(dir, { withFileTypes: true });
  } catch {
    return;
  }
  entries.sort((a, b) => (a.name < b.name ? -1 : a.name > b.name ? 1 : 0));
  for (const entry of entries) {
    if (entry.name.startsWith(".")) continue;
    const path = join(dir, entry.name);
    if (entry.isDirectory()) {
      walk(root, path, out, total);
      continue;
    }
    if (!entry.isFile()) continue;
    let size = 0;
    try {
      size = statSync(path).size;
    } catch {
      continue;
    }
    if (size > MAX_FILE) continue;
    let text: string;
    try {
      const buf = readFileSync(path);
      text = buf.toString("utf8");
      if (!Buffer.from(text, "utf8").equals(buf)) continue;
    } catch {
      continue;
    }
    total.n += Buffer.byteLength(text);
    if (total.n > MAX_TOTAL) throw new Error(`the plugins folder is over ${MAX_TOTAL >> 20} MB`);
    out.push({ path: relative(root, path).split(sep).join("/"), text });
  }
}

function components(path: string): string[] | null {
  if (!path || path.startsWith("/") || path.includes("\0")) return null;
  const parts: string[] = [];
  for (const part of path.split("/")) {
    if (!part) continue;
    if (part === "." || part === "..") return null;
    parts.push(part);
  }
  return parts;
}

/** A path inside the plugins folder that starts with a plugin's folder and cannot climb out of it. */
export function safePluginPath(path: string): boolean {
  const parts = components(path);
  if (!parts || parts.length < 2) return false;
  return validId(parts[0]!) && parts.every((part) => part !== "." && part !== "..");
}

export function exportSync(config: string, machine: string, parts: SyncPart[]): SyncBundle {
  const raw = readRaw(config);
  const bundle: SyncBundle = { machine, app: null, keys: null, plugins: null };
  for (const part of parts) {
    if (part === "app") bundle.app = sharedApp(raw);
    else if (part === "keys") {
      try {
        bundle.keys = readFileSync(keysFile(config), "utf8");
      } catch {
        bundle.keys = "";
      }
    } else if (part === "plugins") {
      const dir = pluginsDir(config);
      const files: { path: string; text: string }[] = [];
      walk(dir, dir, files, { n: 0 });
      bundle.plugins = { config: asTable(table(raw, "plugins")), files };
    }
  }
  return bundle;
}

/** Writes what the bundle holds and reports what changed. Nothing is written, so nothing is announced, when a part is
 * already the same, which keeps two machines that sync to each other from echoing forever. Plugin files are added or
 * replaced but never deleted. */
export function importSync(config: string, bundle: SyncBundle): SyncResult {
  for (const file of bundle.plugins?.files ?? []) {
    if (!safePluginPath(file.path)) {
      throw new Error(`a plugin file path is not allowed: ${JSON.stringify(file.path)}`);
    }
  }
  const result: SyncResult = { app: false, keys: false, plugins: false, files: 0 };
  const raw = readRaw(config);
  let dirty = false;
  if (bundle.app) {
    const theirs = toTable(bundle.app, "app settings");
    if (!same(theirs, sharedApp(raw))) {
      const app = subTable(raw, "app");
      for (const key of Object.keys(app)) {
        if (!own(key)) delete app[key];
      }
      Object.assign(app, theirs);
      result.app = true;
      dirty = true;
    }
  }
  if (bundle.keys != null) {
    try {
      Bun.TOML.parse(bundle.keys);
    } catch (error) {
      const message = error instanceof Error ? error.message : String(error);
      throw new Error(`keys.toml from the other machine: ${message}`);
    }
    let current = "";
    try {
      current = readFileSync(keysFile(config), "utf8");
    } catch {
      current = "";
    }
    if (current !== bundle.keys) {
      mkdirSync(config, { recursive: true });
      writeFileSync(keysFile(config), bundle.keys);
      result.keys = true;
    }
  }
  if (bundle.plugins) {
    const theirs = toTable(bundle.plugins.config, "[plugins]");
    if (!same(theirs, table(raw, "plugins"))) {
      raw.plugins = theirs;
      result.plugins = true;
      dirty = true;
    }
    const dir = pluginsDir(config);
    for (const file of bundle.plugins.files) {
      const dest = join(dir, file.path);
      let current: string | null = null;
      try {
        current = readFileSync(dest, "utf8");
      } catch {
        current = null;
      }
      if (current === file.text) continue;
      mkdirSync(dirname(dest), { recursive: true });
      writeFileSync(dest, file.text);
      result.files += 1;
      result.plugins = true;
    }
  }
  if (dirty) writeRaw(config, raw);
  return result;
}

function validKeys(keys: string): boolean {
  const parts = keys.split("+");
  const key = parts.pop() ?? "";
  if (!key || MODS.has(key) || parts.some((part) => !MODS.has(part))) return false;
  return parts.some((part) => part !== "Shift") || FKEY.test(key);
}

function actionOf(value: string | undefined): CustomAction | null {
  return value && ACTIONS.has(value as CustomAction) ? (value as CustomAction) : null;
}

export function loadKeys(config: string): KeyConfig {
  const path = keysFile(config);
  const empty = (error: string | null): KeyConfig => ({
    path,
    bindings: {},
    custom: [],
    error,
  });
  if (!existsSync(path)) return empty(null);
  let raw: TomlTable;
  try {
    raw = asTable(Bun.TOML.parse(readFileSync(path, "utf8")));
  } catch (error) {
    const message = error instanceof Error ? error.message : String(error);
    return empty(`${path}: ${message.trim()}`);
  }
  const bindingsIn = isTable(raw.bindings) ? raw.bindings : {};
  const customIn = Array.isArray(raw.custom) ? raw.custom : [];
  const bindings: Record<string, string> = {};
  for (const [id, value] of Object.entries(bindingsIn)) {
    if (typeof value === "string" && (value === "" || validKeys(value))) bindings[id] = value;
  }
  const custom: CustomBinding[] = [];
  for (const item of customIn) {
    if (!isTable(item)) continue;
    const keys = typeof item.keys === "string" ? item.keys : "";
    const action = actionOf(typeof item.action === "string" ? item.action : undefined);
    const value = typeof item.value === "string" ? item.value : "";
    if (!validKeys(keys) || !action || !value) continue;
    const label = typeof item.label === "string" && item.label ? item.label : value;
    custom.push({ keys, label, action, value });
  }
  return { path, bindings, custom, error: null };
}

function parseManifest(id: string, text: string): { name: string; description: string; version: string; kind: PluginKind } {
  const parsed = asTable(Bun.TOML.parse(text));
  const field = (key: string) => (typeof parsed[key] === "string" ? parsed[key].trim() : "");
  const kindRaw = field("kind");
  if (kindRaw && kindRaw !== "theme" && kindRaw !== "plugin") {
    throw new Error(`kind is "theme" or "plugin", not ${JSON.stringify(kindRaw)}`);
  }
  const name = field("name");
  return {
    name: name || id,
    description: field("description"),
    version: field("version"),
    kind: kindRaw === "theme" ? "theme" : "plugin",
  };
}

function readPluginFile(path: string): string | null {
  try {
    const meta = statSync(path);
    if (!meta.isFile()) return null;
    if (meta.size > MAX_FILE) throw new Error(`${path.slice(path.lastIndexOf("/") + 1)} is over 2 MB`);
    return readFileSync(path, "utf8");
  } catch (error) {
    if ((error as NodeJS.ErrnoException).code === "ENOENT") return null;
    throw error;
  }
}

export function pluginState(config: string): PluginState {
  const raw = existsSync(configFile(config)) ? readRaw(config) : {};
  const pluginsCfg = table(raw, "plugins");
  const enabled = Array.isArray(pluginsCfg.enabled)
    ? pluginsCfg.enabled.filter((item): item is string => typeof item === "string")
    : [];
  const theme = typeof pluginsCfg.theme === "string" ? pluginsCfg.theme : null;
  const dir = pluginsDir(config);
  const sources = new Map<string, { builtin: boolean; dir?: string; manifest: string; css?: string }>();
  for (const item of BUILTIN) sources.set(item.id, { builtin: true, manifest: item.manifest, css: item.css });
  try {
    for (const entry of readdirSync(dir, { withFileTypes: true })) {
      const id = entry.name;
      if (!validId(id) || !existsSync(join(dir, id, "plugin.toml"))) continue;
      sources.set(id, { builtin: false, dir: join(dir, id), manifest: readFileSync(join(dir, id, "plugin.toml"), "utf8") });
    }
  } catch {
    // No plugins folder yet.
  }
  const plugins: PluginInfo[] = [];
  const code: { rank: number; code: PluginCode }[] = [];
  for (const id of [...sources.keys()].sort()) {
    const src = sources.get(id)!;
    let manifest;
    let error: string | null = null;
    try {
      manifest = parseManifest(id, src.manifest);
    } catch (err) {
      error = `plugin.toml: ${err instanceof Error ? err.message : String(err)}`;
      manifest = { name: id, description: "", version: "", kind: "plugin" as PluginKind };
    }
    const cssPath = src.dir ? join(src.dir, "style.css") : "";
    const jsPath = src.dir ? join(src.dir, "main.js") : "";
    const css = src.builtin ? !!src.css : existsSync(cssPath);
    const js = src.builtin ? false : existsSync(jsPath);
    if (!error && !css && !js) error = "no style.css or main.js";
    const rank =
      manifest.kind === "theme" ? (theme === id ? 0 : null) : enabled.includes(id) ? enabled.indexOf(id) + 1 : null;
    if (rank != null && !error) {
      try {
        code.push({
          rank,
          code: {
            id,
            css: src.builtin ? src.css || null : readPluginFile(cssPath),
            js: src.builtin ? null : readPluginFile(jsPath),
          },
        });
      } catch (err) {
        error = err instanceof Error ? err.message : String(err);
      }
    }
    plugins.push({
      builtin: src.builtin,
      active: rank != null,
      id,
      name: manifest.name,
      description: manifest.description,
      version: manifest.version,
      kind: manifest.kind,
      css,
      js,
      error,
    });
  }
  code.sort((a, b) => a.rank - b.rank);
  return { dir, theme, plugins, code: code.map((item) => item.code) };
}

function asParts(value: unknown): SyncPart[] {
  if (!Array.isArray(value)) throw new Error("parts must be an array");
  return value.map((part) => {
    if (typeof part !== "string" || !PARTS.has(part as SyncPart)) {
      throw new Error(`unknown sync part ${JSON.stringify(part)}`);
    }
    return part as SyncPart;
  });
}

function asBundle(value: unknown): SyncBundle {
  if (!isTable(value)) throw new Error("bundle is required");
  if (value.keys != null && typeof value.keys !== "string") {
    throw new Error("bundle.keys must be a string");
  }
  let plugins: SyncBundle["plugins"] = null;
  if (value.plugins != null) {
    if (!isTable(value.plugins)) throw new Error("bundle.plugins must be a table");
    const filesIn = value.plugins.files;
    if (filesIn != null && !Array.isArray(filesIn)) throw new Error("bundle.plugins.files must be an array");
    const files = (Array.isArray(filesIn) ? filesIn : []).map((file, index) => {
      if (!isTable(file) || typeof file.path !== "string" || typeof file.text !== "string") {
        throw new Error(`bundle.plugins.files[${index}] needs path and text`);
      }
      return { path: file.path, text: file.text };
    });
    plugins = {
      config: isTable(value.plugins.config) ? (value.plugins.config as Record<string, unknown>) : {},
      files,
    };
  }
  return {
    machine: typeof value.machine === "string" ? value.machine : "",
    app: value.app == null ? null : (value.app as Record<string, unknown>),
    keys: value.keys == null ? null : value.keys,
    plugins,
  };
}

/** Copies settings between machines: app settings, keys.toml, and the plugins folder. */
export class SyncService {
  private readonly paths: SaturnPaths;
  private readonly emit: Emit;

  constructor(paths: SaturnPaths, emit: Emit = () => {}) {
    this.paths = paths;
    this.emit = emit;
  }

  supports(method: string): boolean {
    return method === "sync.export" || method === "sync.import";
  }

  handle(method: string, params: Record<string, unknown> = {}): unknown {
    if (method === "sync.export") {
      const raw = existsSync(configFile(this.paths.config)) ? readRaw(this.paths.config) : {};
      return exportSync(this.paths.config, machineName(raw), asParts(params.parts));
    }
    if (method === "sync.import") {
      const result = importSync(this.paths.config, asBundle(params.bundle));
      const raw = existsSync(configFile(this.paths.config)) ? readRaw(this.paths.config) : {};
      if (result.app) this.emit("app.changed", appSettings(raw));
      if (result.keys) this.emit("keys.changed", loadKeys(this.paths.config));
      if (result.plugins) this.emit("plugins.changed", pluginState(this.paths.config));
      return result;
    }
    throw new Error(`Unknown sync method: ${method}`);
  }
}
