import { createSignal } from "solid-js";

export const colors = [
  ["Iris", "#9a8bfa"],
  ["Sky", "#48aed9"],
  ["Mint", "#2db497"],
  ["Amber", "#dd8c5c"],
  ["Rose", "#d275a2"],
] as const;
const [revision, bump] = createSignal(0);
const key = (id: string) => "saturn.tasks.color." + id;
export function projectColor(id = "") {
  revision();
  return (colors[Number(localStorage.getItem(key(id)))] ?? colors[0])[1];
}
export function setProjectColor(id: string, index: number) {
  localStorage.setItem(key(id), String(index));
  bump((n) => n + 1);
}
