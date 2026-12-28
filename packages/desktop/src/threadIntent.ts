// Adapted from T3 Code useThreadIntentPrefetch (MIT, LICENSE-T3).
import {createSignal} from "solid-js";
import {call,connOf,st} from "./state.ts";

type Intent={id:string; target:HTMLElement};
const [threadHover,setThreadHover]=createSignal<Intent>();
export {threadHover};
let active:Intent|undefined;
let delay:ReturnType<typeof setTimeout>|undefined;
let popup:ReturnType<typeof setTimeout>|undefined;
let cached:{id:string;last:number;until:number;request:ReturnType<typeof fetchContext>}|undefined;
const fetchContext=(id:string)=>call("chat.context",{id}).catch(()=>null);
export function takeContext(id:string){
  const result=readContext(id);
  if(cached?.id===id)cached=undefined;
  return result;
}
export function readContext(id:string){
  const last=st.sessions[id]?.lastActivity;
  if(cached?.id===id && cached.last===last && cached.until>Date.now())return cached.request;
  return fetchContext(id);
}
function warm(id:string){
  const s=st.sessions[id];
  // chat.get may spawn a provider process. Hover only reads stored numbers.
  if(!s || s.view!=="chat" || s.archived || connOf(id)!=="open" || st.live[id]?.busy)return;
  cached={id,last:s.lastActivity,request:readContext(id),until:Date.now()+1000};
}
export function leaveThread(target?:HTMLElement){
  if(target && active?.target!==target)return;
  clearTimeout(delay);
  clearTimeout(popup);
  active=undefined;
  setThreadHover(undefined);
}
export function enterThread(id:string,target:HTMLElement){
  leaveThread();
  active={id,target};
  delay=setTimeout(()=>warm(id),150);
  popup=setTimeout(()=>{if(target.isConnected)setThreadHover(active);},550);
}
export function pressThread(id:string){
  leaveThread();
  warm(id);
}
