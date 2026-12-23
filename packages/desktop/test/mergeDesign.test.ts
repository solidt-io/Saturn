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
test("desktop and mobile rebase agent proposals only with the correct original revision", async () => {
  const agent = { ...base, html: "new" };
  expect(await resolveProposal(agent, pen, async () => base)).toEqual({ ...pen, html: "new" });
  expect(await resolveProposal(agent, pen, async () => null)).toBeUndefined();
  expect(await resolveProposal(agent, pen, async () => pen)).toBeUndefined();
  expect(await resolveProposal(agent, { ...pen, html: "other" }, async () => base)).toBeUndefined();
  expect(await resolveProposal(agent, base, async () => { throw Error("unnecessary fetch"); })).toEqual(agent);
});
