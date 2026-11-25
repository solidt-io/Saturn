import { For, Show, createMemo, createSignal, onMount } from "solid-js";
import { FIXED, bindings, keyOf, pretty } from "../keys.ts";
import { setSt } from "../state.ts";

const ORDER = ["General", "Tabs", "Views", "Session", "Terminal", "Custom"];

export function KeysHelp() {
  const [q, setQ] = createSignal("");
  let input!: HTMLInputElement;
  onMount(() => requestAnimationFrame(() => input.focus()));

  const groups = createMemo(() => {
    const needle = q().toLowerCase();
    const rows = [...bindings().filter((b) => b.keys), ...FIXED].filter((r) => !needle || `${r.label} ${r.keys} ${r.group}`.toLowerCase().includes(needle));
    return ORDER.map((g) => ({ name: g, rows: rows.filter((r) => r.group === g) })).filter((g) => g.rows.length);
  });

  const customize = () => setSt({ keysHelp: false, view: "settings" });

  return (
    <div class="overlay top" onClick={(e) => e.target === e.currentTarget && setSt("keysHelp", false)}>
      <div class="modal wide keys-help" role="dialog" aria-modal="true" aria-labelledby="keys-h">
        <div class="modal-head">
          <h2 id="keys-h">Keyboard shortcuts</h2>
          <button class="linkish small" onClick={customize}>
            Customize in Settings
          </button>
        </div>
        <input ref={input} class="search" value={q()} onInput={(e) => setQ(e.currentTarget.value)} placeholder="Filter…" aria-label="Filter shortcuts" spellcheck={false} />
        <div class="keys-grid">
          <For each={groups()} fallback={<div class="hint">Nothing matches.</div>}>
            {(g) => (
              <section>
                <h3>{g.name}</h3>
                <For each={g.rows}>
                  {(r) => (
                    <div class="keys-row">
                      <span>{r.label}</span>
                      <kbd>{pretty(r.keys)}</kbd>
                    </div>
                  )}
                </For>
              </section>
            )}
          </For>
        </div>
        <Show when={keyOf("keys.help")}>
          <p class="hint">
            <kbd>{pretty(keyOf("keys.help"))}</kbd> opens this list from anywhere.
          </p>
        </Show>
      </div>
    </div>
  );
}
