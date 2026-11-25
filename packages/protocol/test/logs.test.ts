import { describe, expect, it } from "bun:test";
import { frames, groupLogs, parseLine, splitTimestamp } from "../src/logs.ts";

describe("logs", () => {
  it("splits the docker timestamp", () => {
    expect(splitTimestamp("2026-11-25T07:00:01.123456789Z hello")).toEqual({ time: Date.parse("2026-11-25T07:00:01.123Z"), text: "hello" });
    expect(splitTimestamp("plain")).toEqual({ time: null, text: "plain" });
  });

  it("reads pino and structlog json", () => {
    const p = parseLine('{"level":50,"time":1764054000000,"pid":1,"hostname":"x","msg":"boom","req":{"method":"GET","url":"/v1"},"ms":12}');
    expect(p).toMatchObject({ level: "error", msg: "boom", time: 1764054000000 });
    expect(p.fields).toEqual([
      ["req.method", "GET"],
      ["req.url", "/v1"],
      ["ms", "12"],
    ]);
    expect(parseLine('{"event":"started","level":"warning","timestamp":"2026-11-25T07:00:00Z"}')).toMatchObject({ level: "warn", msg: "started" });
  });

  it("pulls the stack out of a json error", () => {
    const p = parseLine(JSON.stringify({ level: "error", msg: "request failed", err: { type: "TypeError", message: "x is undefined", stack: "TypeError: x is undefined\n    at refill (/app/src/limits.ts:41:13)\n    at /app/node_modules/express/index.js:5:1" } }));
    expect(p.stack).toHaveLength(2);
    expect(p.fields.map(([k]) => k)).not.toContain("err.stack");
    expect(frames(p.stack)).toEqual([
      { file: "/app/src/limits.ts", line: 41, col: 13, fn: "refill", ours: true },
      { file: "/app/node_modules/express/index.js", line: 5, col: 1, fn: null, ours: false },
    ]);
  });

  it("finds levels in text and logfmt lines", () => {
    expect(parseLine("[2026-11-25 07:00] WARN disk almost full").level).toBe("warn");
    expect(parseLine('time=x level=error msg="db down" host=db retries=3')).toMatchObject({ level: "error", fields: [["host", "db"], ["retries", "3"]] });
    expect(parseLine("listening on :3000").level).toBeNull();
  });

  it("folds node and python stack traces into the entry above", () => {
    const entries = groupLogs([
      "2026-11-25T07:00:00Z server started",
      "2026-11-25T07:00:01Z TypeError: Cannot read properties of undefined (reading 'tokens')",
      "2026-11-25T07:00:01Z     at refill (/app/src/middleware/limits.ts:41:13)",
      "2026-11-25T07:00:01Z     at node:internal/process/task_queues:95:5",
      "2026-11-25T07:00:02Z Traceback (most recent call last):",
      '2026-11-25T07:00:02Z   File "/srv/app/views.py", line 12, in index',
      "2026-11-25T07:00:02Z     return 1 / 0",
      "2026-11-25T07:00:02Z ZeroDivisionError: division by zero",
      "2026-11-25T07:00:03Z next",
    ]);
    expect(entries.map((e) => [e.level, e.msg, e.stack.length])).toEqual([
      [null, "server started", 0],
      ["error", "TypeError: Cannot read properties of undefined (reading 'tokens')", 2],
      ["error", "ZeroDivisionError: division by zero", 2],
      [null, "next", 0],
    ]);
    expect(frames(entries[1].stack).map((f) => f.ours)).toEqual([true, false]);
    expect(frames(entries[2].stack)).toEqual([{ file: "/srv/app/views.py", line: 12, col: null, fn: "index", ours: true }]);
  });

  it("counts anonymous functions in your files as your code", () => {
    expect(frames(["    at <anonymous> (/app/src/routes/usage.js:11:21)", "    at processTicksAndRejections (node:internal/process/task_queues:95:5)"]).map((f) => [f.file, f.ours])).toEqual([
      ["/app/src/routes/usage.js", true],
      ["node:internal/process/task_queues", false],
    ]);
  });

  it("reads php and go frames", () => {
    expect(frames(["#0 /var/www/app/Http/Kernel.php(88): handle()", "\t/go/src/app/main.go:42 +0x1d"])).toEqual([
      { file: "/var/www/app/Http/Kernel.php", line: 88, col: null, fn: "handle()", ours: true },
      { file: "/go/src/app/main.go", line: 42, col: null, fn: null, ours: true },
    ]);
  });
});
