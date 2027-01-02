import { describe, expect, test } from "bun:test";
import { serveMcp, type Rpc } from "../src/mcp.ts";

class Fake implements Rpc {
  calls: [string, unknown][] = [];
  slow = Promise.withResolvers<void>();
  waiting = Promise.withResolvers<void>();
  cancelled = Promise.withResolvers<void>();
  notify: (() => void) | null = null;
  update = false;

  watch(signal: () => void): () => void {
    this.notify = signal;
    return () => {
      this.notify = null;
    };
  }

  async call(method: string, params: unknown): Promise<unknown> {
    this.calls.push([method, params]);
    const p = params as Record<string, unknown>;
    if (method === "mcp.open") {
      return {
        connectionId: "private",
        capabilities: { tools: { listChanged: true } },
        instructions: "Only this role.",
      };
    }
    if (method === "mcp.request") {
      const inner = p.params as Record<string, unknown>;
      if (inner.name === "slow") {
        this.waiting.resolve();
        await this.slow.promise;
      }
      return { result: { echo: inner } };
    }
    if (method === "mcp.changes") {
      if (this.update) {
        this.update = false;
        return { notifications: ["notifications/tools/list_changed"] };
      }
      return {};
    }
    if (method === "mcp.close") return {};
    if (method === "mcp.cancel") {
      this.cancelled.resolve();
      return {};
    }
    throw new Error(`Unexpected daemon RPC ${method}`);
  }
}

function client() {
  const stub = new Fake();
  const inbox: Array<string | null> = [];
  let push: ((chunk: string | null) => void) | null = null;
  const input = {
    async *[Symbol.asyncIterator]() {
      for (;;) {
        const chunk = await new Promise<string | null>((resolve) => {
          if (inbox.length) resolve(inbox.shift()!);
          else push = resolve;
        });
        if (chunk == null) return;
        yield chunk;
      }
    },
  };
  const lines: string[] = [];
  let buf = "";
  let waitLine: ((s: string) => void) | null = null;
  const output = {
    write(s: string) {
      buf += s;
      for (;;) {
        const i = buf.indexOf("\n");
        if (i < 0) break;
        const line = buf.slice(0, i);
        buf = buf.slice(i + 1);
        if (waitLine) {
          const w = waitLine;
          waitLine = null;
          w(line);
        } else lines.push(line);
      }
    },
  };
  const done = serveMcp(stub, "s", input, output);
  const send = (frame: unknown) => {
    const text = `${JSON.stringify(frame)}\n`;
    if (push) {
      const p = push;
      push = null;
      p(text);
    } else inbox.push(text);
  };
  const raw = (text: string) => {
    if (push) {
      const p = push;
      push = null;
      p(text);
    } else inbox.push(text);
  };
  const read = async () => {
    if (lines.length) return JSON.parse(lines.shift()!);
    const line = await Promise.race([
      new Promise<string>((resolve) => {
        waitLine = resolve;
      }),
      Bun.sleep(2000).then(() => {
        throw new Error("timed out waiting for MCP frame");
      }),
    ]);
    return JSON.parse(line);
  };
  const request = async (id: number | string, method: string, params: unknown = {}) => {
    send({ jsonrpc: "2.0", id, method, params });
    return read();
  };
  const finish = async () => {
    if (push) {
      const p = push;
      push = null;
      p(null);
    } else inbox.push(null);
    await done;
    expect(stub.calls.at(-1)?.[0]).toBe("mcp.close");
  };
  return { stub, send, raw, read, request, finish };
}

describe("mcp stdio", () => {
  test("negotiates lifecycle and advertises daemon metadata", async () => {
    const c = client();
    const init = await c.request(1, "initialize", {
      protocolVersion: "unknown",
      capabilities: {},
      clientInfo: { name: "client", version: "0" },
    });
    expect(init.result.protocolVersion).toBe("2025-06-18");
    expect(init.result.instructions).toBe("Only this role.");
    expect(init.result.capabilities.tools.listChanged).toBe(true);
    expect((await c.request(2, "tools/list")).error.code).toBe(-32002);
    c.send({ jsonrpc: "2.0", method: "notifications/initialized" });
    expect((await c.request(3, "tools/list")).result.echo).toEqual({});
    expect((await c.request(4, "mcp.configure")).error.code).toBe(-32601);
    expect((await c.request(5, "initialize")).error.code).toBe(-32600);
    c.stub.update = true;
    c.stub.notify?.();
    const notification = await c.read();
    expect(notification.method).toBe("notifications/tools/list_changed");
    expect(notification.id).toBeUndefined();
    await c.finish();
  });

  test("supports legacy clients and reports invalid frames", async () => {
    const c = client();
    c.raw("\n{bad\n");
    expect((await c.read()).error.code).toBe(-32700);
    const init = await c.request(1, "initialize", { protocolVersion: "2025-03-26" });
    expect(init.result.protocolVersion).toBe("2025-03-26");
    expect((await c.request(2, "tools/list")).result.echo).toEqual({});
    expect((await c.request(3, "prompts/get", { name: "p" })).result.echo.name).toBe("p");
    expect((await c.request(3, "tools/list")).error.code).toBe(-32600);
    c.send({ jsonrpc: "2.0", id: 4, method: "tools/list", params: [] });
    expect((await c.read()).error.code).toBe(-32602);
    await c.finish();
  });

  test("legacy tools/list without initialize", async () => {
    const c = client();
    expect((await c.request(1, "tools/list")).result.echo).toEqual({});
    await c.finish();
  });

  test("bounds frames without a newline", async () => {
    const c = client();
    c.raw("a".repeat(1024 * 1024 + 1));
    expect((await c.read()).error.code).toBe(-32600);
    await c.finish();
  });

  test("eof never waits for a tool", async () => {
    const c = client();
    await c.request(1, "tools/list");
    c.send({ jsonrpc: "2.0", id: "hold", method: "tools/call", params: { name: "slow" } });
    await c.stub.waiting.promise;
    await c.finish();
    c.stub.slow.resolve();
  });

  test("cancellation drops the reply", async () => {
    const c = client();
    await c.request(1, "tools/list");
    c.send({ jsonrpc: "2.0", id: "hold", method: "tools/call", params: { name: "slow" } });
    await c.stub.waiting.promise;
    expect((await c.request(2, "ping")).id).toBe(2);
    c.send({ jsonrpc: "2.0", method: "notifications/cancelled", params: { requestId: "hold" } });
    await c.stub.cancelled.promise;
    c.stub.slow.resolve();
    expect((await c.request(3, "ping")).id).toBe(3);
    await c.finish();
  });
});
