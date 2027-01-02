import type { ChatItem } from "@saturn/protocol";

const OUTPUT_LIMIT = 64_000;

export type Items = {
  get(id: string): ChatItem | undefined;
  upsert(item: ChatItem): void;
  append(id: string, text: string): ChatItem | undefined;
};

function tail(text: string): string {
  if (text.length <= OUTPUT_LIMIT) return text;
  const chars = [...text];
  if (chars.length <= OUTPUT_LIMIT) return text;
  return `…${chars.slice(chars.length - OUTPUT_LIMIT).join("")}`;
}

function itemId(item: ChatItem): string {
  return item.id;
}

/** In-memory chat items, keyed by id, with tool output tails and timestamps. */
export class ItemBuffer implements Items {
  clock: number | null = null;
  private readonly list: ChatItem[] = [];
  private readonly index = new Map<string, number>();

  items(): ChatItem[] {
    return this.list;
  }

  intoItems(): ChatItem[] {
    return this.list;
  }

  get(id: string): ChatItem | undefined {
    const i = this.index.get(id);
    return i == null ? undefined : this.list[i];
  }

  upsert(item: ChatItem): void {
    let next = item;
    if (next.kind === "tool") {
      const prev = this.get(next.id);
      const prevStart = prev?.kind === "tool" ? prev.startedAt : undefined;
      const prevEnd = prev?.kind === "tool" ? prev.endedAt : undefined;
      const startedAt = next.startedAt ?? prevStart ?? this.clock ?? undefined;
      const endedAt =
        next.status !== "running"
          ? (next.endedAt ?? prevEnd ?? this.clock ?? undefined)
          : next.endedAt;
      next = {
        ...next,
        output: next.output == null ? null : tail(next.output),
        ...(startedAt != null ? { startedAt } : {}),
        ...(endedAt != null ? { endedAt } : {}),
      };
    }
    const id = itemId(next);
    const i = this.index.get(id);
    if (i != null) this.list[i] = next;
    else {
      this.index.set(id, this.list.length);
      this.list.push(next);
    }
  }

  append(id: string, text: string): ChatItem | undefined {
    const i = this.index.get(id);
    if (i == null || !text) return undefined;
    const item = this.list[i]!;
    if (item.kind === "tool") {
      const next = { ...item, output: tail((item.output ?? "") + text) };
      this.list[i] = next;
      return next;
    }
    if ("text" in item) {
      const next = { ...item, text: item.text + text };
      this.list[i] = next;
      return next;
    }
    return item;
  }
}
