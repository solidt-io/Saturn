import { existsSync, readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import type { Access, ChatItem } from "@saturn/protocol";
import { claudeHome } from "./detect.ts";
import { ItemBuffer, type Items } from "./items.ts";
import {
  arr,
  asObj,
  obj,
  rel,
  str,
  truncate,
  truthy,
  val,
  type Json,
} from "./json.ts";

export type ImageSink = {
  inline(mediaType: string, data: string): string | null;
};

export function projectsDir(): string {
  return join(claudeHome(), "projects");
}

/** Claude Code keeps one JSONL transcript per session under a folder named after the cwd. */
export function claudeTranscript(ref: string, root = projectsDir()): string | null {
  if (!existsSync(root)) return null;
  const dirs = readdirSync(root).sort();
  for (const dir of dirs) {
    const file = join(root, dir, `${ref}.jsonl`);
    if (existsSync(file)) return file;
  }
  return null;
}

function short(text: string, max: number): string {
  const line =
    text
      .split("\n")
      .find((part) => part.trim())
      ?.trim() ?? "";
  return [...line].length > max ? `${truncate(line, max - 1)}…` : line;
}

export function toolSummary(name: string, input: Json, cwd: string): string {
  const path =
    [str(input, "file_path"), str(input, "notebook_path"), str(input, "path")].find(
      Boolean,
    ) ?? "";
  switch (name) {
    case "Bash":
      return short(str(input, "command"), 120);
    case "Read":
    case "Write":
    case "Edit":
    case "MultiEdit":
    case "NotebookEdit":
      return rel(path, cwd);
    case "Grep":
    case "Glob":
      return `${str(input, "pattern")}${path ? ` in ${rel(path, cwd)}` : ""}`;
    case "WebFetch":
      return str(input, "url");
    case "WebSearch":
      return str(input, "query");
    case "Task":
    case "Agent":
      return str(input, "description");
    case "TodoWrite":
      return "Update the plan";
    default: {
      const first = Object.values(input).find((value) => typeof value === "string");
      return typeof first === "string" ? short(first, 120) : "";
    }
  }
}

function toolDetail(name: string, input: Json): string {
  switch (name) {
    case "Bash":
      return str(input, "command");
    case "Edit":
      return `${str(input, "file_path")}\n--- old\n${str(input, "old_string")}\n+++ new\n${str(input, "new_string")}`;
    case "Write":
      return `${str(input, "file_path")}\n${str(input, "content")}`;
    default:
      return JSON.stringify(input, null, 2) ?? "";
  }
}

function resultText(content: unknown, pictured: boolean): string {
  if (typeof content === "string") return content;
  if (!Array.isArray(content)) return "";
  return content
    .filter((block) => !pictured || str(asObj(block), "type") !== "image")
    .map((block) => {
      const item = asObj(block);
      if (str(item, "type") === "text") return str(item, "text");
      if (str(item, "type") === "image") return "[image]";
      return "";
    })
    .join("\n");
}

function hiddenUserText(text: string): boolean {
  return (
    /^\s*<(command-|local-command-|system-reminder|task-notification)/.test(text) ||
    text.startsWith("Caveat: ")
  );
}

function interrupted(text: string): boolean {
  return /^\s*\[Request interrupted by user[^\]]*\]\s*$/.test(text);
}

function next(counts: Map<string, number>, key: string): string {
  const n = counts.get(key) ?? 0;
  counts.set(key, n + 1);
  return `${key}:${n}`;
}

/** Turns Claude Code messages (live stream-json, or lines of a transcript file) into chat items. */
export class ClaudeReader {
  private readonly cwd: string;
  private readonly images: ImageSink | null;
  private readonly done = new Map<string, number>();
  private readonly streamed = new Map<string, number>();
  private readonly blocks = new Map<number, string>();
  private msgId = "";
  private seq = 0;

  constructor(cwd: string, images: ImageSink | null = null) {
    this.cwd = cwd;
    this.images = images;
  }

  private fallbackId(message: Json): string {
    const uuid = str(message, "uuid");
    if (uuid) return uuid;
    const id = `u${this.seq}`;
    this.seq += 1;
    return id;
  }

  private image(block: Json): string | null {
    const source = obj(block, "source");
    if (str(block, "type") !== "image" || str(source, "type") !== "base64") {
      return null;
    }
    return this.images?.inline(str(source, "media_type"), str(source, "data")) ?? null;
  }

  private queued(items: Items, message: Json): void {
    const attachment = obj(message, "attachment");
    if (
      str(attachment, "type") !== "queued_command" ||
      str(attachment, "commandMode") !== "prompt"
    ) {
      return;
    }
    const prompt = val(attachment, "prompt");
    const images: string[] = [];
    let text = "";
    if (typeof prompt === "string") text = prompt;
    else if (Array.isArray(prompt)) {
      for (const block of prompt) {
        const image = this.image(asObj(block));
        if (image) images.push(image);
      }
      text = prompt
        .map(asObj)
        .filter((block) => str(block, "type") === "text")
        .map((block) => str(block, "text"))
        .join("\n");
    } else return;
    if (hiddenUserText(text) || (!text && !images.length)) return;
    items.upsert({
      kind: "user",
      id: this.fallbackId(message),
      text,
      ...(images.length ? { images } : {}),
    });
  }

  message(items: Items, raw: Json): void {
    if (
      val(raw, "isSidechain") === true ||
      val(raw, "isMeta") === true ||
      val(raw, "isSynthetic") === true ||
      truthy(val(raw, "parent_tool_use_id"))
    ) {
      return;
    }
    if (str(raw, "type") === "system" && str(raw, "subtype") === "compact_boundary") {
      items.upsert({
        kind: "notice",
        id: this.fallbackId(raw),
        text: "Context compacted",
        tone: "info",
      });
      return;
    }
    if (str(raw, "type") === "attachment") {
      this.queued(items, raw);
      return;
    }
    const msg = obj(raw, "message");
    const content = val(msg, "content");
    if (str(raw, "type") === "user") {
      if (
        val(raw, "isCompactSummary") === true ||
        (val(raw, "isSynthetic") === true && typeof content === "string")
      ) {
        return;
      }
      const stop =
        typeof content === "string"
          ? interrupted(content)
          : Array.isArray(content) &&
            content.length > 0 &&
            content.every(
              (block) =>
                str(asObj(block), "type") === "text" &&
                interrupted(str(asObj(block), "text")),
            );
      if (stop) {
        items.upsert({
          kind: "notice",
          id: this.fallbackId(raw),
          text: "Stopped",
          tone: "info",
        });
        return;
      }
      if (typeof content === "string") {
        if (!hiddenUserText(content)) {
          items.upsert({
            kind: "user",
            id: this.fallbackId(raw),
            text: content,
          });
        }
        return;
      }
      if (!Array.isArray(content)) return;
      const texts: string[] = [];
      const images: string[] = [];
      for (const rawBlock of content) {
        const block = asObj(rawBlock);
        switch (str(block, "type")) {
          case "tool_result": {
            const existing = items.get(str(block, "tool_use_id"));
            if (existing?.kind !== "tool") break;
            const pictured = arr(block, "content")
              .map((part) => this.image(asObj(part)))
              .filter((id): id is string => !!id);
            items.upsert({
              ...existing,
              output: resultText(val(block, "content"), pictured.length > 0),
              status: val(block, "is_error") === true ? "error" : "done",
              ...(pictured.length ? { images: pictured } : {}),
            });
            break;
          }
          case "text":
            if (!hiddenUserText(str(block, "text"))) texts.push(str(block, "text"));
            break;
          case "image": {
            const image = this.image(block);
            if (image) images.push(image);
            break;
          }
        }
      }
      if (!texts.length && !images.length) return;
      items.upsert({
        kind: "user",
        id: this.fallbackId(raw),
        text: texts.join("\n"),
        ...(images.length ? { images } : {}),
      });
      return;
    }
    if (!Array.isArray(content) || str(raw, "type") !== "assistant") return;
    const id = str(msg, "id") || str(raw, "uuid");
    for (const rawBlock of content) {
      const block = asObj(rawBlock);
      switch (str(block, "type")) {
        case "text":
          if (str(block, "text")) {
            items.upsert({
              kind: "assistant",
              id: next(this.done, `${id}:text`),
              text: str(block, "text"),
            });
          }
          break;
        case "thinking":
          if (str(block, "thinking")) {
            items.upsert({
              kind: "reasoning",
              id: next(this.done, `${id}:think`),
              text: str(block, "thinking"),
            });
          }
          break;
        case "tool_use": {
          const name = str(block, "name");
          const input = obj(block, "input");
          const existing = items.get(str(block, "id"));
          items.upsert({
            kind: "tool",
            id: str(block, "id"),
            name,
            summary: toolSummary(name, input, this.cwd),
            detail: toolDetail(name, input),
            output: existing?.kind === "tool" ? existing.output : null,
            status: existing?.kind === "tool" ? existing.status : "running",
            ...(existing?.kind === "tool" && existing.images?.length
              ? { images: existing.images }
              : {}),
          });
          break;
        }
      }
    }
  }

  stream(items: Items, raw: Json): void {
    if (truthy(val(raw, "parent_tool_use_id"))) return;
    const event = obj(raw, "event");
    const index = typeof val(event, "index") === "number" ? (val(event, "index") as number) : -1;
    switch (str(event, "type")) {
      case "message_start":
        this.msgId = str(obj(event, "message"), "id");
        this.blocks.clear();
        break;
      case "content_block_start": {
        const block = obj(event, "content_block");
        const kind = str(block, "type");
        if (kind !== "text" && kind !== "thinking") return;
        const id = next(this.streamed, `${this.msgId}:${kind === "text" ? "text" : "think"}`);
        this.blocks.set(index, id);
        if (!items.get(id)) {
          items.upsert(
            kind === "thinking"
              ? { kind: "reasoning", id, text: "" }
              : { kind: "assistant", id, text: "" },
          );
        }
        break;
      }
      case "content_block_delta": {
        const id = this.blocks.get(index);
        if (!id) return;
        const delta = obj(event, "delta");
        const text =
          str(delta, "type") === "text_delta"
            ? str(delta, "text")
            : str(delta, "type") === "thinking_delta"
              ? str(delta, "thinking")
              : "";
        items.append(id, text);
        break;
      }
    }
  }
}

/** The conversation in a transcript file; an unreadable file reads as empty. */
export function claudeHistory(
  file: string,
  cwd: string,
  images: ImageSink | null = null,
): ChatItem[] {
  const buf = new ItemBuffer();
  const reader = new ClaudeReader(cwd, images);
  let raw = "";
  try {
    raw = readFileSync(file, "utf8");
  } catch {
    raw = "";
  }
  for (const line of raw.split("\n")) {
    if (!line.trim()) continue;
    try {
      const parsed = JSON.parse(line) as unknown;
      if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) continue;
      const message = parsed as Json;
      const stamp = Date.parse(str(message, "timestamp"));
      buf.clock = Number.isFinite(stamp) ? stamp : null;
      reader.message(buf, message);
    } catch {
      // Skip a broken transcript line.
    }
  }
  return buf
    .intoItems()
    .filter((item) => item.kind !== "reasoning" || item.text.length > 0);
}

export function claudeMcpArgs(
  mcp: { name: string; command: string; args: string[]; env: Record<string, string> } | null,
): string[] {
  if (!mcp) return [];
  return [
    "--mcp-config",
    JSON.stringify({
      mcpServers: {
        [mcp.name]: {
          type: "stdio",
          command: mcp.command,
          args: mcp.args,
          env: mcp.env,
        },
      },
    }),
    `--allowedTools=mcp__${mcp.name}`,
  ];
}

export function claudeAccessArgs(access: Access): string[] {
  switch (access) {
    case "full":
      return ["--dangerously-skip-permissions"];
    case "auto":
      return ["--permission-mode", "auto"];
    case "readonly":
      return ["--tools", "Read,Glob,Grep", "--strict-mcp-config"];
    default:
      return [];
  }
}

export function claudeResumeArgv(
  bin: string,
  ref: string,
  model: string | null | undefined,
  access: Access,
): string[] {
  const argv = [bin, "--resume", ref];
  if (model) argv.push("--model", model);
  argv.push(...claudeAccessArgs(access));
  return argv;
}
