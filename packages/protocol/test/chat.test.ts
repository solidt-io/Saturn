import { describe, expect, it } from "bun:test";
import { delegations } from "../src/index.ts";
import type { ChatItem } from "../src/index.ts";

describe("delegations", () => {
  it("matches delegate calls without output to the chat's tasks in order", () => {
    const call = (id: string, name: string, output: string | null, status: "done" | "error" = "done"): ChatItem => ({ kind: "tool", id, name, summary: "", detail: "", output, status });
    const items = [call("a", "mcp_saturn_delegate", null), call("b", "mcp_saturn_delegate", null, "error"), call("c", "mcp__saturn__delegate", "Started task T1 with codex."), call("d", "mcp_saturn_delegate", null), call("e", "Shell", null)];
    expect([...delegations(items, ["T0", "T1", "T2"])]).toEqual([["c", "T1"], ["a", "T0"], ["d", "T2"]]);
  });
});
