import { existsSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { parse, stringify } from "smol-toml";
import type { CustomAction, CustomBinding, KeyConfig } from "@saturn/protocol";

const ACTIONS: CustomAction[] = ["command", "test", "shell", "prompt", "view"];
const MODS = ["Ctrl", "Alt", "Shift", "Meta"];

/** A binding needs Ctrl, Alt or Meta, or an F-key, so it never swallows plain typing in a terminal. */
export function validKeys(keys: string): boolean {
  const parts = keys.split("+");
  const key = parts.pop() ?? "";
  if (!key || MODS.includes(key) || parts.some((p) => !MODS.includes(p))) return false;
  return parts.some((p) => p !== "Shift") || /^F([1-9]|1[0-2])$/.test(key);
}

export function keysFile(dir: string): string {
  return join(dir, "keys.toml");
}

function clean(bindings: Record<string, unknown>, custom: unknown[]): { bindings: Record<string, string>; custom: CustomBinding[] } {
  const b: Record<string, string> = {};
  for (const [id, v] of Object.entries(bindings)) if (typeof v === "string" && (v === "" || validKeys(v))) b[id] = v;
  const c: CustomBinding[] = [];
  for (const raw of custom) {
    const x = (raw ?? {}) as Record<string, unknown>;
    if (typeof x.keys !== "string" || !validKeys(x.keys)) continue;
    if (typeof x.action !== "string" || !ACTIONS.includes(x.action as CustomAction) || typeof x.value !== "string" || !x.value) continue;
    c.push({ keys: x.keys, label: typeof x.label === "string" && x.label ? x.label : x.value, action: x.action as CustomAction, value: x.value });
  }
  return { bindings: b, custom: c };
}

export function loadKeys(dir: string): KeyConfig {
  const path = keysFile(dir);
  if (!existsSync(path)) return { path, bindings: {}, custom: [], error: null };
  try {
    const raw = parse(readFileSync(path, "utf8")) as Record<string, unknown>;
    const b = raw.bindings && typeof raw.bindings === "object" ? (raw.bindings as Record<string, unknown>) : {};
    return { path, ...clean(b, Array.isArray(raw.custom) ? raw.custom : []), error: null };
  } catch (e) {
    return { path, bindings: {}, custom: [], error: `${path}: ${(e as Error).message}` };
  }
}

export function saveKeys(dir: string, bindings: Record<string, string>, custom: CustomBinding[]): KeyConfig {
  const c = clean(bindings, custom);
  const body = stringify({ bindings: c.bindings, custom: c.custom });
  writeFileSync(keysFile(dir), `# Saturn keybindings. Edit here or under Settings in the app.\n# bindings overrides built-in actions by id ("" unbinds one); custom adds your own.\n\n${body}\n`);
  return loadKeys(dir);
}
