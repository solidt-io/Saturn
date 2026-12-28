import { expect, test } from "bun:test";
import { changeBatches, emptySelection, selectionChanges, toggleSelection } from "./pullRequestSelection.ts";

test("reviewer changes skip canceled choices and concurrent updates", () => {
  let picks = emptySelection<string>();
  picks = toggleSelection(picks, "user:bo", "bo", false);
  picks = toggleSelection(picks, "team:bo", "team bo", true);
  picks = toggleSelection(picks, "user:lee", "lee", true);
  picks = toggleSelection(picks, "user:lee", "lee", true);
  expect(selectionChanges(picks, id => id === "team:bo")).toEqual({ add: ["bo"], remove: ["team bo"] });
  expect(selectionChanges(picks, id => id === "user:bo")).toEqual({ add: [], remove: [] });
});

test("reviewer batches preserve order and stay within the daemon limit", () => {
  const people = Array.from({ length: 31 }, (_, i) => "user" + i);
  const batches = changeBatches(people);
  expect(batches.map(batch => batch.length)).toEqual([15, 15, 1]);
  expect(batches.flat()).toEqual(people);
});
