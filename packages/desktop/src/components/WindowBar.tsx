import { For, onCleanup, onMount } from "solid-js";
import { pendingSplit, leaveWindowMode } from "../windowMode.ts";

const HINTS: [string, string][] = [
  ["H J K L", "focus"],
  ["V / −", "split right / below"],
  ["C", "new terminal"],
  [",", "rename"],
  ["Ctrl+Alt+A S", "side chat"],
  ["Ctrl+Alt+A P", "capture"],
  ["⇧ + arrow", "move"],
  ["1–9", "go to"],
  ["+ −", "resize"],
  ["Z", "zoom"],
  ["Space", "layout"],
  ["T", "terminal"],
  ["E", "editor"],
  ["X", "hide"],
  ["N P", "next, previous tab"],
  ["Esc", "done"],
];

export function WindowBar() {
  onMount(() => window.addEventListener("pointerdown", leaveWindowMode, true));
  onCleanup(() => {
    window.removeEventListener("pointerdown", leaveWindowMode, true);
    leaveWindowMode();
  });
  return (
    <div class="window-bar" role="status" aria-label="Window control">
      <strong>{pendingSplit() ? "Split " + (pendingSplit() === "rows" ? "below" : "right") + " · T terminal / E editor / S side chat" : "Windows"}</strong>
      <For each={HINTS}>
        {([key, label]) => (
          <span>
            <kbd>{key}</kbd> {label}
          </span>
        )}
      </For>
    </div>
  );
}
