import { expect, test } from "bun:test";
import { predictWindow, quotaKey } from "./quota.ts";
import type { PlanUsage } from "@saturn/protocol";

const hour = 3600000, now = 1700000000000;
const w = { label:"5h", used:82, resetsAt:now + 2*hour };
const initial = { at:now-3*hour, remaining:85, resetsAt:w.resetsAt };

test("predicts exhaustion before the five-hour reset and calculates the sustainable pace", () => {
  const r = predictWindow(w,now,now,[initial]);
  expect(r.status).toBe("At risk");
  expect(r.sustainable).toBe(9);
  expect(r.emptyAt).toBeCloseTo(now+18*3*hour/67,1);
  expect(r.atReset).toBe(0);
});

test("waits for measurements across a real interval and discards old cycles and top-ups", () => {
  for (const history of [[],[{...initial,at:now-hour/10}],[{...initial,resetsAt:now-hour}],[initial,{...initial,at:now-hour,remaining:4}]]) {
    expect(predictWindow(w,now,now,history).status).toBe("Collecting data");
  }
  expect(predictWindow(w,now,now+hour,[initial]).status).toBe("Outdated");
  expect(predictWindow({...w,resetsAt:now},now,now,[]).status).toBe("Outdated");
});

test("reports spare quota and distinguishes idle windows from missing readings", () => {
  const r = predictWindow(w,now,now,[{...initial,remaining:24}]);
  expect(r.atReset).toBe(14);
  expect(r.emptyAt).toBeNull();
  expect(r.status).toBe("On track");
  expect(predictWindow(w,now,now,[{...initial,remaining:18}]).status).toBe("No recent use");
  expect(predictWindow({...w,used:100},now,now,[]).status).toBe("Limit reached");
});

test("only shares history for verified accounts on the same provider", () => {
  const plan:PlanUsage = {provider:"codex",label:"Personal",source:"CLI",windows:[w],fetchedAt:now,error:null};
  expect(quotaKey(plan,null,"5h")).not.toBe(quotaKey(plan,"remote","5h"));
  plan.accountKey="verified";
  expect(quotaKey(plan,null,"5h")).toBe(quotaKey(plan,"remote","5h"));
  expect(quotaKey(plan,null,"5h")).not.toBe(quotaKey(plan,null,"week"));
  expect(quotaKey(plan,null,"5h")).not.toBe(quotaKey({...plan,provider:"claude"},null,"5h"));
});
