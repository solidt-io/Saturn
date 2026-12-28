import { expect, test } from "bun:test";
import type { ChatItem } from "@saturn/protocol";
import { duration, turnFolds } from "./turnFolds.ts";

const user: ChatItem = { kind:"user", id:"u", text:"Inspect" };
const tool: ChatItem = { kind:"tool", id:"t", name:"Read", status:"done", output:"ok", detail:"", summary:"" };
const reply: ChatItem = { kind:"assistant", id:"a", text:"Ready" };
const items = [user, tool, reply];
test("only complete turns are folded, even while the next runs", () => {
  expect(turnFolds(items,true,()=>false).hidden.size).toBe(0);
  expect([...turnFolds([...items,{...user,id:"next"}],true,()=>false).hidden]).toEqual([["t","u"]]);
  expect(turnFolds(items.slice(1),false,()=>false).hidden.size).toBe(0);
  expect(turnFolds(items.slice(0,2),false,()=>false).hidden.size).toBe(0);
});
test("preserves notice, image, delegation and failure visibility", () => {
  const cases: ChatItem[] = [{...tool,status:"error"},{...tool,status:"running"},{...tool,images:["img"]},{kind:"notice",id:"n",tone:"info",text:"Update"}];
  for (const item of cases) expect(turnFolds([user,item,reply],false,()=>false).hidden.size).toBe(0);
  expect(turnFolds(items,false,()=>true).hidden.size).toBe(0);
});
test("duration handles rounding over minute and hour boundaries", () => {
  expect([120,1350,59999,3600000,3601000].map(duration)).toEqual(["120ms","1.4s","1m","1h","1h 1s"]);
});
