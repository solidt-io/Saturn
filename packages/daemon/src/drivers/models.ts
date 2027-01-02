import { existsSync, readFileSync, statSync } from "node:fs";
import { homedir } from "node:os";
import { isAbsolute, join } from "node:path";
import type { AgentDef, ChatDriver, Effort } from "@saturn/protocol";
import { splitWords } from "./resume.ts";
import { codexHome } from "./detect.ts";
import { piModels } from "./pi.ts";

const KEEP_MS = 600_000;
const FAMILIES = ["opus", "sonnet", "fable", "haiku"];
const EFFORTS = new Set<Effort>([
  "low",
  "medium",
  "high",
  "xhigh",
  "max",
  "ultra",
  "persistent",
]);
const CLAUDE_CACHE = new Map<string, { at: number; list: string[] }>();
const AGY_CACHE = new Map<string, { at: number; list: string[] }>();

function def(
  name: string,
  run: string,
  models: string[],
  chat?: ChatDriver,
  acp?: string,
  resume?: string,
): AgentDef {
  return {
    name,
    run,
    models,
    ...(chat ? { chat } : {}),
    ...(acp ? { acp } : {}),
    ...(resume ? { resume } : {}),
  };
}

/** Built-in agents, matching saturn-base `default_agents`. */
export function defaultAgents(): AgentDef[] {
  return [
    def(
      "claude",
      "claude --model {model} {prompt}",
      [
        "claude-opus-5-6",
        "claude-opus-5-5",
        "claude-sonnet-5-5",
        "claude-fable-5-2",
        "claude-haiku-5-5",
      ],
      "claude",
    ),
    def(
      "codex",
      "codex -m {model} {prompt}",
      [
        "gpt-6.3-astra",
        "gpt-6.2-sol",
        "gpt-6.2-astra",
        "gpt-6.1-sol",
        "gpt-6.1-terra",
      ],
      "codex",
    ),
    def("pi", "pi --model {model} {prompt}", [], "pi"),
    def(
      "antigravity",
      "agy --model {model} -i {prompt}",
      [
        "gemini-4-neon",
        "gemini-4-carbon",
        "gemini-helium",
        "gemini-4-hydrogen",
        "claude-opus-5-5",
        "claude-sonnet-5-5",
      ],
      "acp",
      "agy acp",
    ),
    def(
      "vibe",
      "env VIBE_ACTIVE_MODEL={model} vibe {prompt}",
      [
        "mistral-large-4-0-3",
        "mistral-medium-3.5",
        "glm-5-3",
        "zai-glm-5-3-flash",
      ],
      "acp",
      "env VIBE_ACTIVE_MODEL={model} vibe-acp",
    ),
    def("cursor", "cursor-agent --model {model} {prompt}", []),
    def(
      "gemini",
      "gemini -m {model} -i {prompt}",
      ["gemini-3-pro", "gemini-3-flash"],
      "acp",
      "gemini --experimental-acp",
    ),
    def(
      "opencode",
      "opencode --model {model} --prompt {prompt}",
      [],
      "acp",
      "opencode acp",
      "opencode --session {ref} --model {model}",
    ),
  ];
}

function expandHome(path: string): string {
  if (path === "~") return homedir();
  if (path.startsWith("~/")) return join(homedir(), path.slice(2));
  return path;
}

function tableString(block: string, key: string): string | null {
  const match = new RegExp(`^\\s*${key}\\s*=\\s*"([^"]*)"`, "m").exec(block);
  return match?.[1] ? match[1] : null;
}

function tableModels(block: string): string[] | null {
  const match = /^\s*models\s*=\s*\[([\s\S]*?)\]/m.exec(block);
  if (!match) return null;
  return [...match[1]!.matchAll(/"([^"]*)"/g)].map((item) => item[1]!);
}

function chatOf(block: string, fallback: ChatDriver | undefined): ChatDriver | undefined {
  if (/^\s*chat\s*=\s*false\b/m.test(block)) return undefined;
  const chat = tableString(block, "chat");
  if (chat === "claude" || chat === "codex" || chat === "pi" || chat === "acp") return chat;
  return fallback;
}

/** Configured agents, starting from the defaults the way saturnd does. */
export function agentsFromConfig(config: string): AgentDef[] {
  const agents = defaultAgents();
  const blocks = config.split(/\n(?=\[)/);
  for (const block of blocks) {
    const header = /^\[agents\.([^\]]+)\]/.exec(block);
    if (!header) continue;
    const name = header[1]!;
    const idx = agents.findIndex((agent) => agent.name === name);
    const homeRaw = tableString(block, "home");
    const home = homeRaw ? expandHome(homeRaw) : undefined;
    const baseName = tableString(block, "base");
    const chatHint = tableString(block, "chat");
    const codex = !!home && !baseName && (!chatHint || chatHint === "codex");
    const inherited =
      idx >= 0
        ? agents[idx]
        : baseName
          ? agents.find((agent) => agent.name === baseName)
          : codex
            ? agents.find((agent) => agent.name === "codex")
            : undefined;
    const run = tableString(block, "run") ?? inherited?.run;
    if (!run) continue;
    const models = tableModels(block) ?? inherited?.models ?? [];
    const chat = chatOf(block, inherited?.chat);
    const acp =
      tableString(block, "acp") ??
      inherited?.acp ??
      (chat === "acp" ? `${agentBinary(run) ?? name} acp` : undefined);
    const resume = tableString(block, "resume") ?? inherited?.resume;
    const next: AgentDef = {
      name,
      run,
      models,
      ...(chat ? { chat } : {}),
      ...(chat === "acp" && acp ? { acp } : {}),
      ...(chat === "acp" && resume ? { resume } : {}),
      ...(home ? { home } : {}),
    };
    if (idx >= 0) agents[idx] = next;
    else agents.push(next);
  }
  const disabled = /^\s*disabled_agents\s*=\s*\[([\s\S]*?)\]/m.exec(config);
  if (!disabled) return agents;
  const skip = new Set([...disabled[1]!.matchAll(/"([^"]*)"/g)].map((item) => item[1]!));
  return agents.filter((agent) => !skip.has(agent.name));
}

const ENV_ARG = /^-[uCS]$|^--(unset|chdir|split-string)$/;
const ASSIGN = /^\w+=/;

export function agentBinary(run: string): string | null {
  let words: string[];
  try {
    words = splitWords(run);
  } catch {
    return null;
  }
  let i = 0;
  if (words[0] === "env") {
    i += 1;
    while (words[i]?.startsWith("-")) i += ENV_ARG.test(words[i]!) ? 2 : 1;
  }
  while (words[i] && ASSIGN.test(words[i]!)) i += 1;
  return words[i] ?? null;
}

function executable(file: string): boolean {
  try {
    const meta = statSync(file);
    return meta.isFile() && (meta.mode & 0o111) !== 0;
  } catch {
    return false;
  }
}

export function onPath(bin: string, path = process.env.PATH ?? ""): boolean {
  if (bin.includes("/")) {
    const full = isAbsolute(bin) ? bin : join(process.cwd(), bin);
    return executable(full);
  }
  return path.split(":").some((dir) => dir && executable(join(dir, bin)));
}

export function withInstalled(agents: AgentDef[], path?: string): AgentDef[] {
  return agents.map((agent) => ({
    ...agent,
    installed: (() => {
      const bin = agentBinary(agent.run);
      return !!bin && onPath(bin, path);
    })(),
  }));
}

export function effortFallback(
  driver: ChatDriver | null | undefined,
  model: string,
): Effort[] {
  const lower = model.trim().toLowerCase();
  const id = lower.endsWith("[1m]") ? lower.slice(0, -4) : lower;
  const base: Effort[] = ["low", "medium", "high", "xhigh", "max"];
  if (driver === "pi") return base;
  if (driver === "claude" && /(opus|sonnet)[ -]4[.-]6/.test(id)) {
    return ["low", "medium", "high", "max"];
  }
  if (
    driver === "claude" &&
    (id === "" ||
      /^(opus|sonnet|fable|haiku)$|fable[ -]5|opus[ -](5|4[.-][78])|sonnet[ -]5|haiku[ -]5[.-]5/.test(
        id,
      ))
  ) {
    return base;
  }
  if (driver === "codex" && id === "gpt-6.3-astra") {
    return ["low", "medium", "high", "xhigh", "max", "ultra", "persistent"];
  }
  if (driver === "codex" && id === "") return base;
  if (driver === "codex" && /^gpt-6(\.[0-9]+)?-(astra|sol|terra|luna)$/.test(id)) {
    return id.endsWith("-luna") ? base : ["low", "medium", "high", "xhigh", "max", "ultra"];
  }
  return [];
}

function parseEffort(value: string | undefined): Effort | null {
  return value && EFFORTS.has(value as Effort) ? (value as Effort) : null;
}

/** Codex keeps the list its server gave it, best first. */
export function codexModels(cache: string): {
  models: string[];
  efforts: Record<string, Effort[]>;
} {
  const efforts: Record<string, Effort[]> = {};
  let parsed: { models?: unknown } = {};
  try {
    parsed = JSON.parse(existsSync(cache) ? readFileSync(cache, "utf8") : "") as {
      models?: unknown;
    };
  } catch {
    parsed = {};
  }
  const list: { priority: number; slug: string }[] = [];
  for (const raw of Array.isArray(parsed.models) ? parsed.models : []) {
    if (!raw || typeof raw !== "object") continue;
    const model = raw as {
      slug?: string;
      visibility?: string;
      priority?: number;
      supported_reasoning_levels?: { effort?: string }[];
    };
    if (!model.slug) continue;
    if (Array.isArray(model.supported_reasoning_levels)) {
      efforts[model.slug] = model.supported_reasoning_levels
        .map((level) => parseEffort(level.effort))
        .filter((level): level is Effort => !!level);
    }
    if (model.visibility !== "list") continue;
    list.push({
      priority: typeof model.priority === "number" ? model.priority : Number.MAX_SAFE_INTEGER,
      slug: model.slug,
    });
  }
  list.sort((a, b) => a.priority - b.priority);
  return { models: list.map((item) => item.slug), efforts };
}

/** The current models in Claude Code's own picker; older overflow entries stay out. */
export function parseClaudeModels(answer: unknown): string[] {
  const models = (
    answer as {
      response?: { response?: { models?: { overflow?: boolean; resolvedModel?: string }[] } };
    }
  )?.response?.response?.models;
  if (!Array.isArray(models)) return [];
  return models
    .filter((model) => model.overflow !== true)
    .map((model) => model.resolvedModel)
    .filter((id): id is string => !!id && id.startsWith("claude-"));
}

function rank(id: string): [number, number[]] {
  const parts = id.replace(/^claude-/, "").split("-");
  const family = parts.shift() ?? "";
  const newestFirst = parts.map((part) => {
    const n = Number.parseInt(part.split("[")[0] ?? part, 10);
    return Number.isFinite(n) ? -n : 0;
  });
  const at = FAMILIES.indexOf(family);
  return [at < 0 ? FAMILIES.length : at, newestFirst];
}

export function mergeClaude(known: string[], reported: string[]): string[] {
  const all = [...known];
  for (const id of reported) {
    if (!all.includes(id)) all.push(id);
  }
  all.sort((a, b) => {
    const left = rank(a);
    const right = rank(b);
    if (left[0] !== right[0]) return left[0] - right[0];
    const n = Math.max(left[1].length, right[1].length);
    for (let i = 0; i < n; i++) {
      const d = (left[1][i] ?? 0) - (right[1][i] ?? 0);
      if (d) return d;
    }
    return 0;
  });
  return all;
}

function inheritedEnv(): Record<string, string> {
  const marker =
    /^(CLAUDECODE|CLAUDE_CODE_(ENTRYPOINT|SESSION_ID|SESSION_ATTENDED|CHILD_.*|MESSAGING_.*|EXECPATH)|CLAUDE_PID|CLAUDE_AGENT_SDK_VERSION|CODEX_THREAD_ID|CODEX_SANDBOX.*)$/;
  const env: Record<string, string> = {};
  for (const [key, value] of Object.entries(process.env)) {
    if (value != null && !marker.test(key)) env[key] = value;
  }
  return env;
}

async function askClaude(bin: string): Promise<string[] | null> {
  try {
    const proc = Bun.spawn(
      [
        bin,
        "-p",
        "--input-format",
        "stream-json",
        "--output-format",
        "stream-json",
        "--verbose",
        "--no-session-persistence",
        "--strict-mcp-config",
        "--settings",
        '{"disableAllHooks":true}',
      ],
      {
        cwd: "/tmp",
        env: inheritedEnv(),
        stdin: "pipe",
        stdout: "pipe",
        stderr: "ignore",
      },
    );
    if (!proc.stdin || typeof proc.stdin === "number" || !proc.stdout || typeof proc.stdout === "number") {
      proc.kill();
      return null;
    }
    proc.stdin.write(
      '{"type":"control_request","request_id":"models","request":{"subtype":"initialize"}}\n',
    );
    const timer = setTimeout(() => proc.kill(), 10_000);
    const reader = proc.stdout.getReader();
    const decoder = new TextDecoder();
    let buf = "";
    try {
      while (true) {
        const { done, value } = await reader.read();
        if (done) break;
        buf += decoder.decode(value, { stream: true });
        let nl = buf.indexOf("\n");
        while (nl >= 0) {
          const line = buf.slice(0, nl);
          buf = buf.slice(nl + 1);
          try {
            const parsed = JSON.parse(line) as { type?: string };
            if (parsed.type === "control_response") {
              proc.kill();
              return parseClaudeModels(parsed);
            }
          } catch {
            // Skip a non-JSON line.
          }
          nl = buf.indexOf("\n");
        }
      }
    } finally {
      clearTimeout(timer);
      proc.kill();
    }
  } catch {
    return null;
  }
  return null;
}

async function claudeModels(bin: string): Promise<string[]> {
  const cached = CLAUDE_CACHE.get(bin);
  if (cached && Date.now() - cached.at < KEEP_MS) return cached.list;
  const list = (await askClaude(bin)) ?? [];
  CLAUDE_CACHE.set(bin, { at: Date.now(), list });
  return list;
}

/** `agy models` lists each model once per thinking level; `--model` and ACP take the id without it. */
export function parseAgyModels(out: string): string[] {
  const ids = out
    .split("\n")
    .filter((line) => line.includes("\t"))
    .map((line) => line.split("\t")[0]!.trim().replace(/-(low|medium|high|xhigh)$/, ""))
    .filter(Boolean);
  return [...new Set(ids)];
}

async function agyModels(bin: string): Promise<string[]> {
  const cached = AGY_CACHE.get(bin);
  if (cached && Date.now() - cached.at < KEEP_MS) return cached.list;
  let list: string[] = [];
  try {
    const proc = Bun.spawn([bin, "models"], {
      cwd: "/tmp",
      stdin: "ignore",
      stdout: "pipe",
      stderr: "ignore",
      timeout: 10_000,
    });
    const out = await new Response(proc.stdout).text();
    if ((await proc.exited) === 0) list = parseAgyModels(out);
  } catch {
    list = [];
  }
  AGY_CACHE.set(bin, { at: Date.now(), list });
  return list;
}

function sameList(a: string[], b: string[]): boolean {
  return a.length === b.length && a.every((item, i) => item === b[i]);
}

/** Fills in what the installed CLIs report. A list written in config.toml stays as it is. */
export async function fillModels(agents: AgentDef[]): Promise<void> {
  const defaults = defaultAgents();
  const agy = defaults.find((item) => item.name === "antigravity")!;
  const found = await Promise.all(
    agents.map(async (agent) => {
      const own = defaults.find((item) => item.name === agent.name);
      const untouched = !!own && sameList(own.models, agent.models) && own.run === agent.run;
      const bin = agent.installed === true ? agentBinary(agent.run) : null;
      if (!bin) return { list: null as string[] | null, efforts: null as Record<string, Effort[]> | null };
      if (agent.chat === "pi" && agent.models.length === 0) {
        return { list: await piModels(bin), efforts: null };
      }
      if (agent.chat === "claude" && untouched) {
        return { list: mergeClaude(agent.models, await claudeModels(bin)), efforts: null };
      }
      if (bin.split("/").pop() === "agy" && sameList(agent.models, agy.models)) {
        const list = await agyModels(bin);
        return { list: list.length ? list : null, efforts: null };
      }
      if (agent.chat === "codex") {
        const home = agent.home || codexHome();
        const { models, efforts } = codexModels(join(home, "models_cache.json"));
        return {
          list: untouched && models.length ? models : null,
          efforts,
        };
      }
      return { list: null, efforts: null };
    }),
  );
  for (let i = 0; i < agents.length; i++) {
    const agent = agents[i]!;
    const item = found[i]!;
    if (item.list) agent.models = item.list;
    if (item.efforts) agent.efforts = { ...agent.efforts, ...item.efforts };
    const efforts = { ...(agent.efforts ?? {}) };
    for (const id of agent.models) {
      const levels = effortFallback(agent.chat, id);
      if (levels.length && !efforts[id]) efforts[id] = levels;
    }
    if (Object.keys(efforts).length) agent.efforts = efforts;
  }
}
