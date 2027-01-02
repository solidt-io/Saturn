import { existsSync, mkdirSync, readFileSync, realpathSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import type { Access, Attachment, ChatDriver, Effort } from "@saturn/protocol";
import { DEFAULT_ACCESS } from "@saturn/protocol";

const WHOLE = /^\{(\w+)\}$/;
const ASSIGN = /^\w+=\{(\w+)\}$/;
const VAR = /\{(\w+)\}/g;
const SAFE = /^[\w@%+=:,./-]+$/;
const ENV_ARG = /^-[uCS]$|^--(unset|chdir|split-string)$/;
const ENV_ASSIGN = /^\w+=/;

export type EffortSetting = Effort | "default";

export function splitWords(s: string): string[] {
  const out: string[] = [];
  let cur = "";
  let quote: string | null = null;
  let has = false;
  for (let i = 0; i < s.length; i++) {
    const c = s[i]!;
    if (quote) {
      if (c === quote) quote = null;
      else if (c === "\\" && quote === '"' && i + 1 < s.length) cur += s[++i];
      else cur += c;
      continue;
    }
    if (c === '"' || c === "'") {
      quote = c;
      has = true;
    } else if (c === "\\" && i + 1 < s.length) {
      cur += s[++i];
      has = true;
    } else if (/\s/.test(c)) {
      if (has || cur) {
        out.push(cur);
        cur = "";
      }
      has = false;
    } else {
      cur += c;
    }
  }
  if (quote) throw new Error(`unclosed ${quote} in: ${s}`);
  if (has || cur) out.push(cur);
  return out;
}

export function fillTemplate(
  template: string,
  vars: Record<string, string | null | undefined>,
): string[] {
  const get = (k: string) => {
    const v = vars[k];
    return v ? v : undefined;
  };
  const out: string[] = [];
  for (const w of splitWords(template)) {
    const whole = WHOLE.exec(w);
    if (whole) {
      const v = get(whole[1]!);
      if (v) out.push(v);
      else if (out.at(-1)?.startsWith("-")) out.pop();
      continue;
    }
    const assign = ASSIGN.exec(w);
    if (assign && !get(assign[1]!)) continue;
    out.push(w.replace(VAR, (_, k: string) => vars[k] ?? ""));
  }
  return out;
}

export function quote(arg: string): string {
  if (!arg) return "''";
  if (SAFE.test(arg)) return arg;
  return `'${arg.replaceAll("'", "'\\''")}'`;
}

export function display(argv: string[]): string {
  return argv.map(quote).join(" ");
}

export function agentBinary(run: string): string | undefined {
  let words: string[];
  try {
    words = splitWords(run);
  } catch {
    return undefined;
  }
  let i = 0;
  if (words[0] === "env") {
    i += 1;
    while (words[i]?.startsWith("-")) i += ENV_ARG.test(words[i]!) ? 2 : 1;
  }
  while (words[i] && ENV_ASSIGN.test(words[i]!)) i += 1;
  return words[i];
}

export function claudeAccessArgs(access: Access): string[] {
  if (access === "full") return ["--dangerously-skip-permissions"];
  if (access === "auto") return ["--permission-mode", "auto"];
  if (access === "readonly") return ["--tools", "Read,Glob,Grep", "--strict-mcp-config"];
  return [];
}

export function codexAccessArgs(access: Access): string[] {
  if (access === "full") return ["--dangerously-bypass-approvals-and-sandbox"];
  if (access === "auto") return ["--approve-for-me"];
  if (access === "readonly") {
    return ["--sandbox", "read-only", "--ask-for-approval", "never"];
  }
  return [];
}

function sharedCodexHome(home: string): string | null {
  try {
    const own = realpathSync(home);
    const sessions = realpathSync(join(own, "sessions"));
    const shared = dirname(sessions);
    return shared !== own ? shared : null;
  } catch {
    return null;
  }
}

export function homeArgs(home: string | null | undefined): string[] {
  return home && sharedCodexHome(home) ? ["--no-daemon"] : [];
}

const PI_EXTENSION = readFileSync(
  join(dirname(fileURLToPath(import.meta.url)), "pi-extension.js"),
  "utf8",
);

export function piAccessArgs(access: Access, stateDir: string): string[] {
  const file = join(stateDir, "pi-saturn.js");
  const current =
    existsSync(file) && readFileSync(file, "utf8") === PI_EXTENSION ? PI_EXTENSION : null;
  if (current == null) {
    mkdirSync(stateDir, { recursive: true });
    writeFileSync(file, PI_EXTENSION);
  }
  return ["-e", file, "--saturn-access", access];
}

export function effortArgs(
  driver: ChatDriver | null | undefined,
  effort: EffortSetting | null | undefined,
): string[] {
  if (!effort || effort === "default") return [];
  if (driver === "claude") return ["--effort", effort];
  if (driver === "pi") {
    if (effort === "ultra" || effort === "persistent") return [];
    return ["--thinking", effort];
  }
  if (driver === "codex") return ["-c", `model_reasoning_effort="${effort}"`];
  return [];
}

export function validateEffort(
  effort: EffortSetting,
  driver: ChatDriver | null | undefined,
): void {
  if (driver === "codex") return;
  if (
    (driver === "claude" || driver === "pi") &&
    effort !== "ultra" &&
    effort !== "persistent"
  ) {
    return;
  }
  throw new Error(`this agent does not support ${effort} effort`);
}

export function fullPrompt(prompt: string, attachments: Attachment[]): string {
  const full = prompt.trim();
  if (!attachments.length) return full;
  const ctx = attachments.map((a) => `- ${a.kind}: ${a.value}`).join("\n");
  return `${full}\n\nContext:\n${ctx}`;
}

export function asAttachments(value: unknown): Attachment[] {
  if (!Array.isArray(value)) return [];
  return value.map((item) => {
    const row = item as { kind?: string; label?: string; value?: string };
    const kind = row.kind === "test" || row.kind === "text" ? row.kind : "file";
    return { kind, label: String(row.label ?? ""), value: String(row.value ?? "") };
  });
}

export function agentArgv(input: {
  run: string;
  chat?: ChatDriver | null;
  home?: string | null;
  model: string;
  prompt: string;
  attachments?: Attachment[];
  ref?: string | null;
  access?: Access;
  effort?: EffortSetting | null;
  stateDir: string;
}): string[] {
  if (input.chat === ("provider" as ChatDriver)) {
    throw new Error("A packaged agent is available in chat only");
  }
  const full = fullPrompt(input.prompt, input.attachments ?? []);
  const argv = fillTemplate(input.run, {
    model: input.model,
    prompt: full,
  });
  const access = input.access ?? DEFAULT_ACCESS;
  const extra: string[] = [];
  if (input.chat === "claude") {
    if (input.ref) extra.push("--session-id", input.ref);
    extra.push(...claudeAccessArgs(access));
  } else if (input.chat === "codex") {
    extra.push(...codexAccessArgs(access));
  } else if (input.chat === "pi") {
    extra.push(...piAccessArgs(access, input.stateDir));
    if (input.ref) extra.push("--session-id", input.ref);
  }
  extra.push(...homeArgs(input.home));
  if (input.effort) {
    validateEffort(input.effort, input.chat);
    extra.push(...effortArgs(input.chat, input.effort));
  }
  const bin = agentBinary(input.run) ?? "";
  const i = argv.indexOf(bin);
  if (i >= 0 && extra.length) {
    return [...argv.slice(0, i + 1), ...extra, ...argv.slice(i + 1)];
  }
  return argv;
}

export function asAccess(value: unknown): Access {
  if (value === "readonly" || value === "ask" || value === "auto" || value === "full") {
    return value;
  }
  throw new Error("invalid access");
}

export function asEffort(value: unknown): EffortSetting | null {
  if (value == null) return null;
  if (
    value === "default" ||
    value === "low" ||
    value === "medium" ||
    value === "high" ||
    value === "xhigh" ||
    value === "max" ||
    value === "ultra" ||
    value === "persistent"
  ) {
    return value;
  }
  throw new Error("invalid effort");
}
