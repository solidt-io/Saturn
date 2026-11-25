import type { ChatApproval, ChatItem, ChatState } from "@saturn/protocol";

const OUTPUT_LIMIT = 64_000;

/** Where a reader puts what it parses: the live log of a session, or a buffer while history loads. */
export interface Items {
  get(id: string): ChatItem | undefined;
  upsert(item: ChatItem): void;
  append(id: string, text: string): void;
}

export interface ChatSink {
  reset(state: ChatState): void;
  item(item: ChatItem): void;
  delta(itemId: string, text: string): void;
  status(busy: boolean, approvals: ChatApproval[]): void;
}

function tail(text: string): string {
  return text.length > OUTPUT_LIMIT ? "…" + text.slice(text.length - OUTPUT_LIMIT) : text;
}

export class ItemBuffer implements Items {
  protected list: ChatItem[] = [];
  protected index = new Map<string, number>();

  get(id: string): ChatItem | undefined {
    const i = this.index.get(id);
    return i === undefined ? undefined : this.list[i];
  }

  items(): ChatItem[] {
    return this.list;
  }

  upsert(item: ChatItem): void {
    const next = item.kind === "tool" && item.output ? { ...item, output: tail(item.output) } : item;
    const i = this.index.get(item.id);
    if (i === undefined) {
      this.index.set(item.id, this.list.length);
      this.list.push(next);
    } else this.list[i] = next;
  }

  /** Returns the item after the append, or undefined when there is no such item. */
  append(id: string, text: string): ChatItem | undefined {
    const i = this.index.get(id);
    if (i === undefined || !text) return undefined;
    const cur = this.list[i];
    const next: ChatItem = cur.kind === "tool" ? { ...cur, output: tail((cur.output ?? "") + text) } : { ...cur, text: cur.text + text };
    this.list[i] = next;
    return next;
  }
}

export class ChatLog extends ItemBuffer {
  busy = false;
  approvals: ChatApproval[] = [];
  ready = false;
  readonly sessionId: string;
  private sink: ChatSink;

  constructor(sessionId: string, sink: ChatSink) {
    super();
    this.sessionId = sessionId;
    this.sink = sink;
  }

  state(): ChatState {
    return { sessionId: this.sessionId, items: this.list, busy: this.busy, approvals: this.approvals, ready: this.ready };
  }

  reset(items: ChatItem[]): void {
    this.list = [];
    this.index.clear();
    for (const it of items) super.upsert(it);
    this.ready = true;
    this.sink.reset(this.state());
  }

  override upsert(item: ChatItem): void {
    super.upsert(item);
    this.sink.item(this.get(item.id)!);
  }

  override append(id: string, text: string): ChatItem | undefined {
    const next = super.append(id, text);
    if (next) this.sink.delta(id, text);
    return next;
  }

  notice(text: string, tone: "info" | "error" = "error"): void {
    this.upsert({ kind: "notice", id: `notice-${Date.now()}-${this.list.length}`, text, tone });
  }

  setBusy(busy: boolean): void {
    if (busy === this.busy) return;
    this.busy = busy;
    if (!busy) this.approvals = [];
    this.sink.status(this.busy, this.approvals);
  }

  ask(a: ChatApproval): void {
    this.approvals = [...this.approvals.filter((x) => x.id !== a.id), a];
    this.sink.status(this.busy, this.approvals);
  }

  answered(id: string): void {
    this.approvals = this.approvals.filter((x) => x.id !== id);
    this.sink.status(this.busy, this.approvals);
  }

  /** Plain text of the conversation, for settle notes and search. */
  text(): string {
    return this.list
      .map((it) => {
        if (it.kind === "user") return `> ${[it.text, it.images?.length ? `[${it.images.length} image${it.images.length > 1 ? "s" : ""}]` : ""].filter(Boolean).join(" ")}`;
        if (it.kind === "assistant") return it.text;
        if (it.kind === "tool") return `[${it.name}] ${it.summary}`;
        if (it.kind === "notice") return `(${it.text})`;
        return "";
      })
      .filter(Boolean)
      .join("\n\n");
  }
}
