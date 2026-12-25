import { expect, it } from "bun:test";
import { PAGE, windowStart } from "../src/chatWindow.ts";

it("starts a long chat at its newest messages and a short one at its first", () => {
  expect(windowStart(10_000, 0, true)).toBe(10_000 - PAGE);
  expect(windowStart(PAGE, 0, true)).toBe(0);
  expect(windowStart(0, 0, true)).toBe(0);
});

it("keeps its place while you read further up", () => {
  expect(windowStart(1001, 200, false)).toBe(200);
});

it("drops old messages in pages, not one for each new message", () => {
  const start = windowStart(1000, 0, true);
  expect(windowStart(1000 + PAGE, start, true)).toBe(start);
  expect(windowStart(1001 + PAGE, start, true)).toBe(1001);
});

it("starts over when the chat got shorter", () => {
  expect(windowStart(100, 5000, false)).toBe(100 - PAGE);
});
