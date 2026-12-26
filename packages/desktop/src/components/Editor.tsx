import { editorTarget,setEditorTarget,focusPane, newChatTab } from "../editors.ts";
import { For, createEffect, createResource, createSignal, onCleanup, onMount, Show } from "solid-js";
import { basicSetup } from "codemirror";
import { EditorState, Compartment } from "@codemirror/state";
import { EditorView } from "@codemirror/view";
import { LanguageDescription } from "@codemirror/language";
import { languages } from "@codemirror/language-data";
import { vim, getCM } from "@replit/codemirror-vim";
import { attempt, call, st, toast } from "../state.ts";
import { setHandoff } from "../snapshots.ts";
import { confirmSheet } from "../ui/Confirm.tsx";

export default function Editor(p: { id: string; visible: boolean; focused: boolean }) {
  let host!: HTMLDivElement;
  let input!: HTMLInputElement;
  let view: EditorView | undefined;
  type Buffer = { view: EditorView; original: string; revision: string; dirty: boolean };
  const buffers = new Map<string, Buffer>();
  const [paths, setPaths] = createSignal<string[]>([]);
  const recentKey = "saturn.editor.last." + p.id;
  let disposed = false;
  const mode = new Compartment();
  const [keyboard, setKeyboard] = createSignal(localStorage.getItem("saturn.editor.vim") === "1");
  const [file, setFile] = createSignal("");
  const [modified, setModified] = createSignal(new Set<string>());
  const dirty = () => modified().has(file());
  const [busy, setBusy] = createSignal(false);
  const modeExtension = () => (keyboard() ? vim() : []);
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
  function select(path: string) {
    view?.dom.classList.add("hidden");
    view = buffers.get(path)?.view;
    view?.dom.classList.remove("hidden");
    setFile(path);
    input.value = path;
    try {
      if (path) localStorage.setItem(recentKey, path);
      else localStorage.removeItem(recentKey);
    } catch {}
    view?.requestMeasure();
    if (p.focused) {
      if (view) view.focus();
      else input.focus();
    }
  }
  async function close(path: string) {
    if (busy()) return;
    if (modified().has(path) && !(await confirmSheet({ title: "Discard unsaved changes?", body: path, ok: "Discard", danger: true }))) return;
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
    const path = input.value.trim();
    if (!path || busy()) return;
    if (buffers.has(path)) return select(path);
    setBusy(true);
    const result = await attempt(call("editor.read", { sessionId: p.id, path }));
    if (!result || disposed) {
      setBusy(false);
      return;
    }
    const language = LanguageDescription.matchFilename(languages, path);
    const syntax = await language?.load().catch(() => undefined);
    if (disposed) return;
    const original = result.text;
    const next = new EditorView({
      parent: host,
      state: EditorState.create({
        doc: original,
        extensions: [
          mode.of(modeExtension()),
          basicSetup,
          syntax ?? [],
          EditorState.lineSeparator.of(original.includes("\r\n") ? "\r\n" : "\n"),
          EditorView.updateListener.of((u) => {
            if (u.docChanged) checkDirty(path);
          }),
        ],
      }),
    });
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

  const [folder, setFolder] = createSignal("");
  const [browse, setBrowse] = createSignal(true);
  const [entries, {refetch}] = createResource(
    () => p.visible && browse() ? { sessionId: p.id, path: folder() } : false,
    args => call("editor.list", args),
  );
  const [comment, setComment] = createSignal<string | null>(null);
  const [notes, setNotes] = createSignal<string[]>([]);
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
    setHandoff({ sid: p.id, files: [], text });
    focusPane("main");
  }

  let browser!: HTMLDivElement;
  let windowKey = 0;
  function navigateFiles(e: KeyboardEvent) {
    if (e.ctrlKey && e.key === "w") {
      windowKey = Date.now() + 1200;
      e.preventDefault();
      return;
    }
    if (Date.now() < windowKey && ["h","l"].includes(e.key)) {
      windowKey = 0;
      e.preventDefault();
      if (e.key === "l") view?.focus();
      else {
        setBrowse(true);
        queueMicrotask(() => browser?.querySelector("button")?.focus());
      }
      return;
    }
    if (!browser?.contains(e.target as Node) || !["j","k","ArrowDown","ArrowUp"].includes(e.key)) return;
    const entries = Array.from(browser.querySelectorAll<HTMLButtonElement>("button:not(:disabled)"));
    const next = entries.indexOf(e.target as HTMLButtonElement) + (["j","ArrowDown"].includes(e.key) ? 1 : -1);
    e.preventDefault();
    entries[next]?.focus();
  }
  let prefix = "";
  let deadline = 0;
  function leader(e: KeyboardEvent) {
    if (!view || !keyboard() || st.sessions[p.id]?.view !== "chat" || getCM(view)?.state.vim?.insertMode ||
        e.ctrlKey || e.metaKey || e.altKey || e.isComposing || !(e.target instanceof Node && view.dom.contains(e.target))) return;
    if (Date.now() > deadline) prefix = "";
    const key = prefix + e.key;
    prefix = "";
    if (key === " " || key === " a") {
      prefix = key;
      deadline = Date.now() + 1500;
    } else if (key === " av") ask();
    else if (key === " ac") setComment(selection() || null);
    else if (key === " as") newChatTab(p.id, selection() || "");
    else if (key === " am" && notes().length) { ask(notes().join("\n\n")); setNotes([]); }
    else return;
    e.preventDefault();
    e.stopPropagation();
  }
  onMount(() => host.addEventListener("keydown", leader, true));
  onCleanup(() => host.removeEventListener("keydown", leader, true));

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
    const target=editorTarget();
    if (!target || target.id!==p.id || !p.visible || busy()) return;
    setEditorTarget(undefined);
    input.value=target.path;
    void open().then(()=>{
      if(disposed || !view || file()!==target.path || !target.line) return;
      const doc=view.state.doc;
      const line=doc.line(Math.min(doc.lines,target.line));
      const anchor=Math.min(line.to,line.from+(target.column??1)-1);
      const head=target.endLine?doc.line(Math.min(doc.lines,target.endLine)).to:anchor;
      view.dispatch({selection:{anchor,head},effects:EditorView.scrollIntoView(anchor,{y:"center"})});
    });
  });
  let restored = false;
  createEffect(() => {
    if (p.visible && !restored) {
      restored = true;
      const path = localStorage.getItem(recentKey);
      if (path && !input.value) {
        input.value = path;
        void open();
      }
    }
    if (p.visible)
      queueMicrotask(() => {
        if (p.visible) view?.requestMeasure();
        if (p.focused) view ? view.focus() : input.focus();
      });
  });

  return (
    <section
      class="session-editor"
      classList={{ hidden: !p.visible }}
      aria-label="Session editor"
      onKeyDown={(e) => {
        navigateFiles(e);
        if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "s") {
          e.preventDefault();
          void save();
        }
      }}
    >
      <form
        onSubmit={(e) => {
          e.preventDefault();
          void open();
        }}
      >
        <button class="btn" type="button" aria-expanded={browse()} onClick={() => setBrowse(!browse())}>Files</button>
        <input ref={input} aria-label="File path" placeholder="Open file…" disabled={busy()} />
        <button class="btn" disabled={busy()}>
          Open
        </button>
        <button
          type="button"
          class="btn"
          aria-pressed={keyboard()}
          onClick={() => {
            setKeyboard(!keyboard());
            for (const b of buffers.values()) b.view.dispatch({ effects: mode.reconfigure(modeExtension()) });
            localStorage.setItem("saturn.editor.vim", keyboard() ? "1" : "0");
            view?.focus();
          }}
        >
          Vim {keyboard() ? "on" : "off"}
        </button>
      </form>
      <Show when={browse()}>
        <div class="file-browser" ref={browser} title="J/K to move · Enter to open · Ctrl+W H/L to change focus">
          <button class="muted" onClick={() => void refetch()} title="Refresh">{st.sessions[p.id]?.cwd}/{folder()} ↻</button>
          <Show when={folder()}><button onClick={() => setFolder(folder().split("/").slice(0,-1).join("/"))}>↑ ..</button></Show>
          <Show when={entries.error}><span class="error-text">{String(entries.error)}</span></Show>
          <For each={entries()}>{entry =>
            <button disabled={busy() || entries.loading} onClick={() => {
              const path = [folder(), entry.name].filter(Boolean).join("/");
              if (entry.directory) setFolder(path);
              else { input.value = path; void open(); }
            }}>{entry.directory ? "▸ " : ""}{entry.name}</button>
          }</For>
        </div>
      </Show>
      <Show when={comment()}>{snippet =>
        <form onSubmit={e => {
          e.preventDefault();
          const note = String(new FormData(e.currentTarget).get("note") ?? "").trim();
          if (note) setNotes([...notes(), snippet() + note]);
          setComment(null);
          view?.focus();
        }}>
          <input required name="note" ref={el => queueMicrotask(() => el.focus())} placeholder={"Comment on " + snippet().split("\n")[0]} />
          <button class="btn">Add</button>
          <button class="btn" type="button" onClick={() => setComment(null)}>Cancel</button>
        </form>
      }</Show>
      <Show when={notes().length}>
        <div class="editor-tools">
          <button class="btn" title="Space A M" onClick={() => { ask(notes().join("\n\n")); setNotes([]); }}>Add {notes().length} comments to chat</button>
          <button class="btn" onClick={() => setNotes(notes().slice(0,-1))}>Undo last</button>
        </div>
      </Show>
      <Show when={paths().length}>
        <div class="buffer-strip" role="group" aria-label="Open files">
          <For each={paths()}>
            {(path) => (
              <div class="pane-chip" classList={{ selected: path === file() }}>
                <button disabled={busy()} title={path} aria-pressed={path === file()} onClick={() => select(path)}>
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
      <Show when={file()}>
        <div class="editor-tools">
          <span>
            {dirty() ? "● " : ""}
            {file()}
          </span>
          <Show when={st.sessions[p.id]?.view === "chat"}>
            <button class="btn" title="Space A S" onClick={() => newChatTab(p.id, selection() || "")}>Ask in side chat</button>
            <button class="btn" title="Space A C" onClick={() => setComment(selection() || null)}>Comment</button>
            <button class="btn" title="Space A V" disabled={busy()} onClick={() => ask()}>
              Add to chat
            </button>
          </Show>
          <button class="btn primary" disabled={!dirty() || busy()} onClick={save}>
            Save
          </button>
        </div>
      </Show>
      <div ref={host} class="editor-host" inert={busy()} />
    </section>
  );
}
