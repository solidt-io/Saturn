import {test,expect} from "bun:test";
import {pressureWarning,threadPressure} from "./hostPressure.ts";
test("severe pressure only marks the affected sessions and clears on recovery",()=>{
  const p={memory:true,cpu:false,io:true,disk:false,threads:[{sessionId:"s",cpu:120,rss:2**30}]};
  expect(pressureWarning(p)).toBe("Low available memory · I/O stalled");
  expect(threadPressure(p,"s")).toContain("1.0 GB");
  expect(threadPressure(p,"other")).toBe("");
  expect(threadPressure({...p,memory:false,cpu:true},"s")).toContain("120%");
  expect(threadPressure({...p,memory:false},"s")).toBe("");
  expect(pressureWarning(undefined)).toBe("");
});
