import { createServer } from "node:http";
import type { Server } from "node:http";
import { timingSafeEqual } from "node:crypto";
import { WebSocketServer } from "ws";
import type { WebSocket } from "ws";
import type { EventName, Events, Method, RpcRequest } from "@saturn/protocol";
import { Core } from "./core.ts";
import type { Paths } from "./paths.ts";
import { ensureToken } from "./token.ts";

function same(a: string, b: string): boolean {
  const x = Buffer.from(a);
  const y = Buffer.from(b);
  return x.length === y.length && timingSafeEqual(x, y);
}

interface Client {
  ws: WebSocket;
  attached: Set<string>;
}

export interface Daemon {
  core: Core;
  http: Server;
  port: number;
  close(): Promise<void>;
}

export function startDaemon(p: Paths, host: string, port: number): Promise<Daemon> {
  const token = ensureToken(p);
  const clients = new Set<Client>();

  const emit = <E extends EventName>(event: E, data: Events[E]): void => {
    const msg = JSON.stringify({ event, data });
    const target = event === "pty.data" ? (data as Events["pty.data"]).id : null;
    for (const c of clients) {
      if (target && !c.attached.has(target)) continue;
      if (c.ws.readyState === c.ws.OPEN) c.ws.send(msg);
    }
  };
  const core = new Core(p, emit);

  const http = createServer((req, res) => {
    if (req.url === "/health") {
      res.writeHead(200, { "content-type": "application/json" });
      res.end(JSON.stringify({ ok: true, machine: core.config().machine }));
      return;
    }
    res.writeHead(404).end();
  });
  const wss = new WebSocketServer({ noServer: true, maxPayload: 16 * 1024 * 1024 });

  http.on("upgrade", (req, socket, head) => {
    const url = new URL(req.url ?? "/", "http://x");
    const given = url.searchParams.get("token") ?? "";
    if (!same(given, token)) {
      socket.write("HTTP/1.1 401 Unauthorized\r\n\r\n");
      socket.destroy();
      return;
    }
    wss.handleUpgrade(req, socket, head, (ws) => {
      const c: Client = { ws, attached: new Set() };
      clients.add(c);
      ws.on("close", () => clients.delete(c));
      ws.on("message", (raw) => void handle(c, String(raw)));
    });
  });

  async function handle(c: Client, raw: string): Promise<void> {
    let req: RpcRequest;
    try {
      req = JSON.parse(raw) as RpcRequest;
    } catch {
      return;
    }
    const fn = core.handlers[req.method as Method] as ((p: unknown) => unknown) | undefined;
    let reply: string;
    try {
      if (!fn) throw new Error(`unknown method ${req.method}`);
      const params = (req.params ?? {}) as Record<string, unknown>;
      const result = await fn(params);
      if (req.method === "pty.attach") c.attached.add(String(params.id));
      if (req.method === "pty.detach") c.attached.delete(String(params.id));
      reply = JSON.stringify({ id: req.id, result: result ?? null });
    } catch (e) {
      reply = JSON.stringify({ id: req.id, error: { message: (e as Error).message } });
    }
    if (c.ws.readyState === c.ws.OPEN) c.ws.send(reply);
  }

  return new Promise((resolve, reject) => {
    http.once("error", reject);
    http.listen(port, host, () => {
      const addr = http.address();
      const actual = typeof addr === "object" && addr ? addr.port : port;
      core.listening(host, actual);
      resolve({
        core,
        http,
        port: actual,
        close: () =>
          new Promise((done) => {
            for (const c of clients) c.ws.close();
            wss.close();
            core.shutdown();
            http.close(() => done());
          }),
      });
    });
  });
}
