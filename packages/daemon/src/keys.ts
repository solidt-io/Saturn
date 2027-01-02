import { dlopen, FFIType } from "bun:ffi";
import {
  chmodSync,
  closeSync,
  existsSync,
  fsyncSync,
  linkSync,
  lstatSync,
  mkdirSync,
  openSync,
  readFileSync,
  renameSync,
  unlinkSync,
  writeSync,
} from "node:fs";
import { join } from "node:path";
import type { CustomAction, CustomBinding, KeyConfig } from "@saturn/protocol";

const MODS = ["Ctrl", "Alt", "Shift", "Meta"];
const FKEY = /^F([1-9]|1[0-2])$/;
const BARE_KEY = /^[A-Za-z0-9_-]+$/;
const ACTIONS = new Set<CustomAction>(["command", "test", "shell", "prompt", "view"]);
const LOCK_EX = 2;
const LOCK_NB = 4;
const LOCK_UN = 8;

const libc = dlopen(process.platform === "darwin" ? "libc.dylib" : "libc.so.6", {
  flock: { args: [FFIType.i32, FFIType.i32], returns: FFIType.i32 },
});

/** A binding needs Ctrl, Alt or Meta, or an F-key, so it never swallows plain typing in a terminal. */
export function validKeys(keys: string): boolean {
  const parts = keys.split("+");
  const key = parts.pop() ?? "";
  if (!key || MODS.includes(key) || parts.some((part) => !MODS.includes(part))) return false;
  return parts.some((part) => part !== "Shift") || FKEY.test(key);
}

export function keysFile(dir: string): string {
  return join(dir, "keys.toml");
}

function action(value: string): CustomAction | null {
  return ACTIONS.has(value as CustomAction) ? (value as CustomAction) : null;
}

function asObject(value: unknown): Record<string, unknown> | null {
  return value !== null && typeof value === "object" && !Array.isArray(value)
    ? (value as Record<string, unknown>)
    : null;
}

/** Keeps the bindings and custom entries that are valid and drops the rest. */
function clean(
  bindings: Record<string, unknown>,
  custom: unknown[],
): { bindings: [string, string][]; custom: CustomBinding[] } {
  const kept: [string, string][] = [];
  for (const [id, value] of Object.entries(bindings)) {
    if (typeof value === "string" && (value === "" || validKeys(value))) kept.push([id, value]);
  }
  const extras: CustomBinding[] = [];
  for (const raw of custom) {
    const row = asObject(raw);
    if (!row) continue;
    const keys = typeof row.keys === "string" ? row.keys : null;
    if (!keys || !validKeys(keys)) continue;
    const kind = typeof row.action === "string" ? action(row.action) : null;
    const value = typeof row.value === "string" && row.value ? row.value : null;
    if (!kind || !value) continue;
    const label = typeof row.label === "string" && row.label ? row.label : value;
    extras.push({ keys, label, action: kind, value });
  }
  return { bindings: kept, custom: extras };
}

function empty(path: string, error: string | null): KeyConfig {
  return { path, bindings: {}, custom: [], error };
}

function bindingsRecord(pairs: [string, string][]): Record<string, string> {
  const out: Record<string, string> = {};
  for (const [id, keys] of [...pairs].sort(([a], [b]) => (a < b ? -1 : a > b ? 1 : 0))) {
    out[id] = keys;
  }
  return out;
}

export function loadKeys(dir: string): KeyConfig {
  const path = keysFile(dir);
  if (!existsSync(path)) return empty(path, null);
  let text: string;
  try {
    text = readFileSync(path, "utf8");
  } catch (error) {
    const message = error instanceof Error ? error.message : String(error);
    return empty(path, `${path}: ${message.trim()}`);
  }
  let raw: unknown;
  try {
    raw = Bun.TOML.parse(text);
  } catch (error) {
    const message = error instanceof Error ? error.message : String(error);
    return empty(path, `${path}: ${message.trim()}`);
  }
  const table = asObject(raw) ?? {};
  const bindings = asObject(table.bindings) ?? {};
  const custom = Array.isArray(table.custom) ? table.custom : [];
  const cleaned = clean(bindings, custom);
  return {
    path,
    bindings: bindingsRecord(cleaned.bindings),
    custom: cleaned.custom,
    error: null,
  };
}

function tomlStr(value: string): string {
  return JSON.stringify(value).replaceAll("\x7f", "\\u007f");
}

function tomlKey(value: string): string {
  return BARE_KEY.test(value) ? value : tomlStr(value);
}

/** Writes { bindings, custom } in the same layout as the Rust daemon. */
export function stringify(bindings: [string, string][], custom: CustomBinding[]): string {
  const preamble = custom.length === 0 ? "custom = []\n" : "";
  const entries = bindings.map(([key, value]) => `${tomlKey(key)} = ${tomlStr(value)}\n`).join("");
  let tables = entries ? `[bindings]\n${entries}` : "[bindings]";
  let array = "";
  for (const item of custom) {
    if (array) array += "\n";
    array += "[[custom]]\n";
    for (const [key, value] of [
      ["keys", item.keys],
      ["label", item.label],
      ["action", item.action],
      ["value", item.value],
    ] as const) {
      array += `${key} = ${tomlStr(value)}\n`;
    }
  }
  if (array) tables += `\n${array}`;
  const out = preamble ? `${preamble}\n${tables}` : tables;
  return out.endsWith("\n") ? out : `${out}\n`;
}

function sameKeys(a: KeyConfig, b: KeyConfig): boolean {
  if (a.path !== b.path || a.error !== b.error) return false;
  const left = Object.keys(a.bindings).sort();
  const right = Object.keys(b.bindings).sort();
  if (left.length !== right.length) return false;
  for (let i = 0; i < left.length; i++) {
    const key = left[i]!;
    if (key !== right[i] || a.bindings[key] !== b.bindings[key]) return false;
  }
  if (a.custom.length !== b.custom.length) return false;
  return a.custom.every((item, index) => {
    const other = b.custom[index]!;
    return (
      item.keys === other.keys &&
      item.label === other.label &&
      item.action === other.action &&
      item.value === other.value
    );
  });
}

function asExpected(value: unknown): KeyConfig | undefined {
  if (value === undefined || value === null) return undefined;
  const row = asObject(value);
  if (!row || typeof row.path !== "string") throw new Error("invalid expected keys snapshot");
  const bindings = asObject(row.bindings);
  if (!bindings) throw new Error("invalid expected keys snapshot");
  const custom = Array.isArray(row.custom) ? row.custom : null;
  if (!custom) throw new Error("invalid expected keys snapshot");
  const error = row.error === null || typeof row.error === "string" ? row.error : undefined;
  if (error === undefined) throw new Error("invalid expected keys snapshot");
  const cleaned = clean(bindings, custom);
  if (cleaned.bindings.length !== Object.keys(bindings).length || cleaned.custom.length !== custom.length) {
    throw new Error("invalid expected keys snapshot");
  }
  return {
    path: row.path,
    bindings: bindingsRecord(cleaned.bindings),
    custom: cleaned.custom,
    error,
  };
}

function withConfigLock<T>(dir: string, fn: (fd: number) => T): T {
  mkdirSync(dir, { recursive: true });
  const fd = openSync(dir, "r");
  try {
    if (libc.symbols.flock(fd, LOCK_EX | LOCK_NB) !== 0) {
      throw new Error("Another Saturn window is saving settings. Try again.");
    }
    try {
      return fn(fd);
    } finally {
      libc.symbols.flock(fd, LOCK_UN);
    }
  } finally {
    closeSync(fd);
  }
}

/**
 * Saturn's key editor reads a complete snapshot before recording a chord.
 * Reject a stale edit from another window and preserve the original file if
 * an action is invalid. Legacy clients can still omit their base snapshot.
 */
export function saveChecked(
  dir: string,
  bindings: unknown,
  custom: unknown,
  expected?: unknown,
): KeyConfig {
  const snapshot = asExpected(expected);
  return withConfigLock(dir, (parent) => {
    const path = keysFile(dir);
    let previous: ReturnType<typeof lstatSync> | null = null;
    try {
      previous = lstatSync(path);
      if (!previous.isFile()) throw new Error("Expected a regular keys.toml file");
    } catch (error) {
      if ((error as NodeJS.ErrnoException).code !== "ENOENT") throw error;
    }
    const bindingMap = asObject(bindings) ?? {};
    const customList = Array.isArray(custom) ? custom : [];
    const cleaned = clean(bindingMap, customList);
    if (snapshot) {
      if (snapshot.error) throw new Error("Fix the invalid keys.toml before editing shortcuts");
      if (
        !asObject(bindings) ||
        Object.keys(bindingMap).length !== cleaned.bindings.length ||
        !Array.isArray(custom) ||
        custom.length !== cleaned.custom.length
      ) {
        throw new Error("Invalid shortcut. Use Ctrl, Alt or Meta with a key, or F1 through F12.");
      }
    }
    const text = `# Saturn keybindings. Edit here or under Settings in the app.\n# bindings overrides built-in actions by id ("" unbinds one); custom adds your own.\n\n${stringify(cleaned.bindings, cleaned.custom)}\n`;
    const temp = join(dir, `.keys.toml.${process.pid}.${Date.now()}.${Math.random().toString(16).slice(2)}`);
    const mode = previous ? previous.mode & 0o777 : null;
    const fd = openSync(temp, "wx", mode ?? 0o600);
    try {
      writeSync(fd, text);
      if (mode !== null) chmodSync(temp, mode);
      fsyncSync(fd);
    } finally {
      closeSync(fd);
    }
    try {
      if (snapshot && !sameKeys(loadKeys(dir), snapshot)) {
        throw new Error("keys.toml changed in another editor. Reload the shortcuts and retry.");
      }
      if (previous) renameSync(temp, path);
      else {
        linkSync(temp, path);
        unlinkSync(temp);
      }
    } catch (error) {
      try {
        unlinkSync(temp);
      } catch {
        /* already gone */
      }
      throw error;
    }
    fsyncSync(parent);
    return loadKeys(dir);
  });
}

export function saveKeys(dir: string, bindings: unknown, custom: unknown): KeyConfig {
  return saveChecked(dir, bindings, custom);
}
