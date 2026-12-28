// Adapted from T3 Code lib/terminalContext.ts (MIT, LICENSE-T3).
export interface TerminalContextSelection {
  terminalId:string; terminalLabel:string; lineStart:number; lineEnd:number; text:string;
}
export function normalizeTerminalContextText(text:string) {
  return text.replace(/\r\n/g,"\n").replace(/^\n+|\n+$/g,"");
}
export function formatTerminalContextLabel(s:TerminalContextSelection) {
  return s.terminalLabel+" "+(s.lineStart===s.lineEnd?"line "+s.lineStart:"lines "+s.lineStart+"–"+s.lineEnd);
}
export function includeOutput(text:string, selections:TerminalContextSelection[]) {
  return [text,...selections.map(s=>"Terminal output · "+formatTerminalContextLabel(s)+"\n"+s.text.replace(/^/gm,"> "))].filter(Boolean).join("\n\n");
}
