import type { ChatItem } from "@saturn/protocol";

export type Excerpt = { role: "user" | "assistant"; text: string };

// Copy text at review time so streamed changes cannot alter a selection.
export function excerpts(items: ChatItem[]): Excerpt[] {
  return items.flatMap((item) =>
    (item.kind === "user" || item.kind === "assistant") && item.text.trim() ? [{ role: item.kind, text: item.text }] : [],
  );
}

export function handoffCommand(text: string): string | undefined {
  const match = /^\/?handoff(?:[\s:]+([\s\S]*))?$/i.exec(text.trim());
  return match ? (match[1] ?? "") : undefined;
}

export function handoffText(task: string, messages: Excerpt[], branch: string | null, source = "side chat") {
  const context = messages.map((m) => (m.role === "user" ? "User" : "Assistant") + ": " + m.text).join("\n\n");
  return [
    task.trim(),
    "Selected " + source + " messages" + (branch ? " (branch " + branch + ")" : "") + " for context only:",
    context
      .split("\n")
      .map((line) => "> " + line)
      .join("\n"),
  ].join("\n\n");
}
