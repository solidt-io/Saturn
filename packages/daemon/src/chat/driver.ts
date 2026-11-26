import { spawn } from "node:child_process";
import type { ChildProcessWithoutNullStreams } from "node:child_process";
import { createInterface } from "node:readline";
import { inheritedEnv } from "../env.ts";
import type { Access, ApprovalDecision, ChatItem } from "@saturn/protocol";
import type { ChatLog } from "./log.ts";
import type { ImageStore, StoredImage } from "../images.ts";

export interface McpServer {
  name: string;
  command: string;
  args: string[];
  env: Record<string, string>;
}

export interface DriverOpts {
  bin: string;
  /** Arguments after bin, for drivers whose command is configured whole. */
  args?: string[];
  /** The agent's name, for messages. */
  label?: string;
  cwd: string;
  model: string | null;
  /** The agent's session or thread id; null starts a new one. */
  ref: string | null;
  access: Access;
  env: Record<string, string>;
  /** An MCP server the agent gets for this session only, with its tools allowed without asking. */
  mcp?: McpServer | null;
  /** Where images in messages are kept, both those sent and those found in the agent's history. */
  images: ImageStore;
}

export interface Prompt {
  text: string;
  images: StoredImage[];
}

/** The chat item for a message as sent, before the agent confirms it. */
export function userItem(id: string, p: Prompt): ChatItem {
  return p.images.length ? { kind: "user", id, text: p.text, images: p.images.map((i) => i.id) } : { kind: "user", id, text: p.text };
}

export interface DriverHooks {
  log: ChatLog;
  /** The agent assigned or confirmed its session id. */
  ref(id: string): void;
  /** The agent said which model and effort it runs, as text to show. */
  model(label: string): void;
  /** The process ended; error is set when it did not end because Saturn stopped it. */
  exit(error: string | null): void;
}

export interface Driver {
  /** Resolves once history is loaded and the agent accepts messages. */
  ready: Promise<void>;
  /** Resolves when the process has exited. */
  done: Promise<void>;
  send(p: Prompt): void;
  interrupt(): void;
  approve(id: string, decision: ApprovalDecision): void;
  stop(): void;
  alive(): boolean;
}

export type Json = Record<string, unknown>;

export const obj = (v: unknown): Json => (v && typeof v === "object" && !Array.isArray(v) ? (v as Json) : {});
export const str = (v: unknown): string => (typeof v === "string" ? v : "");

/** "claude-opus-5-5" reads as "Opus 5.5", "claude-haiku-4-5-20251001" as "Haiku 4.5"; other ids are kept as they are. */
export function modelName(id: string): string {
  const m = /^claude-([a-z]+)((?:-\d{1,2})+)(?:-\d{8})?(\[1m\])?$/i.exec(id);
  if (!m) return id;
  const version = m[2].slice(1).split("-").join(".");
  return `${m[1][0].toUpperCase()}${m[1].slice(1)} ${version}${m[3] ? " (1M)" : ""}`;
}

export function modelLabel(model: string, effort: string): string {
  return [model ? modelName(model) : "", effort ? `${effort} effort` : ""].filter(Boolean).join(" · ");
}

/** Spawns a JSON-lines child process and keeps the end of its stderr for error messages. */
export function jsonProcess(
  o: DriverOpts,
  args: string[],
  onMessage: (m: Json) => void,
  onExit: (code: number | null, stderr: string) => void,
): ChildProcessWithoutNullStreams {
  const p = spawn(o.bin, args, { cwd: o.cwd, env: { ...inheritedEnv(), ...o.env }, stdio: ["pipe", "pipe", "pipe"] });
  let stderr = "";
  p.stderr.on("data", (d: Buffer) => {
    stderr = (stderr + d.toString()).slice(-4000);
  });
  createInterface({ input: p.stdout }).on("line", (line) => {
    if (!line.trim()) return;
    let m: unknown;
    try {
      m = JSON.parse(line);
    } catch {
      return;
    }
    onMessage(obj(m));
  });
  let done = false;
  const finish = (code: number | null): void => {
    if (done) return;
    done = true;
    onExit(code, stderr.trim());
  };
  p.on("error", (e) => {
    stderr += `\n${e.message}`;
    finish(null);
  });
  p.on("exit", (code) => finish(code));
  return p;
}

export function write(p: ChildProcessWithoutNullStreams, m: unknown): void {
  if (p.stdin.writable) p.stdin.write(JSON.stringify(m) + "\n");
}

export function lastLine(text: string): string {
  return text.split("\n").filter((l) => l.trim()).slice(-3).join(" ").slice(0, 400);
}
