import { existsSync, readFileSync } from "node:fs";
import type {
  Access,
  ChatApproval,
  ChatItem,
  ChatQuestion,
} from "@saturn/protocol";
import type { ImageStore } from "./images.ts";

export type Json = Record<string, unknown>;

const WRAP = /^\S*(?:sh|zsh|bash) -l?c '(.*)'$/s;

export function innerCommand(cmd: string): string {
  const match = WRAP.exec(cmd.trim());
  return match ? match[1]!.replaceAll("'\\''", "'") : cmd;
}

function obj(value: unknown): Json {
  return value && typeof value === "object" && !Array.isArray(value)
    ? (value as Json)
    : {};
}

function str(value: unknown, key: string): string {
  const field = obj(value)[key];
  return typeof field === "string" ? field : "";
}

function arr(value: unknown, key: string): unknown[] {
  const field = obj(value)[key];
  return Array.isArray(field) ? field : [];
}

function truthy(value: unknown): boolean {
  if (value == null || value === false || value === 0 || value === "") return false;
  return true;
}

function stringify(value: unknown): string {
  if (value == null) return "";
  if (typeof value === "string") return value;
  try {
    return JSON.stringify(value, null, 2);
  } catch {
    return String(value);
  }
}

function truncate(text: string, n: number): string {
  return [...text].slice(0, n).join("");
}

function rel(path: string, cwd: string): string {
  return path.startsWith(`${cwd}/`) ? path.slice(cwd.length + 1) : path;
}

function toolStatus(
  status: unknown,
  ok: boolean,
): "running" | "done" | "error" {
  if (status === "inProgress") return "running";
  if (status === "completed" && ok) return "done";
  return "error";
}

function mcpOutput(item: Json): string | null {
  if (truthy(item.error)) {
    const message = str(item.error, "message");
    return message || stringify(item.error);
  }
  const result = obj(item.result);
  if (Array.isArray(result.content)) {
    return result.content
      .map((part) =>
        str(part, "type") === "text" ? str(part, "text") : `[${str(part, "type")}]`,
      )
      .join("\n");
  }
  return truthy(item.result) ? stringify(item.result) : null;
}

function picture(images: ImageStore | undefined, path: string): string[] {
  if (!images || !path || !existsSync(path)) return [];
  try {
    const id = images.inline("", readFileSync(path).toString("base64"));
    return id ? [id] : [];
  } catch {
    return [];
  }
}

/** Maps a Codex thread item to a chat item, or null when the chat does not show it. */
export function codexItem(
  raw: unknown,
  cwd: string,
  images?: ImageStore,
): ChatItem | null {
  const item = obj(raw);
  const id = str(item, "id");
  switch (str(item, "type")) {
    case "userMessage": {
      const content = arr(item, "content").map(obj);
      const text = content
        .map((part) => {
          if (str(part, "type") === "text") return str(part, "text");
          if (str(part, "type") === "localImage" && !images) {
            return `[image ${str(part, "path")}]`;
          }
          return "";
        })
        .filter(Boolean)
        .join("\n");
      const ids = images
        ? content.flatMap((part) => {
            if (str(part, "type") === "localImage") {
              return picture(images, str(part, "path"));
            }
            if (str(part, "type") === "image" && str(part, "url").startsWith("data:")) {
              const stored = images.inline("", str(part, "url"));
              return stored ? [stored] : [];
            }
            return [];
          })
        : [];
      return {
        kind: "user",
        id,
        text,
        ...(ids.length ? { images: ids } : {}),
      };
    }
    case "agentMessage":
    case "plan":
      return { kind: "assistant", id, text: str(item, "text") };
    case "reasoning": {
      const parts = arr(item, "summary").length
        ? arr(item, "summary")
        : arr(item, "content");
      return {
        kind: "reasoning",
        id,
        text: parts.map((part) => (typeof part === "string" ? part : stringify(part))).join("\n\n"),
      };
    }
    case "commandExecution": {
      const actions = arr(item, "commandActions")
        .map((action) => str(action, "command"))
        .filter(Boolean);
      const cmd = innerCommand(str(item, "command"));
      const joined = actions.length ? actions.join(" && ") : cmd;
      const exit = item.exitCode;
      return {
        kind: "tool",
        id,
        name: "Shell",
        summary: joined.split("\n")[0] ?? "",
        detail: cmd,
        output: typeof item.aggregatedOutput === "string" ? item.aggregatedOutput : null,
        status: toolStatus(
          item.status,
          exit == null || exit === 0,
        ),
        images: [],
      };
    }
    case "fileChange": {
      const changes = arr(item, "changes").map(obj);
      return {
        kind: "tool",
        id,
        name: "Edit",
        summary: changes.map((change) => rel(str(change, "path"), cwd)).join(", "),
        detail: changes
          .map((change) => `${rel(str(change, "path"), cwd)}\n${str(change, "diff")}`)
          .join("\n\n"),
        output: null,
        status: toolStatus(item.status, true),
        images: [],
      };
    }
    case "mcpToolCall": {
      const args = stringify(item.arguments);
      return {
        kind: "tool",
        id,
        name: `${str(item, "server")}.${str(item, "tool")}`,
        summary: truncate(args.replace(/\s+/g, " "), 120),
        detail: args,
        output: mcpOutput(item),
        status: toolStatus(item.status, !truthy(item.error)),
        images: [],
      };
    }
    case "dynamicToolCall":
      return {
        kind: "tool",
        id,
        name: str(item, "tool"),
        summary: "",
        detail: stringify(item.arguments),
        output: null,
        status: toolStatus(item.status, item.success !== false),
        images: [],
      };
    case "webSearch":
      return {
        kind: "tool",
        id,
        name: "Web search",
        summary: str(item, "query"),
        detail: str(item, "query"),
        output: null,
        status: "done",
        images: [],
      };
    case "imageView":
      return {
        kind: "tool",
        id,
        name: "View image",
        summary: rel(str(item, "path"), cwd),
        detail: str(item, "path"),
        output: null,
        status: "done",
        images: picture(images, str(item, "path")),
      };
    case "imageGeneration":
      return {
        kind: "tool",
        id,
        name: "Generate image",
        summary: truncate(str(item, "revisedPrompt"), 120),
        detail: str(item, "revisedPrompt"),
        output: null,
        status: truthy(item.failure)
          ? "error"
          : str(item, "savedPath")
            ? "done"
            : "running",
        images: picture(images, str(item, "savedPath")),
      };
    case "contextCompaction":
      return { kind: "notice", id, text: "Context compacted", tone: "info" };
    default:
      return null;
  }
}

export function codexPolicy(access: Access): Json {
  if (access === "full") {
    return { approvalPolicy: "never", sandbox: "danger-full-access" };
  }
  if (access === "auto") {
    return {
      approvalPolicy: "on-request",
      sandbox: "workspace-write",
      approvalsReviewer: "auto_review",
    };
  }
  if (access === "readonly") {
    return { approvalPolicy: "never", sandbox: "read-only" };
  }
  return { approvalPolicy: "on-request", sandbox: "workspace-write" };
}

export function agentBinary(run: string): string {
  const words =
    run.match(/(?:[^\s"]+|"[^"]*")+/g)?.map((part) => part.replaceAll('"', "")) ??
    [];
  let i = 0;
  if (words[0] === "env") {
    i = 1;
    while (words[i]?.startsWith("-")) i += 1;
  }
  while (words[i] && /^\w+=/.test(words[i]!)) i += 1;
  return words[i] ?? "";
}

export function codexQuestions(id: string, params: Json): ChatApproval {
  const questions: ChatQuestion[] = arr(params, "questions").map((raw) => {
    const question = obj(raw);
    const options = arr(question, "options")
      .map((option) => ({
        label: str(option, "label"),
        description: str(option, "description"),
      }))
      .filter((option) => option.label);
    return {
      id: str(question, "id"),
      header: str(question, "header"),
      question: str(question, "question"),
      other: truthy(question.isOther) || options.length === 0,
      options,
      multi: false,
      secret: truthy(question.isSecret),
    };
  });
  return {
    id,
    title: questions[0]?.question ?? "",
    detail: "",
    questions,
  };
}

export function asJson(value: unknown): Json {
  return obj(value);
}

export function jsonStr(value: unknown, key: string): string {
  return str(value, key);
}

export function jsonObj(value: unknown, key: string): Json {
  return obj(obj(value)[key]);
}

export function jsonArr(value: unknown, key: string): unknown[] {
  return arr(value, key);
}

export function jsonNum(value: unknown): number | undefined {
  return typeof value === "number" && Number.isFinite(value) ? value : undefined;
}
