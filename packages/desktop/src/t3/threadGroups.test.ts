import {expect,test} from "bun:test";
import {adjacentGroupMembers,placePinnedGroups} from "./threadGroups.ts";
import {readExcerpt} from "./fileRead.ts";
import {splitReadAloudSpans} from "./speech.ts";

test("groups take the position of their first member and follow a pinned member",()=>{
  const group={name:"Demo",icon:"",id:"a"};
  const a={id:1,group},b={id:2,group:undefined},c={id:3,group};
  expect(adjacentGroupMembers([a,b,c])).toEqual([a,c,b]);
  const pinned=[a],active=[b,c];
  placePinnedGroups(pinned,active);
  expect(pinned).toEqual([a,c]);
  expect(active).toEqual([b]);
});
test("read output retains offsets, strips consecutive numbers and falls back on ambiguous output",()=>{
  expect(readExcerpt('{"offset":43}',"a\nb\n")).toEqual({first:43,lines:["a","b"]});
  expect(readExcerpt("{}"," 23→  first\n 24→next")).toEqual({first:23,lines:["  first","next"]});
  expect(readExcerpt("{}","Read file abc, lines 3-4\n3: q\n4: r")).toEqual({first:3,lines:["q","r"]});
  expect(readExcerpt("{}","1\ta\n3\tb")).toBeFalsy();
  expect(readExcerpt("{}","a\n".repeat(2001))).toBeFalsy();
});
test("speech chunks preserve whole characters and prefer sentence boundaries",()=>{
  const text="Hej. Verden 🌍 her.";
  const parts=splitReadAloudSpans(text,10);
  expect(parts[0].text).toBe("Hej.");
  for(const part of parts)expect(text.slice(part.start,part.start+part.text.length)).toBe(part.text);
});
