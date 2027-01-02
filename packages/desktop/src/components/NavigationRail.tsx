import { For, Show, createMemo } from "solid-js";
import { RunningTerminals } from "./RunningTerminals.tsx";
import { title } from "../keys.ts";
import { NEEDS_YOU } from "../phase.ts";
import { prefs, setPref } from "../prefs.ts";
import { pluginViews, viewKey } from "../plugins.ts";
import { ownerOf } from "../workspaceStore.ts";
import { phase, setSt, st, toast, updatesAvailable, type View } from "../state.ts";
import { Icon, type IconName } from "../ui/Icon.tsx";
import { boardBadge } from "./BoardView.tsx";
import { forgeBadge } from "./ForgeView.tsx";

/** Count of active threads that need user attention (approval, question, unread finished). */
export function attentionCount(): number {
  let count = 0;
  for (const s of Object.values(st.sessions)) {
    if (s.archived || ownerOf(s.id)) continue;
    if (s.parentId && !st.tabs.includes(s.id)) continue;
    if (NEEDS_YOU.includes(phase(s))) count++;
  }
  return count;
}

export function toggleSidebarCollapsed(): void {
  void setPref({ sidebar_collapsed: !prefs().sidebar_collapsed }).catch((e: Error) => toast(e.message, "error"));
}

export function NavigationRail() {
  const badge = createMemo(attentionCount);
  const go = (view: View) => {
    setSt("view", view);
  };
  const onThreadsClick = () => {
    if (st.view !== "terminal") {
      setSt("view", "terminal");
      if (prefs().sidebar_collapsed) toggleSidebarCollapsed();
    } else {
      toggleSidebarCollapsed();
    }
  };
  const compose = () => setSt({ composer: true, palette: false, seed: null });

  const links: { view: View; icon: IconName; label: string; key?: string; count?: () => number }[] = [
    { view: "board", icon: "board", label: "Tasks", key: "view.board", count: boardBadge },
    { view: "forge", icon: "forge", label: "Code review", key: "view.forge", count: forgeBadge },
    { view: "wiki", icon: "wiki", label: "LLM Wiki", key: "view.wiki" },
    { view: "skills", icon: "skills", label: "Skills" },
    { view: "usage", icon: "usage", label: "Usage", key: "view.usage" },
  ];

  return (
    <aside class="nav-rail" aria-label="Navigation rail">
      <button
        class="nav-rail-btn new-round"
        onClick={compose}
        title={title("New thread", "composer")}
        aria-label="New thread"
      >
        <Icon name="plus" size={16} />
      </button>

      <button
        classList={{ "nav-rail-btn": true, on: st.view === "terminal" && !prefs().sidebar_collapsed }}
        onClick={onThreadsClick}
        title={prefs().sidebar_collapsed ? "Show threads sidebar" : "Hide threads sidebar"}
        aria-label="Toggle threads sidebar"
        aria-pressed={!prefs().sidebar_collapsed}
      >
        <Icon name="sidebar" size={17} />
        <Show when={prefs().sidebar_collapsed && badge() > 0}>
          <span class="nav-rail-badge">{badge() > 99 ? "99+" : badge()}</span>
        </Show>
      </button>

      <For each={links}>
        {(item) => {
          const count = () => item.count?.() ?? 0;
          return (
            <button
              classList={{ "nav-rail-btn": true, on: st.view === item.view }}
              onClick={() => go(item.view)}
              title={item.key ? title(item.label, item.key) : item.label}
              aria-label={item.label}
              aria-current={st.view === item.view ? "page" : undefined}
            >
              <Icon name={item.icon} size={17} />
              <Show when={count() > 0}>
                <span class="nav-rail-badge">{count() > 99 ? "99+" : count()}</span>
              </Show>
            </button>
          );
        }}
      </For>

      <For each={pluginViews()}>
        {(v) => {
          const vk = viewKey(v);
          return (
            <button
              classList={{ "nav-rail-btn": true, on: st.view === vk }}
              onClick={() => go(vk)}
              title={v.title}
              aria-label={v.title}
            >
              <Icon name={v.icon} size={17} />
            </button>
          );
        }}
      </For>

      <span class="nav-rail-spacer" />
      <RunningTerminals rail />

      <Show when={updatesAvailable() || st.uiStale}>
        <button
          classList={{ "nav-rail-btn": true, on: st.updatesOpen }}
          onClick={() => setSt("updatesOpen", true)}
          title={updatesAvailable() ? `Updates (${updatesAvailable()} available)` : "Updates"}
          aria-label="Updates"
        >
          <Icon name="update" size={17} />
          <span class="nav-rail-badge dot-only" aria-hidden="true" />
        </button>
      </Show>

      <button
        classList={{ "nav-rail-btn": true, on: st.machinesOpen }}
        onClick={() => setSt("machinesOpen", true)}
        title="Environments & machines"
        aria-label="Machines"
      >
        <Icon name="laptop" size={17} />
      </button>

      <button
        classList={{ "nav-rail-btn": true, on: st.view === "settings" }}
        onClick={() => setSt("view", st.view === "settings" ? "terminal" : "settings")}
        title={title("Settings", "view.settings")}
        aria-label="Settings"
        aria-current={st.view === "settings" ? "page" : undefined}
      >
        <Icon name="gear" size={17} />
      </button>
    </aside>
  );
}
