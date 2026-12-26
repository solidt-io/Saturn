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
import { createBuffer, keyboard, toggleVim, updateMode } from "../codeBuffer.ts";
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
    keyboard();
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
    view?.dom.classList.add("hidden");
    view = buffers.get(path)?.view;
    view?.dom.classList.remove("hidden");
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
      else input.focus();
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
        if (u.docChanged) checkDirty(path);
      },
    );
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
    else input.focus();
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

  let prefix = "";
  let deadline = 0;
  function shortcuts(e: KeyboardEvent) {
    if (e.isComposing || e.altKey || !(e.target instanceof Element) || e.target.closest("dialog")) return;
    const inTree = !!e.target.closest(".file-browser");
    const inBuffer = view?.dom.contains(e.target);
    const inReview = !!e.target.closest(".review-diff") && !e.target.closest("input,textarea");
    const key = e.key.toLowerCase();
    const ctrl = e.ctrlKey || e.metaKey;
    if (Date.now() > deadline) prefix = "";
    const before = prefix;
    prefix = "";
    const sequence = before + e.key;
    const wait = (value: string) => {
      prefix = value;
      deadline = Date.now() + 1400;
    };
    if (ctrl && !e.shiftKey && key === "s") void save();
    else if (ctrl && key === "p") setPicker("files");
    else if (ctrl && key === "b") tree(!browse());
    else if ((ctrl || before === "window") && key === "h") tree(true);
    else if ((ctrl || before === "window") && key === "l") focusBuffer();
    else if (ctrl && key === "w" && (inTree || inBuffer || inReview)) wait("window");
    else if (
      ctrl ||
      !keyboard() ||
      (!inTree && !inBuffer && !inReview) ||
      (inBuffer && (getCM(view!)?.state.vim?.insertMode || e.target.closest("input,textarea")))
    )
      return;
    else if ([" ", " s", " a"].includes(sequence)) wait(sequence);
    else if (sequence === " e") tree(!browse());
    else if (sequence === " sf") setPicker("files");
    else if (sequence === " s.") setPicker("recent");
    else if (sequence === " sg" || sequence === " sw") {
      const word = sequence === " sw" && view?.state.wordAt(view.state.selection.main.head);
      setInitialQuery(word ? view!.state.sliceDoc(word.from, word.to) : "");
      setPicker("grep");
    } else if (sequence === "  ") setPicker("buffers");
    else if (sequence === " /" && view) setPicker("lines");
    else if (!inBuffer || st.sessions[p.id]?.view !== "chat") return;
    else if (sequence === " av") ask();
    else if (sequence === " ac") setComment(selection() || null);
    else if (sequence === " as") newChatTab(p.id, selection() || "");
    else if (sequence === " am" && notes().length) {
      ask(notes().join("\n\n"));
      setNotes([]);
    } else return;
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
        <button
          type="button"
          class="btn"
          aria-pressed={keyboard()}
          onClick={() => {
            toggleVim();
            view?.focus();
          }}
        >
          Vim {keyboard() ? "on" : "off"}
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
          <Show when={comment()}>
            {(snippet) => (
              <form
                onSubmit={(e) => {
                  e.preventDefault();
                  const note = String(new FormData(e.currentTarget).get("note") ?? "").trim();
                  if (note) setNotes([...notes(), snippet() + note]);
                  setComment(null);
                  view?.focus();
                }}
              >
                <input
                  required
                  name="note"
                  ref={(el) => queueMicrotask(() => el.focus())}
                  placeholder={"Comment on " + snippet().split("\n")[0]}
                />
                <button class="btn">Add</button>
                <button class="btn" type="button" onClick={() => setComment(null)}>
                  Cancel
                </button>
              </form>
            )}
          </Show>
          <Show when={notes().length}>
            <div class="editor-tools">
              <button
                class="btn"
                title="Space A M"
                onClick={() => {
                  ask(notes().join("\n\n"));
                  setNotes([]);
                }}
              >
                Add {notes().length} comments to chat
              </button>
              <button class="btn" onClick={() => setNotes(notes().slice(0, -1))}>
                Undo last
              </button>
            </div>
          </Show>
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
              <Show when={st.sessions[p.id]?.view === "chat"}>
                <button class="btn" title="Space A S" onClick={() => newChatTab(p.id, selection() || "")}>
                  Ask in side chat
                </button>
                <button class="btn" title="Space A C" onClick={() => setComment(selection() || null)}>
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
            <div class="editor-empty">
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
          <div ref={host} class="editor-host" classList={{ hidden: showReview() || !file() }} inert={busy()} />
          <Show when={review()}>
            {(r) => (
              <div class="editor-review" classList={{ hidden: !showReview() }}>
                <div class="review-heading">
                  <Icon name="forge" />
                  <strong>{r().item.title}</strong>
                  <code>{r().head.slice(0, 8)}</code>
                  <button class="btn small" onClick={() => setSt("view", "forge")}>
                    Code review
                  </button>
                </div>
                <Show when={r().dirty}>
                  <div class="notice">Local edits in this checkout. The diff shows the committed revision.</div>
                </Show>
                <ReviewDiff
                  comments={r().comments}
                  revision={r().item.forge + ":" + r().item.repo + "#" + r().item.number + ":" + r().head}
                  diff={r().diff}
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
