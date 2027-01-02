import {createSignal} from "solid-js";
export const defaultMacros = [
  {extensions:"tex ltx",trigger:"dm",body:"\\[\n  |\n\\]"},
  {extensions:"md markdown",trigger:"dm",body:"$$\n|\n$$"},
  {extensions:"md markdown tex ltx",trigger:"mk",body:"$|$"},
];
const defaults = {relative:true,wrap:false,tabSize:2,macros:defaultMacros};
function read() {
  try {return {...defaults,...JSON.parse(localStorage.getItem("saturn.editor.options") || "{}")} as typeof defaults;}
  catch {return defaults;}
}
export const [editorOptions,updateOptions] = createSignal(read());
export function configure(change: Partial<typeof defaults>) {
  const next={...editorOptions(),...change};
  localStorage.setItem("saturn.editor.options",JSON.stringify(next));
  updateOptions(next);
}
export function expansion(path:string,prefix:string,macros:typeof defaultMacros) {
  const ext = path.split(".").pop()?.toLowerCase();
  const macro = macros.find(m=>m.trigger && m.extensions.split(/\s+/).includes(ext || "") &&
    prefix.endsWith(m.trigger) && !/\w/.test(prefix.slice(0,-m.trigger.length).slice(-1)));
  if (!macro) return;
  const pos=macro.body.indexOf("|");
  return {length:macro.trigger.length,text:macro.body.replace("|",""),offset:pos<0?macro.body.length:pos};
}
