import { test, expect } from "bun:test";
import { resolveAdjacentThreadId, resolveSidebarSweepKeys } from "./sidebarNavigation.ts";
import { resolveComposerMenuActiveItemId } from "./composerMenuHighlight.ts";
import { listContinuationForEnter, listIndentForTab, listOutdentForTab } from "./listContinuation.ts";
import { normalizeSearchText, scoreQueryMatch } from "./searchRanking.ts";

test("range selection follows visible order in both directions", () => {
  const keys = ["b","c","a","hidden","d"];
  expect(resolveSidebarSweepKeys(keys,"d","c",x=>x!=="hidden")).toEqual(["c","a","d"]);
  expect(resolveSidebarSweepKeys(keys,"gone","d",()=>true)).toEqual([]);
  expect(resolveAdjacentThreadId({threadIds:keys,currentThreadId:"b",direction:"previous"})).toBe("d");
  expect(resolveAdjacentThreadId({threadIds:keys,currentThreadId:"d",direction:"next"})).toBe("b");
});
test("command changes discard stale highlights", () => {
  const items = [{id:"model"},{id:"access"}];
  expect(resolveComposerMenuActiveItemId({items,highlightedItemId:"access",highlightedSearchKey:"/",currentSearchKey:"/mo"})).toBe("model");
  expect(normalizeSearchText("  résumé ")).toBe("resume");
  expect(scoreQueryMatch({value:"file.ts",query:"fts",exactBase:0,fuzzyBase:100})).not.toBeNull();
});
test("numbered and checkbox lists continue, indent and outdent", () => {
  expect(listContinuationForEnter("9. task",7)?.replacement).toBe("\n10. ");
  expect(listContinuationForEnter("- [x] ok",8)?.replacement).toBe("\n- [ ] ");
  expect(listContinuationForEnter("plain",5)).toBeNull();
  expect(listIndentForTab("- item",6,6)?.replacement).toBe("  ");
  expect(listOutdentForTab("  - item",8,8)?.replacement).toBe("");
});

test("code examples do not continue markdown lists", () => {
  const input = "```sh\n- literal";
  expect(listContinuationForEnter(input,input.length)).toBeNull();
});

import { wakeChoices } from "./snooze.ts";
import { modelPickerModelKey, parseModelPickerModelKey } from "./modelPickerKeys.ts";

test("snooze presets only show distinct future times across weekends and year boundaries", () => {
  const sunday = new Date(2023,11,31,23,30);
  const choices = wakeChoices(sunday);
  expect(choices.map(c=>c.label)).toEqual(["In an hour","Tomorrow morning"]);
  expect(+choices[0].at - +sunday).toBe(3600000);
  expect(choices[1].at).toEqual(new Date(2024,0,1,9));
  expect(wakeChoices(new Date(2024,0,1,9)).at(-1)?.at).toEqual(new Date(2024,0,8,9));
});
test("favorite models keep provider and model names distinct even with separators",()=>{
  const key=modelPickerModelKey("pi:a","b:c");
  expect(key).not.toBe(modelPickerModelKey("pi","a:b:c"));
  expect(parseModelPickerModelKey(key)).toEqual({instanceId:"pi:a",slug:"b:c"});
  expect(parseModelPickerModelKey("model:99:a")).toBeNull();
});
