/** A remote PTY subscription belongs to just one authenticated desktop socket.
 * Closing that socket releases its upstream subscription, not the shell. */
import { SaturnClient } from "@saturn/protocol/client";
import type { HubService } from "./hub.ts";

const TERMINAL_METHODS = new Set(["pty.attach", "pty.input", "pty.resize", "pty.detach"]);
const MAX_TERMINALS = 64;
const CONNECT_MS = 8_000;

type Owner = { send(data: string): void };

type Link = {
  upstream: SaturnClient;
  key: string;
  off: () => void;
};

function call(client: SaturnClient, method: string, params: unknown): Promise<unknown> {
  return (client as unknown as { call(method: string, params: unknown): Promise<unknown> }).call(
    method,
    params,
  );
}

function drop(link: Link): void {
  link.off();
  link.upstream.close();
}

async function connect(client: SaturnClient): Promise<void> {
  let timer: ReturnType<typeof setTimeout> | undefined;
  const connecting = client.connect();
  try {
    await Promise.race([
      connecting,
      new Promise<never>((_, reject) => {
        timer = setTimeout(() => reject(new Error("Environment offline")), CONNECT_MS);
      }),
    ]);
  } catch (error) {
    client.close();
    void connecting.catch(() => {});
    throw error;
  } finally {
    if (timer) clearTimeout(timer);
  }
}

/** Per-socket map of remote terminals, matching crates/saturn-daemon/src/terminal_link.rs. */
export class Terminals {
  private readonly links = new Map<string, Link>();
  private readonly hub: HubService;

  constructor(hub: HubService) {
    this.hub = hub;
  }

  close(): void {
    for (const link of this.links.values()) drop(link);
    this.links.clear();
  }

  async call(owner: Owner, params: Record<string, unknown>): Promise<unknown> {
    const name = String(params.name ?? "");
    const method = String(params.method ?? "");
    const inner = (params.params ?? {}) as Record<string, unknown>;
    if (!TERMINAL_METHODS.has(method)) throw new Error("Invalid terminal method");
    const id = inner.id;
    if (typeof id !== "string" || !id) throw new Error("Missing terminal id");
    const slot = `${name}\0${id}`;
    if (method === "pty.detach") {
      const existing = this.links.get(slot);
      if (existing) drop(existing);
      this.links.delete(slot);
      return null;
    }
    const key = this.hub.key(name);
    if (method === "pty.attach") {
      const previous = this.links.get(slot);
      if (previous) drop(previous);
      this.links.delete(slot);
      if (this.links.size >= MAX_TERMINALS) throw new Error("Too many open terminals");
      const upstream = this.hub.terminalClient(name, key);
      const source = name;
      const expected = key;
      const off = upstream.on("pty.data", (data) => {
        try {
          if (data.id === id && this.hub.key(source) === expected) {
            owner.send(
              JSON.stringify({
                event: "hub.pty.data",
                data: { name: source, id, data: data.data },
              }),
            );
          }
        } catch {
          // The environment disappeared or the owner socket closed.
        }
      });
      const link: Link = { upstream, key, off };
      try {
        await connect(upstream);
        if (this.hub.key(name) !== key) throw new Error("Environment changed");
        const result = await call(upstream, "pty.attach", inner);
        this.links.set(slot, link);
        return result;
      } catch (error) {
        drop(link);
        throw error;
      }
    }
    const link = this.links.get(slot);
    if (!link) throw new Error("Attach the terminal first");
    if (link.key !== key) throw new Error("Environment changed");
    return call(link.upstream, method, inner);
  }
}
