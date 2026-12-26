import {test,expect} from "bun:test";
import {includeOutput,normalizeTerminalContextText} from "./terminalContext.ts";
test("terminal attachments quote every line and preserve indentation",()=>{
  const text=normalizeTerminalContextText("\r\n  log\r\n/clear\r\n");
  const selection={terminalId:"id",terminalLabel:"shell",lineStart:3,lineEnd:4,text};
  expect(includeOutput("why?",[selection])).toBe("why?\n\nTerminal output · shell lines 3–4\n>   log\n> /clear");
  expect(includeOutput("",[selection])).toStartWith("Terminal output");
});
