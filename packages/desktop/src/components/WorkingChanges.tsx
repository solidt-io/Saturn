import { attempt, st } from "../state.ts";
import { confirmSheet } from "../ui/Confirm.tsx";
import type { ChangeSet } from "@saturn/protocol";
import { patchLines, splitPatch, reviewQuote, type PatchLine } from "../t3/patchLines.ts";
import { For, Show, createMemo, createResource, createSignal } from "solid-js";
import { call } from "../state.ts";
import { diffCount } from "../t3/diffCount.ts";
import { Icon } from "../ui/Icon.tsx";

function Counts(p: { added: number; removed: number }) {
  return <span class="change-counts" aria-label={p.added+" additions, "+p.removed+" deletions"}>
    <span class="added">+{diffCount(p.added)}</span> <span class="removed">−{diffCount(p.removed)}</span>
  </span>;
}

type Review = { id:string; comment:(quote:string)=>void };

function Patch(p: Review & { path:string; newFile:boolean; saved?:string }) {
  const [patch] = createResource(() => p.path, async path => {
    if(p.saved!==undefined)return p.saved || "Empty file";
    try {
      const result = await call("sessions.changes", { id:p.id, path });
      return typeof result === "string" ? result : "";
    } catch (error) { return String(error); }
  });
  const lines=createMemo(()=>patchLines(patch() ?? "Loading…", p.newFile));
  const [limit,setLimit]=createSignal(500);
  const [split,setSplit]=createSignal(false);
  const [range,setRange]=createSignal(false);
  const [anchor,setAnchor]=createSignal<PatchLine>();
  const [error,setError]=createSignal(false);
  const visible=createMemo(()=>lines().slice(0,limit()));
  function reset(){
    setRange(false);
    setAnchor(undefined);
    setError(false);
  }
  function comment(row:PatchLine){
    if(range() && !anchor())return setAnchor(row);
    const quote=reviewQuote(p.path,lines(),anchor()??row,row);
    if(!quote)return setError(true);
    p.comment(quote);
    reset();
  }
  const cell=(row?:PatchLine,left=false)=><span class={row?.kind} classList={{selected:!!row && row===anchor()}}>
    <Show when={row?.line && !(left && row.kind==="context")} fallback={<Show when={left && row?.line}><i>{row!.line}</i></Show>}>
      <button aria-label={"Comment on "+row!.kind+" line "+row!.line} title="Add to draft"
        onClick={()=>comment(row!)}>{row!.line}</button>
    </Show>{row?.text}</span>;
  return <>
    <div class="patch-tools">
      <button aria-pressed={split()} onClick={()=>setSplit(!split())}>Side by side</button>
      <button aria-pressed={range()} onClick={()=>range()?reset():setRange(true)}>{range()?"Cancel selection":"Select lines"}</button>
      <Show when={range()}><span role="status">{error()?"Select within one hunk on the same side":anchor()?"Choose the last line":"Choose the first line"}</span></Show>
    </div>
    <pre class="change-patch" tabIndex={0}>
      <Show when={split()} fallback={<For each={visible()}>{row=><>{cell(row)}{"\n"}</>}</For>}>
        <For each={splitPatch(visible())}>{pair=>
          <Show when={!pair.header} fallback={cell(pair.header)}>
            <span class="patch-pair">{cell(pair.left,true)}{cell(pair.right)}</span>
          </Show>
        }</For>
      </Show>
      <Show when={lines().length>limit()}><button onClick={()=>setLimit(n=>n+500)}>Show more lines</button></Show>
    </pre>
  </>;
}

function RestoreChange(p:{ id:string; message:string; path:string; created:boolean; changed:()=>void }) {
  const [undone,setUndone]=createSignal(false);
  const [busy,setBusy]=createSignal(false);
  const restore=async()=>{
    const {id,path,message}=p;
    const redo=undone();
    const label=redo?"Redo change":"Undo change";
    if(!await confirmSheet({title:label+"?",danger:true,ok:label,
      body:(p.created && !redo?"Remove the new file ":"Restore "+(redo?"the end":"the start")+" of the turn for ")+path+
        ". This includes any concurrent edits during that turn. Later edits prevent the restore."}))return;
    setBusy(true);
    if(await attempt(call("chat.restoreFile",{id,message,path,redo}))) {
      setUndone(!redo);
      p.changed();
    }
    setBusy(false);
  };
  return <button class="restore-change" disabled={busy() || st.live[p.id]?.busy} onClick={()=>void restore()}>{undone()?"Redo change":"Undo change"}</button>;
}

export function WorkingChanges(p: Review & { saved?:ChangeSet; message?:string; changed?:()=>void; revision?:number }) {
  const [open, setOpen] = createSignal(false);
  const [path, setPath] = createSignal("");
  const [live, {refetch}] = createResource(() => p.saved?false:[p.id,p.revision] as const, async ([id]) => {
    try {
      const result = await call("sessions.changes", { id });
      return typeof result === "string" ? undefined : result;
    } catch { return undefined; } // Remote machines may run an older daemon.
  });
  const changes=():ChangeSet|undefined=>p.saved??live();
  const sums = createMemo(() => changes()?.files.reduce((sum,f) => ({
    added:sum.added+(f.added??0), removed:sum.removed+(f.removed??0)
  }),{added:0,removed:0}));
  return <Show when={changes()?.total || changes()?.skipped}><section class="working-changes">
    <div class="change-row">
      <button aria-expanded={open()} onClick={() => setOpen(!open())}>
        <Icon name={open()?"chev-d":"chev-r"} size={14}/>
        {p.saved?"Changes during this turn":"Workspace changes"} · {changes()!.total} {changes()!.total===1?"file":"files"}
        <span class="grow"/><Show when={sums() && (sums()!.added || sums()!.removed)}><Counts {...sums()!}/></Show>
      </button>
      <Show when={!p.saved}><button aria-label="Refresh workspace changes" disabled={live.loading} onClick={() => {setPath(""); void refetch();}}>↻</button></Show>
    </div>
    <Show when={open()}>
      <div class="change-list">
        <p>{p.saved?"Compared with the start of this turn. Includes concurrent edits in this workspace.":"Uncommitted changes in this workspace, including edits made outside this chat."}</p>
        <Show when={changes()?.skipped}><p>{changes()?.skipped} files omitted due to size, format or preview limits.</p></Show>
        <For each={changes()?.files}>{file => <>
          <button aria-expanded={path()===file.path} onClick={() => setPath(path()===file.path?"":file.path)}>
            <Icon name={path()===file.path?"chev-d":"chev-r"} size={13}/>
            <span class="change-name" title={file.path}>{file.path}</span>{file.created?"New":file.deleted?"Deleted":""}
            <Show when={file.added!==null} fallback={file.newFile?"New":"Binary"}>
              <Counts added={file.added!} removed={file.removed!}/>
            </Show>
          </button>
          <Show when={path()===file.path}><Patch id={p.id} path={file.path} newFile={!!file.newFile} saved={file.patch} comment={p.comment}/>
            <Show when={p.message && !file.deleted && st.sessions[p.id]?.access!=="readonly"}>
              <RestoreChange id={p.id} message={p.message!} path={file.path} created={!!file.created} changed={()=>p.changed?.()}/>
            </Show>
          </Show>
        </>}</For>
        <Show when={!p.saved && changes()!.total>changes()!.files.length}>Showing the first 500 files</Show>
      </div>
    </Show>
  </section></Show>;
}
