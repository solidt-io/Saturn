import {test,expect} from "bun:test";
import {createAssistantTextSelector,findAssistantCitationText,includeCitations,readCitations} from "./assistantCitations.ts";
test("anchors the quoted occurrence in normalized text across whitespace changes",()=>{
  const text="first one\n\nsecond one then";
  const pos=text.lastIndexOf("one");
  const c={...createAssistantTextSelector(text,pos,pos+3)!,messageId:"m",comment:"why?"};
  expect(findAssistantCitationText(text.replace("\n\n"," "),c)).toEqual({start:17,end:20});
  expect(findAssistantCitationText("one two one",c)).toBeNull();
  expect(readCitations(JSON.stringify([c]))).toEqual([c]);
  expect(includeCitations("",[c])).toBe("Earlier assistant response:\n> one\n\nwhy?");
});
