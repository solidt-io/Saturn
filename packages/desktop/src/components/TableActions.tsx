// Adapted from T3 Code MarkdownTable.tsx (MIT, LICENSE-T3).
import {createSignal,onCleanup} from "solid-js";
import {chatMarkdownClipboardPayload,serializeTableElementForChat,serializeTableElementToCsv,
  serializeTableElementToHtml,serializeTableElementToMarkdown} from "../t3/markdownClipboard.ts";
import {showMenu} from "../ui/Menu.tsx";
import {toast} from "../state.ts";
import {Icon} from "../ui/Icon.tsx";

export function copyMarkdownSelection(e:ClipboardEvent & {currentTarget:HTMLElement}){
  const selection=window.getSelection();
  if(!selection || selection.isCollapsed || !e.clipboardData ||
    !e.currentTarget.contains(selection.anchorNode) || !e.currentTarget.contains(selection.focusNode))return;
  const payload=chatMarkdownClipboardPayload(selection);
  if(!payload?.text)return;
  e.clipboardData.setData("text/plain",payload.text);
  if(payload.html)e.clipboardData.setData("text/html",payload.html);
  e.preventDefault();
}

const serializers={
  Markdown:serializeTableElementToMarkdown,
  HTML:serializeTableElementToHtml,
  CSV:serializeTableElementToCsv,
};
export function TableActions(){
  const [copied,setCopied]=createSignal(false);
  let timer:ReturnType<typeof setTimeout>;
  onCleanup(()=>clearTimeout(timer));
  const open=(el:HTMLElement)=>{
    const table=el.parentElement!.querySelector("table")!;
    const canWrite=typeof ClipboardItem!=="undefined" && typeof navigator.clipboard?.write==="function";
    async function copy(format:keyof typeof serializers|"Chat"|"PNG"){
      try{
        if(format==="PNG"){
          const image=import("../t3/tablePng.ts").then(m=>m.renderTablePng(table));
          await navigator.clipboard.write([new ClipboardItem({"image/png":image})]);
        }else{
          const {text,html}=format==="Chat"?serializeTableElementForChat(table):{text:serializers[format](table),html:""};
          if(window.saturnHost)await window.saturnHost.clipboardWrite(text);
          else if(canWrite && (html || format==="HTML")){
            await navigator.clipboard.write([new ClipboardItem({
              "text/plain":new Blob([text],{type:"text/plain"}),
              "text/html":new Blob([html||text],{type:"text/html"}),
            })]);
          }else await navigator.clipboard.writeText(text);
        }
        setCopied(true);
        clearTimeout(timer);
        timer=setTimeout(()=>setCopied(false),1400);
      }catch{toast("Could not copy table","error");}
    }
    const items=(["Chat","Markdown","CSV","HTML","PNG"] as const).filter(f=>f!=="PNG"||canWrite);
    showMenu(el,items.map(label=>({label,run:()=>void copy(label)})),"Copy table");
  };
  return <button class="table-copy icon-btn" title="Copy table" aria-label="Copy table" onClick={e=>open(e.currentTarget)}>
    <Icon name={copied()?"check":"copy"} size={14}/>
  </button>;
}
