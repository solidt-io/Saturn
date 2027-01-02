export type Json = Record<string, unknown>;

const EMPTY: Json = {};

export function asObj(value: unknown): Json {
  return value && typeof value === "object" && !Array.isArray(value)
    ? (value as Json)
    : EMPTY;
}

export function val(obj: Json, key: string): unknown {
  return Object.prototype.hasOwnProperty.call(obj, key) ? obj[key] : undefined;
}

export function str(obj: Json, key: string): string {
  const value = val(obj, key);
  return typeof value === "string" ? value : "";
}

export function obj(parent: Json, key: string): Json {
  return asObj(val(parent, key));
}

export function arr(parent: Json, key: string): unknown[] {
  const value = val(parent, key);
  return Array.isArray(value) ? value : [];
}

export function truthy(value: unknown): boolean {
  if (value == null || value === false) return false;
  if (value === true) return true;
  if (typeof value === "number") return value !== 0;
  if (typeof value === "string") return value.length > 0;
  return true;
}

export function jsString(value: unknown): string {
  if (typeof value === "string") return value;
  if (value == null) return "null";
  if (Array.isArray(value)) {
    return value.map((item) => (item == null ? "" : jsString(item))).join(",");
  }
  if (typeof value === "object") return "[object Object]";
  return String(value);
}

export function stringify(value: unknown): string {
  if (value == null) return "";
  if (typeof value === "string") return value;
  return JSON.stringify(value, null, 2) ?? "";
}

export function truncate(text: string, n: number): string {
  return [...text].slice(0, n).join("");
}

export function rel(path: string, cwd: string): string {
  return path.startsWith(`${cwd}/`) ? path.slice(cwd.length + 1) : path;
}
