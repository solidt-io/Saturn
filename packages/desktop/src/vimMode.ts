import { createSignal } from "solid-js";
const key = "saturn.editor.vim";
const [keyboard, update] = createSignal(localStorage.getItem(key) !== "0");
export { keyboard };
export function setVimMode(enabled: boolean) {
  localStorage.setItem(key, enabled ? "1" : "0");
  update(enabled);
}
