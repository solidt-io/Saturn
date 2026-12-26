import { createSignal } from "solid-js";
import { basicSetup } from "codemirror";
import { EditorState, Compartment } from "@codemirror/state";
import { EditorView, type ViewUpdate } from "@codemirror/view";
import { classHighlighter } from "@lezer/highlight";
import { LanguageDescription, syntaxHighlighting } from "@codemirror/language";
import { languages } from "@codemirror/language-data";
import { vim, Vim } from "@replit/codemirror-vim";

const [keyboard, setKeyboard] = createSignal(localStorage.getItem("saturn.editor.vim") !== "0");
export { keyboard };
const mode = new Compartment();
const modeExtension = () => (keyboard() ? vim() : []);
const saves = new WeakMap<EditorView, () => void>();
Vim.defineEx("write", "w", (cm) => saves.get(cm.cm6)?.());
export function toggleVim() {
  setKeyboard(!keyboard());
  localStorage.setItem("saturn.editor.vim", keyboard() ? "1" : "0");
}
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
