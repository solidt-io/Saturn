import { For, Show } from "solid-js";
import { Icon } from "./Icon.tsx";
export const priorities = ["urgent", "high", "medium", "low"];
export function StatusChip(p: { name: string }) {
  return (
    <i class="task-status" data-status={p.name} aria-hidden="true">
      <Show when={p.name === "done"}>
        <Icon name="check" size={11} />
      </Show>
    </i>
  );
}
export function PriorityIcon(p: { value?: string | null }) {
  const level = () => priorities.indexOf(p.value === "normal" ? "medium" : (p.value ?? ""));
  return (
    <span class="priority-icon" data-level={level()} aria-hidden="true">
      <For each={[1, 2, 3, 4]}>
        {(i) => <i style={{ height: 2 + 2 * i + "px", opacity: level() >= 0 && i <= 4 - level() ? 1 : 0.23 }} />}
      </For>
    </span>
  );
}
