import {lazy} from "solid-js";
const RichPrompt=lazy(()=>import("./RichPrompt.tsx"));
import {Markdown} from "./Markdown.tsx";
import {editorOptions} from "../editorOptions.ts";
import { openReviewSummary } from "./ForgeView.tsx";
import { createLeader, type Command } from "./Leader.tsx";
import { keyboard } from "../vimMode.ts";
import { EditorFiles, EditorPicker, type PickerMode } from "./EditorFiles.tsx";
import { ReviewDiff } from "./ReviewDiff.tsx";
import { Icon } from "../ui/Icon.tsx";
import {
  reviewTarget,
  setReviewTarget,
  type ReviewTarget,
  editorTarget,
  setEditorTarget,
  focusPane,
  newChatTab,
} from "../editors.ts";
import { For, createEffect, createSignal, onCleanup, onMount, Show } from "solid-js";
import { createBuffer, updateMode } from "../codeBuffer.ts";
import { EditorView } from "@codemirror/view";
import { getCM } from "@replit/codemirror-vim";
import { attempt, call, st, setSt, toast } from "../state.ts";
import { setHandoff } from "../snapshots.ts";
import { confirmSheet } from "../ui/Confirm.tsx";

export default function Editor(p: { id: string; visible: boolean; focused: boolean }) {
  let root!: HTMLElement;
  const [review, setReview] = createSignal<ReviewTarget>();
  const [showReview, setShowReview] = createSignal(false);
  const [cursor, setCursor] = createSignal("");
  const [initialQuery, setInitialQuery] = createSignal("");
  const [picker, setPicker] = createSignal<PickerMode>();
  const [focusRequest, setFocusRequest] = createSignal(0);
  let host!: HTMLDivElement;
  let input!: HTMLInputElement;
  let view: EditorView | undefined;
  type Buffer = { view: EditorView; original: string; revision: string; dirty: boolean };
  const buffers = new Map<string, Buffer>();
  const [paths, setPaths] = createSignal<string[]>([]);
  const recentKey = "saturn.editor.last." + p.id;
  const historyKey = "saturn.editor.recent." + p.id;
  function history(): string[] {
    try {
      const data = JSON.parse(localStorage.getItem(historyKey) ?? "[]");
      if (Array.isArray(data)) return data.filter((v): v is string => typeof v === "string");
    } catch {}
    return [];
  }
  let disposed = false;
  createEffect(() => {
    keyboard(); editorOptions();
    for (const b of buffers.values()) updateMode(b.view);
  });
  const [file, setFile] = createSignal("");
  const [modified, setModified] = createSignal(new Set<string>());
  const dirty = () => modified().has(file());
  const [busy, setBusy] = createSignal(false);

  const content = () => view!.state.sliceDoc();
  function checkDirty(path: string) {
    const b = buffers.get(path);
    if (!b) return;
    const changed = b.view.state.sliceDoc() !== b.original;
    if (changed === b.dirty) return;
    b.dirty = changed;
    setModified((prev) => {
      const next = new Set(prev);
      if (changed) next.add(path);
      else next.delete(path);
      return next;
    });
  }
  function location() {
    if (!view) return;
    const pos = view.state.selection.main.head;
    const line = view.state.doc.lineAt(pos);
    setCursor(line.number + ":" + (pos - line.from + 1));
  }
  function select(path: string) {
    setShowReview(false);
    setReport(undefined);
    setRich(false); setReading(false); setPopup(undefined); setComment(null);
    if (view) view.dom.hidden = true;
    view = buffers.get(path)?.view;
    if (view) view.dom.hidden = false;
    setFile(path);
    location();
    input.value = path;
    try {
      if (path) {
        localStorage.setItem(recentKey, path);
        localStorage.setItem(historyKey, JSON.stringify([path, ...history().filter((x) => x !== path)].slice(0, 60)));
      } else localStorage.removeItem(recentKey);
    } catch {}
    view?.requestMeasure();
    if (p.focused) {
      if (view) view.focus();
      else root.querySelector<HTMLElement>(".editor-empty")?.focus();
    }
  }
  async function close(path: string) {
    if (busy()) return;
    if (
      modified().has(path) &&
      !(await confirmSheet({ title: "Discard unsaved changes?", body: path, ok: "Discard", danger: true }))
    )
      return;
    buffers.get(path)?.view.destroy();
    buffers.delete(path);
    setModified((prev) => {
      const next = new Set(prev);
      next.delete(path);
      return next;
    });
    setPaths([...buffers.keys()]);
    if (file() === path) select(paths().at(-1) ?? "");
  }

  async function open() {
    const path = input.value;
    if (!path || busy()) return;
    if (buffers.has(path)) return select(path);
    setBusy(true);
    const result = await attempt(call("editor.read", { sessionId: p.id, path }));
    if (!result || disposed) {
      setBusy(false);
      return;
    }
    const original = result.text;
    const next = createBuffer(
      host,
      path,
      original,
      () => void save(),
      (u) => {
        if (view === u.view && (u.docChanged || u.selectionSet)) location();
        if (u.docChanged) {
          checkDirty(path);
          if (view===u.view) setReport(undefined);
          if (view===u.view && reading()) setMarkdown(content());
        }
        if (view===u.view && (u.selectionSet || u.docChanged)) {
          setPopup(undefined);
          if (!u.state.selection.main.empty && !u.docChanged) requestAnimationFrame(()=>place(false));
        }
      },
    );
    next.scrollDOM.addEventListener("scroll",()=>{if(!comment()) setPopup(undefined);});
    buffers.set(path, { view: next, original, revision: result.revision, dirty: false });
    setPaths([...buffers.keys()]);
    setBusy(false);
    select(path);
  }

  async function save() {
    if (!view || busy() || !dirty()) return;
    setBusy(true);
    const text = content();
    const path = file();
    const b = buffers.get(path)!;
    const result = await attempt(call("editor.save", { sessionId: p.id, path, revision: b.revision, text }));
    if (result && !disposed) {
      b.original = text;
      b.revision = result.revision;
      checkDirty(path);
    }
    setBusy(false);
  }

  const [browse, setBrowse] = createSignal(localStorage.getItem("saturn.editor.tree." + p.id) !== "closed");
  function focusBuffer() {
    if (showReview()) root.querySelector<HTMLElement>(".review-diff")?.focus();
    else if (view) view.focus();
    else root.querySelector<HTMLElement>(".editor-empty")?.focus();
  }
  function tree(visible: boolean) {
    setBrowse(visible);
    localStorage.setItem("saturn.editor.tree." + p.id, visible ? "open" : "closed");
    if (visible) setFocusRequest((n) => n + 1);
    else focusBuffer();
  }
  async function jump(path: string, line?: number, column = 1, endLine?: number) {
    if (busy()) return;
    input.value = path;
    await open();
    if (disposed || !view || file() !== path || !line) return;
    const doc = view.state.doc;
    const row = doc.line(Math.max(1, Math.min(doc.lines, line)));
    const anchor = Math.min(row.to, row.from + Math.max(0, column - 1));
    const head = endLine ? doc.line(Math.min(doc.lines, endLine)).to : anchor;
    view.dispatch({ selection: { anchor, head }, effects: EditorView.scrollIntoView(anchor, { y: "center" }) });
  }
  const [comment, setComment] = createSignal<string | null>(null);
  const [notes,setNotes] = createSignal<{path:string;line:number;text:string}[]>([]);
  const [checking,setChecking]=createSignal(false);
  const [report,setReport]=createSignal<{server:string;issues:{line:number;message:string}[]}>();
  async function checkFile(){
    if(!view || checking()) return;
    const path=file(),text=content();
    setChecking(true);
    const result=await attempt(call("editor.check",{sessionId:p.id,path,text}));
    setChecking(false);
    if (!disposed && view && file()===path && content()===text) setReport(result);
  }
  const [rich,setRich]=createSignal(false);
  const [reading,setReading]=createSignal(false);
  const [markdown,setMarkdown]=createSignal("");
  const isMarkdown=()=>/\.(md|markdown|mdx)$/i.test(file());
  function toggleReading(){
    if (!view || !isMarkdown()) return;
    setRich(false); setMarkdown(content()); setReading(!reading());
    requestAnimationFrame(()=>view?.requestMeasure());
  }
  const [popup,setPopup]=createSignal<{left:string;top:string}>();
  function place(force:boolean) {
    if (!view || (!force && view.state.selection.main.empty) || showReview()) return;
    const rect=view.coordsAtPos(view.state.selection.main.head);
    if (!rect && !force) return;
    const bounds=host.getBoundingClientRect();
    const x=rect?.left ?? bounds.left, y=rect?.bottom ?? bounds.top;
    setPopup({left:Math.max(4,Math.min(x,innerWidth-360))+"px",top:Math.max(4,Math.min(y+6,innerHeight-180))+"px"});
  }
  function beginComment(){
    const snippet=selection();
    if (!snippet) return;
    setComment(snippet); place(true);
  }
  function dismiss(){
    setPopup(undefined);setComment(null);
  }
  function selection() {
    if (!view) return;
    const { from, to } = view.state.selection.main;
    const doc = view.state.doc;
    const start = doc.lineAt(from);
    const snippet = from === to ? start.text : doc.sliceString(from, to);
    if (snippet.length > 50000) return toast("Select a smaller range", "error");
    const location = file() + ":" + start.number + "-" + doc.lineAt(Math.max(from, to - 1)).number;
    return location + (dirty() ? " (unsaved)" : "") + "\n\n```\n" + snippet + "\n```\n\n";
  }
  function ask(text = selection()) {
    if (!text) return;
    dismiss();
    if (st.sessions[p.id]?.view !== "chat") return newChatTab(p.id,text);
    setHandoff({ sid: p.id, files: [], text });
    focusPane("main");
  }

  const leader = createLeader(() => {
    const search: Command[] = [
      { key: "f", label: "Find files", run: () => setPicker("files") },
      {
        key: "g",
        label: "Search in files",
        run: () => {
          setInitialQuery("");
          setPicker("grep");
        },
      },
      { key: ".", label: "Recent files", run: () => setPicker("recent") },
    ];
    const commands: Command[] = [
      { key: "e", label: "Toggle file tree", run: () => tree(!browse()) },
      { key: "s", label: "Search", children: search },
    ];
    if (view) {
      search.push({
        key: "w",
        label: "Word under cursor",
        run: () => {
          const word = view!.state.wordAt(view!.state.selection.main.head);
          setInitialQuery(word ? view!.state.sliceDoc(word.from, word.to) : "");
          setPicker("grep");
        },
      });
      commands.push(
        { key: " ", label: "Switch buffer", run: () => setPicker("buffers") },
        { key: "/", label: "Find line", run: () => setPicker("lines") },
        { key: "w", label: "Save", run: () => void save() },
        { key: "x", label: "Close buffer", run: () => void close(file()) },
      );
      {
        const actions: Command[] = [
          { key: "v", label: "Add to chat", run: () => ask() },
          { key: "c", label: "Comment", run: () => beginComment() },
          { key: "s", label: "Ask in side chat", run: () => newChatTab(p.id, selection() || "") },
        ];
        commands.push({ key: "a", label: "Chat", children: actions });
      }
    }
    if (review())
      commands.push({
        key: "T",
        label: "Code review",
        children: [
          {
            key: "r",
            label: "Show PR diff",
            run: () => {
              setShowReview(true);
              focusBuffer();
            },
          },
          { key: "s", label: "Show summary", run: () => openReviewSummary(review()!.item) },
        ],
      });
    return commands;
  });
  let windowUntil = 0;
  function shortcuts(e: KeyboardEvent) {
    if (e.target instanceof Element && e.target.closest(".rich-prompt") && !(e.ctrlKey && e.key==="s")) return;
    if (e.isComposing || e.altKey || !(e.target instanceof Element) || e.target.closest("dialog,.review-diff")) return;
    const ctrl = e.ctrlKey || e.metaKey;
    const key = e.key.toLowerCase();
    const windowMotion = Date.now() < windowUntil;
    windowUntil = 0;
    if (key==="escape" && popup()) { dismiss(); if (e.target.closest("input")) {e.preventDefault(); view?.focus(); return;} }
    if (e.key==="F8") void checkFile();
    else if (ctrl && e.shiftKey && key==="m" && isMarkdown()) toggleReading();
    else if (ctrl && !e.shiftKey && key === "s") void save();
    else if (ctrl && !e.shiftKey && key === "p") setPicker("files");
    else if (ctrl && key === "b") tree(!browse());
    else if ((ctrl || windowMotion) && key === "h") tree(true);
    else if ((ctrl || windowMotion) && key === "l") focusBuffer();
    else if (ctrl && !e.shiftKey && key === "w" && !e.target.closest("input,textarea")) windowUntil = Date.now() + 1400;
    else {
      if (!e.target.closest("input,textarea") && (!view?.dom.contains(e.target) || !getCM(view)?.state.vim?.insertMode))
        leader.handle(e);
      return;
    }
    leader.close();
    e.preventDefault();
    e.stopPropagation();
  }
  // Run before CodeMirror's Vim keymap can consume window motions.
  onMount(() => root.addEventListener("keydown", shortcuts, true));
  onCleanup(() => root.removeEventListener("keydown", shortcuts, true));

  function warn(e: BeforeUnloadEvent) {
    if (modified().size) {
      e.preventDefault();
      e.returnValue = true;
    }
  }
  onMount(() => window.addEventListener("beforeunload", warn));
  onCleanup(() => {
    disposed = true;
    for (const b of buffers.values()) b.view.destroy();
    window.removeEventListener("beforeunload", warn);
  });
  createEffect(() => {
    const target = reviewTarget();
    if (!target || target.id !== p.id || !p.visible || busy()) return;
    setReviewTarget(undefined);
    setReview(target);
    setShowReview(true);
    if (target.file) void jump(target.file, target.line);
    else queueMicrotask(focusBuffer);
  });
  createEffect(() => {
    const target = editorTarget();
    if (!target || target.id !== p.id || !p.visible || busy()) return;
    setEditorTarget(undefined);
    void jump(target.path, target.line, target.column, target.endLine);
  });
  let restored = false;
  createEffect(() => {
    if (p.visible && !restored) {
      restored = true;
      const path = localStorage.getItem(recentKey);
      if (path && !input.value && !review()) {
        input.value = path;
        void open();
      }
    }
    if (p.visible)
      queueMicrotask(() => {
        if (p.visible) view?.requestMeasure();
        if (p.focused && !root.contains(document.activeElement)) focusBuffer();
      });
  });

  return (
    <section class="session-editor" classList={{ hidden: !p.visible }} aria-label="Session editor" ref={root}>
      <leader.Panel />
      <form
        onSubmit={(e) => {
          e.preventDefault();
          void open();
        }}
      >
        <button
          class="btn"
          type="button"
          aria-expanded={browse()}
          title="Toggle files · Space E or Ctrl B"
          onClick={() => tree(!browse())}
        >
          <Icon name="folder" size={14} />
          Files
        </button>
        <input ref={input} aria-label="File path" placeholder="Open file…" disabled={busy()} />
        <button class="btn" disabled={busy()}>
          Open
        </button>
        <button
          type="button"
          class="icon-btn"
          title="Find file · Space S F or Ctrl P"
          aria-label="Find file"
          onClick={() => setPicker("files")}
        >
          <Icon name="search" />
        </button>
      </form>
      <Show when={picker()} keyed>
        {(mode) => (
          <EditorPicker
            mode={mode}
            paths={mode === "recent" ? history() : paths()}
            initialQuery={mode === "grep" ? initialQuery() : ""}
            id={p.id}
            text={() => (view ? content() : "")}
            close={() => {
              setPicker(undefined);
              queueMicrotask(focusBuffer);
            }}
            pick={(name, line) => {
              setPicker(undefined);
              void jump(mode === "lines" ? file() : name, line);
            }}
          />
        )}
      </Show>
      <div class="editor-body">
        <EditorFiles
          id={p.id}
          current={file()}
          visible={browse() && p.visible}
          busy={busy()}
          open={(path) => void jump(path)}
          hide={() => tree(false)}
          focusBuffer={focusBuffer}
          focusRequest={focusRequest()}
          find={() => setPicker("files")}
        />
        <div class="editor-buffer">
          <Show when={popup()}>{pos=>
            <div class="code-pop" style={pos()} onMouseDown={e=>{if(e.target instanceof HTMLButtonElement)e.preventDefault();}}>
              <Show when={comment()} fallback={<>
                <button class="btn" title="Space A V" onClick={()=>ask()}>Quote</button>
                <button class="btn" title="Space A C" onClick={beginComment}>Comment</button>
                <button class="btn" aria-label="Dismiss" onClick={dismiss}>×</button>
              </>}>{snippet=>
                <form onSubmit={e=>{
                  e.preventDefault();
                  const note=String(new FormData(e.currentTarget).get("note")||"").trim();
                  if(!note || !view) return;
                  setNotes([...notes(),{path:file(),line:view.state.doc.lineAt(view.state.selection.main.from).number,text:note}]);
                  ask(snippet()+note);
                }}>
                  <pre>{snippet().slice(0,600)}</pre>
                  <input required name="note" ref={el=>queueMicrotask(()=>el.focus())} placeholder="Comment on selection"/>
                  <button class="btn">Add to draft</button>
                  <button class="btn" type="button" onClick={dismiss}>Cancel</button>
                </form>
              }</Show>
            </div>
          }</Show>
          <Show when={paths().length || review()}>
            <div class="buffer-strip" role="group" aria-label="Open files">
              <Show when={review()}>
                {(r) => (
                  <button
                    class="review-tab"
                    aria-pressed={showReview()}
                    onClick={() => {
                      setShowReview(true);
                      focusBuffer();
                    }}
                  >
                    <Icon name="forge" size={14} />
                    PR #{r().item.number}
                  </button>
                )}
              </Show>
              <For each={paths()}>
                {(path) => (
                  <div class="pane-chip" classList={{ selected: !showReview() && path === file() }}>
                    <button
                      disabled={busy()}
                      title={path}
                      aria-pressed={!showReview() && path === file()}
                      onClick={() => select(path)}
                    >
                      {modified().has(path) ? "● " : ""}
                      {path.split("/").pop()}
                    </button>
                    <button disabled={busy()} aria-label={"Close " + path} onClick={() => void close(path)}>
                      ×
                    </button>
                  </div>
                )}
              </For>
            </div>
          </Show>
          <Show when={!showReview() && file()}>
            <div class="editor-tools">
              <span>
                {dirty() ? "● " : ""}
                {file()} · {cursor()}
              </span>
              <button class="btn" title="F8 · Run the local language server in this project" disabled={checking()} onClick={checkFile}>{checking()?"Checking…":"Check"}</button>
              <Show when={isMarkdown()}><button class="btn" aria-pressed={rich()} onClick={()=>{
                setReading(false);setMarkdown(content());setRich(!rich());dismiss();
              }}>{rich()?"Source":"Rich"}</button><button class="btn" title="Ctrl+Shift+M" aria-pressed={reading()} onClick={toggleReading}>{reading()?"Source":"Preview"}</button></Show>
              <Show when={file()}>
                <button class="btn" title="Space A S" onClick={() => newChatTab(p.id, selection() || "")}>
                  Ask in side chat
                </button>
                <button class="btn" title="Space A C" onClick={() => beginComment()}>
                  Comment
                </button>
                <button class="btn" title="Space A V" disabled={busy()} onClick={() => ask()}>
                  Add to chat
                </button>
              </Show>
              <button class="btn primary" disabled={!dirty() || busy()} onClick={save}>
                Save
              </button>
            </div>
          </Show>
          <Show when={!file() && !showReview()}>
            <div class="editor-empty" tabindex="-1">
              <Icon name="doc" size={30} />
              <strong>Open a file</strong>
              <button onClick={() => setPicker("files")}>
                Find file <kbd>{keyboard() ? "Space S F" : "Ctrl P"}</kbd>
              </button>
              <Show when={keyboard()}>
                <button
                  onClick={() => {
                    setInitialQuery("");
                    setPicker("grep");
                  }}
                >
                  Search in files <kbd>Space S G</kbd>
                </button>
              </Show>
              <button onClick={() => tree(true)}>
                Focus files <kbd>Ctrl H</kbd>
              </button>
              <button onClick={() => tree(!browse())}>
                Toggle files <kbd>{keyboard() ? "Space E" : "Ctrl B"}</kbd>
              </button>
            </div>
          </Show>
          <Show when={file() && !showReview()}>
            <div class="code-path" title={st.sessions[p.id]?.cwd}>{st.sessions[p.id]?.cwd}/{file()}</div>
            <Show when={report()}>{r=><div class="code-path" style={{"max-height":"120px"}}>
              {r().server} · {r().issues.length} diagnostics
              <button class="btn" onClick={()=>setReport(undefined)}>×</button>
              <For each={r().issues}>{issue=><div><button class="linkish" onClick={()=>jump(file(),issue.line)}>Line {issue.line} · {issue.message}</button></div>}</For>
            </div>}</Show>
            <For each={notes().filter(n=>n.path===file())}>{n=>
              <div class="code-path">
                <button class="linkish" onClick={()=>jump(n.path,n.line)}>Line {n.line} · {n.text}</button>
                <button class="btn" title="Dismiss marker" onClick={()=>setNotes(notes().filter(x=>x!==n))}>×</button>
              </div>
            }</For>
          </Show>
          <div class="buffer-layout" classList={{hidden:showReview() || !file()}}>
            <Show when={rich()}><div class="md-reading"><RichPrompt document label="Rich Markdown" value={markdown()}
              change={text=>{
                if(!view || busy())return;
                const updated=text+(text && content().endsWith("\n") && !text.endsWith("\n")?"\n":"");
                view.dispatch({changes:{from:0,to:view.state.doc.length,insert:updated}});
                setMarkdown(text);
              }} send={()=>void save()} files={()=>{}}/></div></Show>
            <div ref={host} class="editor-host" classList={{hidden:rich()}} inert={busy()} onContextMenu={e=>{
              if (!view || view.state.selection.main.empty) return;
              e.preventDefault(); place(true);
            }} />
            <Show when={reading()}><div class="md-reading"><Markdown text={markdown()}/></div></Show>
          </div>
          <Show when={review()}>
            {(r) => (
              <div class="editor-review" classList={{ hidden: !showReview() }}>
                <div class="review-heading">
                  <Icon name="forge" />
                  <strong>{r().item.title}</strong>
                  <code>{r().head.slice(0, 8)}</code>
                  <button class="btn small" onClick={() => openReviewSummary(r().item)}>
                    Code review
                  </button>
                </div>
                <Show when={r().dirty}>
                  <div class="notice">Local edits in this checkout. The diff shows the committed revision.</div>
                </Show>
                <ReviewDiff
                  summary={() => openReviewSummary(r().item)}
                  comments={r().comments}
                  revision={r().item.forge + ":" + r().item.repo + "#" + r().item.number + ":" + r().head}
                  diff={r().diff}
                  load={r().base ? path=>call("forge.filePatch",{path,base:r().base!,head:r().head,forge:r().item.forge,repo:r().item.repo,number:r().item.number}) : undefined}
                  open={(path, line) => void jump(path, line)}
                />
              </div>
            )}
          </Show>
        </div>
      </div>
    </section>
  );
}
