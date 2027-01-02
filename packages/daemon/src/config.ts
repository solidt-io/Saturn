import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { homedir } from "node:os";
import { join } from "node:path";
import type { SaturnPaths } from "./home.ts";

export function configPath(paths: SaturnPaths): string {
  return join(paths.config, "config.toml");
}

export function readConfig(paths: SaturnPaths): string {
  const path = configPath(paths);
  return existsSync(path) ? readFileSync(path, "utf8") : "";
}

export function writeConfig(paths: SaturnPaths, text: string): void {
  mkdirSync(paths.config, { recursive: true });
  writeFileSync(configPath(paths), text.endsWith("\n") ? text : `${text}\n`);
}

export function tableBody(config: string, name: string): string {
  const escaped = name.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
  return new RegExp(`(?:^|\\n)\\[${escaped}\\]([\\s\\S]*?)(?=\\n\\[|$)`).exec(config)?.[1] ?? "";
}

export function tableString(config: string, table: string, key: string): string | null {
  const body = tableBody(config, table);
  const match = new RegExp(`^\\s*${key}\\s*=\\s*"([^"]*)"`, "m").exec(body);
  return match?.[1] ?? null;
}

export function tableBool(config: string, table: string, key: string): boolean | null {
  const body = tableBody(config, table);
  const match = new RegExp(`^\\s*${key}\\s*=\\s*(true|false)`, "m").exec(body);
  if (!match) return null;
  return match[1] === "true";
}

export function tableInt(config: string, table: string, key: string): number | null {
  const body = tableBody(config, table);
  const match = new RegExp(`^\\s*${key}\\s*=\\s*(-?\\d+)`, "m").exec(body);
  return match ? Number(match[1]) : null;
}

function formatValue(value: string | number | boolean | null): string | null {
  if (value === null) return null;
  if (typeof value === "boolean") return value ? "true" : "false";
  if (typeof value === "number") return String(value);
  return JSON.stringify(value);
}

export function setTable(
  config: string,
  table: string,
  values: Record<string, string | number | boolean | null | undefined>,
): string {
  const escaped = table.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
  const header = `[${table}]`;
  const block = new RegExp(`(?:^|\\n)(\\[${escaped}\\][\\s\\S]*?)(?=\\n\\[|$)`);
  const existing = block.exec(config);
  let body = existing?.[1] ?? `${existing ? "" : header}\n`;
  if (!existing) body = `${header}\n`;
  else if (!body.startsWith("[")) body = `${header}${body}`;
  for (const [key, raw] of Object.entries(values)) {
    if (raw === undefined) continue;
    const formatted = formatValue(raw);
    const line = formatted === null ? null : `${key} = ${formatted}`;
    const keyRe = new RegExp(`^\\s*${key}\\s*=\\s*.*$`, "m");
    if (line === null) {
      body = body.replace(keyRe, "").replace(/\n{3,}/g, "\n\n");
    } else if (keyRe.test(body)) {
      body = body.replace(keyRe, line);
    } else {
      body = `${body.replace(/\s*$/, "")}\n${line}\n`;
    }
  }
  if (existing) return config.replace(block, (full) => (full.startsWith("\n") ? `\n${body.trimEnd()}` : body.trimEnd()));
  const trimmed = config.replace(/\s*$/, "");
  return `${trimmed}${trimmed ? "\n\n" : ""}${body.trimEnd()}\n`;
}

export function removeTable(config: string, table: string): string {
  const escaped = table.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
  const block = new RegExp(`(?:^|\\n)\\[${escaped}\\][\\s\\S]*?(?=\\n\\[|$)`);
  const next = config.replace(block, "").replace(/^\n+/, "").replace(/\n{3,}/g, "\n\n");
  return next ? `${next.trimEnd()}\n` : "";
}

function expandHome(path: string): string {
  if (path === "~") return homedir();
  if (path.startsWith("~/")) return join(homedir(), path.slice(2));
  return path;
}

export const DEFAULT_AGENTS: Record<string, { run: string; chat?: string; acp?: string }> = {
  claude: { run: "claude --model {model} {prompt}", chat: "claude" },
  codex: { run: "codex -m {model} {prompt}", chat: "codex" },
  pi: { run: "pi --model {model} {prompt}", chat: "pi" },
  antigravity: { run: "agy --model {model} -i {prompt}", chat: "acp", acp: "agy acp" },
};

export function agentSpec(
  config: string,
  name: string,
): { run: string; chat?: string; acp?: string; home?: string; base?: string } {
  const block =
    config.split(/\n(?=\[)/).find((part) => part.startsWith(`[agents.${name}]`)) ?? "";
  const run = /^\s*run\s*=\s*"([^"]*)"/m.exec(block)?.[1];
  const chat = /^\s*chat\s*=\s*"([^"]*)"/m.exec(block)?.[1];
  const acp = /^\s*acp\s*=\s*"([^"]*)"/m.exec(block)?.[1];
  const base = /^\s*base\s*=\s*"([^"]*)"/m.exec(block)?.[1];
  const homeRaw = /^\s*home\s*=\s*"([^"]*)"/m.exec(block)?.[1];
  const home = homeRaw ? expandHome(homeRaw) : undefined;
  const inferredBase =
    base ??
    (DEFAULT_AGENTS[name]
      ? name
      : home && (!chat || chat === "codex") && !run
        ? "codex"
        : undefined);
  const fallback = inferredBase ? DEFAULT_AGENTS[inferredBase] : undefined;
  return {
    run: run ?? fallback?.run ?? "",
    chat: chat ?? fallback?.chat,
    acp: acp ?? fallback?.acp,
    ...(home ? { home } : {}),
    ...(inferredBase ? { base: inferredBase } : {}),
  };
}

export function chatAgents(config: string): string[] {
  const names: string[] = [];
  const re = /\[agents\.([^\]]+)\]([\s\S]*?)(?=\n\[|$)/g;
  let match: RegExpExecArray | null;
  while ((match = re.exec(config))) {
    if (/^\s*chat\s*=\s*"/m.test(match[2] ?? "")) names.push(match[1]!);
  }
  return names;
}

export function settleRun(config: string): string | null {
  return tableString(config, "settle", "run");
}

export function wikiPath(config: string): string | null {
  const path = tableString(config, "wiki", "path");
  return path?.startsWith("~/") ? join(homedir(), path.slice(2)) : path;
}
