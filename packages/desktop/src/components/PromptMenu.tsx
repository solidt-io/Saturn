import { For, Show, createEffect, createMemo, createResource, createSignal, onCleanup } from "solid-js";
import { threadLink } from "../threadLinks.ts";
import { call, callOn, machineOf, st, machineName } from "../state.ts";
import { resolveComposerMenuActiveItemId } from "../t3/composerMenuHighlight.ts";
import { insertRankedSearchResult, type RankedSearchResult, normalizeSearchText, scoreQueryMatch } from "../t3/searchRanking.ts";
import { listContinuationForEnter, listIndentForTab, listOutdentForTab } from "../t3/listContinuation.ts";

import { composerCodeBlockRanges } from "../t3/codeFence.ts";

type Item = { id: string; label?:string; detail: string; run: () => void };
export function promptMenu(sessionId: string, input: () => HTMLTextAreaElement, changed: () => void, commands: () => Item[], target:()=>string=()=>sessionId) {
  const [trigger, setTrigger] = createSignal<{start: number; end: number; key: string}>();
  const [highlight, setHighlight] = createSignal<{key: string; id: string}>();
  let richReplace: ((length:number,text:string)=>void) | undefined;
  const close = () => { richReplace = undefined; setTrigger(undefined); };
  const formatted = (prefix:string, replace:(length:number,text:string)=>void) => {
    const key = prefix.match(/(?:^|\s)(@[^\s@]*|\$[\w-]*)$/)?.[1] ?? prefix.match(/^\s*(\/[\w-]*)$/)?.[1];
    if (!key) return close();
    richReplace = replace;
    setTrigger({key,start:prefix.length-key.length,end:prefix.length});
  };
  const update = () => {
    const ta = input();
    const end = ta.selectionStart;
    const prefix = ta.value.slice(0, end);
    const key = prefix.match(/(?:^|\s)(@[^\s@]*|\$[\w-]*)$/)?.[1] ?? prefix.match(/^\s*(\/[\w-]*)$/)?.[1];
    if (!key || end !== ta.selectionEnd || composerCodeBlockRanges(prefix).some(r => r.end === end) || /\S/.test(ta.value.charAt(end))) return close();
    setTrigger({key, start: end - key.length, end});
  };
  const path = () => {
    const key = trigger()?.key;
    if (!target() || !key?.startsWith("@") || key.startsWith("@thread:")) return false;
    const dir = key.slice(1, Math.max(1, key.lastIndexOf("/")));
    return key.startsWith("@/") || dir.split("/").includes("..") ? false : dir;
  };
  const [skills] = createResource(() => trigger()?.key.startsWith("$") ? target() : false, async id => {
    try {return (await callOn(machineOf(id),"skills.list",sessionId ? {sessionId} : {projectId:id})).skills.filter(s=>s.enabled);}
    catch {return [];}
  });
  const fileKey=createMemo(()=>{
    const folder=path();
    return folder===false?false:JSON.stringify([target(),folder]);
  });
  const [files] = createResource(fileKey, async key => {
    const [id,folder]=JSON.parse(key) as [string,string];
    const params=sessionId?{sessionId,path:folder}:{projectId:id,path:folder};
    try { return await call("composer.paths",params); }
    catch {
      return sessionId?call("editor.list",{sessionId,path:folder}).catch(()=>[]):[];
    }
  });
  const rankedFiles=createMemo(()=>files()?.map(f=>({...f,normalized:normalizeSearchText(f.name)}))??[]);
  const replace = (value: string) => {
    const t = trigger();
    if (!t) return;
    const ta = input();
    if (richReplace) {
      const insert = richReplace;
      close();
      insert(t.key.length,value);
      return;
    }
    ta.focus();
    ta.setRangeText(value, t.start, t.end, "end");
    close();
    changed();
  };
  const items = createMemo(() => {
    const key = trigger()?.key;
    if (!key) return [];
    const dir = path();
    const slash = key[0] === "/";
    const threads = key.startsWith("@thread:");
    const query = normalizeSearchText(threads ? key.slice(8) : key.slice(Math.max(1, key.lastIndexOf("/") + 1)));
    const suggestions=()=>{
      const best:RankedSearchResult<{name:string;directory:boolean}>[]=[];
      for(const file of rankedFiles()){
        if(/[\r\n]/.test(file.name) || (!query && file.name.includes("/")))continue;
        if(!query){
          best.push({item:file,score:0,tieBreaker:file.name});
          if(best.length===40)break;
          continue;
        }
        const score=scoreQueryMatch({query,value:file.normalized,exactBase:0,prefixBase:2,boundaryBase:4,
          includesBase:6,fuzzyBase:100,boundaryMarkers:["/","-","_","."]});
        if(score!==null)insertRankedSearchResult(best,{item:file,score,tieBreaker:file.name},40);
      }
      return best.map(entry=>entry.item);
    };
    const options: Item[] = slash ? commands() : key.startsWith("$") ?
      (skills.loading?[]:skills()??[]).map(skill=>({
        id:skill.name,detail:skill.description||"Skill",run:()=>replace("$"+skill.name+" "),
      })) : threads ?
      Object.values(st.sessions).filter(s=>s.id!==sessionId && s.view==="chat" && !s.archived)
        .sort((a,b)=>b.lastActivity-a.lastActivity)
        .map(s=>({id:s.id,label:s.title,detail:"Thread · "+machineName(s.id),run:()=>replace(threadLink(s.id)+" ")}))
      : dir === false || files.loading ? [] :
      suggestions().map(f => ({
        id: f.name, detail: f.directory ? "Folder  →" : "File",
        run: () => {
          const ref = (dir ? dir + "/" : "") + f.name;
          if (f.directory && !/\s/.test(ref)) { const rich = !!richReplace; replace("@" + ref + "/"); if (!rich) update(); }
          else replace("@" + (/\s/.test(ref) ? JSON.stringify(ref) : ref) + " ");
        },
      }));
    if(dir!==false)return options;
    return options.map(item => ({item, score: !query ? 0 : scoreQueryMatch({
      query, value: normalizeSearchText(item.label??item.id), exactBase: 0, prefixBase: 2, boundaryBase: 4,
      includesBase: 6, fuzzyBase: 100, boundaryMarkers: ["-", "_", "."],
    }) ?? (slash && normalizeSearchText(item.detail).includes(query) ? 20 : Infinity)}))
      .filter(x => Number.isFinite(x.score)).sort((a,b) => a.score - b.score).slice(0, 40).map(x => x.item);
  });
  const selected = createMemo(() => resolveComposerMenuActiveItemId({
    items: items(), highlightedItemId: highlight()?.id ?? null,
    currentSearchKey: trigger()?.key ?? null, highlightedSearchKey: highlight()?.key ?? null,
  }));
  const choose = (item: Item) => {
    if (trigger()?.key.startsWith("/")) replace("");
    item.run();
  };
  let menu: HTMLDivElement | undefined;
  createEffect(() => {
    if (!trigger()) return;
    const outside = (e: PointerEvent) => { if (!menu?.contains(e.target as Node)) close(); };
    document.addEventListener("pointerdown", outside, true);
    onCleanup(() => document.removeEventListener("pointerdown", outside, true));
  });
  const handle = (e: KeyboardEvent, newline: boolean, rich = false) => {
    if (e.isComposing || e.keyCode === 229) return false;
    const ta = input();
    const t = trigger();
    if (rich && !richReplace) return false;
    if (!rich && t && (ta.selectionStart !== t.end || ta.selectionEnd !== t.end || ta.value.slice(t.start,t.end) !== t.key)) close();
    const options = items();
    if (trigger() && e.key === "Escape") { close(); return true; }
    if (options.length && !e.shiftKey && !e.ctrlKey && !e.metaKey && !e.altKey) {
      const index = options.findIndex(item => item.id === selected());
      if (e.key === "ArrowDown" || e.key === "ArrowUp") {
        const next = options[(index + (e.key === "ArrowDown" ? 1 : -1) + options.length) % options.length];
        setHighlight({key: trigger()!.key, id: next.id});
        menu?.querySelector('[aria-selected=true]')?.scrollIntoView({block:"nearest"});
        return true;
      }
      if (e.key === "Enter" || e.key === "Tab") { choose(options[index]); return true; }
    }
    if (["ArrowLeft","ArrowRight","Home","End","Enter","Tab"].includes(e.key)) close();
    if (rich || e.altKey || e.ctrlKey || e.metaKey) return false;
    const {value, selectionStart: start, selectionEnd: end} = ta;
    const edit = e.key === "Tab" ? (e.shiftKey ? listOutdentForTab : listIndentForTab)(value,start,end) :
      e.key === "Enter" && newline && start === end ? listContinuationForEnter(value,start) : null;
    if (!edit) return false;
    ta.setRangeText(edit.replacement,edit.start,edit.end);
    ta.setSelectionRange(edit.cursorAfter,edit.cursorAfter);
    changed();
    return true;
  };
  const Menu = () => <Show when={items().length}>
    <div class="prompt-menu" ref={menu} role="listbox" aria-label="Message suggestions" data-escape="self">
      <For each={items()}>{item =>
        <button role="option" aria-selected={selected() === item.id} tabIndex={-1}
          onMouseDown={e => e.preventDefault()} onClick={() => choose(item)}>
          <strong>{trigger()?.key.startsWith("/") ? "/" : trigger()?.key.startsWith("$") ? "$" : ""}{item.label??item.id}</strong><span>{item.detail}</span>
        </button>}
      </For>
    </div>
  </Show>;
  return {Menu, handle, update, formatted, close};
}
