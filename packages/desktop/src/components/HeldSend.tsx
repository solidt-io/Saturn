// Adapted from T3 Code ComposerHeldSendBanner and useComposerSend (MIT, LICENSE-T3).
import {createSignal,onCleanup,Show} from "solid-js";
import {toast} from "../state.ts";
import type {PendingImages} from "./Images.tsx";

export function useImageSend(images:PendingImages){
  const [preparing,setPreparing]=createSignal(0);
  const [held,setHeld]=createSignal(false);
  let failed=false;
  let disposed=false;
  let expected=0;
  let finish:(()=>void)|undefined;
  const cancel=()=>{
    finish=undefined;
    setHeld(false);
  };
  onCleanup(()=>{disposed=true;cancel();});
  async function add(files:File[],valid:()=>boolean=()=>true){
    if(!files.length)return;
    cancel();
    if(!preparing()){failed=false;expected=images.list().length;}
    setPreparing(count=>count+files.length);
    expected+=files.length;
    try{
      if(!await images.add(files,()=>!disposed && valid()))failed=true;
    }catch{failed=true;}
    finally{
      const left=setPreparing(count=>count-files.length);
      if(!left && !disposed){
        const run=finish;
        cancel();
        if(run && !failed)run();
        else if(run)toast("An image could not be attached. Review the draft and send again.","error");
      }
    }
  }
  function hold(state:()=>unknown[],send:()=>void){
    if(!preparing())return false;
    if(held())return true;
    const before=state();
    const existing=images.list();
    const count=expected;
    setHeld(true);
    finish=()=>{
      const current=state();
      if(count!==images.list().length || before.some((v,i)=>current[i]!==v) || existing.some(item=>!images.list().includes(item))){
        toast("The draft changed while preparing images. Check it before sending.","info");
        return;
      }
      send();
    };
    return true;
  }
  function Banner(){
    return <Show when={preparing()}><div role="status" class="held-send">
      <span>{held()?"Sending when images are ready…":"Preparing images…"}</span>
      <Show when={held()}><button type="button" class="linkish" onClick={cancel}>Cancel send</button></Show>
    </div></Show>;
  }
  return {preparing,held,hold,cancel,add,Banner};
}
