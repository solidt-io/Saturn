import { For, Show, createMemo, createSignal } from "solid-js";
import type { Project, Session, UsageWindow } from "@saturn/protocol";
import {
  activeSession,
  addProject,
  archiveSession,
  connOf,
  homeOf,
  machineName,
  machineOf,
  newShell,
  openSession,
  removeProject,
  renameSession,
  restartSession,
  servicesOf,
  setSt,
  st,
  stopSession,
  updatesAvailable,
} from "../state.ts";
import type { View } from "../state.ts";
import { ago } from "../format.ts";
import { forgeBadge } from "./ForgeView.tsx";
import { boardBadge } from "./BoardView.tsx";
import { level } from "./UsageView.tsx";
import { keyOf, pretty, title } from "../keys.ts";
import { machineIcon } from "../machines.ts";
import { Icon, type IconName } from "../ui/Icon.tsx";
import { type MenuItem, showMenu } from "../ui/Menu.tsx";
import { Slot } from "./PluginHost.tsx";
import { pluginViews, viewKey } from "../plugins.ts";
import { groupProjects } from "../groups.ts";

export function statusDot(s: Session): string {
  if (s.status === "exited") return s.exitCode === 0 || s.exitCode === null ? "dot-off" : "dot-bad";
  return s.status === "running" ? "dot-busy" : "dot-ok";
}

export function kindLabel(s: Session): string {
  if (s.kind === "agent") return [s.agent, s.modelLabel ?? s.model].filter(Boolean).join(" ");
  return s.kind;
}

export function sessionMenu(s: Session): MenuItem[] {
  return [
    { label: "Rename…", run: () => renameSession(s.id) },
    s.status === "exited" ? { label: "Restart", run: () => void restartSession(s.id) } : { label: "Stop session", run: () => void stopSession(s.id) },
    { label: "Archive", run: () => void archiveSession(s.id) },
    "sep",
    { label: "Settle…", hint: pretty(keyOf("settle")), run: () => setSt("settle", s.id) },
  ];
}

function SessionRow(p: { s: Session }) {
  const on = () => st.active === p.s.id && st.view === "terminal";
  return (
    <div classList={{ srow: true, on: on(), offline: connOf(p.s.id) !== "open" }} onContextMenu={(e) => showMenu(e, sessionMenu(p.s), p.s.title)}>
      <button class="session" onClick={() => openSession(p.s.id)} aria-current={on() ? "page" : undefined}>
        <span class="srow-ic" title={connOf(p.s.id) === "open" ? machineName(p.s.id) : `${machineName(p.s.id)} is offline`}>
          {machineIcon(machineName(p.s.id))}
          <span class={`dot ${statusDot(p.s)}`} aria-hidden="true" />
        </span>
        <span class="session-body">
          <span class="session-line">
            <span class="session-title">{p.s.title}</span>
            <span class="session-age">{ago(p.s.lastActivity)}</span>
          </span>
          <span class="session-meta">
            {kindLabel(p.s)}
            <Show when={p.s.branch}> · {p.s.branch}</Show>
          </span>
        </span>
      </button>
      <button class="srow-settle" onClick={() => setSt("settle", p.s.id)} title={title("Settle…", "settle")} aria-label={`Settle ${p.s.title}`}>
        <Icon name="settle" size={14} />
      </button>
    </div>
  );
}

function svcErrors(): number {
  const s = activeSession();
  return (s && servicesOf(s)?.services.reduce((n, x) => n + x.errors, 0)) || 0;
}

function NavLink(p: { view: View; icon: IconName; label: string; key?: string; count?: number; bad?: boolean }) {
  return (
    <button
      classList={{ navlink: true, on: st.view === p.view }}
      onClick={() => setSt("view", p.view)}
      title={p.key ? title(p.label, p.key) : p.label}
      aria-current={st.view === p.view ? "page" : undefined}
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
  const plans = createMemo(() =>
    (st.usage?.plans ?? []).flatMap((p) => {
      const w = p.windows.reduce<UsageWindow | null>((a, b) => (a && a.used >= b.used ? a : b), null);
      return w ? [{ label: p.label, w }] : [];
    }),
  );
  return (
    <div class="sidebar-foot">
      <Show when={plans().length}>
        <button class="meters" onClick={() => setSt("view", "usage")} title={title("Usage", "view.usage")}>
          <For each={plans()}>
            {(t) => (
              <span class="meter-row" title={`${t.label} ${t.w.label}: ${Math.round(t.w.used)}% used`}>
                <span class="meter-label">{t.label}</span>
                <span class="meter-bar">
                  <span class={`tone-${level(t.w).tone}`} style={{ width: `${Math.min(100, t.w.used)}%` }} />
                </span>
                <span class="meter-pct">{Math.round(t.w.used)}%</span>
              </span>
            )}
          </For>
        </button>
      </Show>
      <div class="foot-row">
        <button class="machine" onClick={() => setSt("machinesOpen", true)} title="Machines">
          <span class="srow-ic machine-here">
            {machineIcon(st.hello?.machine)}
            <span classList={{ dot: true, conn: true, [`conn-${st.conn}`]: true }} aria-hidden="true" />
          </span>
          <span class="machine-name">{st.hello?.machine ?? "saturnd"}</span>
          <Show when={st.usage?.machine}>
            <span class="machine-cpu">{st.usage!.machine.cpu.toFixed(0)}%</span>
          </Show>
          <For each={Object.values(st.machines)}>
            {(m) => (
              <span class="srow-ic" title={`${m.name}: ${m.conn === "open" ? "connected" : "offline"}`}>
                {machineIcon(m.name)}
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

export function Sidebar() {
  const [open, setOpen] = createSignal<Record<string, boolean>>({});
  const [collapsed, setCollapsed] = createSignal<Record<string, boolean>>(storedCollapsed());
  const toggle = (id: string) => setOpen((o) => ({ ...o, [id]: !o[id] }));
  const fold = (id: string) => {
    const next = { ...collapsed(), [id]: !collapsed()[id] };
    setCollapsed(next);
    try {
      localStorage.setItem(COLLAPSED_KEY, JSON.stringify(next));
    } catch {}
  };
  const sessionsOf = (ids: string[]) => ids.flatMap((id) => byProject().get(id) ?? []).sort((a, b) => b.lastActivity - a.lastActivity);
  const live = (ids: string[]) => sessionsOf(ids).filter((s) => s.status !== "exited" || st.tabs.includes(s.id));
  const stopped = (ids: string[]) => sessionsOf(ids).filter((s) => s.status === "exited" && !st.tabs.includes(s.id));
  const groups = createMemo(() => groupProjects(st.projects, machineOf));
  const byProject = createMemo(() => {
    const m = new Map<string, Session[]>();
    for (const s of Object.values(st.sessions)) {
      if (s.parentId && !st.tabs.includes(s.id)) continue;
      const list = m.get(s.projectId) ?? [];
      list.push(s);
      m.set(s.projectId, list);
    }
    return m;
  });
  const compose = (projectId?: string) =>
    setSt({
      composer: true,
      palette: false,
      seed: projectId ? { projectId, branch: null, agent: null, model: null, prompt: "", attachments: [] } : null,
    });

  return (
    <nav class="sidebar" aria-label="Projects and sessions">
      <div class="side-top">
        <div class="brand">
          <Icon name="logo" size={18} class="brand-logo" />
          Saturn
        </div>
        <button class="icon-btn" onClick={() => compose()} title={title("New session", "composer")} aria-label="New session">
          <Icon name="compose" />
        </button>
      </div>
      <button class="side-search" onClick={() => setSt("palette", true)} title={title("Search", "palette")}>
        <Icon name="search" size={14} />
        <span>Search</span>
      </button>

      <Slot name="sidebar.top" />
      <div class="navlinks">
        <NavLink view="terminal" icon="terminal" label="Workspace" />
        <NavLink view="board" icon="board" label="Board" key="view.board" count={boardBadge()} />
        <NavLink view="sessions" icon="sessions" label="Sessions" key="view.sessions" />
        <NavLink view="forge" icon="forge" label="Forge" key="view.forge" count={forgeBadge()} />
        <NavLink view="services" icon="services" label="Services" key="view.services" count={svcErrors()} bad />
        <NavLink view="usage" icon="usage" label="Usage" key="view.usage" />
        <NavLink view="wiki" icon="wiki" label="Wiki" key="view.wiki" />
        <For each={pluginViews()}>{(v) => <NavLink view={viewKey(v)} icon={v.icon} label={v.title} />}</For>
      </div>

      <div class="side-head">
        <h2>Projects</h2>
        <button class="icon-btn small" onClick={() => void addProject()} title="Add project" aria-label="Add project">
          <Icon name="plus" size={14} />
        </button>
      </div>

      <div class="projects">
        <For each={groups()}>
          {(g) => {
            const p = () => g.projects[0];
            const ids = () => g.projects.map((x) => x.id);
            const on = (id: string) => machineOf(id) ?? st.hello?.machine ?? "this machine";
            const machines = () => [...new Set(g.projects.map((x) => on(x.id)))];
            const where = (x: Project) => {
              const twins = g.projects.filter((y) => on(y.id) === on(x.id));
              if (twins.length === 1) return on(x.id);
              const home = homeOf(x.id);
              const dir = x.repos[0]?.path ?? "";
              return `${on(x.id)} (${home && dir.startsWith(home) ? `~${dir.slice(home.length)}` : dir}, ${twins.indexOf(x) + 1})`;
            };
            const menu = (): MenuItem[] =>
              g.projects.length === 1
                ? [
                    { label: "New shell", run: () => void newShell(p().id) },
                    { label: "New agent session", run: () => compose(p().id) },
                    "sep",
                    { label: "Remove project…", danger: true, run: () => void removeProject(p().id) },
                  ]
                : [
                    ...g.projects.flatMap((x): MenuItem[] => [
                      { label: `New shell on ${where(x)}`, run: () => void newShell(x.id) },
                      { label: `New agent session on ${where(x)}`, run: () => compose(x.id) },
                    ]),
                    "sep",
                    ...g.projects.map((x): MenuItem => ({ label: `Remove from ${where(x)}…`, danger: true, run: () => void removeProject(x.id) })),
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
                  <button class="project-name" onClick={() => setSt("focusProject", p().id)} title={p().repos.map((r) => r.name).join(", ")}>
                    {g.name}
                  </button>
                  <Show
                    when={machines().length > 1}
                    fallback={
                      <Show when={machineOf(p().id)}>
                        <span class="project-on" title={`On ${machineOf(p().id)}`}>
                          {machineIcon(machineOf(p().id)!)} {machineOf(p().id)}
                        </span>
                      </Show>
                    }
                  >
                    <span class="project-on" title={`On ${machines().join(" and ")}`}>
                      {machines().map((m) => machineIcon(m)).join("")}
                    </span>
                  </Show>
                  <span class="project-actions">
                    <button class="icon-btn small" onClick={() => void newShell(p().id)} title="New shell in this project" aria-label={`New shell in ${g.name}`}>
                      <Icon name="terminal" size={14} />
                    </button>
                    <button
                      class="icon-btn small"
                      onClick={() => compose(p().id)}
                      title="New agent session in this project"
                      aria-label={`New agent session in ${g.name}`}
                    >
                      <Icon name="sparkle" size={14} />
                    </button>
                  </span>
                </div>
                <Show when={!collapsed()[g.key]}>
                  <For each={live(ids())} fallback={<div class="empty-sessions">{stopped(ids()).length ? "Nothing running" : "No sessions yet"}</div>}>
                    {(s) => <SessionRow s={s} />}
                  </For>
                  <Show when={stopped(ids()).length}>
                    <button class="stopped-toggle" onClick={() => toggle(g.key)} aria-expanded={!!open()[g.key]}>
                      {open()[g.key] ? "Hide" : "Show"} {stopped(ids()).length} stopped
                    </button>
                    <Show when={open()[g.key]}>
                      <For each={stopped(ids())}>{(s) => <SessionRow s={s} />}</For>
                    </Show>
                  </Show>
                </Show>
              </div>
            );
          }}
        </For>
        <Show when={!st.projects.length && st.conn === "open"}>
          <div class="hint">Add a folder to start. A project can hold several repos.</div>
        </Show>
      </div>

      <Slot name="sidebar.bottom" />
      <Footer />
    </nav>
  );
}
