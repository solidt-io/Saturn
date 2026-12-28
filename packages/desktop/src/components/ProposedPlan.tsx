import { attempt, call, toast } from "../state.ts";
import { confirmSheet } from "../ui/Confirm.tsx";
import { Show, createMemo, createSignal } from "solid-js";
import { CopyText, Markdown } from "./Markdown.tsx";
import { buildCollapsedProposedPlanPreviewMarkdown, buildProposedPlanMarkdownFilename, normalizePlanMarkdownForExport, downloadPlanAsTextFile, PLAN_IMPLEMENTATION_PROMPT_PREFIX } from "../t3/proposedPlan.ts";
import { proposedPlanTitle, stripDisplayedPlanMarkdown } from "../t3/proposedPlanText.ts";

export default function ProposedPlan(p:{text:string; session:string; item:string; found:boolean; draft:(value:string,plan:boolean)=>void}) {
  const save=async()=>{
    const filename=buildProposedPlanMarkdownFilename(p.text);
    const text=normalizePlanMarkdownForExport(p.text);
    const id=p.session;
    if(!await confirmSheet({title:"Save plan to workspace?",body:"Create "+filename+" in the session directory. Existing files are kept.",ok:"Save plan"}))return;
    if(await attempt(call("chat.savePlan",{id,filename,text})))toast("Saved "+filename);
  };
  const title=createMemo(()=>proposedPlanTitle(p.text) ?? "Proposed plan");
  const long=()=>p.text.length>900 || p.text.split(/\r?\n/,21).length>20;
  const [collapsed,setCollapsed]=createSignal(false);
  const content=createMemo(()=>p.found?p.text:collapsed()?buildCollapsedProposedPlanPreviewMarkdown(p.text,{maxLines:10}):stripDisplayedPlanMarkdown(p.text));
  return <section class="proposed-plan" aria-label="Proposed plan">
    <div class="plan-bar"><span class="tag">Plan</span><strong>{title()}</strong><span class="grow"/>
      <Show when={long() && !p.found}><button onClick={()=>setCollapsed(v=>!v)}>{collapsed()?"Expand":"Collapse"}</button></Show>
      <CopyText label="Copy plan" text={p.text}/>
      <button onClick={()=>void save()}>Save to workspace</button>
      <button onClick={()=>downloadPlanAsTextFile(buildProposedPlanMarkdownFilename(p.text),normalizePlanMarkdownForExport(p.text))}>Download .md</button>
    </div>
    <div class="plan-body"><Markdown text={content()} from={{session:p.session,item:p.item}}/></div>
    <div class="plan-bar">
      <button onClick={()=>p.draft("Revise this plan:\n\n"+p.text+"\n\nRequested changes:\n",true)}>Revise</button>
      <span class="grow"/>
      <button class="btn primary" title="Prepare an editable prompt for implementation" onClick={()=>p.draft(PLAN_IMPLEMENTATION_PROMPT_PREFIX+p.text,false)}>Implement plan</button>
    </div>
  </section>;
}
