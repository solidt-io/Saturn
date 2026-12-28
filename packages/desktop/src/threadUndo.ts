import { createSignal } from "solid-js";

type Action = { label:string; undo:()=>void | Promise<void> };
export const [threadUndo, setThreadUndo] = createSignal<Action>();
let expiry: ReturnType<typeof setTimeout>;
export function offerUndo(label:string, undo:Action["undo"]) {
  clearTimeout(expiry);
  setThreadUndo({label,undo});
  expiry = setTimeout(()=>setThreadUndo(undefined),10000);
}
export function undoLatest() {
  const action = threadUndo();
  clearTimeout(expiry);
  setThreadUndo(undefined);
  void action?.undo();
}
