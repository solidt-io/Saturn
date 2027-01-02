import {
  existsSync,
  mkdirSync,
  readdirSync,
  readFileSync,
  statSync,
  writeFileSync,
} from "node:fs";
import { homedir } from "node:os";
import { join } from "node:path";
import type { Access, ChatItem, Effort } from "@saturn/protocol";
import { saturnPaths } from "../home.ts";
import { ItemBuffer } from "./items.ts";
import {
  arr,
  asObj,
  obj,
  rel,
  str,
  stringify,
  truncate,
  truthy,
  val,
  type Json,
} from "./json.ts";

export type PiImages = {
  inline(mediaType: string, data: string): string | null;
};

const EXTENSION = readFileSync(join(import.meta.dirname, "pi-extension.js"), "utf8");

/** Use the same policy for RPC, fresh terminals and resumed sessions. */
export function piAccessArgs(access: Access, stateDir = saturnPaths().state): string[] {
  const file = join(stateDir, "pi-saturn.js");
  let current = "";
  try {
    const meta = statSync(file);
    if (meta.isFile() && meta.size === Buffer.byteLength(EXTENSION)) {
      current = readFileSync(file, "utf8");
    }
  } catch {
    current = "";
  }
  if (current !== EXTENSION) {
    mkdirSync(stateDir, { recursive: true });
    writeFileSync(file, EXTENSION);
  }
  return ["-e", file, "--saturn-access", access];
}

/** Pi's thinking levels; it has no ultra. */
export function piThinking(effort: Effort | "default" | null | undefined): string | null {
  if (!effort || effort === "default" || effort === "ultra" || effort === "persistent") {
    return null;
  }
  return effort;
}

export function piResumeArgv(
  bin: string,
  ref: string,
  model: string | null | undefined,
): string[] {
  const argv = [bin, "--session", ref];
  if (model) argv.push("--model", model);
  return argv;
}

function firstLine(text: string, n: number): string {
  return truncate(text.trim().split("\n")[0] ?? "", n);
}

function toolSummary(name: string, args: Json, cwd: string): string {
  const path = rel(str(args, "path"), cwd);
  switch (name) {
    case "bash":
      return firstLine(str(args, "command"), 120);
    case "read":
    case "write":
    case "edit":
      return path;
    case "ls":
      return path || ".";
    case "grep":
    case "find":
      return path ? `${str(args, "pattern")} in ${path}` : str(args, "pattern");
    default: {
      const first = Object.values(args).find((value) => typeof value === "string");
      return typeof first === "string" ? firstLine(first, 120) : "";
    }
  }
}

function toolDetail(name: string, args: Json): string {
  switch (name) {
    case "bash":
      return str(args, "command");
    case "write":
      return `${str(args, "path")}\n${str(args, "content")}`;
    case "edit":
      return [
        str(args, "path"),
        ...arr(args, "edits").map((edit) => {
          const item = asObj(edit);
          return `--- old\n${str(item, "oldText")}\n+++ new\n${str(item, "newText")}`;
        }),
      ].join("\n");
    default:
      return stringify(args);
  }
}

function resultText(value: unknown): string {
  const content =
    typeof value === "string"
      ? value
      : value && typeof value === "object" && !Array.isArray(value)
        ? val(asObj(value), "content")
        : value;
  if (typeof content === "string") return content;
  if (!Array.isArray(content)) return "";
  return content
    .map((block) => {
      const item = asObj(block);
      return str(item, "type") === "text" ? str(item, "text") : `[${str(item, "type")}]`;
    })
    .join("\n");
}

function resultImages(value: unknown, images: PiImages | null): string[] {
  if (!images) return [];
  return arr(asObj(value), "content")
    .map(asObj)
    .filter((block) => str(block, "type") === "image")
    .map((block) => images.inline(str(block, "mimeType"), str(block, "data")))
    .filter((id): id is string => !!id);
}

function toolItem(id: string, name: string, args: Json, cwd: string): ChatItem {
  return {
    kind: "tool",
    id,
    name,
    summary: toolSummary(name, args, cwd),
    detail: toolDetail(name, args),
    output: null,
    status: "running",
    images: [],
  };
}

function finishTool(
  items: ItemBuffer,
  id: string,
  result: unknown,
  failed: boolean,
  images: PiImages | null,
): void {
  const existing = items.get(id);
  if (existing?.kind !== "tool") return;
  const out = resultText(result);
  items.upsert({
    ...existing,
    output: out || null,
    status: failed ? "error" : "done",
    images: resultImages(result, images),
  });
}

function userText(content: unknown, images: PiImages | null): { text: string; ids: string[] } {
  if (typeof content === "string") return { text: content, ids: [] };
  if (!Array.isArray(content)) return { text: "", ids: [] };
  const text: string[] = [];
  const ids: string[] = [];
  for (const raw of content) {
    const block = asObj(raw);
    if (str(block, "type") === "text") text.push(str(block, "text"));
    else if (str(block, "type") === "image") {
      const id = images?.inline(str(block, "mimeType"), str(block, "data"));
      if (id) ids.push(id);
      else text.push("[image]");
    }
  }
  return { text: text.join("\n"), ids };
}

/** Pi's messages as chat items; tool calls are matched with their results by id. */
export function piItems(
  messages: unknown[],
  cwd: string,
  images: PiImages | null = null,
): ChatItem[] {
  const out = new ItemBuffer();
  let ordinal = 0;
  for (let i = 0; i < messages.length; i++) {
    const message = asObj(messages[i]);
    switch (str(message, "role")) {
      case "user": {
        const { text, ids } = userText(val(message, "content"), images);
        out.upsert({
          kind: "user",
          id: `m${i}`,
          text,
          ...(ids.length ? { images: ids } : {}),
        });
        break;
      }
      case "assistant": {
        ordinal += 1;
        const key = `pi-${ordinal}`;
        arr(message, "content").forEach((raw, j) => {
          const block = asObj(raw);
          const id = `${key}-${j}`;
          switch (str(block, "type")) {
            case "text":
              if (str(block, "text").trim()) {
                out.upsert({ kind: "assistant", id, text: str(block, "text") });
              }
              break;
            case "thinking":
              if (str(block, "thinking").trim()) {
                out.upsert({ kind: "reasoning", id, text: str(block, "thinking") });
              }
              break;
            case "toolCall":
              out.upsert(
                toolItem(str(block, "id"), str(block, "name"), obj(block, "arguments"), cwd),
              );
              break;
          }
        });
        if (str(message, "stopReason") === "error" && str(message, "errorMessage")) {
          out.upsert({
            kind: "notice",
            id: `m${i}-error`,
            text: str(message, "errorMessage"),
            tone: "error",
          });
        }
        break;
      }
      case "toolResult":
        finishTool(
          out,
          str(message, "toolCallId"),
          message,
          truthy(val(message, "isError")),
          images,
        );
        break;
      case "bashExecution": {
        const code = val(message, "exitCode");
        out.upsert({
          kind: "tool",
          id: `m${i}`,
          name: "bash",
          summary: firstLine(str(message, "command"), 120),
          detail: str(message, "command"),
          output: str(message, "output") || null,
          status: code === 0 ? "done" : "error",
          images: [],
        });
        break;
      }
      case "compactionSummary":
        out.upsert({
          kind: "notice",
          id: `m${i}`,
          text: "Context compacted",
          tone: "info",
        });
        break;
    }
  }
  return out.intoItems().map((item) =>
    item.kind === "tool" && item.status === "running"
      ? { ...item, status: "error" as const }
      : item,
  );
}

export function piSessionsDir(): string {
  const sessionDir = process.env.PI_CODING_AGENT_SESSION_DIR;
  if (sessionDir) return sessionDir;
  const agent = process.env.PI_CODING_AGENT_DIR || join(homedir(), ".pi/agent");
  return join(agent, "sessions");
}

/** The session file is `<dir>/--<cwd>--/<timestamp>_<id>.jsonl`. */
export function piSessionFile(ref: string, dir = piSessionsDir()): string | null {
  const suffix = `_${ref}.jsonl`;
  if (!existsSync(dir)) return null;
  for (const folder of readdirSync(dir)) {
    const path = join(dir, folder);
    let names: string[] = [];
    try {
      names = readdirSync(path);
    } catch {
      continue;
    }
    const name = names.find((file) => file.endsWith(suffix));
    if (name) return join(path, name);
  }
  return null;
}

/** The active branch of a session file: the chain of entries that ends with the last one. */
export function piHistory(
  file: string,
  cwd: string,
  images: PiImages | null = null,
): ChatItem[] {
  let raw = "";
  try {
    raw = readFileSync(file, "utf8");
  } catch {
    return [];
  }
  const entries: Json[] = [];
  for (const line of raw.split("\n")) {
    try {
      const parsed = JSON.parse(line) as unknown;
      if (parsed && typeof parsed === "object" && !Array.isArray(parsed)) {
        const entry = parsed as Json;
        if (str(entry, "type") !== "session") entries.push(entry);
      }
    } catch {
      // Skip a broken session line.
    }
  }
  const byId = new Map(entries.map((entry) => [str(entry, "id"), entry]));
  const chain: Json[] = [];
  let current: Json | undefined = entries.at(-1);
  while (current) {
    chain.push(current);
    const parent = val(current, "parentId");
    current = typeof parent === "string" ? byId.get(parent) : undefined;
    if (chain.length > entries.length) break;
  }
  const messages = chain
    .reverse()
    .filter((entry) => str(entry, "type") === "message")
    .map((entry) => val(entry, "message"));
  return piItems(messages, cwd, images);
}

/** `pi --list-models` prints a table of provider and model; Pi takes them as `provider/model`. */
export function parsePiModels(text: string): string[] {
  const lines = text.split("\n");
  const start = lines.findIndex((line) => line.trimStart().startsWith("provider"));
  if (start < 0) return [];
  return lines.slice(start + 1).flatMap((line) => {
    const [provider, model] = line.trim().split(/\s+/);
    return provider && model ? [`${provider}/${model}`] : [];
  });
}

const MODEL_CACHE = new Map<string, { at: number; list: string[] }>();

/** Every model Pi knows, local ones included. Listing takes a second, so it is kept for a few minutes. */
export async function piModels(bin: string): Promise<string[]> {
  const cached = MODEL_CACHE.get(bin);
  if (cached && Date.now() - cached.at < 300_000) return cached.list;
  try {
    const proc = Bun.spawn([bin, "--list-models"], {
      stdin: "ignore",
      stdout: "pipe",
      stderr: "ignore",
    });
    const timer = setTimeout(() => proc.kill(), 20_000);
    const output = await new Response(proc.stdout).text();
    const code = await proc.exited;
    clearTimeout(timer);
    const list = code === 0 ? parsePiModels(output) : [];
    MODEL_CACHE.set(bin, { at: Date.now(), list });
    return list;
  } catch {
    return [];
  }
}
