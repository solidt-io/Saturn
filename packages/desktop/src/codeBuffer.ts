import { keyboard } from "./vimMode.ts";
import { basicSetup } from "codemirror";
import { EditorState, Compartment } from "@codemirror/state";
import {editorOptions,expansion} from "./editorOptions.ts";
import { EditorView, lineNumbers, showPanel, type Panel, type ViewUpdate } from "@codemirror/view";
import { classHighlighter } from "@lezer/highlight";
import {StreamLanguage, LanguageDescription, syntaxHighlighting } from "@codemirror/language";
import { languages } from "@codemirror/language-data";
import { getCM, vim, Vim } from "@replit/codemirror-vim";

const options = new Compartment();
const settings = () => {
  const o=editorOptions();
  return [EditorState.tabSize.of(o.tabSize), o.wrap ? EditorView.lineWrapping : [],
    o.relative ? lineNumbers({formatNumber:(n,state)=>{
      const current=state.doc.lineAt(state.selection.main.head).number;
      return String(Math.abs(current-n)||n);
    }}) : []];
};
const nix=StreamLanguage.define({
  token(s) {
    if (s.eatSpace()) return null;
    if (s.match(/#.*/)) return "comment";
    if (s.match(/"(?:\\.|[^"\\])*"/)) return "string";
    if (s.match(/\b(?:let|in|inherit|with|if|then|else|assert|rec|or|import)\b/)) return "keyword";
    if (s.match(/\b(?:true|false|null)\b/)) return "atom";
    if (s.match(/\d+/)) return "number";
    if (s.match(/[\w'-]+(?=\s*=)/)) return "propertyName";
    if (s.match(/[\w'-]+/)) return "variableName";
    s.next(); return null;
  }
});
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
  const keys = document.createElement("kbd");
  const hint = document.createElement("span");
  dom.append(badge, keys, hint);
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
  function showKeys() {
    keys.textContent = cm?.state.vim?.status || "";
  }
  cm?.on("vim-keypress",showKeys);
  cm?.on("vim-command-done",showKeys);
  cm?.on("vim-mode-change", refresh);
  cm?.on("dialog", refresh);
  refresh();
  return {
    dom,
    destroy() {
      cm?.off("vim-mode-change", refresh);
      cm?.off("dialog", refresh);
      cm?.off("vim-keypress",showKeys);
      cm?.off("vim-command-done",showKeys);
    },
  };
}

const saves = new WeakMap<EditorView, () => void>();
Vim.defineEx("write", "w", (cm) => saves.get(cm.cm6)?.());
export function updateMode(view: EditorView) {
  view.dispatch({ effects: [mode.reconfigure(modeExtension()), options.reconfigure(settings())] });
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
        options.of(settings()),
        EditorView.inputHandler.of((v,from,to,text)=>{
          if (text.length!==1 || from!==to || v.composing || v.state.selection.ranges.length!==1) return false;
          const line=v.state.doc.lineAt(from);
          const hit=expansion(path,v.state.sliceDoc(line.from,from)+text,editorOptions().macros);
          if (!hit) return false;
          const start=from+1-hit.length;
          v.dispatch({changes:{from:start,to,insert:hit.text},selection:{anchor:start+hit.offset},userEvent:"input.type"});
          return true;
        }),
        basicSetup,
        syntaxHighlighting(classHighlighter),
        syntax.of(path.endsWith(".nix") ? nix : []),
        EditorState.lineSeparator.of(doc.includes("\r\n") ? "\r\n" : "\n"),
        EditorView.contentAttributes.of({ "aria-label": "Text of " + path }),
        EditorView.updateListener.of(update),
      ],
    }),
  });
  saves.set(view, save);
  void LanguageDescription.matchFilename(languages, /(^|\/)(\.env(\..*)?|\.envrc)$/.test(path) ? "env.sh" :
    /(^|\/)(\.gitignore|\.editorconfig|\.gitattributes)$/.test(path) ? "file.properties" : path.endsWith("flake.lock") ? "flake.json" : path)
    ?.load()
    .then((language) => {
      if (view.dom.parentElement === parent) view.dispatch({ effects: syntax.reconfigure(language) });
    })
    .catch(() => {});
  return view;
}
