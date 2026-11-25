import { existsSync, readFileSync, writeFileSync } from "node:fs";
import { hostname } from "node:os";
import { join } from "node:path";
import { parse, stringify } from "smol-toml";
import { DEFAULT_PORT } from "@saturn/protocol";
import type { AgentDef } from "@saturn/protocol";
import { expandHome } from "./paths.ts";

export interface WikiConfig {
  path: string | null;
  remote: string | null;
  syncAt: string | null;
  maintainer: { run: string | null; at: string | null; prompt: string };
}

export interface Config {
  host: string;
  port: number;
  machine: string;
  shell: string;
  editor: string;
  agents: AgentDef[];
  wiki: WikiConfig;
  settle: { run: string | null };
}

export const DEFAULT_AGENTS: AgentDef[] = [
  { name: "claude", run: "claude --model {model} {prompt}", models: ["opus", "sonnet", "haiku"] },
  { name: "codex", run: "codex -m {model} {prompt}", models: ["gpt-5.5", "gpt-5.5-mini"] },
  { name: "pi", run: "pi --model {model} {prompt}", models: [] },
  { name: "gemini", run: "gemini -m {model} -i {prompt}", models: ["gemini-3-pro", "gemini-3-flash"] },
  { name: "opencode", run: "opencode --model {model} --prompt {prompt}", models: [] },
];

export const DEFAULT_MAINTAINER_PROMPT = [
  "You maintain the markdown wiki in the current directory.",
  "Read index.md and recent changes (git log --since=1.day).",
  "Merge duplicate notes, fix broken links, keep index.md up to date and move stale facts to an archive section.",
  "Do not delete information you cannot verify is duplicated. Do not commit; Saturn commits and syncs after you finish.",
].join(" ");

type Table = Record<string, unknown>;

function table(v: unknown): Table {
  return v && typeof v === "object" && !Array.isArray(v) ? (v as Table) : {};
}

function str(v: unknown): string | null {
  return typeof v === "string" && v.trim() ? v : null;
}

function strings(v: unknown): string[] {
  return Array.isArray(v) ? v.filter((x): x is string => typeof x === "string") : [];
}

export function configFile(dir: string): string {
  return join(dir, "config.toml");
}

export function parseConfig(raw: Table): Config {
  const daemon = table(raw.daemon);
  const editor = table(raw.editor);
  const wiki = table(raw.wiki);
  const sync = table(wiki.sync);
  const maint = table(wiki.maintainer);
  const settle = table(raw.settle);

  const agents = DEFAULT_AGENTS.map((a) => ({ ...a, models: [...a.models] }));
  for (const [name, v] of Object.entries(table(raw.agents))) {
    const t = table(v);
    const def = agents.find((a) => a.name === name);
    const run = str(t.run) ?? def?.run;
    if (!run) continue;
    const models = Array.isArray(t.models) ? strings(t.models) : (def?.models ?? []);
    if (def) Object.assign(def, { run, models });
    else agents.push({ name, run, models });
  }
  const disabled = new Set(strings(raw.disabled_agents));

  const wikiPath = str(wiki.path);
  return {
    host: str(daemon.host) ?? "127.0.0.1",
    port: typeof daemon.port === "number" ? daemon.port : DEFAULT_PORT,
    machine: str(daemon.name) ?? hostname(),
    shell: str(daemon.shell) ?? process.env.SHELL ?? "/bin/sh",
    editor: str(editor.command) ?? "nvim +{line} {file}",
    agents: agents.filter((a) => !disabled.has(a.name)),
    wiki: {
      path: wikiPath ? expandHome(wikiPath) : null,
      remote: str(sync.remote),
      syncAt: str(sync.at),
      maintainer: {
        run: str(maint.run),
        at: str(maint.at),
        prompt: str(maint.prompt) ?? DEFAULT_MAINTAINER_PROMPT,
      },
    },
    settle: { run: str(settle.run) },
  };
}

export function readRaw(dir: string): Table {
  const f = configFile(dir);
  if (!existsSync(f)) return {};
  return parse(readFileSync(f, "utf8")) as Table;
}

export function loadConfig(dir: string): Config {
  return parseConfig(readRaw(dir));
}

export function updateConfig(dir: string, patch: (raw: Table) => void): Config {
  const raw = readRaw(dir);
  patch(raw);
  writeFileSync(configFile(dir), stringify(raw) + "\n");
  return parseConfig(raw);
}

export function subTable(raw: Table, ...keys: string[]): Table {
  let t = raw;
  for (const k of keys) {
    const next = table(t[k]);
    t[k] = next;
    t = next;
  }
  return t;
}
