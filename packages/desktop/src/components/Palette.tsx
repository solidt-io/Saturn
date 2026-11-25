import { For, Show, createMemo, createSignal, onMount } from "solid-js";
import { activeSession, addProject, newShell, openSession, runCommand, runTest, setSt, st } from "../state.ts";
import { bindings, pretty } from "../keys.ts";

interface Item {
  group: string;
  label: string;
  detail?: string;
  keys?: string;
  run(): void;
}

export function score(query: string, text: string): number {
  if (!query) return 1;
  const q = query.toLowerCase();
  const t = text.toLowerCase();
  const idx = t.indexOf(q);
  if (idx >= 0) return 100 - idx;
  let ti = 0;
  let gaps = 0;
  for (const ch of q) {
    const found = t.indexOf(ch, ti);
    if (found < 0) return 0;
    gaps += found - ti;
    ti = found + 1;
  }
  return Math.max(1, 50 - gaps);
}

export function Palette() {
  const [q, setQ] = createSignal("");
  const [sel, setSel] = createSignal(0);
  let input!: HTMLInputElement;
  onMount(() => requestAnimationFrame(() => input.focus()));

  const items = createMemo<Item[]>(() => {
    const out: Item[] = [];
    const s = activeSession();
    const cfg = s ? st.repoCfg[s.id] : undefined;
    if (s && cfg) {
      for (const t of cfg.tests) out.push({ group: "Test", label: `Run ${t.name}`, detail: t.run, run: () => void runTest(s.id, t.name) });
      for (const c of cfg.commands) out.push({ group: "Command", label: c.name, detail: c.run, run: () => void runCommand(s.id, c.name) });
    }
    for (const x of Object.values(st.sessions).sort((a, b) => b.lastActivity - a.lastActivity)) {
      const p = st.projects.find((pp) => pp.id === x.projectId);
      out.push({ group: "Session", label: x.title, detail: [p?.name, x.branch].filter(Boolean).join(" · "), run: () => openSession(x.id) });
    }
    for (const p of st.projects) out.push({ group: "Shell", label: `New shell in ${p.name}`, run: () => void newShell(p.id) });
    for (const k of bindings()) if (!k.id?.startsWith("terminal.")) out.push({ group: k.id ? "Action" : "Shortcut", label: k.label, keys: pretty(k.keys), run: k.run });
    out.push({ group: "Action", label: "Add project", run: () => void addProject() });
    out.push({ group: "Action", label: "Wiki settings", run: () => setSt("view", "wiki") });
    return out;
  });

  const filtered = createMemo(() =>
    items()
      .map((it) => ({ it, s: Math.max(score(q(), it.label), score(q(), `${it.group} ${it.label}`) * 0.8) }))
      .filter((x) => x.s > 0)
      .sort((a, b) => b.s - a.s)
      .slice(0, 60)
      .map((x) => x.it),
  );

  const choose = (it: Item | undefined) => {
    if (!it) return;
    setSt("palette", false);
    it.run();
  };

  return (
    <div class="overlay top" onClick={(e) => e.target === e.currentTarget && setSt("palette", false)}>
      <div class="modal palette" role="dialog" aria-modal="true" aria-label="Command palette">
        <input
          ref={input}
          class="palette-input"
          placeholder="Run a test, a command, jump to a session…"
          value={q()}
          onInput={(e) => {
            setQ(e.currentTarget.value);
            setSel(0);
          }}
          onKeyDown={(e) => {
            const n = filtered().length;
            if (e.key === "ArrowDown" || (e.ctrlKey && e.key === "j")) {
              e.preventDefault();
              setSel((sel() + 1) % Math.max(n, 1));
            } else if (e.key === "ArrowUp" || (e.ctrlKey && e.key === "k")) {
              e.preventDefault();
              setSel((sel() - 1 + n) % Math.max(n, 1));
            } else if (e.key === "Enter") {
              e.preventDefault();
              choose(filtered()[sel()]);
            }
          }}
          aria-label="Search"
          spellcheck={false}
        />
        <div class="palette-list" role="listbox">
          <For each={filtered()} fallback={<div class="hint pad">Nothing matches</div>}>
            {(it, i) => (
              <button
                role="option"
                aria-selected={i() === sel()}
                classList={{ "palette-item": true, on: i() === sel() }}
                onMouseMove={() => setSel(i())}
                onClick={() => choose(it)}
              >
                <span class="palette-group">{it.group}</span>
                <span class="palette-label">{it.label}</span>
                <Show when={it.detail}>
                  <span class="palette-detail">{it.detail}</span>
                </Show>
                <Show when={it.keys}>
                  <kbd>{it.keys}</kbd>
                </Show>
              </button>
            )}
          </For>
        </div>
      </div>
    </div>
  );
}
