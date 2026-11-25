import { existsSync, readFileSync, writeFileSync } from "node:fs";
import { hostname } from "node:os";
import { join } from "node:path";
import { parse, stringify } from "smol-toml";
import { DEFAULT_PORT } from "@saturn/protocol";
import type { AgentDef, ForgeKind } from "@saturn/protocol";
import { agentBinary } from "./agents.ts";
import { expandHome } from "./paths.ts";

export interface WikiConfig {
  path: string | null;
  remote: string | null;
  syncAt: string | null;
  maintainer: { run: string | null; at: string | null; prompt: string };
}

export interface ForgeAccountConfig {
  id: string;
  kind: ForgeKind;
  host: string;
  url: string;
  tokenFile: string | null;
  tokenEnv: string | null;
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
  forge: { cloneDir: string; accounts: ForgeAccountConfig[] };
}

export const DEFAULT_AGENTS: AgentDef[] = [
  { name: "claude", run: "claude --model {model} {prompt}", models: ["opus", "sonnet", "fable", "haiku"], chat: "claude" },
  { name: "codex", run: "codex -m {model} {prompt}", models: ["gpt-6.2-sol", "gpt-6.2-astra", "gpt-6.1-sol", "gpt-6.1-terra"], chat: "codex" },
  { name: "pi", run: "pi --model {model} {prompt}", models: [] },
  {
    name: "antigravity",
    run: "agy --model {model} -i {prompt}",
    models: ["gemini-4-neon", "gemini-4-carbon", "gemini-4-argon", "gemini-3.8-flash", "claude-opus-5-5", "claude-sonnet-5-5"],
    chat: "acp",
    acp: "agy acp",
    resume: "agy --conversation {ref} --model {model}",
  },
  // vibe's --model only applies to headless runs; the interactive TUI reads active_model, which VIBE_ACTIVE_MODEL overrides.
  {
    name: "vibe",
    run: "env VIBE_ACTIVE_MODEL={model} vibe {prompt}",
    models: ["mistral-large-4-0-3", "mistral-medium-3.5", "glm-5-3", "zai-glm-5-3-flash"],
    chat: "acp",
    acp: "env VIBE_ACTIVE_MODEL={model} vibe-acp",
  },
  { name: "cursor", run: "cursor-agent --model {model} {prompt}", models: [] },
  { name: "gemini", run: "gemini -m {model} -i {prompt}", models: ["gemini-3-pro", "gemini-3-flash"], chat: "acp", acp: "gemini --experimental-acp" },
  {
    name: "opencode",
    run: "opencode --model {model} --prompt {prompt}",
    models: [],
    chat: "acp",
    acp: "opencode acp",
    resume: "opencode --session {ref} --model {model}",
  },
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
  const forge = table(raw.forge);

  const agents = DEFAULT_AGENTS.map((a) => ({ ...a, models: [...a.models] }));
  for (const [name, v] of Object.entries(table(raw.agents))) {
    const t = table(v);
    const def = agents.find((a) => a.name === name);
    const run = str(t.run) ?? def?.run;
    if (!run) continue;
    const models = Array.isArray(t.models) ? strings(t.models) : (def?.models ?? []);
    const chat = t.chat === "claude" || t.chat === "codex" || t.chat === "acp" ? t.chat : t.chat === false ? undefined : def?.chat;
    const acp = str(t.acp) ?? def?.acp ?? (chat === "acp" ? `${agentBinary(run) ?? name} acp` : undefined);
    const resume = str(t.resume) ?? def?.resume;
    const extra = { ...(chat ? { chat } : {}), ...(chat === "acp" && acp ? { acp } : {}), ...(chat === "acp" && resume ? { resume } : {}) };
    if (def) {
      for (const k of ["chat", "acp", "resume"] as const) delete def[k];
      Object.assign(def, { run, models, ...extra });
    } else agents.push({ name, run, models, ...extra });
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
    forge: { cloneDir: expandHome(str(forge.clone_dir) ?? "~/dev"), accounts: forgeAccounts(forge) },
  };
}

function hostOf(url: string): string {
  try {
    return new URL(url).host;
  } catch {
    return url;
  }
}

function forgeAccounts(forge: Table): ForgeAccountConfig[] {
  const out: ForgeAccountConfig[] = [];
  const gh = table(forge.github);
  if (gh.enabled !== false) {
    const host = str(gh.host) ?? "github.com";
    out.push({ id: "github", kind: "github", host, url: `https://${host}`, tokenFile: null, tokenEnv: null });
  }
  for (const [id, v] of Object.entries(forge)) {
    if (id === "github" || !v || typeof v !== "object" || Array.isArray(v)) continue;
    const t = table(v);
    if (t.enabled === false) continue;
    const kind = t.kind === "github" ? "github" : "forgejo";
    const url = (str(t.url) ?? (kind === "github" ? `https://${str(t.host) ?? "github.com"}` : "")).replace(/\/+$/, "");
    if (!url) continue;
    out.push({
      id,
      kind,
      host: str(t.host) ?? hostOf(url),
      url,
      tokenFile: str(t.token_file) ? expandHome(str(t.token_file)!) : null,
      tokenEnv: str(t.token_env),
    });
  }
  return out;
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
