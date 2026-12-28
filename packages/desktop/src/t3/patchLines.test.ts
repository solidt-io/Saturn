import {test,expect} from "bun:test";
import {patchLines} from "./patchLines.ts";
test("review comments follow hunk line numbers on both sides",()=>{
  const lines=patchLines("--- a/x\n+++ b/x\n@@ -3,2 +5,2 @@ context\n-old\n+new\n same\n@@ -12 +14 @@\n-late\n+later\n",false);
  expect(lines.map(l=>l.line)).toEqual([0,0,0,3,5,6,0,12,14]);
  expect(patchLines("+++counter\n+\n",true).map(l=>l.line)).toEqual([1,2]);
});

import {splitPatch,reviewQuote} from "./patchLines.ts";
test("split view aligns replacements, insertions and hunk boundaries",()=>{
  const lines=patchLines("@@ -3,2 +5,3 @@\n-old\n+one\n+two\n same\n@@ -12 +14 @@\n-late\n+later",false);
  expect(splitPatch(lines).map(r=>[r.left?.line??0,r.right?.line??0])).toEqual([[0,0],[3,5],[0,6],[4,7],[0,0],[12,14]]);
  expect(reviewQuote("x",lines,lines[4]!,lines[2]!)).toBe("x:5-7\n> one\n> two\n> same\n");
  expect(reviewQuote("x",lines,lines[1]!,lines[2]!)).toBeUndefined();
  expect(reviewQuote("x",lines,lines[2]!,lines[7]!)).toBeUndefined();
});
