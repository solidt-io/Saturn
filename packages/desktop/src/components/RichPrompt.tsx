import {CODE_BLOCK_LANGUAGES, codeLanguageEntry, languageOfInfoString, withInfoStringLanguage} from "../t3/composerCodeLanguages.ts";
import { ComposerBoldExtension, ComposerItalicExtension, ComposerStrikeExtension } from "../t3/richMarks.ts";
import { COMPOSER_UNDO_GROUP_DELAY, groupUndoByChangeKind, type ComposerChangeKind } from "../t3/undoGrouping.ts";
import { TaskItem, TaskList } from "@tiptap/extension-list";
import { Editor, Extension } from "@tiptap/core";
import StarterKit from "@tiptap/starter-kit";
import { Markdown } from "@tiptap/markdown";
import { For, Show, createEffect, createSignal, onCleanup, onMount } from "solid-js";

// The editor and the source view share a Markdown draft. Switching views alone
// must never normalize the original prompt or trigger a send.
export default function RichPrompt(p: {
  document?: boolean;
  menu?: ReturnType<typeof import("./PromptMenu.tsx").promptMenu>;
  value: string; label: string; change: (value: string) => void;
  recall?: (e:KeyboardEvent)=>boolean;
  send: () => void; files: (list: FileList, insert: (text:string) => void) => void;
}) {
  let host!: HTMLDivElement;
  let editor: Editor | undefined;
  const [revision, tick] = createSignal(0);
  const [locked,setLocked] = createSignal(false);
  let serialized = p.value;
  let previous: ComposerChangeKind | null = null;
  const tools = [
    ["Bold","bold"], ["Italic","italic"], ["Strike","strike"], ["Inline code","code"],
    ["Heading","heading"], ["Bullet list","bulletList"], ["Numbered list","orderedList"],
    ["Checklist","taskList"], ["Quote","blockquote"], ["Code block","codeBlock"], ["Undo","undo"], ["Redo","redo"],
  ];
  const run = (name:string) => {
    if (!editor || locked()) return;
    const c = editor.chain().focus();
    switch(name) {
      case "bold": return c.toggleBold().run();
      case "italic": return c.toggleItalic().run();
      case "strike": return c.toggleStrike().run();
      case "code": return c.toggleCode().run();
      case "heading": return c.toggleHeading({level:2}).run();
      case "bulletList": return c.toggleBulletList().run();
      case "orderedList": return c.toggleOrderedList().run();
      case "taskList": return c.toggleTaskList().run();
      case "blockquote": return c.toggleBlockquote().run();
      case "codeBlock": return c.toggleCodeBlock().run();
      case "undo": return c.undo().run();
      case "redo": return c.redo().run();
    }
  };
  function suggestions(ed: Editor) {
    if (!p.menu) return;
    const { $from, empty } = ed.state.selection;
    const parent = $from.parent;
    if (!empty || ed.isActive("codeBlock") || ed.isActive("code") ||
        /\S/.test(parent.textContent.charAt($from.parentOffset))) return p.menu.close();
    const prefix = ($from.start() === 1 ? "" : "… ") + parent.textBetween(0,$from.parentOffset);
    p.menu.formatted(prefix, (length,value) => {
      if (ed.isDestroyed || ed.state.selection.from !== $from.pos) return;
      ed.view.dispatch(ed.state.tr.insertText(value,$from.pos-length,$from.pos));
      ed.view.focus();
    });
  }
  onMount(() => {
    editor = new Editor({
      element:host, extensions:[Extension.create({name:"draftUndo",dispatchTransaction({transaction,next}) {
        previous=groupUndoByChangeKind(transaction,previous);
        next(transaction);
      }}), StarterKit.configure({bold:false,italic:false,strike:false,undoRedo:{newGroupDelay:COMPOSER_UNDO_GROUP_DELAY},link:{openOnClick:false,autolink:false}}), ComposerBoldExtension, ComposerItalicExtension, ComposerStrikeExtension, TaskList, TaskItem, Markdown],
      content: p.value, contentType:"markdown", autofocus:false,
      editorProps:{
        attributes:{role:"textbox","aria-label":p.label,"aria-multiline":"true",class:"formatted-draft"},
        handleKeyDown: (view,e) => {
          if (p.menu?.handle(e,false,true)) { e.preventDefault(); return true; }
          const selection=view.state.selection;
          if(selection.empty && selection.to===view.state.doc.content.size-1 && p.recall?.(e))return true;
          if (e.isComposing || e.keyCode===229 || e.shiftKey || e.key !== "Enter" || !(e.ctrlKey || e.metaKey)) return false;
          e.preventDefault(); p.send(); return true;
        },
        handlePaste: (view,e) => {
          if (!e.clipboardData?.files.length) return false;
          p.files(e.clipboardData.files, text => view.dispatch(view.state.tr.insertText(text))); return true;
        }
      },
      onTransaction:()=>tick(n=>n+1),
      onUpdate:({editor})=>{ serialized = editor.isEmpty ? "" : editor.getMarkdown(); p.change(serialized); suggestions(editor); },
      onSelectionUpdate:({transaction})=>{ if (!transaction.docChanged) p.menu?.close(); },
    });
    if (p.document && editor.getMarkdown().trimEnd() !== p.value.trimEnd()) {
      setLocked(true);
      editor.setEditable(false);
      host.before(Object.assign(document.createElement("p"),{textContent:"This file uses Markdown that would change in rich mode. Use Source to edit it."}));
    }
    if (!locked()) editor.commands.focus("end");
    createEffect(()=>{
      if (!editor || p.value === serialized) return;
      serialized=p.value;
      editor.commands.setContent(serialized,{contentType:"markdown",emitUpdate:false});
      editor.commands.setTextSelection(editor.state.doc.content.size - 1);
    });
  });
  onCleanup(()=>{p.menu?.close(); editor?.destroy();});
  const active = (name:string) => { revision(); return !!editor?.isActive(name); };
  const info=()=>{ revision(); return String(editor?.getAttributes("codeBlock").language??""); };
  const language=()=>languageOfInfoString(info());
  const selected=()=>codeLanguageEntry(language())?.id??language();
  return <div class="rich-prompt">
    <div role="toolbar" aria-label="Formatting">
      <For each={tools}>{([label,key])=><button type="button" aria-label={label} title={label}
        aria-pressed={active(key)} onMouseDown={e=>e.preventDefault()} disabled={locked()} onClick={()=>run(key)}>
        {({bold:"𝐁",italic:"𝐼",strike:"S̶",code:"‹›",heading:"H₂",bulletList:"• ≡",orderedList:"1.",taskList:"☑",blockquote:"❞",codeBlock:"{ }",undo:"↶",redo:"↷"} as Record<string,string>)[key]}
      </button>}</For>
      <Show when={active("codeBlock")}>
        <select aria-label="Code block language" value={selected()} onChange={e=>{
          const language=withInfoStringLanguage(info(),e.currentTarget.value);
          editor?.chain().focus().updateAttributes("codeBlock",{language:language||null}).run();
        }}>
          <Show when={!codeLanguageEntry(language())}><option value={language()}>{language()}</option></Show>
          <For each={CODE_BLOCK_LANGUAGES}>{item=><option value={item.id}>{item.label}</option>}</For>
        </select>
      </Show>
    </div>
    <div ref={host} />
    <div class="muted small">{p.document ? "Ctrl+S to save" : "Enter for a new line · Ctrl+Enter to send"}</div>
  </div>;
}
