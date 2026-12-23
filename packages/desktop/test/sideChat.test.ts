import { expect, test } from "bun:test";
import { excerpts, handoffCommand, handoffText } from "../src/sideChat.ts";

test("handoff is a side chat command only at the start of the message", () => {
  expect(handoffCommand("handoff")).toBe("");
  expect(handoffCommand(" /handoff implement the design ")).toBe("implement the design");
  expect(handoffCommand("Handoff: follow the plan")).toBe("follow the plan");
  expect(handoffCommand("Explain handoff")).toBeUndefined();
  expect(handoffCommand("handoffs")).toBeUndefined();
});

test("handoff copies only reviewed conversation text and excludes agent internals", () => {
  const assistant = { id: "2", kind: "assistant" as const, text: "Use blue.\nTest it." };
  const items = excerpts([
    { kind: "user", id: "1", text: "Review", images: ["blob"] },
    { kind: "reasoning", id: "r", text: "private" },
    { kind: "tool", id: "t", name: "shell", summary: "command", detail: "data", output: "stdout", status: "done" },
    assistant,
  ]);
  assistant.text += "new text";
  expect(items).toEqual([
    { role: "user", text: "Review" },
    { role: "assistant", text: "Use blue.\nTest it." },
  ]);
  expect(handoffText("Implement", items.slice(1), "main")).toEndWith("> Assistant: Use blue.\n> Test it.");
});
