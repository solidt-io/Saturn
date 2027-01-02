import { realpathSync, readFileSync } from "node:fs";
import { dirname } from "node:path";
import type { Access, ChatItem } from "@saturn/protocol";
import {
  arr,
  asObj,
  jsString,
  obj,
  rel,
  str,
  stringify,
  truncate,
  truthy,
  val,
  type Json,
} from "./json.ts";

export type CodexImages = {
  inline(mediaType: string, data: string): string | null;
  file(path: string): string | null;
};

/** Codex wraps commands as `zsh -lc '…'`; the inner command is what the agent wrote. */
export function innerCommand(cmd: string): string {
  const match = /^\S*(?:sh|zsh|bash) -l?c '(.*)'$/s.exec(cmd.trim());
  return match ? match[1]!.replaceAll("'\\''", "'") : cmd;
}

function mcpOutput(item: Json): string | null {
  if (truthy(val(item, "error"))) {
    const message = str(obj(item, "error"), "message");
    return message || stringify(val(item, "error"));
  }
  const result = obj(item, "result");
  const content = val(result, "content");
  if (Array.isArray(content)) {
    return content
      .map((block) =>
        str(asObj(block), "type") === "text"
          ? str(asObj(block), "text")
          : `[${str(asObj(block), "type")}]`,
      )
      .join("\n");
  }
  return truthy(val(item, "result")) ? stringify(val(item, "result")) : null;
}

function toolStatus(status: unknown, ok: boolean): "running" | "done" | "error" {
  if (status === "inProgress") return "running";
  if (status === "completed" && ok) return "done";
  return "error";
}

function mcpImages(item: Json, store: CodexImages): string[] {
  return arr(obj(item, "result"), "content")
    .map(asObj)
    .filter((block) => str(block, "type") === "image")
    .map((block) => store.inline(str(block, "mimeType"), str(block, "data")))
    .filter((id): id is string => !!id);
}

function picture(images: CodexImages | null, path: string): string[] {
  const id = images?.file(path);
  return id ? [id] : [];
}

/** Maps a codex thread item to a chat item, or null for items the chat does not show. */
export function codexItem(
  raw: unknown,
  cwd: string,
  images: CodexImages | null = null,
): ChatItem | null {
  const item = asObj(raw);
  const id = str(item, "id");
  switch (str(item, "type")) {
    case "userMessage": {
      const content = arr(item, "content").map(asObj);
      const text = content
        .map((block) => {
          if (str(block, "type") === "text") return str(block, "text");
          if (str(block, "type") === "localImage" && !images) {
            return `[image ${str(block, "path")}]`;
          }
          return "";
        })
        .filter(Boolean)
        .join("\n");
      const ids = images
        ? content
            .map((block) => {
              if (str(block, "type") === "localImage") return images.file(str(block, "path"));
              if (str(block, "type") === "image" && str(block, "url").startsWith("data:")) {
                return images.inline("", str(block, "url"));
              }
              return null;
            })
            .filter((value): value is string => !!value)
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
      const parts = arr(item, "summary").length ? arr(item, "summary") : arr(item, "content");
      return {
        kind: "reasoning",
        id,
        text: parts.map(jsString).join("\n\n"),
      };
    }
    case "commandExecution": {
      const actions = arr(item, "commandActions")
        .map((action) => str(asObj(action), "command"))
        .filter(Boolean);
      const cmd = innerCommand(str(item, "command"));
      const joined = actions.length ? actions.join(" && ") : cmd;
      const exit = val(item, "exitCode");
      return {
        kind: "tool",
        id,
        name: "Shell",
        summary: joined.split("\n")[0] ?? "",
        detail: cmd,
        output: typeof val(item, "aggregatedOutput") === "string"
          ? (val(item, "aggregatedOutput") as string)
          : null,
        status: toolStatus(
          val(item, "status"),
          exit == null || exit === 0,
        ),
        images: [],
      };
    }
    case "fileChange": {
      const changes = arr(item, "changes").map(asObj);
      return {
        kind: "tool",
        id,
        name: "Edit",
        summary: changes.map((change) => rel(str(change, "path"), cwd)).join(", "),
        detail: changes
          .map((change) => `${rel(str(change, "path"), cwd)}\n${str(change, "diff")}`)
          .join("\n\n"),
        output: null,
        status: toolStatus(val(item, "status"), true),
        images: [],
      };
    }
    case "mcpToolCall": {
      const args = stringify(val(item, "arguments"));
      return {
        kind: "tool",
        id,
        name: `${str(item, "server")}.${str(item, "tool")}`,
        summary: truncate(args.replace(/\s+/g, " "), 120),
        detail: args,
        output: mcpOutput(item),
        status: toolStatus(val(item, "status"), !truthy(val(item, "error"))),
        images: images ? mcpImages(item, images) : [],
      };
    }
    case "dynamicToolCall":
      return {
        kind: "tool",
        id,
        name: str(item, "tool"),
        summary: "",
        detail: stringify(val(item, "arguments")),
        output: null,
        status: toolStatus(val(item, "status"), val(item, "success") !== false),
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
        status: truthy(val(item, "failure"))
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

/** The messages of a thread from its rollout file, without asking Codex. */
export function codexHistory(file: string): ChatItem[] {
  const out: ChatItem[] = [];
  let raw = "";
  try {
    raw = readFileSync(file, "utf8");
  } catch {
    return out;
  }
  for (const line of raw.split("\n")) {
    if (!line.includes('"item_completed"')) continue;
    let parsed: unknown;
    try {
      parsed = JSON.parse(line);
    } catch {
      continue;
    }
    const item = obj(obj(asObj(parsed), "payload"), "item");
    const text = arr(item, "content")
      .map((block) => str(asObj(block), "text"))
      .filter(Boolean)
      .join("\n");
    const id = str(item, "id");
    if (str(item, "type") === "UserMessage") {
      out.push({ kind: "user", id, text });
    } else if (str(item, "type") === "AgentMessage") {
      out.push({ kind: "assistant", id, text });
    }
  }
  return out;
}

export type McpServer = {
  name: string;
  command: string;
  args: string[];
  env: Record<string, string>;
};

/** Codex takes config overrides per thread, which is how a thread gets an MCP server the shared daemon does not have. */
export function codexMcpConfig(mcp: McpServer | null | undefined): Record<string, unknown> {
  if (!mcp) return {};
  const key = `mcp_servers.${mcp.name}`;
  return {
    [`${key}.command`]: mcp.command,
    [`${key}.args`]: mcp.args,
    [`${key}.env`]: mcp.env,
    [`${key}.tool_timeout_sec`]: 3600,
    [`${key}.default_tools_approval_mode`]: "approve",
  };
}

/** The Codex home whose threads this one links to, when only the login is its own. */
export function sharedCodexHome(home: string): string | null {
  try {
    const own = realpathSync(home);
    const sessions = realpathSync(`${own}/sessions`);
    const shared = dirname(sessions);
    return shared !== own ? shared : null;
  } catch {
    return null;
  }
}

export function codexAccessArgs(access: Access): string[] {
  switch (access) {
    case "full":
      return ["--dangerously-bypass-approvals-and-sandbox"];
    case "auto":
      return ["--approve-for-me"];
    case "readonly":
      return ["--sandbox", "read-only", "--ask-for-approval", "never"];
    default:
      return [];
  }
}

export function codexResumeArgv(
  bin: string,
  ref: string,
  model: string | null | undefined,
  access: Access,
): string[] {
  const argv = [bin, "resume", ref];
  if (model) argv.push("-m", model);
  argv.push(...codexAccessArgs(access));
  return argv;
}
