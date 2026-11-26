import { For } from "solid-js";

export function Segmented<T extends string>(p: { value: T; options: { id: T; label: string }[]; onChange(v: T): void; label: string }) {
  return (
    <div class="seg" role="radiogroup" aria-label={p.label}>
      <For each={p.options}>
        {(o) => (
          <button role="radio" aria-checked={p.value === o.id} classList={{ on: p.value === o.id }} onClick={() => p.onChange(o.id)}>
            {o.label}
          </button>
        )}
      </For>
    </div>
  );
}
