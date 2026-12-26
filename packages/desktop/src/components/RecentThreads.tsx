import { For, Show, createEffect, createSignal, onCleanup, onMount } from "solid-js";
import { openSwitcher, updateSwitcher, switcherKeyEvent, type SwitcherOpen, type SwitcherResult } from "../t3/recentThreadSwitcher.logic.ts";
import { recentThreadList, RECENT_THREAD_LIMIT } from "../t3/recentThreadVisits.logic.ts";
import { openSession, st } from "../state.ts";
import { ownerOf } from "../workspaceStore.ts";

const [current,setCurrent] = createSignal<SwitcherOpen|null>(null);
let timer: ReturnType<typeof setTimeout>;
let visits:string[]=[];
function apply(result:SwitcherResult) {
  clearTimeout(timer);
  setCurrent(result.state);
  if(result.switchTo && st.sessions[result.switchTo] && !st.sessions[result.switchTo].archived)
    openSession(result.switchTo);
}
export function recentKey(e:KeyboardEvent) {
  const state=current();
  if(!state)return false;
  const event=switcherKeyEvent(e,null);
  if(!event)return false;
  apply(updateSwitcher(state,event));
  return e.ctrlKey || e.key==="Escape";
}
export function beginRecent(backwards:boolean) {
  const sessions=Object.values(st.sessions).filter(s=>!s.archived && !ownerOf(s.id) &&
    (st.tabs.includes(s.id) || s.kind==="agent" && !s.parentId));
  const {keys,ownCount}=recentThreadList(visits,new Set(sessions.map(s=>s.id)),
    ()=>sessions.map(s=>({key:s.id,recentUse:s.lastActivity})));
  const result=openSwitcher(keys,{backwards,ownCount,covered:st.view!=="terminal" || keys[0]!==st.active});
  if(!result.state)return false;
  apply(result);
  timer=setTimeout(()=>{const state=current(); if(state)apply(updateSwitcher(state,{type:"show"}));},180);
  return true;
}
export function RecentThreads() {
  createEffect(()=>{
    const id=st.active;
    if(id && st.view==="terminal")visits=[id,...visits.filter(v=>v!==id)].slice(0,RECENT_THREAD_LIMIT);
  });
  const release=(e:KeyboardEvent)=>{
    const state=current();
    if(state && e.key==="Control")apply(updateSwitcher(state,{type:"commit"}));
  };
  const cancel=()=>apply({state:null,switchTo:null});
  onMount(()=>{
    window.addEventListener("keyup",release,true);
    window.addEventListener("blur",cancel);
  });
  onCleanup(()=>{
    window.removeEventListener("keyup",release,true);
    window.removeEventListener("blur",cancel);
    cancel();
  });
  return <Show when={current()?.shown}><div class="recent-shade" onMouseDown={cancel}>
    <div role="listbox" aria-label="Recent threads" class="recent-threads" onMouseDown={e=>e.stopPropagation()}>
      <div class="label">Recent threads</div>
      <For each={current()?.order}>{(id,index)=>
        <button role="option" aria-selected={current()?.highlight===index()}
          onClick={()=>{const s=current(); if(s)apply(updateSwitcher(s,{type:"choose",index:index()}));}}>
          <span>{st.sessions[id]?.title}</span>
          <small>{st.projects.find(p=>p.id===st.sessions[id]?.projectId)?.name}</small>
        </button>
      }</For>
    </div>
  </div></Show>;
}
