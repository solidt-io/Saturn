import { For, Show, createEffect, createSignal, on, onCleanup } from "solid-js";
import type { Project, Session } from "@saturn/protocol";
import { callOn, continueFrom, machineName, machineOf, openInEditor, reopen, setSt, st } from "../state.ts";
import { ago } from "../format.ts";
import { Icon } from "../ui/Icon.tsx";
import { type MenuItem, showMenu } from "../ui/Menu.tsx";
import { kindLabel, MachineIcon } from "./Sidebar.tsx";

const OPEN_KEY = "saturn.sidebar.settled";
const PAGE = 50;

function menu(s: Session): MenuItem[] {
  return [
    { label: "Open", run: () => void reopen(s) },
    ...(s.summaryPath
      ? [
          { label: "Continue in a new thread", run: () => continueFrom(s) },
          { label: "Open summary", run: () => void openInEditor(s.id, s.summaryPath!, null) },
        ]
      : []),
  ];
}

function SettledRow(p: { s: Session; named?: boolean }) {
  const project = () => st.projects.find((x) => x.id === p.s.projectId)?.name;
  return (
    <div class="srow" onContextMenu={(e) => showMenu(e, menu(p.s), p.s.title)}>
      <button
        class="session"
        title={[p.s.title, project(), kindLabel(p.s), p.s.branch].filter(Boolean).join(" · ")}
        onClick={() => void reopen(p.s)}
      >
        <span class="srow-ic" title={machineName(p.s.id)}>
          <MachineIcon name={machineName(p.s.id)} />
        </span>
        <span class="session-body">
          <span class="session-line">
            <span class="session-title">{p.s.title}</span>
            <span class="session-age">{ago(p.s.lastActivity)}</span>
          </span>
          <Show when={p.named && project()}>
            <span class="session-meta">{project()}</span>
          </Show>
        </span>
      </button>
      <button class="srow-settle" aria-label={`More for ${p.s.title}`} onClick={(e) => showMenu(e.currentTarget, menu(p.s), p.s.title)}>
        <Icon name="more" size={14} />
      </button>
    </div>
  );
}

interface Source {
  /** null is this machine. */
  machine: string | null;
  projectId?: string;
}

const onlineMachines = () => [null, ...Object.values(st.machines).flatMap((m) => (m.conn === "open" ? [m.name] : []))];

/** The newest settled threads of some sources; loads while `active`, and a page more each time `next` is called. */
function createSettled(sources: () => Source[], active: () => boolean) {
  const [limit, setLimit] = createSignal(PAGE);
  const [list, setList] = createSignal<Session[]>([]);
  const [more, setMore] = createSignal(false);
  const [loading, setLoading] = createSignal(false);
  let seq = 0;

  const load = async () => {
    const n = ++seq;
    const max = limit();
    setLoading(true);
    const lists = await Promise.all(
      sources().map(async ({ machine, projectId }) => {
        const hits = await callOn(machine, "sessions.search", { query: "", limit: max, settledOnly: true, projectId }).catch(() => []);
        if (machine) for (const h of hits) setSt("owner", h.session.id, machine);
        return hits.map((h) => h.session);
      }),
    );
    if (n !== seq) return;
    const old = new Map(list().map((s) => [s.id, s]));
    const next = lists
      .flat()
      .filter((s) => s.archived)
      .sort((a, b) => b.lastActivity - a.lastActivity)
      .slice(0, max)
      .map((s) => {
        const was = old.get(s.id);
        return was && JSON.stringify(was) === JSON.stringify(s) ? was : s;
      });
    setList(next);
    setMore(lists.some((l) => l.length >= max));
    setLoading(false);
  };

  const key = () => sources().map((x) => `${x.machine ?? ""}/${x.projectId ?? ""}`).join("\n");
  createEffect(
    on([active, limit, () => st.conn, key, () => Object.keys(st.sessions).length], () => {
      if (!active() || st.conn !== "open") return;
      const timer = setTimeout(() => void load(), 50);
      onCleanup(() => clearTimeout(timer));
    }),
  );
  onCleanup(() => seq++);
  return { list, more, loading, next: () => setLimit((n) => n + PAGE), reset: () => setLimit(PAGE) };
}

function SettledList(p: { of: ReturnType<typeof createSettled>; label: string; named?: boolean }) {
  const watchEnd = (el: HTMLElement) => {
    const io = new IntersectionObserver((seen) => {
      if (seen.some((e) => e.isIntersecting) && !p.of.loading()) p.of.next();
    });
    io.observe(el);
    onCleanup(() => io.disconnect());
  };
  return (
    <div class="settled" role="group" aria-label={p.label}>
      <For each={p.of.list()} fallback={<div class="hint">{p.of.loading() ? "Loading…" : "Settle a thread to keep its summary here."}</div>}>
        {(s) => <SettledRow s={s} named={p.named} />}
      </For>
      <Show when={p.of.more() && !p.of.loading()}>
        <div ref={watchEnd} class="hint">Loading more…</div>
      </Show>
    </div>
  );
}

/** One project's settled threads, on every machine it is on, folded in under its open ones. */
export function ProjectSettled(p: { name: string; projects: Project[]; open: boolean; toggle(): void }) {
  const settled = createSettled(
    () => {
      const online = onlineMachines();
      return p.projects.map((x) => ({ machine: machineOf(x.id), projectId: x.id })).filter((x) => online.includes(x.machine));
    },
    () => true,
  );
  const count = () => `${settled.list().length}${settled.more() ? "+" : ""}`;
  return (
    <Show when={settled.list().length}>
      <button class="stopped-toggle" onClick={() => p.toggle()} aria-expanded={p.open} aria-label={`${count()} settled in ${p.name}`}>
        <Icon name={p.open ? "chev-d" : "chev-r"} size={10} /> {count()} settled
      </button>
      <Show when={p.open}>
        <SettledList of={settled} label={`Settled in ${p.name}`} />
      </Show>
    </Show>
  );
}

/** The settled threads of every connected machine, folded out at the bottom of the sidebar and fetched as you scroll. */
export function SettledThreads() {
  const [open, setOpen] = createSignal(localStorage.getItem(OPEN_KEY) === "true");
  const settled = createSettled(() => onlineMachines().map((machine) => ({ machine })), open);
  const toggle = () => {
    const next = !open();
    if (next) settled.reset();
    setOpen(next);
    localStorage.setItem(OPEN_KEY, String(next));
  };

  return (
    <div class="settled-dock">
      <button class="settled-head" aria-expanded={open()} onClick={toggle}>
        <Icon name={open() ? "chev-d" : "chev-r"} size={12} />
        <Icon name="settle" size={14} />
        Settled
      </button>
      <Show when={open()}>
        <SettledList of={settled} label="Settled threads" named />
      </Show>
    </div>
  );
}
