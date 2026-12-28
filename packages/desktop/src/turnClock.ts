import { createSignal } from "solid-js";
import type { ChatItem } from "@saturn/protocol";

// Record only locally observed turns. Imported histories have no timestamps.
const pending=new Map<string,{id:string;start:number}>();
const key="saturn.turnTimes";
function read() {
  try {return new Map<string,number>(JSON.parse(localStorage.getItem(key)??"[]"));}
  catch {return new Map<string,number>();}
}
const [times,setTimes]=createSignal(read());
export const turnTime=(sid:string,id:string)=>times().get(JSON.stringify([sid,id]));
export function observePrompt(sid:string,item:ChatItem) {
  if(item.kind==="user" && pending.get(sid)?.id!==item.id)
    pending.set(sid,{id:item.id,start:Date.now()});
}
export function finishTurn(sid:string) {
  const turn=pending.get(sid);
  if(!turn)return;
  pending.delete(sid);
  const value=new Map(times());
  value.set(JSON.stringify([sid,turn.id]),Date.now()-turn.start);
  if(value.size>2000)value.delete(value.keys().next().value!);
  setTimes(value);
  try{localStorage.setItem(key,JSON.stringify([...value]));}catch{}
}
