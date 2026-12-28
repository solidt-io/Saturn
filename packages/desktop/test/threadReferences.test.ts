import { expect,test } from "bun:test";
import type { ForgeState } from "@saturn/protocol";
import {indexReferences} from "../src/threadReferences.ts";

test("thread links respect project, repository and issue number boundaries",()=>{
  const base={forge:"local",repo:"me/demo",branch:"issue-12-fix",title:"Fix",url:"https://example.com/12"};
  const lookup=indexReferences([],{
    repos:[{forge:"local",name:"me/demo",projectId:"here"}],
    items:[{...base,kind:"issue",number:1},{...base,kind:"issue",number:12},{...base,kind:"pr",number:16}]
  } as unknown as ForgeState);
  const thread={id:"t",repo:"demo",projectId:"here",branch:base.branch,prompt:null};
  expect(lookup(thread,true).issues.map(i=>i.label)).toEqual(["#12"]);
  expect(lookup(thread,true).pr?.number).toBe(16);
  expect(lookup({...thread,projectId:"elsewhere"},false).pr).toBeUndefined();
  expect(lookup({...thread,repo:"other"},true).issues).toEqual([]);
});
