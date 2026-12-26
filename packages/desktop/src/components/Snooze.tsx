import { offerUndo } from "../threadUndo.ts";
import { createSignal, For, onMount, Show } from "solid-js";
import { Portal } from "solid-js/web";
import { wakeChoices } from "../t3/snooze.ts";
import { toast } from "../state.ts";

const key="saturn.snoozed";
function read() {
  try {
    const rows = JSON.parse(localStorage.getItem(key)??"[]");
    return new Map<string,number>(rows.filter(([id,at]:[string,number])=>typeof id==="string" && Number.isFinite(at) && at>Date.now()));
  } catch { return new Map<string,number>(); }
}
export const [snoozes,setSnoozes]=createSignal(read());
const [target,setTarget]=createSignal<string[]>([]);
export const requestSnooze=(ids:string[])=>setTarget(ids);
export function schedule(ids:string[], at?:number) {
  if(at!==undefined && (!Number.isFinite(at)||at<=Date.now())) return toast("Choose a time in the future","error");
  const next=new Map(snoozes());
  for(const id of ids) at ? next.set(id,at) : next.delete(id);
  try {localStorage.setItem(key,JSON.stringify([...next]));} catch { toast("Could not save snoozes on this device","error"); }
  setSnoozes(next);
  if (at !== undefined) {
    setTarget([]);
    offerUndo("Snoozed " + ids.length, () => {
      const current = ids.filter(id=>snoozes().get(id)===at);
      if (current.length) schedule(current);
    });
  }
}
function SnoozeDialog() {
  let dialog!: HTMLDialogElement;
  let time!: HTMLInputElement;
  onMount(()=>dialog.showModal());
  return <dialog ref={dialog} class="modal thread-snooze" aria-label="Snooze threads" onCancel={()=>setTarget([])}>
    <h2>Snooze on this device</h2>
    <p class="muted small">Work continues. An approval request, question or error brings the thread back.</p>
    <For each={wakeChoices(new Date())}>{choice=>
      <button class="ns-item" onClick={()=>schedule(target(),+choice.at)}>{choice.label}<span class="grow"/><span class="muted">{choice.at.toLocaleTimeString([],{hour:"2-digit",minute:"2-digit"})}</span></button>}
    </For>
    <input ref={time} aria-label="Wake time" type="datetime-local"/>
    <div><button class="btn" onClick={()=>setTarget([])}>Cancel</button>
    <button class="btn primary" onClick={()=>schedule(target(),Date.parse(time.value))}>Set wake time</button></div>
  </dialog>;
}
export function SnoozeHost(){return <Show when={target().length}><Portal><SnoozeDialog/></Portal></Show>;}
