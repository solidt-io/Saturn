import { For, Show, createSignal } from "solid-js";
import { SIDEBAR_ROW_LINES, type SidebarRowLine } from "../t3/sidebarRowLayout.ts";
import {
  resolveSidebarRowLayout, storedSidebarRowLayout, moveSidebarRowToken, insertSidebarRowSpacer,
  sidebarRowItemForms, setSidebarRowTokenForm, SIDEBAR_ROW_ITEMS, type SidebarRowLayout,
} from "../t3/threadRowLayout.ts";

const key = "saturn.threadRows";
export const detailed = resolveSidebarRowLayout({
  top:["projectIcon","projectName","spacer","time"],middle:["title"],
  bottom:["environment:compact","branch:wide","spacer","issues","pullRequest","terminals","subagents","agents"],
  hidden:[],
});
const compact = resolveSidebarRowLayout({
  top:["environment:compact","title","spacer","time"],
  hidden:["projectIcon","projectName","branch","agents","issues","pullRequest","terminals","subagents"],
});
function read() {
  try {
    const raw=localStorage.getItem(key);
    return raw ? resolveSidebarRowLayout(JSON.parse(raw)) : detailed;
  } catch {return detailed;}
}
export const [rowLayout, update] = createSignal(read());
function save(layout:SidebarRowLayout) {
  update(layout);
  try {localStorage.setItem(key,JSON.stringify(storedSidebarRowLayout(layout)));} catch {}
}
export const [flatThreads,setFlat] = createSignal(localStorage.getItem("saturn.flatThreads")==="true");
export function toggleFlat() {
  localStorage.setItem("saturn.flatThreads",String(setFlat(v=>!v)));
}
export function RowEditor() {
  const name=(id:string)=>SIDEBAR_ROW_ITEMS.find(item=>item.id===id)?.label;
  const move=(token:string,line:SidebarRowLine,index:number)=>save(moveSidebarRowToken(rowLayout(),token,line,index));
  const mime="application/x-saturn-row-item";
  return <section class="row-editor">
    <h2 class="label">Sidebar threads</h2>
    <div class="row-presets">
      <button class="btn" onClick={()=>save(detailed)}>Detailed</button>
      <button class="btn" onClick={()=>save(compact)}>Compact</button>
      <button class="btn" onClick={()=>save(resolveSidebarRowLayout({}))}>Standard</button>
      <button class="btn" aria-pressed={flatThreads()} onClick={toggleFlat}>{flatThreads()?"Group by project":"All threads together"}</button>
    </div>
    <p class="muted small">Drag fields between lines. Click a field to change its format. Arrow keys move the focused field.</p>
    <For each={SIDEBAR_ROW_LINES}>{(line,i)=>
      <div class="row-band" onDragOver={e=>e.preventDefault()} onDrop={e=>{
        e.preventDefault();
        const key=e.dataTransfer?.getData(mime);
        if(key) move(key,line,rowLayout()[line].length);
      }}>
        <span>{line}</span>
        <div class="row-fields">
        <For each={rowLayout()[line]}>{t=>{
          const forms=sidebarRowItemForms(t.id);
          const index=()=>rowLayout()[line].indexOf(t);
          return <button type="button" class="chip" draggable data-field={t.key}
            onDragStart={e=>e.dataTransfer?.setData(mime,t.key)}
            onDrop={e=>{
              e.preventDefault();e.stopPropagation();
              const key=e.dataTransfer?.getData(mime);
              if(key && key!==t.key)move(key,line,index());
            }}
            onKeyDown={e=>{
              const direction=["ArrowLeft","ArrowUp","ArrowRight","ArrowDown"].indexOf(e.key);
              if(direction<0)return;
              e.preventDefault();
              const step=direction<2?-1:1;
              const dest=direction%2?SIDEBAR_ROW_LINES[i()+step]:line;
              if(!dest)return;
              move(t.key,dest,dest===line?index()+step:rowLayout()[dest].length);
              document.querySelector<HTMLElement>('.row-editor [data-field="'+t.key+'"]')?.focus();
            }}
            onClick={()=>{
              if(t.id==="spacer")move(t.key,"hidden",0);
              else if(forms.length && t.form)save(setSidebarRowTokenForm(rowLayout(),t.key,forms[(forms.indexOf(t.form)+1)%forms.length]));
            }}>{name(t.id)}{t.form?" · "+t.form:t.id==="spacer"?" ×":""}</button>;
        }}</For>
        <Show when={line!=="hidden"}><button aria-label={"Add spacer to "+line} onClick={()=>{
          if(line!=="hidden")save(insertSidebarRowSpacer(rowLayout(),line,rowLayout()[line].length).layout);
        }}>＋</button></Show>
        </div>
      </div>}
    </For>
  </section>;
}
