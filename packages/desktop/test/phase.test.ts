import { describe, expect, it } from "bun:test";
import type { ChatApproval, Session } from "@saturn/protocol";
import { cue, phaseLabel, phaseOf, urgent } from "../src/phase.ts";

const session = (over: Partial<Session> = {}): Session => ({
  id: "s1",
  projectId: "p1",
  repo: "r",
  branch: null,
  cwd: "/r",
  kind: "agent",
  agent: "claude",
  model: null,
  modelLabel: null,
  command: [],
  title: "t",
  titleLocked: false,
  status: "idle",
  exitCode: null,
  archived: false,
  createdAt: 0,
  lastActivity: 100,
  prompt: null,
  settledAt: null,
  summaryPath: null,
  view: "chat",
  driver: "claude",
  ref: null,
  refs: {},
  access: "auto",
  parentId: null,
  ...over,
});

const approval: ChatApproval = { id: "a", title: "Run rm", detail: "" };
const question: ChatApproval = {
  id: "q",
  title: "Pick one",
  detail: "",
  questions: [{ id: "x", header: "", question: "Which?", options: [], multi: false, other: true, secret: false }],
};

describe("phaseOf", () => {
  it("puts an approval before busy, since the agent is held up", () => {
    expect(phaseOf(session({ status: "running" }), { busy: true, approvals: [approval] }, 100)).toBe("approval");
    expect(phaseOf(session({ status: "running" }), { busy: true, approvals: [question] }, 100)).toBe("question");
  });

  it("is working while busy or while the terminal prints", () => {
    expect(phaseOf(session(), { busy: true, approvals: [] }, 100)).toBe("working");
    expect(phaseOf(session({ view: "terminal", status: "running" }), undefined, 100)).toBe("working");
  });

  it("marks an agent done when it went quiet after you last looked", () => {
    expect(phaseOf(session({ lastActivity: 200 }), { busy: false, approvals: [] }, 100)).toBe("done");
    expect(phaseOf(session({ lastActivity: 200 }), undefined, 200)).toBe("idle");
    expect(phaseOf(session({ lastActivity: 200 }), undefined, undefined)).toBe("idle");
  });

  it("tells what runs in the background apart from working, once its answer is seen", () => {
    const live = { busy: false, background: 2, approvals: [] };
    expect(phaseOf(session(), live, 100)).toBe("background");
    expect(phaseLabel("background", session(), live)).toBe("2 running in the background");
    expect(phaseOf(session(), { ...live, busy: true }, 100)).toBe("working");
    expect(phaseOf(session({ lastActivity: 200 }), live, 100)).toBe("done");
    expect(phaseLabel("done", session(), live)).toBe("Done · 2 running in the background");
  });

  it("never marks a shell done", () => {
    expect(phaseOf(session({ kind: "shell", lastActivity: 200 }), undefined, 100)).toBe("idle");
  });

  it("tells a failed exit from a clean one", () => {
    expect(phaseOf(session({ status: "exited", exitCode: 1 }), { busy: true, approvals: [approval] }, 0)).toBe("failed");
    expect(phaseOf(session({ status: "exited", exitCode: 0 }), undefined, 0)).toBe("ended");
  });
});

describe("urgent", () => {
  it("picks what waits on you over what works", () => {
    expect(urgent(["idle", "working", "done"])).toBe("done");
    expect(urgent(["working", "question", "approval"])).toBe("approval");
    expect(urgent(["idle", "ended"])).toBe(null);
  });
});

describe("cue", () => {
  it("knocks once when an agent starts asking, not again while it still asks", () => {
    expect(cue("working", "approval", true)).toBe("input");
    expect(cue("approval", "question", true)).toBe(null);
  });

  it("chimes when an agent's turn ends, but not for a shell", () => {
    expect(cue("working", "done", true)).toBe("done");
    expect(cue("working", "idle", true)).toBe("done");
    expect(cue("working", "background", true)).toBe("done");
    expect(cue("background", "idle", true)).toBe(null);
    expect(cue("working", "idle", false)).toBe(null);
    expect(cue("approval", "working", true)).toBe(null);
  });
});
