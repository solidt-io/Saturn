import { For, Match, Show, Switch, createEffect, onCleanup, onMount } from "solid-js";
import { activeSession, closeTab, currentProject, init, loadSessionInfo, newShell, openSession, setSt, st } from "./state.ts";
import { handleKey, keyOf, pretty, title } from "./keys.ts";
import { Sidebar } from "./components/Sidebar.tsx";
import { Terminal } from "./components/Terminal.tsx";
import { Chat } from "./components/Chat.tsx";
import { Inspector } from "./components/Inspector.tsx";
import { Composer } from "./components/Composer.tsx";
import { Palette } from "./components/Palette.tsx";
import { UsageSummary, UsageView } from "./components/UsageView.tsx";
import { WikiView } from "./components/WikiView.tsx";
import { Welcome } from "./components/Welcome.tsx";
import { SuggestModal } from "./components/SuggestModal.tsx";
import { SettleModal } from "./components/SettleModal.tsx";
import { AddProject } from "./components/AddProject.tsx";
import { SessionsView } from "./components/SessionsView.tsx";
import { ForgeView } from "./components/ForgeView.tsx";
import { BoardView } from "./components/BoardView.tsx";
import { ServicesView } from "./components/ServicesView.tsx";
import { SettingsView } from "./components/SettingsView.tsx";
import { KeysHelp } from "./components/KeysHelp.tsx";
import { Lightbox } from "./components/Images.tsx";

function Logo() {
  return (
    <svg width="20" height="20" viewBox="0 0 24 24" fill="none" stroke="var(--accent)" stroke-width="1.8" aria-hidden="true">
      <circle cx="12" cy="12" r="5.5" />
      <ellipse cx="12" cy="12" rx="10.5" ry="3.6" transform="rotate(-20 12 12)" />
    </svg>
  );
}

function Header() {
  const s = () => activeSession();
  return (
    <header class="topbar">
      <div class="brand">
        <Logo />
        Saturn
      </div>
      <div class="crumb mono">
        <Show when={currentProject()} fallback={<span class="muted">no project</span>}>
          <span>{currentProject()!.name}</span>
          <Show when={s()?.branch}>
            <span class="muted"> / </span>
            <span class="accent">{s()!.branch}</span>
          </Show>
        </Show>
      </div>
      <button class="palette-btn" onClick={() => setSt("palette", true)}>
        <span>Search sessions, commands, tests</span>
        <Show when={keyOf("palette")}>
          <kbd>{pretty(keyOf("palette"))}</kbd>
        </Show>
      </button>
      <button class="usage-link" onClick={() => setSt("view", "usage")} title={title("Usage", "view.usage")}>
        <UsageSummary />
      </button>
      <span classList={{ conn: true, [`conn-${st.conn}`]: true }} title={`saturnd: ${st.conn}`}>
        {st.hello?.machine ?? "saturnd"}
      </span>
    </header>
  );
}

function Tabs() {
  return (
    <div class="tabs" role="tablist">
      <For each={st.tabs}>
        {(id, i) => {
          const s = () => st.sessions[id];
          return (
            <Show when={s()}>
              <div classList={{ tab: true, on: st.active === id }} role="tab" aria-selected={st.active === id}>
                <button class="tab-main" onClick={() => openSession(id)} title={`${s()!.title} (Alt+${i() + 1})`}>
                  <span class={`dot ${s()!.status === "exited" ? "dot-off" : s()!.status === "running" ? "dot-busy" : "dot-ok"}`} aria-hidden="true" />
                  <span class="tab-kind">{s()!.kind === "agent" ? s()!.agent : s()!.kind}</span>
                  <span class="tab-title">{s()!.title}</span>
                </button>
                <button class="tab-close" onClick={() => closeTab(id)} aria-label={`Close ${s()!.title}`} title="Close tab (keeps running)">
                  ×
                </button>
              </div>
            </Show>
          );
        }}
      </For>
      <button class="tab-add" onClick={() => void newShell()} title={title("New shell", "shell.new")}>
        &gt;_
      </button>
      <button class="tab-add" onClick={() => setSt("composer", true)} title={title("New agent session", "composer")}>
        +
      </button>
    </div>
  );
}

export function App() {
  const onKey = (e: KeyboardEvent) => {
    if (handleKey(e)) {
      e.preventDefault();
      e.stopPropagation();
    }
  };
  onMount(() => {
    window.addEventListener("keydown", onKey, true);
    void init();
  });
  onCleanup(() => window.removeEventListener("keydown", onKey, true));
  createEffect(() => {
    const id = st.active;
    if (st.conn === "open" && id && st.sessions[id] && !st.repoCfg[id]) void loadSessionInfo(id);
  });

  return (
    <div class="app">
      <Header />
      <Show when={st.error}>
        <div class="banner error">{st.error}</div>
      </Show>
      <Show when={st.conn !== "open" && !st.error}>
        <div class="banner">{st.conn === "connecting" ? "Connecting to saturnd…" : "Lost connection to saturnd. Retrying…"}</div>
      </Show>
      <div class="body">
        <Sidebar />
        <main class="center">
          <Switch>
            <Match when={st.view === "board"}>
              <BoardView />
            </Match>
            <Match when={st.view === "usage"}>
              <UsageView />
            </Match>
            <Match when={st.view === "wiki"}>
              <WikiView />
            </Match>
            <Match when={st.view === "sessions"}>
              <SessionsView />
            </Match>
            <Match when={st.view === "forge"}>
              <ForgeView />
            </Match>
            <Match when={st.view === "services"}>
              <ServicesView />
            </Match>
            <Match when={st.view === "settings"}>
              <SettingsView />
            </Match>
          </Switch>
          <div classList={{ workspace: true, hidden: st.view !== "terminal" }}>
            <Show when={st.tabs.length}>
              <Tabs />
            </Show>
            <div class="terms">
              <For each={st.tabs}>
                {(id) => {
                  const visible = () => st.view === "terminal" && st.active === id;
                  return (
                    <Show when={st.sessions[id]?.view === "chat"} fallback={<Terminal id={id} visible={visible()} />}>
                      <Chat id={id} visible={visible()} />
                    </Show>
                  );
                }}
              </For>
              <Show when={!st.tabs.length && st.conn === "open"}>
                <Welcome />
              </Show>
            </div>
          </div>
          <Show when={st.composer}>
            <Composer />
          </Show>
        </main>
        <Show when={st.view === "terminal" && activeSession()}>
          <Inspector session={activeSession()!} />
        </Show>
      </div>
      <Show when={st.palette}>
        <Palette />
      </Show>
      <Show when={st.keysHelp}>
        <KeysHelp />
      </Show>
      <Show when={st.suggest}>
        <SuggestModal />
      </Show>
      <Show when={st.settle}>
        <SettleModal id={st.settle!} />
      </Show>
      <Show when={st.adding}>
        <AddProject />
      </Show>
      <Lightbox />
      <Show when={st.toast}>
        <div class={`toast toast-${st.toast!.kind}`} role="status">
          {st.toast!.text}
        </div>
      </Show>
    </div>
  );
}
