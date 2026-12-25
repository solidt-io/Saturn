import { expect, test } from "bun:test";
import { windowCommand } from "../src/windowKeys.ts";

const key = (key: string, code = "", shiftKey = false) => windowCommand({ key, code, shiftKey });

test("arrows and hjkl focus, and move with Shift", () => {
  expect(key("ArrowLeft")).toEqual({ do: "focus", dir: "Left" });
  expect(key("j")).toEqual({ do: "focus", dir: "Down" });
  expect(key("ArrowUp", "ArrowUp", true)).toEqual({ do: "move", dir: "Up" });
  expect(key("L", "KeyL", true)).toEqual({ do: "move", dir: "Right" });
});

test("digits go to a pane by the key, whatever the layout types there", () => {
  expect(key("2", "Digit2")).toEqual({ do: "pane", index: 1 });
  expect(key("é", "Digit2")).toEqual({ do: "pane", index: 1 });
});

test("other keys do nothing", () => {
  expect(key("w", "KeyW")).toBeNull();
  expect(key("F5", "F5")).toBeNull();
  expect(key("Escape", "Escape")).toEqual({ do: "leave" });
});
