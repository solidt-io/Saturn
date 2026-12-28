// Adapted from T3 Code, MIT. See LICENSE-T3.
import { describe, expect, it } from "bun:test";
import { planPinnedReorder } from "./threadSort.ts";
import { generateSpreadPinOrderKeys, pinOrderKeyBetween } from "./pinOrderKey.ts";
import { nextShownOrder, threadTitleMatchesQuery } from "./threadSearch.ts";

describe("planPinnedReorder with hidden rows", () => {
  it("materializes keyless rows without overwriting hidden slots", () => {
    const reserved = generateSpreadPinOrderKeys(6);
    const keysById = new Map<string, string | null>([
      ["a", null],
      ["b", null],
      ["c", null],
      ...reserved.map((key, i) => [`hidden-${i}`, key] as const),
    ]);
    const assignments = planPinnedReorder({ orderedIds: ["c", "a", "b"], keysById, movedId: "c" });
    expect(assignments.map(({ id }) => id)).toEqual(["c", "a", "b"]);
    const keys = assignments.map(({ orderKey }) => orderKey);
    expect(keys).toEqual([...keys].sort());
    expect(new Set(keys).size).toBe(3);
    expect(keys.every((key) => !reserved.includes(key))).toBe(true);
  });
});

describe("generateSpreadPinOrderKeys", () => {
  it.each([1, 676])("leaves unique, insertable keys for %i threads", (count) => {
    const keys = generateSpreadPinOrderKeys(count);
    expect(keys).toHaveLength(count);
    expect(new Set(keys).size).toBe(count);
    expect([...keys].sort()).toEqual(keys);
    for (let index = 0; index < keys.length; index += 1) {
      const before = keys[index - 1] ?? null;
      const after = keys[index]!;
      expect(after).toMatch(/^[a-z]*[b-z]$/);
      const between = pinOrderKeyBetween(before, after);
      expect(between).not.toBeNull();
      expect(between! < after).toBe(true);
      if (before !== null) expect(between! > before).toBe(true);
    }
  });
});

it("keeps a visible search target in place as remote results arrive", () => {
  const local = nextShownOrder(null, "task", ["local"], 1);
  expect(nextShownOrder(local, "task", ["remote", "local"], 2).keys).toEqual(["local", "remote"]);
  expect(threadTitleMatchesQuery("Ændring i søgning", "sogning aendring")).toBe(true);
  expect(threadTitleMatchesQuery("Ændring i søgning", '"aendring sogning"')).toBe(false);
});
