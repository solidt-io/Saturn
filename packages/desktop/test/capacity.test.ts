import { expect, test } from "bun:test";
import { selectChatHost, capacityStatus, resourceBlock, freeMiB, historyPoints } from "../src/capacity.ts";

test("worker thresholds match strict CPU and inclusive memory limits", () => {
  const limits = { maxCpu: 80, minFreeMiB: 4096 };
  expect(resourceBlock(79, 4096, limits)).toBeNull();
  expect(resourceBlock(80, 4096, limits)).toBeTruthy();
  expect(resourceBlock(79, 4095, limits)).toBeTruthy();
  expect(resourceBlock(null, null, {})).toBeNull();
  expect(resourceBlock(null, 4096, limits)).toBeTruthy();
  expect(resourceBlock(10, null, limits)).toBeTruthy();
  expect(capacityStatus({active: 4, cpu: 1, freeMiB: 6000}, limits)).toContain("limit");
});
test("history leaves gaps and clips the first bucket to the selected period", () => {
  const samples = [0,60,240].map(at => ({at, cpu: 40, memTotal: 8 * 1024 ** 3, memUsed: 2 * 1024 ** 3,
    gpu:null, gpuMem:null, gpuMemTotal:null, power:null, gpuPower:null}));
  expect(historyPoints(samples, 10, 60, freeMiB)).toEqual([
    {x:10,y:6144}, {x:60,y:6144}, {x:180,y:null}, {x:240,y:6144}
  ]);
});

test("automatic chat placement checks capacity before comparing utilization, pressure and previous assignments", () => {
  const a = {id:"a", load:{active:1, cpu:30, freeMiB:8192}, limits:{limit:4}, assignments:0};
  const b = {...a, id:"b", limits:{limit:8}, assignments:4};
  expect(selectChatHost([a,b])).toBe(b);
  expect(selectChatHost([a,{...b,limits:{maxCpu:30}}])).toBe(a);
  expect(selectChatHost([{...a,limits:{limit:1}},{...b,limits:{minFreeMiB:9000}}])).toBeUndefined();
  expect(selectChatHost([a,{...b,limits:a.limits,load:{...a.load,cpu:10}}])?.id).toBe("b");
  expect(selectChatHost([{...a,assignments:1},{...a,id:"b"}])?.id).toBe("b");
});
