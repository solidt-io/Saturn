import { randomBytes } from "node:crypto";
import { chmodSync, existsSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import type { Paths } from "./paths.ts";

export function tokenFile(p: Paths): string {
  return join(p.state, "token");
}

export function readToken(p: Paths): string | null {
  const f = tokenFile(p);
  return existsSync(f) ? readFileSync(f, "utf8").trim() : null;
}

export function ensureToken(p: Paths): string {
  const existing = readToken(p);
  if (existing) return existing;
  const t = randomBytes(24).toString("base64url");
  writeFileSync(tokenFile(p), t + "\n", { mode: 0o600 });
  chmodSync(tokenFile(p), 0o600);
  return t;
}
