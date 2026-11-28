import { isEvent } from "./index.ts";
import type { EventName, Events, Method, Params, Result, ServerMessage } from "./index.ts";

type Handler<E extends EventName> = (data: Events[E]) => void;
type Pending = { resolve: (v: unknown) => void; reject: (e: Error) => void };

export type ClientState = "connecting" | "open" | "closed";

export class SaturnClient {
  private ws: WebSocket | null = null;
  private seq = 0;
  private pending = new Map<number, Pending>();
  private handlers = new Map<string, Set<(d: unknown) => void>>();
  private stateHandlers = new Set<(s: ClientState) => void>();
  private retry: ReturnType<typeof setTimeout> | null = null;
  private closedByUser = false;
  state: ClientState = "closed";
  readonly url: string;
  readonly reconnect: boolean;

  constructor(url: string, token: string | null, reconnect = true) {
    this.reconnect = reconnect;
    // String building rather than URL.searchParams, which React Native only partly implements.
    this.url = token ? `${url}${url.includes("?") ? "&" : "?"}token=${encodeURIComponent(token)}` : url;
  }

  connect(): Promise<void> {
    this.closedByUser = false;
    return new Promise((resolve, reject) => {
      this.setState("connecting");
      const ws = new WebSocket(this.url);
      this.ws = ws;
      let opened = false;
      ws.onopen = () => {
        opened = true;
        this.setState("open");
        resolve();
      };
      ws.onmessage = (ev) => this.receive(String(ev.data));
      ws.onclose = () => {
        this.ws = null;
        for (const p of this.pending.values()) p.reject(new Error("connection closed"));
        this.pending.clear();
        this.setState("closed");
        if (!opened) reject(new Error(`could not connect to ${redact(this.url)}`));
        if (this.reconnect && !this.closedByUser) {
          this.retry = setTimeout(() => this.connect().catch(() => {}), 1000);
        }
      };
      ws.onerror = () => {};
    });
  }

  close(): void {
    this.closedByUser = true;
    if (this.retry) clearTimeout(this.retry);
    this.ws?.close();
  }

  call<M extends Method>(method: M, params: Params<M>): Promise<Result<M>> {
    const ws = this.ws;
    if (!ws || ws.readyState !== WebSocket.OPEN) {
      return Promise.reject(new Error("not connected to saturnd"));
    }
    const id = ++this.seq;
    ws.send(JSON.stringify({ id, method, params }));
    return new Promise((resolve, reject) => {
      this.pending.set(id, { resolve: resolve as (v: unknown) => void, reject });
    });
  }

  on<E extends EventName>(event: E, fn: Handler<E>): () => void {
    let set = this.handlers.get(event);
    if (!set) this.handlers.set(event, (set = new Set()));
    const f = fn as (d: unknown) => void;
    set.add(f);
    return () => set.delete(f);
  }

  onState(fn: (s: ClientState) => void): () => void {
    this.stateHandlers.add(fn);
    return () => this.stateHandlers.delete(fn);
  }

  private setState(s: ClientState): void {
    this.state = s;
    for (const fn of this.stateHandlers) fn(s);
  }

  private receive(raw: string): void {
    let msg: ServerMessage;
    try {
      msg = JSON.parse(raw) as ServerMessage;
    } catch {
      return;
    }
    if (isEvent(msg)) {
      for (const fn of this.handlers.get(msg.event) ?? []) fn(msg.data);
      return;
    }
    const p = this.pending.get(msg.id);
    if (!p) return;
    this.pending.delete(msg.id);
    if (msg.error) p.reject(new Error(msg.error.message));
    else p.resolve(msg.result);
  }
}

function redact(url: string): string {
  return url.replace(/([?&]token=)[^&]*/, "$1…");
}
