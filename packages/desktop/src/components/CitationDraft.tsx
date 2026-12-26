import {createSignal,For,Show} from "solid-js";
import {type Citation,MAX_QUOTE} from "../t3/assistantCitations.ts";
import {Icon} from "../ui/Icon.tsx";

export function CitationDraft(p:{items:Citation[];change:(next:Citation[])=>void;source:(c:Citation)=>void;send:()=>void}){
  return <For each={p.items}>{c=>{
    const [expanded,expand]=createSignal(true);
    let comment!:HTMLTextAreaElement;
    // Keep the row mounted while typing, even when the selection spans several paragraphs.
    return <div class="citation-draft">
      <div class="citation-row">
        <button type="button" class="icon-btn" aria-label="Show source" onClick={()=>p.source(c)}><Icon name="reply" size={14}/></button>
        <button type="button" class="citation-summary" aria-expanded={expanded()} onClick={()=>expand(!expanded())}>{c.text}</button>
        <button type="button" class="icon-btn" aria-label="Remove citation" onClick={()=>p.change(p.items.filter(item=>item!==c))}>×</button>
      </div>
      <Show when={expanded()}>
        <textarea aria-label="Comment on quote" placeholder="Comment on this passage…" rows={2} maxLength={MAX_QUOTE} value={c.comment}
          ref={el=>{comment=el;queueMicrotask(()=>{if(el.isConnected && !c.comment && p.items.at(-1)===c)el.focus();});}}
          onInput={()=>{c.comment=comment.value;p.change([...p.items]);}}
          onKeyDown={e=>{
            e.stopPropagation();
            if(e.isComposing)return;
            if(e.key==="Escape"){e.preventDefault();expand(false);}
            if(e.key==="Enter" && (e.ctrlKey||e.metaKey)){e.preventDefault();p.send();}
          }}/>
      </Show>
    </div>;
  }}</For>;
}
