import { createSignal, For, onCleanup, Show } from "solid-js";
import { Popover } from "../ui/Popover.tsx";
import { Icon } from "../ui/Icon.tsx";
import { toast } from "../state.ts";
import { persist, recover } from "../composerRecovery.ts";
import type { PendingFiles } from "./Files.tsx";
import type { PendingImages } from "./Images.tsx";

type Entry = {text:string; id?:string; names?:string[]};
const key = "saturn.prompt-stash";
function read(): Entry[] {
  try {
    const data = JSON.parse(localStorage.getItem(key) ?? sessionStorage.getItem(key) ?? "[]");
    if (Array.isArray(data)) return data.map(t=>typeof t==="string"?{text:t}:t)
      .filter(t=>typeof t?.text==="string" && (!t.id || (typeof t.id==="string" && t.id.startsWith("stash:") && Array.isArray(t.names))));
  } catch {}
  return [];
}
const [entries, setEntries] = createSignal(read());
const [saving, setSaving] = createSignal(false);
function save(next: Entry[]) {
  localStorage.setItem(key, JSON.stringify(next));
  setEntries(next);
  try {sessionStorage.removeItem(key);} catch {}
}
async function release(entry?:Entry) {
  if(entry?.id) await persist(entry.id,{files:[],images:[],queue:[]});
}

export function PromptStash(p: {
  draft:string; replace:(value:string)=>void; docs:PendingFiles; images:PendingImages; disabled?:boolean;
}) {
  let disposed=false;
  onCleanup(()=>{disposed=true;});
  const attached=()=>!!(p.docs.list().length || p.images.list().length);
  // Swap the current prompt with a saved one. Never clear a draft that changed
  // while its files were being persisted, or drop a prompt on a failed read.
  async function swap(close:()=>void, entry?:Entry) {
    if (saving() || p.disabled) return;
    const text=p.draft, files=p.docs.list(), images=p.images.list();
    const next=entries().filter(e=>e!==entry && (e.id || attached() || e.text!==text));
    const current:Entry={text};
    if (text.trim() || attached()) next.unshift(current);
    if (next.length>100) return toast("Delete a saved prompt before adding another.","info");
    setSaving(true);
    try {
      const restored = entry?.id ? await recover(entry.id) : undefined;
      if (entry?.id && !restored) return toast("The saved attachments are unavailable on this device.","error");
      if (files.length || images.length) {
        current.id="stash:"+crypto.getRandomValues(new Uint32Array(4)).join("-");
        current.names=[...files,...images].map(f=>f.name);
        await persist(current.id,{files,images:images.map(({name,upload})=>({name,upload})),queue:[]});
      }
      if(disposed || p.disabled || p.draft!==text || files!==p.docs.list() || images!==p.images.list()) {
        await release(current);
        return;
      }
      save(next);
      close();
      p.docs.clear();
      p.images.clear();
      if(restored) {
        p.images.restore(restored.images);
        void p.docs.add(restored.files);
      }
      p.replace(entry?.text??"");
      void release(entry).catch(()=>toast("Could not remove the saved attachments.","error"));
    } catch (error) {
      if (!entries().includes(current)) void release(current).catch(()=>{});
      toast("Could not save or restore the prompt on this device. "+String(error),"error");
    } finally {setSaving(false);}
  }
  async function remove(entry:Entry) {
    if (saving()) return;
    try {
      save(entries().filter(e=>e!==entry));
      await release(entry);
    } catch {toast("Could not delete the saved prompt.","error");}
  }
  return <Popover label="Prompt stash" title="Save and restore drafts on this device" panel="stash-panel"
    face={<><Icon name="archive" size={14} /><Show when={entries().length}>{entries().length}</Show></>}>
    {close => <>
      <button type="button" class="ns-item" disabled={saving() || p.disabled || !(p.draft.trim() || attached())}
        onClick={()=>void swap(close)}>{attached()?"Stash with attachments":"Stash prompt text"}</button>
      <For each={entries()}>{entry => <div class="stash-entry">
        <button type="button" class="ns-item" disabled={saving() || p.disabled}
          title={[entry.text,...entry.names??[]].join("\n")} onClick={()=>void swap(close,entry)}>
          {entry.text || entry.names?.[0]}<Show when={entry.names?.length}><span> · {entry.names!.length} attached</span></Show>
        </button>
        <button type="button" class="icon-btn" disabled={saving()} aria-label="Delete saved prompt" onClick={()=>void remove(entry)}><Icon name="x" /></button>
      </div>}</For>
    </>}
  </Popover>;
}
