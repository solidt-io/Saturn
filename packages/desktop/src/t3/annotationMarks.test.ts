import { describe, expect, test } from "bun:test";
import {
  boxFromPoints,
  clearSavedDrawing,
  eraseAtPoint,
  hitTestMark,
  readSavedDrawing,
  resizeMarkByCorner,
  translateMark,
  writeSavedDrawing,
  type Mark,
} from "./annotationMarks.ts";

describe("annotationMarks", () => {
  test("partial-stroke eraser splits a pen stroke around the erased point", () => {
    let seq = 10;
    const stroke: Mark = {
      id: 1,
      kind: "pen",
      color: "#ef4444",
      width: 4,
      points: [
        { x: 0, y: 0 },
        { x: 10, y: 0 },
        { x: 20, y: 0 },
        { x: 30, y: 0 },
        { x: 40, y: 0 },
        { x: 50, y: 0 },
        { x: 60, y: 0 },
      ],
    };
    const res = eraseAtPoint([stroke], { x: 30, y: 0 }, 8, () => ++seq);
    expect(res.changed).toBe(true);
    expect(res.marks.length).toBe(2);
    expect(res.marks[0].kind).toBe("pen");
    expect(res.marks[1].kind).toBe("pen");
  });

  test("translate, resize, and hit-test rectangles accurately", () => {
    const rect: Mark = { id: 2, kind: "rect", color: "#3b82f6", width: 3, box: boxFromPoints({ x: 10, y: 10 }, { x: 110, y: 60 }) };
    expect(hitTestMark(rect, { x: 10, y: 30 })).toBe(true);
    expect(hitTestMark(rect, { x: 60, y: 35 })).toBe(false);
    const moved = translateMark(rect, 20, 15);
    expect(moved.kind === "rect" && moved.box.x).toBe(30);
    const resized = resizeMarkByCorner(moved, "se", { x: 200, y: 120 });
    expect(resized.kind === "rect" && resized.box.width).toBe(170);
  });

  test("persists and clears saved drawings per storage key", () => {
    const key = "test:drawing";
    writeSavedDrawing(key, {
      marks: [{ id: 1, kind: "line", color: "#fff", width: 2, from: { x: 0, y: 0 }, to: { x: 10, y: 10 } }],
      comments: [{ id: 2, box: { x: 5, y: 5, width: 20, height: 20 }, note: "Bigger" }],
    });
    const loaded = readSavedDrawing(key);
    expect(loaded?.marks.length).toBe(1);
    expect(loaded?.comments[0].note).toBe("Bigger");
    clearSavedDrawing(key);
    expect(readSavedDrawing(key)).toBeUndefined();
  });
});
