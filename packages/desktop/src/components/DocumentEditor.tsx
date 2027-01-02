import {editorOptions} from "../editorOptions.ts";
import { getCM, Vim } from "@replit/codemirror-vim";
import { createLeader } from "./Leader.tsx";
import { keyboard } from "../vimMode.ts";
import { createEffect, on, onCleanup, onMount } from "solid-js";
import { createBuffer, updateMode } from "../codeBuffer.ts";
export default function DocumentEditor(p: {
  path: string;
  text: string;
  save: () => void;
  change: (text: string) => void;
  visible: boolean;
  preview: () => void;
}) {
  let host!: HTMLDivElement;
  let view: ReturnType<typeof createBuffer>;
  const leader = createLeader(() => [
    { key: "w", label: "Save", run: p.save },
    {
      key: "/",
      label: "Find in document",
      run: () =>
        getCM(view)?.operation(() => {
          Vim.handleKey(getCM(view)!, "/", "user");
        }),
    },
    { key: "p", label: "Preview", run: p.preview },
  ]);
  const shortcuts = (e: KeyboardEvent) => {
    if (
      !view ||
      !(e.target instanceof Element) ||
      e.target.closest("input,textarea") ||
      getCM(view)?.state.vim?.insertMode
    )
      return;
    leader.handle(e);
  };
  onMount(() => {
    host.addEventListener("keydown", shortcuts, true);
    view = createBuffer(host, p.path, p.text, p.save, (u) => {
      if (u.docChanged) p.change(u.state.sliceDoc());
    });
  });
  onCleanup(() => {
    host.removeEventListener("keydown", shortcuts, true);
    view?.destroy();
  });
  createEffect(
    on(
      [keyboard,editorOptions],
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
      <leader.Panel />
      <div ref={host} class="editor-host" />
      <div class="editor-tools">
        <span>{p.path}</span>
      </div>
    </div>
  );
}
