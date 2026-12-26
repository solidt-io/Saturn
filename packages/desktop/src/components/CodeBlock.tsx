import {HtmlPreview} from "./HtmlPreview.tsx";
import {extractFenceTitle} from "../t3/fenceTitle.ts";
import {confirmSheet} from "../ui/Confirm.tsx";
import {attempt,callOn,machineOf,st,setSt} from "../state.ts";
import {attach} from "../editors.ts";
import {ownerOf} from "../workspaceStore.ts";
import { For,Show,createEffect, createSignal, onCleanup } from "solid-js";
import { classHighlighter, highlightTree } from "@lezer/highlight";
import { LanguageDescription } from "@codemirror/language";
import { languages } from "@codemirror/language-data";
import { CopyText } from "./Markdown.tsx";

export function CodeBlock(p: {firstLine?:number; openLine?:(line:number)=>void; lang?: string; text: string; meta?:string; incomplete?:boolean; session?:string}) {
  const title=()=>extractFenceTitle(p.meta);
  const [starting,setStarting]=createSignal(false);
  const runnable=()=>{
    const id=p.session;
    if(!id || p.incomplete || !/^(bash|sh|zsh|fish|shell)$/i.test(p.lang??""))return false;
    const session=st.sessions[id];
    return !!session && !session.archived && session.access!=="readonly" && st.chats[id]?.busy===false &&
      !!p.text.trim() && !p.text.trim().endsWith("\\") && !/[\p{Cc}\p{Cf}]/u.test(p.text);
  };
  async function run(){
    const id=p.session;
    if(!id || !runnable() || starting())return;
    const command=p.text;
    const cwd=st.sessions[id].cwd;
    const root=ownerOf(id)??id;
    const machine=machineOf(id);
    if(!await confirmSheet({title:"Run in a new terminal?",body:cwd+"\n\n"+command,ok:"Run in terminal",danger:true}))return;
    if(!runnable() || st.active!==root || p.session!==id || command!==p.text || cwd!==st.sessions[id].cwd)return;
    setStarting(true);
    try {
      const shell=await attempt(callOn(machine,"sessions.shellHere",{id}));
      if(!shell)return;
      setSt("sessions",shell.id,shell);
      if(st.active===root)attach(root,shell.id,"rows");
      await attempt(callOn(machine,"pty.input",{id:shell.id,data:command+"\r"}));
    } finally {setStarting(false);}
  }
  const [previewing,setPreviewing]=createSignal(false);
  const [wrap, setWrap] = createSignal(false);
  let code!: HTMLElement;
  createEffect(() => {
    const source = p.text;
    const name = p.lang?.split(/\s/)[0];
    code.textContent = source;
    if (!name || source.length > 100_000) return;
    const description = LanguageDescription.matchLanguageName(languages, name);
    if (!description) return;
    let disposed = false;
    onCleanup(() => { disposed = true; });
    void description.load().then(({language}) => {
      if (disposed) return;
      const out = document.createDocumentFragment();
      let pos = 0;
      highlightTree(language.parser.parse(source), classHighlighter, (from, to, classes) => {
        if (from > pos) out.append(source.slice(pos, from));
        const el = document.createElement("span");
        el.className = classes;
        el.textContent = source.slice(from, to);
        out.append(el);
        pos = to;
      });
      out.append(source.slice(pos));
      code.replaceChildren(out);
    }).catch(() => { /* Keep the original text if a grammar cannot load. */ });
  });
  return <div class="code-frame">
    <div class="code-head"><span>{p.lang || "Code"}</span><Show when={title()}>{name=><span class="fence-title" title={name()}>{name()}</span>}</Show>
      <span class="grow" />
      <Show when={p.lang?.toLowerCase()==="html" && !p.incomplete}><button class="linkish" onClick={()=>setPreviewing(true)}>Preview</button></Show>
      <Show when={previewing()}><HtmlPreview text={p.text} close={()=>setPreviewing(false)}/></Show>
      <Show when={runnable()}><button class="linkish" disabled={starting()} onClick={run}>Run in terminal</button></Show>
      <Show when={!p.firstLine}><button class="linkish" aria-pressed={wrap()} onClick={() => setWrap(!wrap())}>{wrap() ? "Unwrap" : "Wrap"}</button></Show>
      <CopyText text={p.text} label="Copy code" />
    </div>
    <pre class="md-code" classList={{wrapped:wrap()}} data-lang={p.lang || undefined}>
      <Show when={p.firstLine}>{first=><span class="file-lines">
        <For each={p.text.split("\n").map((_,i)=>i+first())}>{line=>
          <button aria-label={"Open line "+line} onClick={()=>p.openLine?.(line)}>{line}</button>
        }</For>
      </span>}</Show><code ref={code} /></pre>
  </div>;
}
