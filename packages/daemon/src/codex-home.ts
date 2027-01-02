import { realpathSync } from "node:fs";
import { dirname, join } from "node:path";

/** Codex home whose threads this one links to, when only the login is its own. */
export function sharedCodexHome(homeDir: string): string | null {
  try {
    const own = realpathSync(homeDir);
    const sessions = realpathSync(join(own, "sessions"));
    const shared = dirname(sessions);
    return shared !== own ? shared : null;
  } catch {
    return null;
  }
}

export function codexEnv(homeDir: string): Record<string, string> {
  const envVars: Record<string, string> = { CODEX_HOME: homeDir };
  const shared = sharedCodexHome(homeDir);
  if (shared) envVars.CODEX_SQLITE_HOME = shared;
  return envVars;
}
