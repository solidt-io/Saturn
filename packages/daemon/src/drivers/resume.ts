import type { Access, ChatDriver, Effort, Session } from "@saturn/protocol";
import { claudeAccessArgs, claudeResumeArgv } from "./claude.ts";
import { codexAccessArgs, codexResumeArgv, sharedCodexHome } from "./codex.ts";
import { piAccessArgs, piResumeArgv, piThinking } from "./pi.ts";

export function effortArgs(
  driver: ChatDriver | null | undefined,
  effort: Effort | "default" | null | undefined,
): string[] {
  if (!effort || effort === "default") return [];
  if (driver === "claude") return ["--effort", effort];
  if (driver === "pi") {
    const level = piThinking(effort);
    return level ? ["--thinking", level] : [];
  }
  if (driver === "codex") return ["-c", `model_reasoning_effort="${effort}"`];
  return [];
}

export function splitWords(template: string): string[] {
  const out: string[] = [];
  let cur = "";
  let quote: string | null = null;
  let has = false;
  for (let i = 0; i < template.length; i++) {
    const c = template[i]!;
    if (quote) {
      if (c === quote) quote = null;
      else if (c === "\\" && quote === '"' && i + 1 < template.length) {
        cur += template[++i];
      } else cur += c;
      continue;
    }
    if (c === '"' || c === "'") {
      quote = c;
      has = true;
    } else if (c === "\\" && i + 1 < template.length) {
      cur += template[++i];
      has = true;
    } else if (/\s/.test(c)) {
      if (has || cur) out.push(cur);
      cur = "";
      has = false;
    } else cur += c;
  }
  if (quote) throw new Error(`unclosed ${quote} in: ${template}`);
  if (has || cur) out.push(cur);
  return out;
}

export function fillTemplate(
  template: string,
  vars: Record<string, string | null | undefined>,
): string[] {
  const get = (key: string) => {
    const value = vars[key];
    return value ? value : null;
  };
  const out: string[] = [];
  for (const word of splitWords(template)) {
    const whole = /^\{(\w+)\}$/.exec(word);
    if (whole) {
      const value = get(whole[1]!);
      if (value) out.push(value);
      else if (out.at(-1)?.startsWith("-")) out.pop();
      continue;
    }
    const assign = /^(\w+)=\{(\w+)\}$/.exec(word);
    if (assign && !get(assign[2]!)) continue;
    out.push(word.replaceAll(/\{(\w+)\}/g, (_, key: string) => vars[key] ?? ""));
  }
  return out;
}

/** The CLI would join the shared daemon, which runs on the login of the home it belongs to. */
export function homeArgs(home: string | null | undefined): string[] {
  return home && sharedCodexHome(home) ? ["--no-daemon"] : [];
}

/** Access, session id and effort flags inserted after the agent binary when a terminal starts. */
export function startExtraArgs(
  driver: ChatDriver | null | undefined,
  ref: string | null | undefined,
  access: Access,
  effort: Effort | "default" | null | undefined,
  home?: string | null,
  stateDir?: string,
): string[] {
  const extra: string[] = [];
  if (driver === "claude") {
    if (ref) extra.push("--session-id", ref);
    extra.push(...claudeAccessArgs(access));
  } else if (driver === "codex") {
    extra.push(...codexAccessArgs(access));
  } else if (driver === "pi") {
    extra.push(...piAccessArgs(access, stateDir));
    if (ref) extra.push("--session-id", ref);
  }
  extra.push(...homeArgs(home));
  extra.push(...effortArgs(driver, effort));
  return extra;
}

export function insertAfterBin(argv: string[], extra: string[]): string[] {
  if (!extra.length || !argv.length) return argv;
  return [argv[0]!, ...extra, ...argv.slice(1)];
}

/** The CLI command that opens a session's conversation; ACP agents need a resume template from their config. */
export function resumeArgv(
  session: Session,
  bin: string,
  template: string | null | undefined,
  stateDir?: string,
  home?: string | null,
): string[] {
  const ref = session.ref;
  if (!ref) throw new Error("this session has no agent session to resume yet");
  switch (session.driver) {
    case "claude": {
      const argv = claudeResumeArgv(bin, ref, session.model, session.access);
      argv.push(...effortArgs(session.driver, session.effort));
      argv.push(...homeArgs(home));
      return argv;
    }
    case "codex": {
      const argv = codexResumeArgv(bin, ref, session.model, session.access);
      argv.push(...effortArgs(session.driver, session.effort));
      argv.push(...homeArgs(home));
      return argv;
    }
    case "pi": {
      const argv = piResumeArgv(bin, ref, session.model);
      argv.push(...piAccessArgs(session.access, stateDir));
      argv.push(...effortArgs(session.driver, session.effort));
      return argv;
    }
    case "acp":
      if (template) {
        return fillTemplate(template, { ref, model: session.model });
      }
      break;
  }
  throw new Error(
    `${session.agent ?? "this agent"} has no command to open its conversation in a terminal; set resume for it in config.toml`,
  );
}
