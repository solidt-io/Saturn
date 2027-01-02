import type { ChatItem } from "@saturn/protocol";

/** Shared timeline at the last agent switch. Native threads only keep their own turns. */
export type Handoff = {
  items: ChatItem[];
  seen: Record<string, number>;
  marker: string;
  from: number;
};

export function newHandoff(
  items: ChatItem[],
  previous: Handoff | null,
  old: string,
  target: string,
  resume: boolean,
): Handoff {
  const received =
    !previous ||
    items.slice(previous.items.length).some((item) => item.kind === "user");
  const seen = { ...(previous?.seen ?? {}) };
  if (received) seen[old] = items.length;
  const from = resume ? Math.min(seen[target] ?? 0, items.length) : 0;
  return {
    items: items.map((item, index) => ({ ...item, id: `history-${index}` })),
    seen,
    marker: crypto.randomUUID(),
    from,
  };
}

export function handoffText(items: ChatItem[]): string {
  return items
    .map((item) => {
      if (item.kind === "user") {
        const images = item.images?.length
          ? `[${item.images.length} image${item.images.length > 1 ? "s" : ""}]`
          : "";
        const parts = [item.text, images].filter(Boolean);
        return `> ${parts.join(" ")}`;
      }
      if (item.kind === "assistant") return item.text;
      if (item.kind === "tool") return `[${item.name}] ${item.summary}`;
      if (item.kind === "notice") return `(${item.text})`;
      return "";
    })
    .filter(Boolean)
    .join("\n\n");
}

export function handoffPrefix(handoff: Handoff): string {
  return (
    "Earlier conversation for context only. Continue directly with the new user message below.\n" +
    `<context-${handoff.marker}>\n` +
    `${handoffText(handoff.items.slice(handoff.from))}\n` +
    `</context-${handoff.marker}>\n\n`
  );
}

export function handoffMessage(handoff: Handoff, text: string): string | null {
  const close = `</context-${handoff.marker}>`;
  const at = text.indexOf(close);
  if (at < 0) return null;
  const rest = text.slice(at + close.length);
  return rest.startsWith("\n\n") ? rest.slice(2) : rest;
}

export function displayHandoff(handoff: Handoff, item: ChatItem): ChatItem {
  if (item.kind !== "user") return item;
  const message = handoffMessage(handoff, item.text);
  return message == null ? item : { ...item, text: message };
}

export function mergeHandoff(handoff: Handoff, native: ChatItem[]): ChatItem[] {
  const start = native.findIndex(
    (item) => item.kind === "user" && handoffMessage(handoff, item.text) != null,
  );
  if (start < 0) return handoff.items.map((item) => ({ ...item }));
  return [
    ...handoff.items.map((item) => ({ ...item })),
    ...native.slice(start).map((item) => displayHandoff(handoff, item)),
  ];
}
