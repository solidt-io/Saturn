import { expect, test } from "bun:test";
import { join } from "node:path";

const main = join(import.meta.dirname, "../src/main.ts");

test("bun entry prints help", async () => {
  const proc = Bun.spawn(["bun", main, "help"], { stdout: "pipe", stderr: "pipe" });
  const out = await new Response(proc.stdout).text();
  expect(await proc.exited).toBe(0);
  expect(out).toContain("saturn mcp [--parent id]");
});

test("bun entry serves mcp --parent against a fake daemon", async () => {
  const token = "tok";
  const server = Bun.serve({
    port: 0,
    fetch(req, srv) {
      if (srv.upgrade(req)) return undefined;
      return new Response("no", { status: 400 });
    },
    websocket: {
      message(ws, raw) {
        const msg = JSON.parse(String(raw)) as { id: number; method: string; params: Record<string, unknown> };
        const reply = (result: unknown) => ws.send(JSON.stringify({ id: msg.id, result }));
        if (msg.method === "mcp.open") {
          expect(msg.params.sessionId).toBe("parent-1");
          reply({
            connectionId: "c1",
            capabilities: { tools: { listChanged: true } },
            instructions: "delegate",
          });
        } else if (msg.method === "mcp.request") {
          reply({ result: { tools: [{ name: "delegate" }] } });
        } else if (msg.method === "mcp.changes" || msg.method === "mcp.close" || msg.method === "mcp.cancel") {
          reply({});
        } else {
          ws.send(JSON.stringify({ id: msg.id, error: { message: `unknown ${msg.method}` } }));
        }
      },
    },
  });
  const proc = Bun.spawn(["bun", main, "mcp", "--parent", "parent-1"], {
    env: { ...process.env, SATURN_URL: `ws://127.0.0.1:${server.port}`, SATURN_TOKEN: token },
    stdin: "pipe",
    stdout: "pipe",
    stderr: "pipe",
  });
  const reader = proc.stdout.getReader();
  let buf = "";
  const readLine = async () => {
    for (;;) {
      const i = buf.indexOf("\n");
      if (i >= 0) {
        const line = buf.slice(0, i);
        buf = buf.slice(i + 1);
        return JSON.parse(line);
      }
      const { done, value } = await reader.read();
      if (done) throw new Error(`mcp stdout closed: ${await new Response(proc.stderr).text()}`);
      buf += new TextDecoder().decode(value);
    }
  };
  proc.stdin.write(`${JSON.stringify({ jsonrpc: "2.0", id: 1, method: "initialize", params: { protocolVersion: "2025-03-26" } })}\n`);
  const init = await readLine();
  expect(init.result.protocolVersion).toBe("2025-03-26");
  proc.stdin.write(`${JSON.stringify({ jsonrpc: "2.0", id: 2, method: "tools/list", params: {} })}\n`);
  const tools = await readLine();
  expect(tools.result.tools[0].name).toBe("delegate");
  proc.stdin.end();
  expect(await proc.exited).toBe(0);
  server.stop(true);
});
