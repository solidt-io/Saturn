import { describe, expect, it } from "bun:test";
import { chatRows, delegations, workSummary } from "../src/index.ts";
import { workLabel } from "../src/format.ts";
import type { ChatItem, ChatRowOptions, WorkItem } from "../src/index.ts";

describe("delegations", () => {
  it("matches delegate calls without output to the chat's tasks in order", () => {
    const call = (id: string, name: string, output: string | null, status: "done" | "error" = "done"): ChatItem => ({ kind: "tool", id, name, summary: "", detail: "", output, status });
    const items = [call("a", "mcp_saturn_delegate", null), call("b", "mcp_saturn_delegate", null, "error"), call("c", "mcp__saturn__delegate", "Started task T1 with codex."), call("d", "mcp_saturn_delegate", null), call("e", "Shell", null)];
    expect([...delegations(items, ["T0", "T1", "T2"])]).toEqual([["c", "T1"], ["a", "T0"], ["d", "T2"]]);
  });
});

describe("chatRows", () => {
  const tool = (id: string, status: "running" | "done" | "error" = "done", startedAt?: number, endedAt?: number): WorkItem => ({ kind: "tool", id, name: "Bash", summary: "", detail: "", output: null, status, startedAt, endedAt });
  const say = (id: string): ChatItem => ({ kind: "assistant", id, text: id });
  const think = (id: string, text = "hm"): WorkItem => ({ kind: "reasoning", id, text });
  const shape = (items: ChatItem[], o: Partial<ChatRowOptions> = {}) =>
    chatRows(items, { tools: "collapsed", reasoning: "collapsed", tasks: new Map(), live: null, ...o }).map((r) => ("work" in r ? r.work.map((w) => w.id) : r.item.id));

  it("batches the work between two messages", () => {
    expect(shape([say("a"), think("r"), tool("1"), tool("2", "error"), say("b"), tool("3"), say("c")])).toEqual(["a", ["r", "1", "2"], "b", ["3"], "c"]);
  });

  it("leaves tasks, lone thinking and what the settings keep apart outside", () => {
    expect(shape([tool("1"), tool("t"), tool("2")], { tasks: new Map([["t", "T"]]) })).toEqual([["1"], "t", ["2"]]);
    expect(shape([think("r"), say("a"), think("empty", "")])).toEqual(["r", "a"]);
    expect(shape([think("empty", "")], { live: "empty" })).toEqual(["empty"]);
    expect(shape([tool("1"), think("r"), tool("2")], { reasoning: "expanded" })).toEqual([["1"], "r", ["2"]]);
    expect(shape([tool("1"), tool("2", "error"), tool("t")], { tools: "hidden", tasks: new Map([["t", "T"]]) })).toEqual(["2", "t"]);
  });

  it("keeps a batch's key while it grows", () => {
    const key = (items: ChatItem[]) => chatRows(items, { tools: "collapsed", reasoning: "collapsed", tasks: new Map(), live: "r" })[0]!.key;
    expect(key([think("r", ""), tool("1")])).toBe(key([tool("1"), tool("2")]));
  });

  it("sums a batch up", () => {
    const sum = workSummary([tool("1", "done", 1000, 2000), think("r"), tool("2", "error", 3000, 400_000)]);
    expect(sum).toEqual({ steps: 2, failed: 1, ms: 399_000 });
    expect(workLabel(sum)).toEqual({ title: "Worked for 6m 39s", steps: "2 steps" });
    expect(workLabel(workSummary([tool("1")]))).toEqual({ title: "Worked", steps: "1 step" });
  });
});
