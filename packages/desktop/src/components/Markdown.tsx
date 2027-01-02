import {lazy} from "solid-js";
import {TableActions,copyMarkdownSelection} from "./TableActions.tsx";
const MermaidDiagram=lazy(()=>import("./MermaidDiagram.tsx"));
import { CodeBlock } from "./CodeBlock.tsx";
import katex from "katex";
import "katex/dist/katex.min.css";
import { Show, createContext, useContext } from "solid-js";
import type { JSX } from "solid-js";
import { createMemo, createSignal, For, onCleanup } from "solid-js";
import { blocks, spans } from "@saturn/protocol/markdown";
import type { Block, Span } from "@saturn/protocol/markdown";
import { Icon } from "../ui/Icon.tsx";
import {revealSource} from "../editors.ts";
import {projectLink} from "../t3/filePosition.ts";
import {showMenu} from "../ui/Menu.tsx";
import {enterThread,leaveThread} from "../threadIntent.ts";
import {copyThread} from "../threadLinks.ts";
import {setReferenceDrag} from "../t3/referenceDrag.ts";
import { toast,st,openInEditor,openSession } from "../state.ts";
import { openLink } from "../browser.ts";
import { FileImage } from "./Images.tsx";
import type { FileSource } from "./Images.tsx";

const Source = createContext<FileSource>();

function Picture(p: { path: string; alt: string }) {
  const from = useContext(Source);
  return (
    <Show when={from} fallback={<span class="md-noimg" title={p.path}>{p.alt || p.path}</span>}>
      <FileImage from={from!} path={p.path} alt={p.alt} />
    </Show>
  );
}

function math(source: string): JSX.Element {
  const displayMode = source.startsWith("$$") || source.startsWith("\\[");
  const width = source.startsWith("$") && !displayMode ? 1 : 2;
  const node = document.createElement("span");
  try {
    katex.render(source.slice(width, -width), node, {
      displayMode,
      trust: false,
      maxSize: 20,
      maxExpand: 1000,
    });
    node.dataset.markdownMath=displayMode?"display":"inline";
    node.dataset.markdownCopy=source;
    return node;
  } catch {
    return source;
  }
}

function threadLink(url:string,label?:JSX.Element){
  let id:string;
  try{id=decodeURIComponent(url.slice("saturn://thread/".length));}catch{return label??url;}
  const session=()=>st.sessions[id];
  return <Show when={session()?.view==="chat" && !session()?.archived} fallback={label??url}>
    <button class="md-thread-link ref-chip ref-chat" title={session()?.title} ref={el=>onCleanup(()=>leaveThread(el))}
      draggable
      onDragStart={e => setReferenceDrag(e.dataTransfer, { kind: "chat", label: session()?.title ?? id, value: id })}
      onPointerEnter={e=>enterThread(id,e.currentTarget)} onPointerLeave={e=>leaveThread(e.currentTarget)}
      onClick={()=>{leaveThread();openSession(id);}}
      onContextMenu={e=>showMenu(e,[{label:"Open thread",run:()=>openSession(id)},{label:"Copy thread",run:()=>void copyThread(id)}],session().title)}>
      <Icon name="branch" size={12}/>{label??session()?.title}
    </button>
  </Show>;
}

function span(s: Span): JSX.Element {
  switch (s.t) {
    case "math":
      return math(s.text);
    case "text":
      if(!s.text.includes("saturn://thread/"))return s.text;
      return s.text.split(/(saturn:\/\/thread\/[\w%~-]+)/g).map((part,i)=>i%2?threadLink(part):part);
    case "code":
      return <code>{s.text}</code>;
    case "strong":
      return <strong>{s.kids.map(span)}</strong>;
    case "em":
      return <em>{s.kids.map(span)}</em>;
    case "link": {
      if(s.href.startsWith("saturn://thread/"))return threadLink(s.href,s.kids.map(span));
      const id=useContext(Source)?.session;
      const cwd=id && st.sessions[id]?.cwd;
      const file=cwd && projectLink(s.href,cwd);
      if(id && file) {
        const open=()=>revealSource(id,file);
        const copy=(text:string)=>void navigator.clipboard.writeText(text).catch(()=>toast("Copy failed","error"));
        return <a class="md-file ref-chip ref-file" role="link" tabindex="0" title={s.href}
          draggable
          onDragStart={e => setReferenceDrag(e.dataTransfer, { kind: "file", label: file.path, value: file.line ? `${file.path}:${file.line}` : file.path })}
          onClick={open}
          onKeyDown={e=>{if(e.key==="Enter"){e.preventDefault();open();}}}
          onContextMenu={e=>showMenu(e,[
            {label:"Open in Saturn",run:open},
            {label:"Open in external editor",run:()=>void openInEditor(id,file.path,file.line??null)},
            {label:"Copy path",run:()=>copy(file.absolute)},
            {label:"Copy relative path",run:()=>copy(file.path)}
          ],file.path)}>{s.kids.map(span)}</a>;
      }
      if(!/^https?:/i.test(s.href)) return <span title={s.href}>{s.kids.map(span)}</span>;
      return (
        <a
          href={s.href}
          onClick={(e) => {
            e.preventDefault();
            if (/^https?:/.test(s.href)) openLink(s.href);
          }}
          title={s.href}
        >
          {s.kids.map(span)}
        </a>
      );
    }
    case "image":
      return <Picture path={s.path} alt={s.alt} />;
  }
}

export function inline(text: string): JSX.Element[] {
  return spans(text).map(span);
}

function lines(text: string): JSX.Element[] {
  return text.split("\n").flatMap((l, i) => (i ? [<br />, ...inline(l)] : inline(l)));
}

export function CopyText(p: { text: string; label: string }) {
  const [copied, setCopied] = createSignal(false);
  let timer: ReturnType<typeof setTimeout>;
  onCleanup(() => clearTimeout(timer));
  const copy = async () => {
    try {
      if (window.saturnHost) await window.saturnHost.clipboardWrite(p.text);
      else await navigator.clipboard.writeText(p.text);
      setCopied(true);
      clearTimeout(timer);
      timer = setTimeout(() => setCopied(false), 1600);
    } catch { toast("Could not copy to the clipboard", "error"); }
  };
  return <button class="icon-btn copy-text" title={copied() ? "Copied" : p.label} aria-label={p.label} onClick={copy}>
    <Icon name={copied() ? "check" : "copy"} size={14} />
  </button>;
}

function block(b: Block): JSX.Element {
  const source=useContext(Source);
  switch (b.t) {
    case "details":
      return <details data-markdown-details="" data-markdown-details-open={String(b.open)} open={b.open}
        onToggle={e=>e.currentTarget.dataset.markdownDetailsOpen=String(e.currentTarget.open)}>
        <summary data-markdown-details-summary="">{inline(b.title)}</summary>
        <div><div data-markdown-details-content="">{b.children.map(block)}</div></div>
      </details>;
    case "math":
      return math(b.text);
    case "code":
      if(b.lang.toLowerCase()==="mermaid")return <MermaidDiagram source={b.text}/>;
      return <CodeBlock session={source?.session} meta={b.meta} incomplete={b.incomplete} lang={b.lang} text={b.text} />;
    case "h":
      return <div class={`md-h md-h${Math.min(b.level, 4)}`}>{inline(b.text)}</div>;
    case "hr":
      return <hr />;
    case "list": {
      const items = b.items.map((it) => <li>{inline(it)}</li>);
      return b.ordered ? <ol>{items}</ol> : <ul>{items}</ul>;
    }
    case "quote":
      return <blockquote>{lines(b.text)}</blockquote>;
    case "table":
      return (
        <div class="md-table-wrap"><TableActions/>
        <div class="md-table">
          <table>
            <thead>
              <tr>{b.head.map((c) => <th>{inline(c)}</th>)}</tr>
            </thead>
            <tbody>
              {b.rows.map((r) => (
                <tr>{r.map((c) => <td>{inline(c)}</td>)}</tr>
              ))}
            </tbody>
          </table>
        </div></div>
      );
    case "p":
      return <p>{lines(b.text)}</p>;
  }
}

/** `from` is the message the text stands in; without it image files show as their names. */
export function Markdown(p: { text: string; from?: FileSource }) {
  // Keep completed blocks mounted during streaming, including their selections and scroll positions.
  const parsed = createMemo<Block[]>((previous) => blocks(p.text).map((next, index) => {
    const old = previous[index];
    if (!old || old.t !== next.t) return next;
    if (next.t === "p" && old.t === "p") return next.text === old.text ? old : next;
    return JSON.stringify(old) === JSON.stringify(next) ? old : next;
  }), []);
  return (
    <Source.Provider value={p.from}>
      <div class="md" onCopy={copyMarkdownSelection}><For each={parsed()}>{block}</For></div>
    </Source.Provider>
  );
}
