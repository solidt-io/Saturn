import { describe, expect, it } from "bun:test";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import {
  locations,
  parseJunit,
  parseOutput,
  runTest,
  stripAnsi,
  summarize,
} from "../src/tests_run.ts";

function repo(): { dir: string; cleanup: () => void } {
  const dir = mkdtempSync(join(tmpdir(), "saturn-tests-"));
  mkdirSync(join(dir, "src"), { recursive: true });
  mkdirSync(join(dir, "test"), { recursive: true });
  writeFileSync(join(dir, "src", "math.ts"), "x");
  writeFileSync(join(dir, "test", "math.test.ts"), "x");
  return { dir, cleanup: () => rmSync(dir, { recursive: true, force: true }) };
}

describe("tests run", () => {
  it("finds file:line inside the repo only", () => {
    const { dir, cleanup } = repo();
    try {
      const text = `at x (file://${dir}/test/math.test.ts:10:5)\n at node_modules/vitest/a.js:3\n ❯ src/math.ts:4\n /etc/passwd.c:1\n ghost.ts:9`;
      expect(locations(text, dir, true)).toEqual([
        { file: "test/math.test.ts", line: 10, col: 5 },
        { file: "src/math.ts", line: 4, col: null },
      ]);
    } finally {
      cleanup();
    }
  });

  it("keeps a drive letter only outside a word", () => {
    expect(locations("at C:/app/x.ts:3", "/", false)).toEqual([{ file: "C:/app/x.ts", line: 3, col: null }]);
    expect(locations("ab:src/x.ts:3", "/", false)).toEqual([{ file: "src/x.ts", line: 3, col: null }]);
  });

  it("parses junit from vitest and node test", () => {
    const { dir, cleanup } = repo();
    try {
      const vitest = `<testsuites><testsuite name="a"><testcase classname="test/math.test.ts" name="ok"/><testcase classname="test/math.test.ts" name="bad"><failure message="expected 1 to be 2">AssertionError
 ❯ test/math.test.ts:7:3</failure></testcase><testcase name="s"><skipped/></testcase></testsuite></testsuites>`;
      expect(parseJunit(vitest, dir, true)).toEqual({
        passed: 1,
        failed: 1,
        skipped: 1,
        failures: [
          {
            name: "test/math.test.ts › bad",
            file: "test/math.test.ts",
            line: 7,
            col: 3,
            message: "expected 1 to be 2\nAssertionError",
          },
        ],
      });
      const node = `<testsuites><testcase name="pct" classname="test" file="${dir}/test/math.test.ts" failure="x"><failure type="testCodeFailure" message="Expected equal:&#10;&#10;1 !== 2">at (file://${dir}/test/math.test.ts:10:10)</failure></testcase><testcase name="ok" classname="test"/></testsuites>`;
      const parsed = parseJunit(node, dir, true);
      expect([parsed.passed, parsed.failed]).toEqual([1, 1]);
      expect(parsed.failures[0]?.file).toBe("test/math.test.ts");
      expect(parsed.failures[0]?.line).toBe(10);
      expect(parsed.failures[0]?.message).toBe("Expected equal:\n1 !== 2");
    } finally {
      cleanup();
    }
  });

  it("reads junit text entities and cdata", () => {
    const parsed = parseJunit(
      `<testsuite><testcase name="a"><error><![CDATA[a < b &amp; c]]></error></testcase><testcase name="b"><failure>x &lt; y&nbsp;z</failure></testcase></testsuite>`,
      "/",
      false,
    );
    expect(parsed.failed).toBe(2);
    expect(parsed.failures[0]?.message).toBe("a < b &amp; c");
    expect(parsed.failures[1]?.message).toBe("x < y\u00a0z");
  });

  it("reads summaries from plain output", () => {
    const { dir, cleanup } = repo();
    try {
      const counts = (text: string) => {
        const parsed = parseOutput(text, dir, true);
        return [parsed.passed, parsed.failed];
      };
      expect(counts("test result: FAILED. 3 passed; 1 failed; 0 ignored")).toEqual([3, 1]);
      expect(counts(" Tests  2 failed | 5 passed (7)")).toEqual([5, 2]);
      expect(counts("Tests:       1 failed, 4 passed, 5 total")).toEqual([4, 1]);
      expect(counts("==== 2 failed, 8 passed in 0.12s ====")).toEqual([8, 2]);
      expect(counts("ℹ tests 3\nℹ suites 0\nℹ pass 2\nℹ fail 1\nℹ cancelled 0\nℹ skipped 0")).toEqual([2, 1]);
      expect(counts("  1 failed\n  1 flaky\n  4 passed (3.2s)")).toEqual([5, 1]);
    } finally {
      cleanup();
    }
  });

  it("names failures from the lines above", () => {
    const { dir, cleanup } = repo();
    try {
      const parsed = parseOutput(
        "FAIL  test/math.test.ts > adds\nAssertionError: expected 1 to be 2\n ❯ test/math.test.ts:7:3",
        dir,
        true,
      );
      expect(parsed.failures).toEqual([
        {
          name: "test/math.test.ts > adds",
          file: "test/math.test.ts",
          line: 7,
          col: 3,
          message: "AssertionError: expected 1 to be 2",
        },
      ]);
    } finally {
      cleanup();
    }
  });

  it("never reports a failing exit as green", () => {
    const { dir, cleanup } = repo();
    try {
      expect(summarize("garbage", 0, dir, null, Date.now()).failures).toEqual([]);
    } finally {
      cleanup();
    }
  });

  it("strips ansi", () => {
    expect(stripAnsi("\x1b[31mred\x1b[0m\r\n\x1b]8;;http://x\x07link\x1b]8;;\x07")).toBe("red\nlink");
  });

  it("runs a command and reads its report", async () => {
    const { dir, cleanup } = repo();
    try {
      const xml = `<testsuite><testcase name="a"/><testcase name="b"><failure message="boom">at test/math.test.ts:2</failure></testcase></testsuite>`;
      const seen: string[] = [];
      const run = await runTest({
        run: {
          id: "r",
          sessionId: "s",
          name: "t",
          command: `echo "$X"; printf '%s' '${xml}' > out/r.xml; exit 1`,
          cwd: dir,
          status: "running",
          startedAt: Date.now(),
          endedAt: null,
          passed: 0,
          failed: 0,
          skipped: 0,
          failures: [],
          output: "",
        },
        shell: "sh",
        report: "out/r.xml",
        env: { X: "hello" },
        update: (item) => seen.push(item.status),
      });
      expect(run.status).toBe("failed");
      expect([run.passed, run.failed]).toEqual([1, 1]);
      expect(run.failures[0]?.line).toBe(2);
      expect(run.output).toBe("hello\n");
      expect(run.endedAt).not.toBeNull();
      expect(seen).toEqual(["failed"]);
    } finally {
      cleanup();
    }
  });

  it("fails a nonzero exit without counts and reports spawn errors", async () => {
    const { dir, cleanup } = repo();
    try {
      const run = await runTest({
        run: {
          id: "r",
          sessionId: "s",
          name: "t",
          command: "exit 3",
          cwd: dir,
          status: "running",
          startedAt: Date.now(),
          endedAt: null,
          passed: 0,
          failed: 0,
          skipped: 0,
          failures: [],
          output: "",
        },
        shell: "sh",
        report: null,
        env: {},
        update: () => {},
      });
      expect([run.status, run.failed]).toEqual(["failed", 1]);
      const ok = await runTest({
        run: {
          id: "r",
          sessionId: "s",
          name: "t",
          command: "echo 'test result: ok. 2 passed; 0 failed; 1 ignored'",
          cwd: dir,
          status: "running",
          startedAt: Date.now(),
          endedAt: null,
          passed: 0,
          failed: 0,
          skipped: 0,
          failures: [],
          output: "",
        },
        shell: "sh",
        report: null,
        env: {},
        update: () => {},
      });
      expect([ok.status, ok.passed, ok.skipped, ok.failed]).toEqual(["passed", 2, 1, 0]);
      const bad = await runTest({
        run: {
          id: "r",
          sessionId: "s",
          name: "t",
          command: "true",
          cwd: dir,
          status: "running",
          startedAt: Date.now(),
          endedAt: null,
          passed: 0,
          failed: 0,
          skipped: 0,
          failures: [],
          output: "",
        },
        shell: "/no/such/shell",
        report: null,
        env: {},
        update: () => {},
      });
      expect(bad.status).toBe("error");
      expect(bad.output).toBe("Error: spawn /no/such/shell ENOENT");
    } finally {
      cleanup();
    }
  });
});
