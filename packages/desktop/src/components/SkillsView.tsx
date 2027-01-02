import { lazy, For, Show, createMemo, createResource, createSignal } from "solid-js";
import type { SkillChange, SkillEntry } from "@saturn/protocol";
import { callOn, currentProject, machineOf, st, toast } from "../state.ts";
import { editWikiSkills } from "./WikiView.tsx";
import { Toggle } from "./ThreadPane.tsx";

import {Markdown} from "./Markdown.tsx";
const DocumentEditor=lazy(()=>import("./DocumentEditor.tsx"));
export function SkillsView() {
  const [host,setHost] = createSignal(machineOf(currentProject()?.id) ?? "");
  const [project,setProject] = createSignal("");
  const [query,setQuery] = createSignal("");
  const [folder,setFolder] = createSignal("");
  const [busy,setBusy] = createSignal(false);
  const [doc,setDoc]=createSignal<{path:string;revision:string;text:string;readOnly:boolean}>();
  const [text,setText]=createSignal("");
  const [preview,setPreview]=createSignal(false);
  async function edit(path:string, save=false) {
    if (busy()) return;
    setBusy(true);
    try {
      const current=doc();
      const result=await callOn(host()||null,"skills.document",{path,projectId:project()||undefined,...(save?{revision:current?.revision,text:text()}:{})});
      setText(result.text);
      setDoc({...result,path});
      if (save) {toast("Skill saved"); void refetch();}
      else setPreview(result.readOnly);
    } catch (e) { toast(String(e),"error"); }
    finally {setBusy(false);}
  }
  const scope = createMemo(()=>({host:host() || null, projectId:project() || undefined}));
  const [data,{mutate,refetch}] = createResource(scope, s=>callOn(s.host,"skills.list",{projectId:s.projectId,visit:true}));
  async function change(values: SkillChange) {
    if (busy() || data.loading) return;
    const target = scope();
    setBusy(true);
    try {
      const result = await callOn(target.host,"skills.list",{...values,projectId:target.projectId});
      if (target===scope()) mutate(result);
      if (values.add) setFolder("");
    } catch (e) { toast(String(e),"error"); void refetch(); }
    finally { setBusy(false); }
  }
  const visible = createMemo(() => data.error || data.loading ? [] : (data()?.skills ?? []).filter(s=>
    [s.name,s.description,s.path].join(" ").toLowerCase().includes(query().trim().toLowerCase())));
  const toggle = (items:SkillEntry[],enabled:boolean|null)=>change({paths:items.map(s=>s.path),enabled});
  return <>
    <fieldset class="skills-panel" disabled={busy() || data.loading}>
      <div class="skill-actions">
        <select aria-label="Skills machine" value={host()} onChange={e=>{setProject("");setHost(e.currentTarget.value);}}>
          <option value="">{st.hello?.machine ?? "This machine"}</option>
          <For each={Object.keys(st.machines)}>{m=><option value={m}>{m}</option>}</For>
        </select>
        <select aria-label="Skills scope" value={project()} onChange={e=>setProject(e.currentTarget.value)}>
          <option value="">All projects</option>
          <For each={st.projects.filter(p=>machineOf(p.id)===(host()||null))}>{p=><option value={p.id}>{p.name}</option>}</For>
        </select>
        <button class="btn" onClick={()=>void refetch()}>Refresh</button>
        <Show when={!host() && st.wiki?.exists}><button class="btn" onClick={()=>void editWikiSkills()}>Edit Wiki skills</button></Show>
      </div>
      <p class="hint">Changes apply to the next message in Saturn. Project overrides take priority. New skills start off.</p>
      <input type="search" placeholder="Find skills…" aria-label="Find skills" value={query()} onInput={e=>setQuery(e.currentTarget.value)}/>
      <Show when={!data.error} fallback={<p class="error-text">{String(data.error)}</p>}>
        <For each={["Repository","Team","Personal","Wiki","Bundled"] as const}>{group=>{
          const rows = createMemo(()=>visible().filter(s=>s.group===group));
          return <Show when={rows().length || group==="Team"}>
            <div class="skill-actions"><h2 class="label grow">{group} · {rows().length}</h2>
              <Show when={rows().length}>
                <button class="linkish" onClick={()=>toggle(rows(),true)}>Enable all</button>
                <button class="linkish" onClick={()=>toggle(rows(),false)}>Disable all</button>
                <Show when={project()}><button class="linkish" onClick={()=>toggle(rows(),null)}>Reset</button></Show>
              </Show>
            </div>
            <Show when={group==="Team"}>
              <For each={data()?.folders}>{path=><div class="skill-actions"><code class="grow">{path}</code>
                <button class="linkish" onClick={()=>change({remove:path})}>Remove</button></div>}</For>
              <div class="skill-actions">
                <input class="grow" placeholder="Absolute path to team folder" value={folder()} onInput={e=>setFolder(e.currentTarget.value)}/>
                <button class="btn" onClick={async ()=>{
                  const add = folder().trim() || (!host() && (await window.saturnHost?.pickFolder())?.[0]);
                  if(add) await change({add});
                }}>Add folder</button>
                <Show when={data()?.folders.length}><button class="btn" onClick={()=>change({pull:true})}>Pull all</button></Show>
              </div>
            </Show>
            <Show when={rows().length}><div class="group">
              <For each={rows()}>{item=><div class="form-row">
                <span class="form-label" title={item.path}><button class="linkish" onClick={()=>edit(item.path)}>{item.name}</button> <Show when={item.fresh}><b class="skill-new">New</b></Show>
                  <small>{item.description || item.path}</small>
                </span>
                <Show when={item.override}><button class="linkish" onClick={()=>toggle([item],null)}>Reset</button></Show>
                <Toggle label={item.name} checked={item.enabled} onChange={v=>toggle([item],v)}/>
              </div>}</For>
            </div></Show>
          </Show>;
        }}</For>
      </Show>
    </fieldset>
    <Show when={doc()}>{file=><dialog class="skill-dialog" ref={el=>queueMicrotask(()=>el.showModal())} onCancel={e=>{e.preventDefault(); if (!busy() && (text()===file().text || confirm("Discard skill edits?"))) setDoc(undefined);}}>
      <div class="editor-tools"><code class="grow">{file().path}</code>
        <Show when={!file().readOnly} fallback="Read only">
          <button class="btn" onClick={()=>setPreview(!preview())}>{preview()?"Source":"Preview"}</button>
          <button class="btn primary" disabled={busy() || text()===file().text} onClick={()=>edit(file().path,true)}>Save</button>
        </Show>
        <button class="btn" disabled={busy()} onClick={()=>{if (text()===file().text || confirm("Discard skill edits?")) setDoc(undefined);}}>Close</button>
      </div>
      <Show when={preview()} fallback={<DocumentEditor path={file().path} visible={true} text={text()} change={setText} preview={()=>setPreview(true)} save={()=>void edit(file().path,true)}/>}>
        <div class="md-reading"><Markdown text={text()}/></div>
      </Show>
    </dialog>}</Show>
  </>;
}
