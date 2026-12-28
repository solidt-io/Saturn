import {preview} from "@saturn/protocol/preview";
import {onMount,onCleanup} from "solid-js";
import {Portal} from "solid-js/web";

export function HtmlPreview(p:{text:string;close:()=>void}){
  let dialog!:HTMLDialogElement;
  onMount(()=>dialog.showModal());
  onCleanup(()=>dialog.close());
  return <Portal><dialog class="chat-html" ref={dialog} aria-label="HTML preview" onKeyDown={e=>{if(e.key==="Escape"){e.preventDefault();e.stopPropagation();dialog.close();}}} onClose={p.close}>
    <header><strong>HTML preview</strong><span class="muted">Scripts and network access disabled</span>
      <button class="btn" onClick={()=>dialog.close()}>Close</button></header>
    <iframe title="Static HTML" sandbox="" referrerpolicy="no-referrer" srcdoc={preview(p.text,"").source}/>
  </dialog></Portal>;
}
