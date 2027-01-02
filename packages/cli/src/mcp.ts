/** MCP stdio adapter. The authenticated owning daemon resolves tools and binds them to a session. */

const VERSIONS = ["2025-06-18", "2025-03-26", "2024-11-05"] as const;
const MAX_FRAME = 1024 * 1024;
const VERSION = "0.1.0";

export type Rpc = {
  call(method: string, params: unknown): Promise<unknown>;
  watch?(signal: () => void): () => void;
};

type Json = Record<string, unknown>;

function error(id: unknown, code: number, message: string): Json {
  return { id, error: { code, message } };
}

function isObject(v: unknown): v is Json {
  return typeof v === "object" && v !== null && !Array.isArray(v);
}

function idKey(id: unknown): string {
  return JSON.stringify(id);
}

function validId(id: unknown): boolean {
  return (typeof id === "number" && Number.isInteger(id)) || (typeof id === "string" && id.length <= 256);
}

type Phase = "start" | "initializing" | "ready" | "legacy";

type Incoming =
  | { kind: "reply"; id: unknown; reply: { ok: true; value: unknown } | { ok: false; error: string } }
  | { kind: "changes"; result: { ok: true; value: unknown } | { ok: false } }
  | { kind: "cancelled" };

class Session {
  phase: Phase = "start";
  seen = new Set<string>();
  pending = new Set<string>();
  cancelled = new Set<string>();
  inflight = new Set<Promise<Incoming>>();
  refreshing = false;

  client: Rpc;
  opened: Json;

  constructor(client: Rpc, opened: Json) {
    this.client = client;
    this.opened = opened;
  }

  input(frame: Json): Json | null {
    const id = frame.id;
    const method = frame.jsonrpc === "2.0" && typeof frame.method === "string" ? frame.method : null;
    if (!method) return error(null, -32600, "Invalid JSON-RPC request");
    const params = frame.params != null ? frame.params : {};
    const connection = this.opened.connectionId;
    if (!("id" in frame)) {
      if (method === "notifications/initialized" && (this.phase === "initializing" || this.phase === "legacy")) {
        this.phase = "ready";
      } else if (method === "notifications/cancelled" && isObject(params)) {
        const request = params.requestId;
        const key = idKey(request);
        if (this.pending.has(key) && !this.cancelled.has(key)) {
          this.cancelled.add(key);
          this.track(
            this.client.call("mcp.cancel", { connectionId: connection, requestId: request }).then(
              () => ({ kind: "cancelled" }) as Incoming,
              () => ({ kind: "cancelled" }) as Incoming,
            ),
          );
        }
      }
      return null;
    }
    if (!validId(id)) return error(null, -32600, "Invalid request id");
    const key = idKey(id);
    if (this.seen.size >= 65536 || this.seen.has(key)) {
      return error(id, -32600, "Request id already used or connection limit reached");
    }
    this.seen.add(key);
    if (!isObject(params)) return error(id, -32602, "Expected named parameters");
    if (method === "ping") return { id, result: {} };
    if (method === "initialize") {
      if (this.phase !== "start") return error(id, -32600, "Already initialized");
      const requested = typeof params.protocolVersion === "string" ? params.protocolVersion : "";
      const version = (VERSIONS as readonly string[]).includes(requested) ? requested : VERSIONS[0];
      this.phase = "clientInfo" in params || "capabilities" in params ? "initializing" : "legacy";
      return {
        id,
        result: {
          protocolVersion: version,
          capabilities: this.opened.capabilities,
          serverInfo: { name: "saturn", version: VERSION },
          instructions: this.opened.instructions,
        },
      };
    }
    if (this.phase === "initializing") return error(id, -32002, "Send notifications/initialized first");
    if (
      method === "tools/list" ||
      method === "tools/call" ||
      method === "resources/list" ||
      method === "resources/read" ||
      method === "resources/templates/list" ||
      method === "prompts/list" ||
      method === "prompts/get"
    ) {
      if (this.phase === "start") {
        if (method !== "tools/list") return error(id, -32002, "Initialize first");
        this.phase = "legacy";
      }
      if (this.pending.size >= 32) return error(id, -32000, "Too many concurrent MCP requests");
      this.pending.add(key);
      this.track(
        this.client.call("mcp.request", {
          connectionId: connection,
          requestId: id,
          method,
          params,
        }).then(
          (value) => ({ kind: "reply" as const, id, reply: { ok: true as const, value } }),
          (e: unknown) => ({
            kind: "reply" as const,
            id,
            reply: { ok: false as const, error: e instanceof Error ? e.message : String(e) },
          }),
        ),
      );
      return null;
    }
    return error(id, -32601, "Method not found");
  }

  changes(): void {
    if (this.phase !== "ready" || this.refreshing) return;
    this.refreshing = true;
    this.track(
      this.client.call("mcp.changes", { connectionId: this.opened.connectionId }).then(
        (value) => ({ kind: "changes" as const, result: { ok: true as const, value } }),
        () => ({ kind: "changes" as const, result: { ok: false as const } }),
      ),
    );
  }

  private track(p: Promise<Incoming>): void {
    this.inflight.add(p);
    void p.finally(() => this.inflight.delete(p));
  }
}

async function send(out: { write(s: string): void | Promise<unknown> }, msg: Json): Promise<void> {
  await out.write(`${JSON.stringify({ jsonrpc: "2.0", ...msg })}\n`);
}

function asciiWhitespace(line: Buffer): boolean {
  for (const b of line) {
    if (b !== 0x09 && b !== 0x0a && b !== 0x0b && b !== 0x0c && b !== 0x0d && b !== 0x20) return false;
  }
  return true;
}

export async function serveMcp(
  client: Rpc,
  parent: string,
  input: AsyncIterable<Uint8Array | string>,
  output: { write(s: string): void | Promise<unknown> },
): Promise<void> {
  const opened = (await client.call("mcp.open", { sessionId: parent })) as Json;
  const close = { connectionId: opened.connectionId };
  let fire: (() => void) | undefined;
  let changeWait = new Promise<void>((resolve) => {
    fire = resolve;
  });
  const arm = () => {
    changeWait = new Promise<void>((resolve) => {
      fire = resolve;
    });
  };
  const unsubscribe = client.watch?.(() => fire?.()) ?? (() => {});
  const session = new Session(client, opened);

  let buf = Buffer.alloc(0);
  let ended = false;
  const iterator = input[Symbol.asyncIterator]();
  let pendingRead: Promise<IteratorResult<Uint8Array | string>> | null = iterator.next();

  const takeLine = (): Buffer | "eof" | "overflow" | null => {
    const nl = buf.indexOf(0x0a);
    if (nl >= 0) {
      const line = buf.subarray(0, nl + 1);
      buf = buf.subarray(nl + 1);
      if (line.length > MAX_FRAME) return "overflow";
      return Buffer.from(line);
    }
    if (buf.length > MAX_FRAME) return "overflow";
    if (ended) {
      if (buf.length === 0) return "eof";
      const line = buf;
      buf = Buffer.alloc(0);
      return Buffer.from(line);
    }
    return null;
  };

  try {
    let periodic = Date.now() + 15_000;
    while (true) {
      const line = takeLine();
      if (line === "eof") break;
      if (line === "overflow") {
        await send(output, error(null, -32600, "MCP request exceeds 1 MiB"));
        break;
      }
      if (line) {
        if (!asciiWhitespace(line)) {
          try {
            const frame = JSON.parse(line.toString("utf8")) as Json;
            const reply = session.input(frame);
            if (reply) await send(output, reply);
          } catch {
            await send(output, error(null, -32700, "Parse error"));
          }
        }
        continue;
      }

      const waits: Promise<{ type: string; value?: unknown }>[] = [];
      if (pendingRead) waits.push(pendingRead.then((value) => ({ type: "read", value })));
      if (session.inflight.size) {
        waits.push(Promise.race([...session.inflight]).then((value) => ({ type: "rpc", value })));
      }
      if (session.phase === "ready" && !session.refreshing) {
        waits.push(changeWait.then(() => ({ type: "change" })));
        waits.push(Bun.sleep(Math.max(0, periodic - Date.now())).then(() => ({ type: "tick" })));
      }
      if (!waits.length) break;
      const winner = await Promise.race(waits);
      if (winner.type === "read") {
        const result = winner.value as IteratorResult<Uint8Array | string>;
        pendingRead = null;
        if (result.done) ended = true;
        else {
          const chunk = typeof result.value === "string" ? Buffer.from(result.value) : Buffer.from(result.value);
          buf = Buffer.concat([buf, chunk]);
          pendingRead = iterator.next();
        }
      } else if (winner.type === "rpc") {
        const response = winner.value as Incoming;
        if (response.kind === "reply") {
          const key = idKey(response.id);
          session.pending.delete(key);
          if (session.cancelled.delete(key)) continue;
          let body: Json;
          if (response.reply.ok) {
            const value = response.reply.value;
            if (isObject(value) && ("result" in value || "error" in value)) body = { ...value };
            else body = error(response.id, -32603, "Invalid daemon reply");
          } else {
            body = error(response.id, -32603, response.reply.error);
          }
          body.id = response.id;
          await send(output, body);
        } else if (response.kind === "changes") {
          session.refreshing = false;
          if (response.result.ok && isObject(response.result.value)) {
            const notes = response.result.value.notifications;
            if (Array.isArray(notes)) {
              for (const method of notes) {
                if (typeof method === "string") await send(output, { method });
              }
            }
          }
        }
      } else if (winner.type === "change" || winner.type === "tick") {
        if (winner.type === "change") arm();
        if (winner.type === "tick") periodic = Date.now() + 15_000;
        session.changes();
      }
    }
  } finally {
    unsubscribe();
    await Promise.race([client.call("mcp.close", close).catch(() => undefined), Bun.sleep(750)]);
  }
}

export function watchClient(
  client: { on(event: string, fn: (data: unknown) => void): () => void },
  signal: () => void,
): () => void {
  const events = ["mcp.changed", "config.changed", "wiki.changed", "bots.changed"];
  const offs = events.map((event) => client.on(event, () => signal()));
  return () => {
    for (const off of offs) off();
  };
}
