import {createSignal} from "solid-js";
import type { TerminalContextSelection } from "./t3/terminalContext.ts";
// Selected output can contain credentials. Keep unsent excerpts in memory.
const [drafts,setDrafts]=createSignal(new Map<string,TerminalContextSelection[]>());
const empty:TerminalContextSelection[]=[];
export const terminalSelections=(id:string)=>drafts().get(id)??empty;
export function updateSelections(id:string, next:TerminalContextSelection[]) {
  const values=new Map(drafts());
  if(next.length)values.set(id,next);else values.delete(id);
  setDrafts(values);
}
