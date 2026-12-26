import { createEffect, on, onCleanup, onMount } from "solid-js";
import { createBuffer, keyboard, toggleVim, updateMode } from "../codeBuffer.ts";
export default function DocumentEditor(p: {
  path: string;
  text: string;
  save: () => void;
  change: (text: string) => void;
  visible: boolean;
}) {
  let host!: HTMLDivElement;
  let view: ReturnType<typeof createBuffer>;
  onMount(() => {
    view = createBuffer(host, p.path, p.text, p.save, (u) => {
      if (u.docChanged) p.change(u.state.sliceDoc());
    });
  });
  onCleanup(() => view?.destroy());
  createEffect(
    on(
      keyboard,
      () => {
        if (view) updateMode(view);
      },
      { defer: true },
    ),
  );
  createEffect(() => {
    const value = p.text;
    if (view && value !== view.state.sliceDoc())
      view.dispatch({ changes: { from: 0, to: view.state.doc.length, insert: value } });
  });
  createEffect(() => {
    if (p.visible) queueMicrotask(() => view?.requestMeasure());
  });
  return (
    <div
      class="document-editor"
      classList={{ hidden: !p.visible }}
      onKeyDown={(e) => {
        if ((e.metaKey || e.ctrlKey) && e.key === "s") {
          e.preventDefault();
          e.stopPropagation();
          p.save();
        }
      }}
    >
      <div ref={host} class="editor-host" />
      <div class="editor-tools">
        <span>{p.path}</span>
        <button
          class="btn"
          aria-pressed={keyboard()}
          onClick={() => {
            toggleVim();
            view.focus();
          }}
        >
          Vim {keyboard() ? "on" : "off"}
        </button>
      </div>
    </div>
  );
}
