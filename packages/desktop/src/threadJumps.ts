// Adapted from T3 Code Sidebar.logic.ts, MIT. See LICENSE-T3.
import {onCleanup} from "solid-js";
const THREAD_JUMP_HINT_SHOW_DELAY_MS=200;
const modKeys=["Control","Meta","Shift","Alt"];
function targets(){
  return [...document.querySelectorAll<HTMLButtonElement>(".sidebar .projects button[data-thread-id],.sidebar .projects button.draft-open")]
    .filter(button=>button.getClientRects().length && !button.disabled).slice(0,9);
}
export function jumpAllowed(){
  return !document.querySelector("dialog[open],[data-popover=open],.recent-shade,.overlay:not(.hidden)") &&
    !document.activeElement?.closest(".term,.cm-editor");
}
export function jumpThread(index:number){
  if(jumpAllowed())targets()[index]?.click();
}
export function useJumpHints(shortcut:(n:number)=>string){
  let pending:ReturnType<typeof setTimeout>;
  const marked=new Set<HTMLElement>();
  function hide(){
    clearTimeout(pending);
    for(const button of marked)delete button.dataset.jumpHint;
    marked.clear();
  }
  function down(e:KeyboardEvent){
    if(e.repeat)return;
    hide();
    if(e.defaultPrevented || !modKeys.includes(e.key) || !jumpAllowed())return;
    const prefix=[e.ctrlKey?"Ctrl":"",e.altKey?"Alt":"",e.shiftKey?"Shift":"",e.metaKey?"Meta":""].filter(Boolean).join("+");
    pending=setTimeout(()=>{
      if(!jumpAllowed())return;
      targets().forEach((button,index)=>{
        const key=shortcut(index).split("+");
        const label=key.pop();
        if(!label || key.join("+")!==prefix)return;
        button.dataset.jumpHint=label;
        marked.add(button);
      });
    },THREAD_JUMP_HINT_SHOW_DELAY_MS);
  }
  window.addEventListener("keydown",down,true);
  window.addEventListener("keyup",hide,true);
  window.addEventListener("blur",hide);
  window.addEventListener("pointerdown",hide,true);
  onCleanup(()=>{
    hide();
    window.removeEventListener("keydown",down,true);
    window.removeEventListener("keyup",hide,true);
    window.removeEventListener("blur",hide);
    window.removeEventListener("pointerdown",hide,true);
  });
}
