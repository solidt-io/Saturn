import { For, Show, createEffect, createSignal, on, onCleanup } from "solid-js";
import type { Session } from "@saturn/protocol";
import { callOn, continueFrom, machineName, openInEditor, reopen, setSt, st } from "../state.ts";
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

function SettledRow(p: { s: Session }) {
  return (
    <div class="srow" onContextMenu={(e) => showMenu(e, menu(p.s), p.s.title)}>
      <button
        class="session"
        title={[p.s.title, st.projects.find((x) => x.id === p.s.projectId)?.name, kindLabel(p.s), p.s.branch].filter(Boolean).join(" · ")}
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
        </span>
      </button>
      <button class="srow-settle" aria-label={`More for ${p.s.title}`} onClick={(e) => showMenu(e.currentTarget, menu(p.s), p.s.title)}>
        <Icon name="more" size={14} />
      </button>
    </div>
  );
}

/** The settled threads of every connected machine, folded out below the projects and fetched as you scroll. */
export function SettledThreads() {
  const [open, setOpen] = createSignal(localStorage.getItem(OPEN_KEY) === "true");
  const [limit, setLimit] = createSignal(PAGE);
  const [list, setList] = createSignal<Session[]>([]);
  const [more, setMore] = createSignal(false);
  const [loading, setLoading] = createSignal(false);
  const online = () => [null, ...Object.values(st.machines).flatMap((m) => (m.conn === "open" ? [m.name] : []))];
  let group: HTMLDivElement | undefined;
  let seq = 0;
  let reveal = false;

  const load = async () => {
    const n = ++seq;
    const max = limit();
    setLoading(true);
    const lists = await Promise.all(
      online().map(async (m) => {
        const hits = await callOn(m, "sessions.search", { query: "", limit: max, settledOnly: true }).catch(() => []);
        if (m) for (const h of hits) setSt("owner", h.session.id, m);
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
    if (reveal) group?.scrollIntoView({ block: "start" });
    reveal = false;
  };

  createEffect(
    on([open, limit, () => st.conn, () => online().join("\n"), () => Object.keys(st.sessions).length], () => {
      if (open() && st.conn === "open") void load();
    }),
  );
  onCleanup(() => seq++);

  const toggle = () => {
    const next = !open();
    reveal = next;
    if (next) setLimit(PAGE);
    setOpen(next);
    localStorage.setItem(OPEN_KEY, String(next));
  };
  const watchEnd = (el: HTMLElement) => {
    const io = new IntersectionObserver((seen) => {
      if (seen.some((e) => e.isIntersecting) && !loading()) setLimit((n) => n + PAGE);
    });
    io.observe(el);
    onCleanup(() => io.disconnect());
  };

  return (
    <>
      <button class="settled-head" aria-expanded={open()} onClick={toggle}>
        <Icon name={open() ? "chev-d" : "chev-r"} size={12} />
        <Icon name="settle" size={14} />
        Settled
      </button>
      <Show when={open()}>
        <div class="settled" role="group" aria-label="Settled threads" ref={group}>
          <For each={list()} fallback={<div class="hint">{loading() ? "Loading…" : "Settle a thread to keep its summary here."}</div>}>
            {(s) => <SettledRow s={s} />}
          </For>
          <Show when={more() && !loading()}>
            <div ref={watchEnd} class="hint">Loading more…</div>
          </Show>
        </div>
      </Show>
    </>
  );
}
