import { expect, test } from "bun:test";
import type { Design } from "@saturn/protocol";
import { mergeDesign, resolveProposal } from "@saturn/protocol/design";

const base: Design = {
  version: 1,
  html: "a",
  css: "",
  purposes: { buy: "Buy" },
  strokes: [
    [
      [1, 2],
      [3, 4],
    ],
  ],
};
const pen: Design = {
  ...base,
  version: 2,
  css: "button{}",
  purposes: { ...base.purposes, sell: "Sell" },
  strokes: [
    ...base.strokes,
    [
      [3, 5],
      [6, 7],
    ],
  ],
};
const local: Design = {
  ...base,
  html: "b",
  purposes: {},
  strokes: [
    ...base.strokes,
    [
      [7, 8],
      [9, 10],
    ],
  ],
};
test("keeps local code, intent deletion and both pens across successive revisions", () => {
  const merged = mergeDesign(base, local, pen)!;
  expect(merged).toEqual({ ...pen, html: "b", purposes: { sell: "Sell" }, strokes: [...pen.strokes, local.strokes[1]] });
  expect(mergeDesign(pen, merged, { ...pen, version: 3 })?.strokes).toEqual(merged.strokes);
});
test("conflicting markup, purposes and undo require a decision", () => {
  expect(mergeDesign(base, local, { ...pen, html: "c" })).toBeUndefined();
  expect(mergeDesign(base, local, { ...pen, purposes: { buy: "Review" } })).toBeUndefined();
  expect(mergeDesign(base, { ...local, strokes: [] }, pen)).toBeUndefined();
});
test("preserves visual components unless both sides change them", () => {
  const component = { id: "save", kind: "button" as const, text: "Save", x: 10, y: 20, w: 120, h: 40 };
  const visual = { ...base, components: [component] };
  const local = { ...visual, html: "local" };
  const remote = { ...visual, version: 2, css: "remote" };
  expect(mergeDesign(visual, local, remote)?.components).toEqual([component]);
  expect(mergeDesign(visual, { ...visual, components: [] }, remote)?.components).toEqual([]);
  const other = { ...component, id: "other", text: "Other" };
  expect(
    mergeDesign(visual, { ...visual, components: [other] }, { ...remote, components: [{ ...component, text: "Remote" }] }),
  ).toBeUndefined();
});

test("merges independent visual component edits without losing either side", () => {
  const save = { id: "save", kind: "button" as const, text: "Save", x: 10, y: 20, w: 120, h: 40 };
  const label = { id: "label", kind: "text" as const, text: "Label", x: 200, y: 20, w: 120, h: 40 };
  const visual = { ...base, components: [save, label] };
  const local = { ...visual, components: [{ ...save, text: "Local" }, label] };
  const remote = { ...visual, components: [save, { ...label, text: "Remote" }] };
  expect(mergeDesign(visual, local, remote)?.components).toEqual([
    { ...save, text: "Local" },
    { ...label, text: "Remote" },
  ]);

  const deleted = { ...visual, components: [label] };
  const remoteEdit = { ...visual, components: [save, { ...label, text: "Remote" }] };
  expect(mergeDesign(visual, deleted, remoteEdit)?.components).toEqual([{ ...label, text: "Remote" }]);

  const input = { id: "input", kind: "input" as const, text: "Search", x: 10, y: 100, w: 120, h: 40 };
  const other = { id: "other", kind: "text" as const, text: "Other", x: 200, y: 100, w: 120, h: 40 };
  const localAddition = { ...visual, components: [save, label, input] };
  const remoteAddition = { ...visual, components: [save, label, other] };
  expect(mergeDesign(visual, localAddition, remoteAddition)?.components).toEqual([save, label, other, input]);

  expect(
    mergeDesign(
      visual,
      { ...visual, components: [{ ...save, text: "Local" }, label] },
      { ...visual, components: [{ ...save, text: "Remote" }, label] },
    ),
  ).toBeUndefined();
});

test("desktop and mobile rebase agent proposals only with the correct original revision", async () => {
  const agent = { ...base, html: "new" };
  expect(await resolveProposal(agent, pen, async () => base)).toEqual({ ...pen, html: "new" });
  expect(await resolveProposal(agent, pen, async () => null)).toBeUndefined();
  expect(await resolveProposal(agent, pen, async () => pen)).toBeUndefined();
  expect(await resolveProposal(agent, { ...pen, html: "other" }, async () => base)).toBeUndefined();
  expect(await resolveProposal(agent, base, async () => { throw Error("unnecessary fetch"); })).toEqual(agent);
});
