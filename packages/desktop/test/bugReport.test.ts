import { expect, test } from "bun:test";
import { diagnostics, issueUrl } from "../src/bugReport.ts";

test("stuck thread report includes conflicting states without private data", () => {
  const snapshot = {
    platform: "linux",
    view: "plugin:PRIVATE",
    remote: true,
    connection: "open",
    stale: false,
    hello: {
      version: "0.1.0",
      protocol: 1,
      commit: "abc123456789",
      machine: "PRIVATE",
      home: "/home/PRIVATE",
    },
    session: {
      id: "PRIVATE",
      title: "PRIVATE",
      agent: "PRIVATE",
      cwd: "PRIVATE",
      view: "chat",
      driver: "codex",
      status: "running",
    },
    chat: {
      ready: false,
      busy: false,
      items: [
        { kind: "tool", name: "PRIVATE", status: "running", output: "PRIVATE" },
        { kind: "notice", tone: "error", text: "PRIVATE" },
        { kind: "user", text: "PRIVATE" },
      ],
    },
    live: { busy: false, approvals: [{ title: "PRIVATE" }] },
  } as Parameters<typeof diagnostics>[0];
  const body = diagnostics(snapshot);
  expect(body).toContain("saved status running");
  expect(body).toContain("busy false, approvals 1");
  expect(body).toContain("1 running tools");
  expect(body).not.toContain("PRIVATE");
  expect(issueUrl).toBe("https://github.com/solidt-io/Saturn/issues/new");
});

test("can report a disconnected desktop without any daemon data", () => {
  expect(
    diagnostics({ platform: "web", view: "settings", connection: "closed", remote: false, stale: false }),
  ).toContain("local closed");
});
