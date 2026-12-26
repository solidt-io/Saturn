import { keyboard } from "./vimMode.ts";
import { basicSetup } from "codemirror";
import { EditorState, Compartment } from "@codemirror/state";
import { EditorView, showPanel, type Panel, type ViewUpdate } from "@codemirror/view";
import { classHighlighter } from "@lezer/highlight";
import { LanguageDescription, syntaxHighlighting } from "@codemirror/language";
import { languages } from "@codemirror/language-data";
import { getCM, vim, Vim } from "@replit/codemirror-vim";

const mode = new Compartment();
const modeExtension = () => (keyboard() ? [vim(), showPanel.of(vimStatus)] : []);

// Each buffer owns its mode, including while its tab is hidden. Listen to the
// Vim adapter since entering insert mode need not change the document or cursor.
function vimStatus(view: EditorView): Panel {
  const dom = document.createElement("div");
  dom.className = "vim-status";
  const badge = document.createElement("strong");
  badge.setAttribute("role", "status");
  badge.setAttribute("aria-label", "Vim mode");
  const hint = document.createElement("span");
  dom.append(badge, hint);
  const cm = getCM(view);
  function refresh() {
    const prompt = cm?.state.dialog?.querySelector("input");
    let current = cm?.state.vim?.mode || "normal";
    if (prompt) {
      // The Vim adapter opens a dialog without emitting a mode change for :, / and ?.
      const prefix = prompt.parentElement?.textContent?.trim()[0];
      current = prefix === "/" || prefix === "?" ? "search" : "command";
    }
    badge.dataset.mode = current;
    badge.textContent = current.toUpperCase();
    hint.textContent = prompt ? "Esc  Cancel" : current === "normal" ? "Space  Commands" : "Esc  Normal";
  }
  cm?.on("vim-mode-change", refresh);
  cm?.on("dialog", refresh);
  refresh();
  return {
    dom,
    destroy() {
      cm?.off("vim-mode-change", refresh);
      cm?.off("dialog", refresh);
    },
  };
}

const saves = new WeakMap<EditorView, () => void>();
Vim.defineEx("write", "w", (cm) => saves.get(cm.cm6)?.());
export function updateMode(view: EditorView) {
  view.dispatch({ effects: mode.reconfigure(modeExtension()) });
}
export function createBuffer(
  parent: HTMLElement,
  path: string,
  doc: string,
  save: () => void,
  update: (u: ViewUpdate) => void,
) {
  const syntax = new Compartment();
  const view = new EditorView({
    parent,
    state: EditorState.create({
      doc,
      extensions: [
        mode.of(modeExtension()),
        basicSetup,
        syntaxHighlighting(classHighlighter),
        syntax.of([]),
        EditorState.lineSeparator.of(doc.includes("\r\n") ? "\r\n" : "\n"),
        EditorView.contentAttributes.of({ "aria-label": "Text of " + path }),
        EditorView.updateListener.of(update),
      ],
    }),
  });
  saves.set(view, save);
  void LanguageDescription.matchFilename(languages, path)
    ?.load()
    .then((language) => {
      if (view.dom.parentElement === parent) view.dispatch({ effects: syntax.reconfigure(language) });
    })
    .catch(() => {});
  return view;
}
