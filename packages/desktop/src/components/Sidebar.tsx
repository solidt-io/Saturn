import { RunningTerminals } from "./RunningTerminals.tsx";
import { sendToMachine } from "./SendToMachine.tsx";
import { focusPane, visibleLayout } from "../editors.ts";
import { pins, pinBot, pinRevision, selectBot, type Pin } from "../botPins.ts";
import { members, ownerOf } from "../workspaceStore.ts";
import { For, Show, createMemo, createResource, createSignal, onCleanup } from "solid-js";
import type { Project, Session } from "@saturn/protocol";
import {
  addProject,
  callOn,
  archiveSession,
  connOf,
  homeOf,
  machineName,
  machineOf,
  newShell,
  openSession,
  phase,
  removeProject,
  renameSession,
  restartSession,
  setSt,
  st,
  stopSession,
  updatesAvailable,
} from "../state.ts";
import type { View } from "../state.ts";
import { ago } from "../format.ts";
import { forgeBadge } from "./ForgeView.tsx";
import { boardBadge } from "./BoardView.tsx";
import { keyOf, pretty, title } from "../keys.ts";
import { machineIcon } from "../machines.ts";
import { Icon, type IconName } from "../ui/Icon.tsx";
import { type MenuItem, showMenu } from "../ui/Menu.tsx";
import { Slot } from "./PluginHost.tsx";
import { ProjectSettled, SettledThreads } from "./SettledThreads.tsx";
import { pluginViews, viewKey } from "../plugins.ts";
import { groupProjects, type Group } from "../groups.ts";
import { NEEDS_YOU, type Phase, phaseDot, phaseLabel, urgent } from "../phase.ts";
import { prefs } from "../prefs.ts";
import { set } from "./ThreadPane.tsx";

export function MachineIcon(p: { name: string | undefined }) {
  const icon = () => machineIcon(p.name);
  return (
    <Show when={icon() !== "🖥️"} fallback={<Icon name="laptop" />}>
      {icon()}
    </Show>
  );
}

export function statusDot(s: Session): string {
  return phaseDot(phase(s));
}

export function statusLabel(s: Session): string {
  return phaseLabel(phase(s), s, st.live[s.id]);
}

export function kindLabel(s: Session): string {
  if (s.kind === "agent") return [s.agent, s.modelLabel ?? s.model].filter(Boolean).join(" ");
  return s.kind;
}

export function sessionMenu(s: Session): MenuItem[] {
  return [
    { label: "Rename…", run: () => renameSession(s.id) },
    ...(s.view === "chat" ? [{ label: "Send to machine…", run: () => void sendToMachine(s) }] : []),
    s.status === "exited"
      ? { label: "Restart", run: () => void restartSession(s.id) }
      : { label: "Stop thread", run: () => void stopSession(s.id) },
    { label: "Archive", run: () => void archiveSession(s.id) },
    "sep",
    { label: "Settle…", hint: pretty(keyOf("settle")), run: () => setSt("settle", s.id) },
  ];
}

const withTabs = (s: Session): Session[] => [s, ...members(s.id).map((id) => st.sessions[id]).filter((x) => x !== undefined)];

/** The thread, or the tab in it that asks most for you, so a tab that waits shows on the thread's row. */
function pressing(s: Session): Session {
  const all = withTabs(s);
  const top = urgent(all.map(phase));
  return all.find((x) => phase(x) === top) ?? s;
}

/** project names the session's project, for lists that are not grouped by project. */
function SessionRow(p: { s: Session; project?: string }) {
  const on = () => st.active === p.s.id && st.view === "terminal";
  const ph = () => phase(pressing(p.s));
  const label = () => statusLabel(pressing(p.s));
  const loud = () => ph() !== "idle" && ph() !== "ended";
  return (
    <div
      classList={{ srow: true, on: on(), offline: connOf(p.s.id) !== "open", [`ph-${ph()}`]: true }}
      onContextMenu={(e) => showMenu(e, sessionMenu(p.s), p.s.title)}
    >
      <button
        class="session"
        title={[p.s.title, label(), kindLabel(p.s), p.s.branch].filter(Boolean).join(" · ")}
        onClick={() => openSession(p.s.id)}
        aria-current={on() ? "page" : undefined}
      >
        <span class="srow-ic" title={connOf(p.s.id) === "open" ? machineName(p.s.id) : `${machineName(p.s.id)} is offline`}>
          <Show when={machineOf(p.s.id)} fallback={<Icon name={p.s.kind === "agent" ? "chat" : "terminal"} size={15} />}>
            <MachineIcon name={machineName(p.s.id)} />
          </Show>
          <span class={`dot ${phaseDot(ph())}`} aria-hidden="true" />
        </span>
        <span class="session-body">
          <span class="session-line">
            <span class="session-title">{p.s.title}</span>
            <Show when={members(p.s.id).length}>
              <span class="thread-count">{members(p.s.id).length + 1} tabs</span>
            </Show>
            <span class="session-age">{ago(p.s.lastActivity)}</span>
          </span>
          <Show when={loud() || p.project}>
            <span class="session-meta">
              <Show when={loud()}>
                <span class="phase">{label()}</span>
              </Show>
              <Show when={loud() && p.project}> · </Show>
              {p.project}
            </span>
          </Show>
        </span>
      </button>
      <button
        class="srow-settle"
        onClick={() => setSt("settle", p.s.id)}
        title={title("Settle…", "settle")}
        aria-label={`Settle ${p.s.title}`}
      >
        <Icon name="settle" size={14} />
      </button>
    </div>
  );
}

function NavLink(p: { view: View; icon: IconName; label: string; key?: string; count?: number; bad?: boolean }) {
  const current = () => st.view === p.view;
  return (
    <button
      classList={{ navlink: true, on: current() }}
      onClick={() => {
        if (p.view === "bots") selectBot(undefined);
        setSt("view", p.view);
      }}
      title={p.key ? title(p.label, p.key) : p.label}
      aria-current={current() ? "page" : undefined}
    >
      <Icon name={p.icon} />
      <span class="navlink-label">{p.label}</span>
      <Show when={p.count}>
        <span classList={{ count: true, bad: !!p.bad }}>{p.count}</span>
      </Show>
    </button>
  );
}

const COLLAPSED_KEY = "saturn.collapsed";

function storedCollapsed(): Record<string, boolean> {
  try {
    return JSON.parse(localStorage.getItem(COLLAPSED_KEY) ?? "{}") as Record<string, boolean>;
  } catch {
    return {};
  }
}

function Footer() {
  return (
    <div class="sidebar-foot">
      <div class="foot-row">
        <button class="machine" onClick={() => setSt("machinesOpen", true)} title="Machines">
          <span class="srow-ic machine-here">
            <MachineIcon name={st.hello?.machine} />
            <span classList={{ dot: true, conn: true, [`conn-${st.conn}`]: true }} aria-hidden="true" />
          </span>
          <span class="machine-name">{st.hello?.machine ?? "saturnd"}</span>
          <Show when={st.usage?.machine}>
            <span class="machine-cpu">{st.usage!.machine.cpu.toFixed(0)}%</span>
          </Show>
          <For each={Object.values(st.machines)}>
            {(m) => (
              <span class="srow-ic" title={`${m.name}: ${m.conn === "open" ? "connected" : "offline"}`}>
                <MachineIcon name={m.name} />
                <span classList={{ dot: true, conn: true, [`conn-${m.conn}`]: true }} aria-hidden="true" />
              </span>
            )}
          </For>
        </button>
        <button
          classList={{ "icon-btn": true, "update-btn": true, on: st.updatesOpen }}
          onClick={() => setSt("updatesOpen", true)}
          title={updatesAvailable() ? `Updates (${updatesAvailable()} available)` : "Updates"}
          aria-label="Updates"
        >
          <Icon name="update" />
          <Show when={updatesAvailable() || st.uiStale}>
            <span class="update-badge" aria-hidden="true" />
          </Show>
        </button>
        <button
          classList={{ "icon-btn": true, on: st.view === "usage" }}
          onClick={() => setSt("view", "usage")}
          title={title("Usage", "view.usage")}
          aria-label="Usage"
        >
          <Icon name="usage" />
        </button>
        <button
          classList={{ "icon-btn": true, on: st.view === "settings" }}
          onClick={() => setSt("view", "settings")}
          title={title("Settings", "view.settings")}
          aria-label="Settings"
        >
          <Icon name="gear" />
        </button>
      </div>
    </div>
  );
}

const SECTIONS: { key: string; label: string; phases: Phase[] }[] = [
  { key: "status:you", label: "Needs you", phases: NEEDS_YOU },
  { key: "status:working", label: "Working", phases: ["working", "background"] },
  { key: "status:idle", label: "Idle", phases: ["idle", "failed", "ended"] },
];

/** Every session in one list per phase, what waits on you first; within a section the most pressing, then the newest. */
function ByStatus(p: { standalone: boolean; collapsed: Record<string, boolean>; fold(key: string): void }) {
  const [showStopped, setShowStopped] = createSignal(false);
  const name = (s: Session) => st.projects.find((x) => x.id === s.projectId)?.name;
  const all = createMemo(() =>
    Object.values(st.sessions)
      .filter((s) => (!s.parentId || st.tabs.includes(s.id)) && !ownerOf(s.id) && name(s) !== undefined)
      .filter((s) => s.kind === "agent" || members(s.id).length || p.standalone)
      .sort((a, b) => b.lastActivity - a.lastActivity),
  );
  const live = (s: Session) => st.tabs.includes(s.id) || withTabs(s).some((x) => x.status !== "exited");
  const shown = () => all().filter(live);
  const stopped = () => all().filter((s) => !live(s));
  const rank = (s: Session) => NEEDS_YOU.indexOf(phase(pressing(s)));
  const of = (phases: Phase[]) =>
    shown()
      .filter((s) => phases.includes(phase(pressing(s))))
      .sort((a, b) => rank(a) - rank(b));
  return (
    <>
      <For each={SECTIONS}>
        {(sec) => (
          <Show when={of(sec.phases).length}>
            <div class="project">
              <div class="project-head">
                <button
                  class="chev"
                  onClick={() => p.fold(sec.key)}
                  aria-expanded={!p.collapsed[sec.key]}
                  aria-label={`${p.collapsed[sec.key] ? "Expand" : "Collapse"} ${sec.label}`}
                >
                  <Icon name={p.collapsed[sec.key] ? "chev-r" : "chev-d"} size={12} />
                </button>
                <span class="project-name">{sec.label}</span>
                <span class="count">{of(sec.phases).length}</span>
              </div>
              <Show when={!p.collapsed[sec.key]}>
                <For each={of(sec.phases)}>{(s) => <SessionRow s={s} project={name(s)} />}</For>
              </Show>
            </div>
          </Show>
        )}
      </For>
      <Show when={!shown().length && st.projects.length}>
        <div class="empty-sessions">{stopped().length ? "Nothing running" : "No sessions yet"}</div>
      </Show>
      <Show when={stopped().length}>
        <button class="stopped-toggle" onClick={() => setShowStopped((v) => !v)} aria-expanded={showStopped()}>
          {showStopped() ? "Hide" : "Show"} {stopped().length} stopped
        </button>
        <Show when={showStopped()}>
          <For each={stopped()}>{(s) => <SessionRow s={s} project={name(s)} />}</For>
        </Show>
      </Show>
    </>
  );
}


function PinnedBots() {
  const [tick, setTick] = createSignal(0);
  const timer = setInterval(() => setTick((n) => n + 1), 30000);
  onCleanup(() => clearInterval(timer));
  const hosts = createMemo(() => [...new Set(pins().map((p) => p.host))]);
  const [lists] = createResource(
    () => {
      tick();
      pinRevision();
      return hosts().filter((h) => (h ? st.machines[h]?.conn : st.conn) === "open");
    },
    async (names) =>
      new Map(await Promise.all(names.map(async (name) => [name, await callOn(name || null, "bots.list", {}).catch(() => [])] as const))),
  );
  function manage(pin: Pin) {
    selectBot(pin);
    setSt("view", "bots");
  }
  return (
    <div class="pinned-bots" aria-label="Pinned bots">
      <For each={pins()}>
        {(pin) => {
          const bot = () =>
            lists()
              ?.get(pin.host)
              ?.find((b) => b.id === pin.id);
          const latest = () => bot()?.threads.find((id) => st.sessions[id] && machineOf(id) === (pin.host || null));
          const name = () => bot()?.name ?? pin.name;
          const menu = (): MenuItem[] => [
            { label: "Open bot", run: () => manage(pin) },
            { label: "Unpin from sidebar", run: () => pinBot(pin.host, pin, false) },
          ];
          return (
            <div
              class="pin-row"
              classList={{ on: !!latest() && latest() === st.active && st.view === "terminal" }}
              onContextMenu={(e) => showMenu(e, menu(), name())}
            >
              <button
                class="navlink"
                title={name() + " · " + (pin.host || st.hello?.machine || "Local")}
                onClick={() => {
                  const id = latest();
                  if (id) openSession(id);
                  else manage(pin);
                }}
              >
                <Icon name="sparkle" size={15} />
                <span class="session-title">{name()}</span>
                <Show when={latest()}>{(id) => <span class={"dot " + statusDot(st.sessions[id()])} />}</Show>
              </button>
              <button class="icon-btn small" aria-label={"Manage " + name()} onClick={(e) => showMenu(e.currentTarget, menu(), name())}>
                <Icon name="more" />
              </button>
            </div>
          );
        }}
      </For>
    </div>
  );
}

const terminalPreference = "saturn.sidebar.standalone";
export function Sidebar() {
  const [standalone, setStandalone] = createSignal(localStorage.getItem(terminalPreference) === "true");
  const [collapsed, setCollapsed] = createSignal<Record<string, boolean>>(storedCollapsed());
  const byStatus = () => prefs().sidebar_order === "status";
  const options = (el: HTMLElement) =>
    showMenu(
      el,
      [
        {
          label: standalone() ? "Hide standalone terminals" : "Show standalone terminals",
          run: () => {
            const value = setStandalone((v) => !v);
            localStorage.setItem(terminalPreference, String(value));
            if (st.view === "terminal") focusPane(visibleLayout().active);
          },
        },
      ],
      "Project display",
    );
  const fold = (id: string) => {
    const next = { ...collapsed(), [id]: !collapsed()[id] };
    setCollapsed(next);
    try {
      localStorage.setItem(COLLAPSED_KEY, JSON.stringify(next));
    } catch {}
  };
  const groups = createMemo<Group[]>((before) => groupProjects(st.projects, machineOf, before), []);
  const byProject = createMemo(() => {
    const m = new Map<string, Session[]>();
    for (const s of Object.values(st.sessions)) {
      if ((s.parentId && !st.tabs.includes(s.id)) || ownerOf(s.id)) continue;
      const list = m.get(s.projectId) ?? [];
      list.push(s);
      m.set(s.projectId, list);
    }
    return m;
  });
  const compose = (projectId?: string, useProjectPlacement = true) =>
    setSt({
      composer: true,
      palette: false,
      seed: projectId ? { projectId, useProjectPlacement, branch: null, agent: null, model: null, prompt: "", attachments: [] } : null,
    });

  return (
    <nav class="sidebar" aria-label="Projects and threads">
      <div class="side-top">
        <div class="brand">
          <Icon name="logo" size={26} class="brand-logo" />
          Saturn
        </div>
        <button class="new-thread" onClick={() => compose()} title={title("New thread", "composer")} aria-label="New thread">
          <Icon name="compose" size={14} /> New thread
        </button>
      </div>
      <button class="side-search" onClick={() => setSt("palette", true)} title={title("Search", "palette")}>
        <Icon name="search" size={14} />
        <span>Search</span>
        <kbd>{pretty(keyOf("palette"))}</kbd>
      </button>

      <Slot name="sidebar.top" />
      <div class="navlinks">
        <NavLink view="board" icon="board" label="Tasks" key="view.board" count={boardBadge()} />
        <NavLink view="bots" icon="sparkle" label="Bots" />
        <NavLink view="forge" icon="forge" label="Code review" key="view.forge" count={forgeBadge()} />
        <NavLink view="wiki" icon="wiki" label="Wiki" key="view.wiki" />
        <For each={pluginViews()}>{(v) => <NavLink view={viewKey(v)} icon={v.icon} label={v.title} />}</For>
      </div>

      <Show when={pins().length}>
        <h2 class="pin-heading">Pinned bots</h2>
        <PinnedBots />
      </Show>
      <div class="side-head">
        <h2>{byStatus() ? "Threads" : "Projects"}</h2>
        <RunningTerminals />
        <button
          classList={{ "icon-btn": true, small: true, on: byStatus() }}
          onClick={() => set({ sidebar_order: byStatus() ? "project" : "status" })}
          title={byStatus() ? "Group by project" : "Sort by status: what needs you first"}
          aria-label="Sort sessions by status"
          aria-pressed={byStatus()}
        >
          <Icon name="updown" size={14} />
        </button>
        <button class="icon-btn small" aria-label="Project display" title="Project display" onClick={(e) => options(e.currentTarget)}>
          <Icon name="more" />
        </button>
        <button
          class="icon-btn small"
          classList={{ on: st.view === "sessions" }}
          aria-label="Search threads"
          title={title("Search threads and archives", "view.sessions")}
          onClick={() => setSt("view", "sessions")}
        >
          <Icon name="sessions" size={15} />
        </button>
        <button class="icon-btn small" onClick={() => void addProject()} title="Add project" aria-label="Add project">
          <Icon name="plus" size={14} />
        </button>
      </div>

      <div class="projects">
        <Show when={byStatus()}>
          <ByStatus standalone={standalone()} collapsed={collapsed()} fold={fold} />
        </Show>
        <For each={byStatus() ? [] : groups()}>
          {(g) => {
            const p = () => g.projects[0];
            const ids = () => g.projects.map((x) => x.id);
            const rows = createMemo(() =>
              ids()
                .flatMap((id) => byProject().get(id) ?? [])
                .sort((a, b) => b.lastActivity - a.lastActivity),
            );
            const threads = () =>
              rows().filter(
                (s) => s.kind === "agent" || members(s.id).length || (standalone() && (s.status !== "exited" || st.tabs.includes(s.id))),
              );
            const on = (id: string) => machineOf(id) ?? st.hello?.machine ?? "this machine";
            const machines = () => [...new Set(g.projects.map((x) => on(x.id)))];
            const where = (x: Project) => {
              const twins = g.projects.filter((y) => on(y.id) === on(x.id));
              if (twins.length === 1) return on(x.id);
              const home = homeOf(x.id);
              const dir = x.repos[0]?.path ?? "";
              return `${on(x.id)} (${home && dir.startsWith(home) ? `~${dir.slice(home.length)}` : dir}, ${twins.indexOf(x) + 1})`;
            };
            const phases = () => threads().flatMap(withTabs).map(phase);
            const top = () => urgent(phases());
            const waiting = () => phases().filter((x) => NEEDS_YOU.includes(x)).length;
            const working = () => phases().filter((x) => x === "working").length;
            const menu = (): MenuItem[] =>
              g.projects.length === 1
                ? [
                    { label: "New shell", run: () => void newShell(p().id) },
                    { label: "New thread", run: () => compose(p().id) },
                    "sep",
                    { label: "Remove project…", danger: true, run: () => void removeProject(p().id) },
                  ]
                : [
                    ...g.projects.flatMap((x): MenuItem[] => [
                      { label: `New shell on ${where(x)}`, run: () => void newShell(x.id) },
                      { label: `New thread on ${where(x)}`, run: () => compose(x.id, false) },
                    ]),
                    "sep",
                    ...g.projects.map((x): MenuItem => ({
                      label: `Remove from ${where(x)}…`,
                      danger: true,
                      run: () => void removeProject(x.id),
                    })),
                  ];
            return (
              <div class="project">
                <div class="project-head" onContextMenu={(e) => showMenu(e, menu(), g.name)}>
                  <button
                    class="chev"
                    onClick={() => fold(g.key)}
                    aria-expanded={!collapsed()[g.key]}
                    aria-label={`${collapsed()[g.key] ? "Expand" : "Collapse"} ${g.name}`}
                  >
                    <Icon name={collapsed()[g.key] ? "chev-r" : "chev-d"} size={12} />
                  </button>
                  <Icon name="folder" size={15} />
                  <button
                    class="project-name"
                    aria-current={st.view === "project" && st.focusProject === p().id ? "page" : undefined}
                    onClick={() => setSt({ focusProject: p().id, view: "project" })}
                    title={p()
                      .repos.map((r) => r.name)
                      .join(", ")}
                  >
                    {g.name}
                  </button>
                  <Show when={waiting()}>
                    <span class="project-now" role="img" aria-label={`${waiting()} waiting on you`} title={`${waiting()} waiting on you`}>
                      <span class={`dot ${phaseDot(top()!)}`} />
                      {waiting()}
                    </span>
                  </Show>
                  <Show when={working()}>
                    <span class="project-now is-working" role="img" aria-label={`${working()} working`} title={`${working()} working`}>
                      <span class="spin" />
                      {working()}
                    </span>
                  </Show>
                  <Show
                    when={machines().length > 1}
                    fallback={
                      <Show when={machineOf(p().id)}>
                        <span class="project-on" title={`On ${machineOf(p().id)}`}>
                          <MachineIcon name={machineOf(p().id)!} /> {machineOf(p().id)}
                        </span>
                      </Show>
                    }
                  >
                    <span class="project-on" title={`On ${machines().join(" and ")}`}>
                      <For each={machines()}>{(name) => <MachineIcon name={name} />}</For>
                    </span>
                  </Show>
                  <span class="project-actions">
                    <button
                      class="icon-btn small"
                      onClick={() => void newShell(p().id)}
                      title="New shell in this project"
                      aria-label={`New shell in ${g.name}`}
                    >
                      <Icon name="terminal" size={14} />
                    </button>
                    <button
                      class="icon-btn small"
                      onClick={() => compose(p().id)}
                      title="New thread in this project"
                      aria-label={`New thread in ${g.name}`}
                    >
                      <Icon name="sparkle" size={14} />
                    </button>
                  </span>
                </div>
                <Show when={!collapsed()[g.key]}>
                  <For
                    each={threads()}
                    fallback={
                      <button class="empty-sessions" onClick={() => compose(p().id)}>
                        + Start a thread
                      </button>
                    }
                  >
                    {(s) => <SessionRow s={s} />}
                  </For>
                  <ProjectSettled
                    name={g.name}
                    projects={g.projects}
                    open={!!collapsed()[`settled:${g.key}`]}
                    toggle={() => fold(`settled:${g.key}`)}
                  />
                </Show>
              </div>
            );
          }}
        </For>
        <Show when={!st.projects.length && st.conn === "open"}>
          <div class="hint">Add a folder to start. A project can hold several repos.</div>
        </Show>
      </div>
      <SettledThreads />

      <Slot name="sidebar.bottom" />
      <Footer />
    </nav>
  );
}
