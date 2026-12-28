import {selectedCitation,type Citation} from "../t3/assistantCitations.ts";
import { createSignal, onCleanup, onMount, Show } from "solid-js";
import { Portal } from "solid-js/web";
import { observeSelectionActions, resolveSelectionToolbarPosition, resolveSelectionToolbarMaxWidth,
  selectionClipRects, isSelectionRectVisible } from "../t3/selectionActions.ts";
import { toast } from "../state.ts";

export function SelectionActions(p:{list:()=>HTMLElement; cite:(value:Citation)=>void; quote:(text:string)=>void; ask:(text:string)=>void}) {
  const [citation,setCitation]=createSignal<Citation|null>(null);
  let bar: HTMLDivElement | undefined;
  const [value,setValue] = createSignal("");
  const clear = () => { setValue(""); document.getSelection()?.removeAllRanges(); };
  onMount(()=>{
    const list=p.list();
    const observer=observeSelectionActions({
      element:list, getActionElement:()=>bar??null, restoreAfterScroll:true, immediateMultiClick:true,
      onDismiss:()=>setValue(""),
      onSelection: release=>{
        const sel=document.getSelection();
        const text=sel?.toString().trim();
        if (!text || !sel?.rangeCount || !list.contains(sel.anchorNode) || !list.contains(sel.focusNode)) return setValue("");
        const range=sel.getRangeAt(0);
        const node=range.startContainer.parentElement;
        if(!node?.closest(".chat-assistant,.chat-user,.chat-tool,.chat-reason")) return setValue("");
        const bounds=list.getBoundingClientRect();
        const selection=range.getBoundingClientRect();
        if (!isSelectionRectVisible(selection,selectionClipRects(node,list.parentElement))) return setValue("");
        setCitation(selectedCitation(range));
        setValue(text);
        if (!bar) return;
        const viewport={width:window.innerWidth,height:window.innerHeight};
        bar.style.maxWidth=resolveSelectionToolbarMaxWidth({bounds,viewport})+"px";
        const point=resolveSelectionToolbarPosition({selection,bounds,viewport,release,anchorLeft:selection.left,size:bar.getBoundingClientRect()});
        bar.style.left=point.x+"px";
        bar.style.top=point.y+"px";
      },
    });
    const changed=()=>observer.selectionChanged();
    document.addEventListener("selectionchange",changed);
    onCleanup(()=>{document.removeEventListener("selectionchange",changed);observer.dispose();});
  });
  const quote=()=>value().replace(/^/gm,"> ")+"\n";
  return <Show when={value()}><Portal>
    <div class="selection-actions" role="toolbar" aria-label="Selected text" ref={bar} onMouseDown={e=>e.preventDefault()}>
      <Show when={citation()}>{c=><button onClick={()=>{p.cite(c());clear();}}>Cite</button>}</Show>
      <button onClick={()=>{p.quote(quote());clear();}}>Quote</button>
      <button onClick={()=>{p.ask(quote());clear();}}>Ask in side chat</button>
      <button onClick={()=>{void (window.saturnHost?.clipboardWrite(value())??navigator.clipboard.writeText(value())).catch(()=>toast("Copy failed","error"));clear();}}>Copy</button>
    </div>
  </Portal></Show>;
}
