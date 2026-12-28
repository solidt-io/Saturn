import {createMemo,Show} from "solid-js";
import {LanguageDescription} from "@codemirror/language";
import {languages} from "@codemirror/language-data";
import type {ChatItem} from "@saturn/protocol";
import {readExcerpt} from "../t3/fileRead.ts";
import {projectLink} from "../t3/filePosition.ts";
import {st} from "../state.ts";
import {revealSource} from "../editors.ts";
import {CopyText} from "./Markdown.tsx";
import {CodeBlock} from "./CodeBlock.tsx";

export function ToolOutput(p:{item:Extract<ChatItem,{kind:"tool"}>;session:string}){
  const read=createMemo(()=>{
    const item=p.item;
    const cwd=st.sessions[p.session]?.cwd;
    if(!cwd || !item.output || item.status!=="done" || !/^read(_file)?$/i.test(item.name))return;
    const path=projectLink(item.summary,cwd)?.path;
    const excerpt=readExcerpt(item.detail,item.output);
    if(!path || !excerpt)return;
    return {...excerpt,path,lang:LanguageDescription.matchFilename(languages,path)?.name};
  });
  const raw=()=> <>
    <Show when={p.item.detail && p.item.detail!==p.item.summary}>
      <pre class="chat-pre">{p.item.detail}</pre>
    </Show>
    <Show when={p.item.output}>
      <div class="tool-raw"><CopyText text={p.item.output!} label="Copy tool output"/>
        <pre class="chat-pre chat-out">{p.item.output}</pre>
      </div>
    </Show>
  </>;
  return <Show when={read()} fallback={raw()}>{r=>
    <div class="file-read">
      <button class="linkish" onClick={()=>revealSource(p.session,{path:r().path,line:r().first})}>{r().path} · {r().first}–{r().first+r().lines.length-1}</button>
      <CodeBlock lang={r().lang} text={r().lines.join("\n")} firstLine={r().first}
        openLine={line=>revealSource(p.session,{path:r().path,line})}/>
      <details><summary>Raw tool data</summary>{raw()}</details>
    </div>
  }</Show>;
}
