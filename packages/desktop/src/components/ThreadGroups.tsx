// Adapted from T3 Code SidebarThreadGroup and ThreadGroupDialog (MIT, LICENSE-T3).
import {For,Show,createMemo,createSignal,createEffect,on,onMount,type JSX} from "solid-js";
import {Portal} from "solid-js/web";
import type {Session} from "@saturn/protocol";
import {st,toast} from "../state.ts";
import {Icon} from "../ui/Icon.tsx";
import {showMenu} from "../ui/Menu.tsx";
import {offerUndo} from "../threadUndo.ts";
import {adjacentGroupMembers,threadGroups,type ThreadGroup} from "../t3/threadGroups.ts";

const storeKey="saturn.threadGroups.v1";
const hiddenKey=storeKey+".collapsed";
function saved<T>(key:string,valid:(item:unknown)=>boolean):T[]{
  try{return JSON.parse(localStorage.getItem(key)??"[]").filter(valid);}catch{return [];}
}
type Entry=[string,ThreadGroup];
const [groups,setGroups]=createSignal(new Map(saved<Entry>(storeKey,x=>Array.isArray(x) &&
  typeof x[0]==="string" && typeof x[1]?.name==="string" && typeof x[1]?.id==="string" && typeof x[1]?.icon==="string")));
const [hidden,setHidden]=createSignal(new Set(saved<string>(hiddenKey,x=>typeof x==="string")));
const [request,setRequest]=createSignal<{ids:string[];edit?:ThreadGroup}>();
export const groupOf=(id:string)=>groups().get(id);
export const groupThreads=(ids:string[])=>setRequest({ids});
function save(next:Map<string,ThreadGroup>){
  try{localStorage.setItem(storeKey,JSON.stringify([...next]));}catch{toast("Could not save groups on this device.","error");return false;}
  setGroups(next);
  return true;
}
export function assignGroup(ids:string[],group?:ThreadGroup){
  const before=groups();
  const next=new Map(before);
  for(const id of ids)group?next.set(id,group):next.delete(id);
  if(!save(next))return;
  offerUndo(group?"Grouped "+ids.length:"Ungrouped "+ids.length,()=>{save(before);});
}
function toggle(key:string){
  const next=new Set(hidden());
  if(!next.delete(key))next.add(key);
  const keys=[...next].slice(-200);
  setHidden(new Set(keys));
  try{localStorage.setItem(hiddenKey,JSON.stringify(keys));}catch{}
}

function GroupDialog(p:{ids:string[];edit?:ThreadGroup}){
  let el!:HTMLDialogElement;
  let input!:HTMLInputElement;
  const [name,setName]=createSignal(p.edit?.name??"");
  const [icon,setIcon]=createSignal(p.edit?.icon??"");
  const choices=createMemo(()=>[...new Map([...groups().values()].map(g=>[g.id,g])).values()]
    .filter(g=>g.name.toLowerCase().includes(name().trim().toLowerCase())));
  const apply=(group:ThreadGroup)=>{assignGroup(p.ids,group);setRequest(undefined);};
  onMount(()=>{el.showModal();input.select();});
  return <dialog ref={el} class="thread-group-dialog" aria-label="Thread group" onCancel={()=>setRequest(undefined)}
    onKeyDown={e=>{e.stopPropagation();if(e.key==="Escape")setRequest(undefined);}}>
    <form onSubmit={e=>{e.preventDefault();if(name().trim())apply({name:name().trim(),icon:icon().trim(),id:p.edit?.id??crypto.getRandomValues(new Uint32Array(4)).join("-")});}}>
      <strong>{p.edit?"Edit group":"Group threads"}</strong>
      <div><input aria-label="Group icon" value={icon()} maxlength={8} placeholder="◇" onInput={e=>setIcon(e.currentTarget.value)}/>
      <input ref={input} aria-label="Group name" placeholder="Group name" maxlength={80} required value={name()} onInput={e=>setName(e.currentTarget.value)}/></div>
      <Show when={!p.edit}><section><For each={choices()}>{g=>
        <button class="ns-item" type="button" onClick={()=>apply(g)}>{g.icon||"◇"} {g.name}</button>
      }</For></section></Show>
      <div><span class="grow"/><button class="btn" type="button" onClick={()=>setRequest(undefined)}>Cancel</button>
        <button class="btn primary" disabled={!name().trim()}>{p.edit?"Save":"Create group"}</button></div>
    </form>
  </dialog>;
}
export function GroupHost(){
  return <Portal><Show when={request()} keyed>{r=><GroupDialog {...r}/>}</Show></Portal>;
}

export function ThreadRows(p:{section:string;rows:Session[];children:(s:Session)=>JSX.Element}){
  const members=createMemo(()=>p.rows.map(s=>({s,group:groupOf(s.id)})));
  const byGroup=createMemo(()=>threadGroups(members()));
  const entries=createMemo(()=>adjacentGroupMembers(members()).flatMap<Session|string>(x=>
    !x.group?[x.s]:byGroup().get(x.group.id)?.[0]===x?[x.group.id]:[]));
  return <For each={entries()}>{entry=>{
    if(typeof entry!=="string")return p.children(entry);
    const rows=createMemo(()=>byGroup().get(entry)?.map(m=>m.s)??[]);
    const group=()=>byGroup().get(entry)?.[0]?.group;
    const key=p.section+"|"+entry;
    const collapsed=()=>hidden().has(key);
    const active=()=>rows().some(s=>s.id===st.active);
    createEffect(on(()=>st.active,()=>{if(active() && collapsed())toggle(key);},{defer:true}));
    function menu(e:MouseEvent|HTMLElement){
      const ids=[...groups()].filter(([,g])=>g.id===entry).map(([id])=>id);
      showMenu(e,[
        {label:"Edit group…",run:()=>setRequest({ids,edit:group()})},
        {label:"Ungroup all",run:()=>assignGroup(ids)}
      ],group()?.name??"Group");
    }
    return <section class="thread-group">
      <div onContextMenu={menu} classList={{"thread-group-head":true,active:active()}}>
        <button aria-expanded={!collapsed()} onClick={()=>toggle(key)}>
          <Icon name={collapsed()?"chev-r":"chev-d"} size={12}/><span>{group()?.icon||"◇"} {group()?.name}</span><small>{rows().length}</small>
        </button>
        <button class="icon-btn" aria-label={"Manage "+group()?.name} onClick={e=>menu(e.currentTarget)}><Icon name="more" size={14}/></button>
      </div>
      <Show when={!collapsed()}><div class="thread-members"><For each={rows()}>{p.children}</For></div></Show>
    </section>;
  }}</For>;
}
