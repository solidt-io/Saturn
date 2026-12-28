import {test,expect} from "bun:test";
import {blocks} from "@saturn/protocol/markdown";
import {projectLink} from "./filePosition.ts";
import {extractFenceTitle} from "./fenceTitle.ts";

test("project links retain source position and stay under the current workspace",()=>{
  expect(projectLink("file:///work/src/a%20b.ts#L3C4-L6","/work")).toEqual({
    path:"src/a b.ts",absolute:"/work/src/a b.ts",line:3,column:4,endLine:6,
  });
  expect(projectLink("src/main.rs:23:2","/work")?.line).toBe(23);
  for(const path of ["../secret","%2e%2e/secret","file://remote/work/file","/workspace/a","javascript:alert(1)","https://x","//host/a","a%00b"]){
    expect(projectLink(path,"/work")).toBeUndefined();
  }
});
test("fences keep titles and distinguish streaming commands",()=>{
  expect(extractFenceTitle('title="Build demo"')).toBe("Build demo");
  expect(extractFenceTitle("example src/main.rs")).toBe("src/main.rs");
  expect(blocks('~~~sh title="Demo"\necho ok')[0]).toMatchObject({meta:'title="Demo"',incomplete:true});
  expect(blocks('~~~sh\necho ok\n~~~')[0]).toEqual({t:"code",lang:"sh",text:"echo ok"});
});
test("details group Markdown but leave fenced markup untouched",()=>{
  expect(blocks("<details open>\n<summary>Logs</summary>\n~~~html\n</details>\n~~~\n</details>\nafter")).toEqual([
    {t:"details",title:"Logs",open:true,children:[{t:"code",lang:"html",text:"</details>"}]},
    {t:"p",text:"after"}
  ]);
});
