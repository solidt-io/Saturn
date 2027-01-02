import {For,createResource,Show} from "solid-js";
import {configure,editorOptions as opts,defaultMacros} from "../editorOptions.ts";
import {call} from "../state.ts";
import {keyboard,setVimMode} from "../vimMode.ts";
export function EditorSettings(){
  const [tools,{refetch}]=createResource(()=>call("editor.tools",{}));
  return <>
    <h2>Editor</h2>
    <div class="group">
      <label class="form-row">Vim keys<input type="checkbox" checked={keyboard()} onChange={e=>setVimMode(e.currentTarget.checked)}/></label>
      <label class="form-row">Relative line numbers<input type="checkbox" checked={opts().relative} onChange={e=>configure({relative:e.currentTarget.checked})}/></label>
      <label class="form-row">Wrap long lines<input type="checkbox" checked={opts().wrap} onChange={e=>configure({wrap:e.currentTarget.checked})}/></label>
      <label class="form-row">Tab width<select value={opts().tabSize} onChange={e=>configure({tabSize:Number(e.currentTarget.value)})}><option>2</option><option>4</option><option>8</option></select></label>
    </div>
    <h3>Text macros</h3>
    <p class="hint">Type the trigger in insert mode. Use | for the cursor and separate file extensions with spaces.</p>
    <For each={opts().macros}>{(m,i)=><div class="group">
      <form class="form-row" onSubmit={e=>{
        e.preventDefault();
        const fields=new FormData(e.currentTarget);
        configure({macros:opts().macros.map((old,j)=>j===i()?{trigger:String(fields.get("trigger")),extensions:String(fields.get("extensions")),body:String(fields.get("body"))}:old)});
      }}>
        <div class="grow">
          <input required name="extensions" aria-label="File extensions" value={m.extensions}/>
          <input required name="trigger" aria-label="Trigger" value={m.trigger}/>
          <textarea required name="body" aria-label="Expansion" value={m.body}/>
        </div>
        <button class="btn">Save</button>
        <button type="button" class="btn" onClick={()=>configure({macros:opts().macros.filter(x=>x!==m)})}>Remove</button>
      </form>
    </div>}</For>
    <button class="btn" onClick={()=>configure({macros:[...opts().macros,{extensions:"md",trigger:"",body:""}]})}>Add macro</button>
    <button class="btn" onClick={()=>configure({macros:defaultMacros})}>Restore defaults</button>
    <h3>Language servers and linters</h3>
    <button class="btn" onClick={()=>refetch()}>Check again</button>
    <Show when={!tools.error} fallback={<p>Could not check the tools on this machine.</p>}>
      <For each={tools()}>{t=><div class="form-row"><strong>{t.name}</strong><code>{t.path || "Not on PATH"}</code></div>}</For>
    </Show>
  </>;
}
