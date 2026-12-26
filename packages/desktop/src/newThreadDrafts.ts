import {createSignal} from "solid-js";
import {persist,readText,recover,saveText,type Recovery} from "./composerRecovery.ts";

export const draftKey=(project:string,workspace?:string)=>"new:"+JSON.stringify([project,workspace??null]);
export type DraftInfo={agent:string;model:string;plan:boolean;count:number;time:number};
const [revision,refresh]=createSignal(0);
const storageKey=(id:string)=>"saturn.draftInfo."+id;
// Enumerate stored drafts once. Reading every session on each keystroke stalls large sidebars.
let ids:Set<string>|undefined;
export function draftIds(){
  revision();
  if(!ids){
    ids=new Set();
    try{
      for(const store of [localStorage,sessionStorage]){
        for(let i=0;i<store.length;i++){
          const key=store.key(i);
          const match=key?.match(/^saturn\.draft(?:Info)?\.(new:.+)$/);
          if(match)ids.add(match[1]);
        }
      }
    }catch{}
  }
  return ids;
}
if(typeof window!=="undefined")window.addEventListener("storage",e=>{
  if(e.key && !e.key.startsWith("saturn.draft"))return;
  ids=undefined;
  refresh(n=>n+1);
});
export function draftInfo(id:string):DraftInfo|undefined{
  revision();
  try{
    const info=JSON.parse(localStorage.getItem(storageKey(id))??"null");
    if(info && typeof info.agent==="string" && typeof info.model==="string" && Number.isInteger(info.count))return info;
  }catch{}
}
export function updateDraft(id:string,text:string,info?:DraftInfo){
  saveText(id,text);
  if(info && (text.trim() || info.count))localStorage.setItem(storageKey(id),JSON.stringify(info));
  else localStorage.removeItem(storageKey(id));
  if(text.trim() || info?.count)ids?.add(id);
  else ids?.delete(id);
  refresh(n=>n+1);
}
export const emptyDraft=():Recovery=>({files:[],images:[],queue:[]});
export async function discardDraft(id:string){
  const text=readText(id),info=draftInfo(id);
  const old=info?.count?await recover(id):undefined;
  if(text!==readText(id) || info?.time!==draftInfo(id)?.time)throw Error("Draft changed");
  updateDraft(id,"");
  if(old)await persist(id,emptyDraft());
  return async()=>{
    if(readText(id) || draftInfo(id))throw Error("Another draft is open in this project");
    if(old)await persist(id,old);
    updateDraft(id,text,info);
  };
}
