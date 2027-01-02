import { setReportOpen } from "./BugReport.tsx";
import { openPluginPane } from "../editors.ts";
import { For, Show, createEffect, createMemo, createSignal, onMount } from "solid-js";
import { activeSession, addProject, attempt, call, newShell, openSession, runCommand, runTest, setSt, st } from "../state.ts";
import { bindings, pretty } from "../keys.ts";
import { Icon } from "../ui/Icon.tsx";
import { pluginCommands, pluginPanes } from "../plugins.ts";

const HEADS: Record<string, string> = {
  Test: "Tests",
  Command: "Commands",
  Session: "Threads",
  Shell: "New shell",
  Action: "Actions",
  Shortcut: "Shortcuts",
  Plugin: "Plugins",
};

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
  let list!: HTMLDivElement;
  onMount(() => requestAnimationFrame(() => input.focus()));
  createEffect(() => {
    sel();
    groups();
    list?.querySelector(".palette-item.on")?.scrollIntoView({ block: "nearest" });
  });

  const items = createMemo<Item[]>(() => {
    const out: Item[] = [];
    const s = activeSession();
    const cfg = s ? st.repoCfg[s.id] : undefined;
    if (s && cfg) {
      for (const t of cfg.tests)
        out.push({
          group: "Test",
          label: `Run ${t.name}`,
          detail: t.run,
          run: () => void runTest(s.id, t.name),
        });
      for (const c of cfg.commands)
        out.push({
          group: "Command",
          label: c.name,
          detail: c.run,
          run: () => void runCommand(s.id, c.name),
        });
    }
    for (const x of Object.values(st.sessions).sort((a, b) => b.lastActivity - a.lastActivity)) {
      const p = st.projects.find((pp) => pp.id === x.projectId);
      out.push({
        group: "Session",
        label: x.title,
        detail: [p?.name, x.branch].filter(Boolean).join(" · "),
        run: () => openSession(x.id),
      });
    }
    for (const p of st.projects)
      out.push({
        group: "Shell",
        label: `New shell in ${p.name}`,
        run: () => void newShell(p.id),
      });
    for (const k of bindings())
      if (!k.id?.startsWith("terminal."))
        out.push({
          group: k.id ? "Action" : "Shortcut",
          label: k.label,
          keys: pretty(k.keys),
          run: k.run,
        });
    if (st.view === "terminal" && st.active)
      for (const p of pluginPanes()) out.push({group:"Plugin",label:"Open "+p.title+" pane",detail:p.owner,run:()=>openPluginPane(p.key)});
    for (const c of pluginCommands())
      out.push({
        group: "Plugin",
        label: c.title,
        detail: st.plugins?.plugins.find((x) => x.id === c.owner)?.name ?? c.owner,
        run: c.run,
      });
    out.push({
      group: "Action",
      label: "Reload plugins",
      detail: "Read the plugin folders again",
      run: () => void attempt(call("plugins.reload", {})),
    });
    out.push({
      group: "Action",
      label: "Add project",
      run: () => void addProject(),
    });
    out.push({
      group: "Action",
      label: "Wiki settings",
      run: () => setSt("view", "wiki"),
    });
    out.push({ group: "Action", label: "Report a bug · I’m stuck", run: () => setReportOpen(true) });
    return out;
  });

  const filtered = createMemo(() =>
    items()
      .map((it) => ({
        it,
        s: Math.max(score(q(), it.label), score(q(), `${it.group} ${it.label}`) * 0.8),
      }))
      .filter((x) => x.s > 0)
      .sort((a, b) => b.s - a.s)
      .slice(0, 60)
      .map((x) => x.it),
  );

  const groups = createMemo(() => {
    const out: { head: string; items: { it: Item; i: number }[] }[] = [];
    const flat: Item[] = [];
    for (const it of filtered()) {
      let g = out.find((x) => x.head === (HEADS[it.group] ?? it.group));
      if (!g) out.push((g = { head: HEADS[it.group] ?? it.group, items: [] }));
      g.items.push({ it, i: 0 });
    }
    for (const g of out) for (const x of g.items) x.i = flat.push(x.it) - 1;
    return { out, flat };
  });

  const choose = (it: Item | undefined) => {
    if (!it) return;
    setSt("palette", false);
    it.run();
  };

  return (
    <div class="overlay top" onClick={(e) => e.target === e.currentTarget && setSt("palette", false)}>
      <div class="modal palette" role="dialog" aria-modal="true" aria-label="Command palette">
        <div class="palette-search">
          <Icon name="search" size={18} />
          <input
            ref={input}
            class="palette-input"
            placeholder="Search threads, commands, tests and actions"
            value={q()}
            onInput={(e) => {
              setQ(e.currentTarget.value);
              setSel(0);
            }}
            onKeyDown={(e) => {
              const n = groups().flat.length;
              if (e.key === "ArrowDown" || (e.ctrlKey && e.key === "j")) {
                e.preventDefault();
                setSel((sel() + 1) % Math.max(n, 1));
              } else if (e.key === "ArrowUp" || (e.ctrlKey && e.key === "k")) {
                e.preventDefault();
                setSel((sel() - 1 + n) % Math.max(n, 1));
              } else if (e.key === "Enter") {
                e.preventDefault();
                choose(groups().flat[sel()]);
              }
            }}
            aria-label="Search"
            spellcheck={false}
          />
        </div>
        <div class="palette-list" ref={list} role="listbox" aria-label="Results">
          <For each={groups().out} fallback={<div class="palette-empty">No results</div>}>
            {(g) => (
              <div role="group" aria-labelledby={`pg-${g.head.replace(" ", "-")}`}>
                <div class="palette-head" id={`pg-${g.head.replace(" ", "-")}`}>
                  {g.head}
                </div>
                <For each={g.items}>
                  {(x) => (
                    <button
                      role="option"
                      aria-selected={x.i === sel()}
                      classList={{ "palette-item": true, on: x.i === sel() }}
                      onMouseMove={() => setSel(x.i)}
                      onClick={() => choose(x.it)}
                    >
                      <span class="palette-label">{x.it.label}</span>
                      <Show when={x.it.detail}>
                        <span class="palette-detail">{x.it.detail}</span>
                      </Show>
                      <Show when={x.it.keys}>
                        <span class="palette-keys">{x.it.keys}</span>
                      </Show>
                    </button>
                  )}
                </For>
              </div>
            )}
          </For>
        </div>
      </div>
    </div>
  );
}
