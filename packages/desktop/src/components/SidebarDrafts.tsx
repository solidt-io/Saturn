// Adapted from T3 Code SidebarDraftBlock (MIT, LICENSE-T3).
import {For,Show,createMemo,createSignal} from "solid-js";
import {machineName,setSt,st,toast} from "../state.ts";
import {readText} from "../composerRecovery.ts";
import {discardDraft,draftInfo,draftIds} from "../newThreadDrafts.ts";
import {offerUndo} from "../threadUndo.ts";
import {Icon} from "../ui/Icon.tsx";

export function SidebarDrafts(p:{includes:(id:string)=>boolean}){
  const [open,toggle]=createSignal(true);
  const drafts=createMemo(()=>{
    const projects=new Map(st.projects.map(project=>[project.id,project]));
    return [...draftIds()].flatMap(id=>{
      let pair:unknown;
      try{pair=JSON.parse(id.slice(4));}catch{return [];}
      if(!Array.isArray(pair) || typeof pair[0]!=="string" || (pair[1]!==null && typeof pair[1]!=="string"))return [];
      const project=projects.get(pair[0]);
      const workspace:string|undefined=pair[1]??undefined;
      if(!project || !p.includes(project.id))return [];
      if(workspace && (st.sessions[workspace]?.projectId!==project.id || st.sessions[workspace].archived))return [];
      const info=draftInfo(id);
      const text=readText(id).trim();
      return text || info?.count?[{id,project,workspace,info,text}]:[];
    }).sort((a,b)=>(b.info?.time??0)-(a.info?.time??0));
  });
  async function discard(id:string){
    try{
      const restore=await discardDraft(id);
      offerUndo("Draft discarded",async()=>{
        if(st.composer)return toast("Close the current draft first.");
        try{await restore();}catch(e){toast(String(e),"error");}
      });
    }catch(e){toast(String(e),"error");}
  }
  return <Show when={drafts().length}><section class="sidebar-drafts" aria-label="Drafts">
    <button class="ns-item" aria-expanded={open()} onClick={()=>toggle(!open())}>
      <Icon name="pencil" size={13}/> Drafts ({drafts().length}) <span class="grow"/><Icon name={open()?"chev-d":"chev-r"}/>
    </button>
    <Show when={open()}><For each={drafts()}>{d=>
      <div class="sidebar-draft">
        <button class="draft-open" onClick={()=>setSt({composer:true,palette:false,seed:{
          projectId:d.project.id,workspaceId:d.workspace,branch:d.workspace?st.sessions[d.workspace]?.branch??null:null,
          agent:d.info?.agent??null,model:d.info?.model??null,prompt:"",attachments:[],useProjectPlacement:!d.workspace,
        }})}>
          <small>{d.project.name} · {machineName(d.project.id)}{d.workspace?" · Side chat":""}{d.info?.plan?" · Plan":""}</small>
          <span dir="auto">{d.text||"Attachments"}</span>
          <Show when={d.info?.count}><small>{d.info?.count} attached</small></Show>
        </button>
        <button class="icon-btn" title="Discard draft" aria-label={"Discard draft in "+d.project.name} onClick={()=>void discard(d.id)}><Icon name="x" size={14}/></button>
      </div>
    }</For></Show>
  </section></Show>;
}
