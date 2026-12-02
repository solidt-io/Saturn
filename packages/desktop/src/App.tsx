import { For, Match, Show, Switch, createEffect, onCleanup, onMount } from "solid-js";
import type { SessionView } from "@saturn/protocol";
import {
  activeSession,
  attempt,
  call,
  canSwitch,
  closeTab,
  connOf,
  currentProject,
  init,
  loadSessionInfo,
  machineOf,
  newShell,
  openSession,
  setSt,
  st,
  switchView,
  toggleInspector,
} from "./state.ts";
import { handleKey, keyOf, pretty, title } from "./keys.ts";
import { Sidebar, sessionMenu, statusDot, statusLabel } from "./components/Sidebar.tsx";
import { Terminal } from "./components/Terminal.tsx";
import { Chat } from "./components/Chat.tsx";
import { Inspector } from "./components/Inspector.tsx";
import { Composer } from "./components/Composer.tsx";
import { Palette } from "./components/Palette.tsx";
import { UsageView } from "./components/UsageView.tsx";
import { WikiView } from "./components/WikiView.tsx";
import { Welcome } from "./components/Welcome.tsx";
import { SuggestModal } from "./components/SuggestModal.tsx";
import { SettleModal } from "./components/SettleModal.tsx";
import { AddProject } from "./components/AddProject.tsx";
import { MachinesSheet } from "./components/Machines.tsx";
import { UpdatesSheet } from "./components/Updates.tsx";
import { SessionsView } from "./components/SessionsView.tsx";
import { ForgeView } from "./components/ForgeView.tsx";
import { BoardView } from "./components/BoardView.tsx";
import { ServicesView } from "./components/ServicesView.tsx";
import { SettingsView } from "./components/SettingsView.tsx";
import { KeysHelp } from "./components/KeysHelp.tsx";
import { Lightbox } from "./components/Images.tsx";
import { Icon } from "./ui/Icon.tsx";
import { MenuHost, showMenu } from "./ui/Menu.tsx";
import { ConfirmHost } from "./ui/Confirm.tsx";
import { Segmented } from "./ui/Segmented.tsx";
import { PluginPage, Slot } from "./components/PluginHost.tsx";
import { layout, startPlugins } from "./plugins.ts";
import { startSync } from "./sync.ts";
import { watchSounds } from "./sound.ts";
import { canCapture, snap, toggleSnapshots } from "./snapshots.ts";
import { SnapBar } from "./components/SnapBar.tsx";
import { BrowserPane } from "./components/BrowserPane.tsx";
import { browser, canBrowse, toggleBrowser } from "./browser.ts";
import { DevicePane } from "./components/DevicePane.tsx";
import { device, toggleDevice } from "./device.ts";

function TitleBar() {
  const s = () => activeSession();
  let input!: HTMLInputElement;
  const editing = () => !!s() && st.renaming === s()!.id;
  createEffect(() => {
    if (editing())
      requestAnimationFrame(() => {
        input.focus();
        input.select();
      });
  });
  const rename = async (v: string) => {
    const cur = s();
    setSt("renaming", null);
    if (cur && v.trim() && v !== cur.title) await attempt(call("sessions.rename", { id: cur.id, title: v.trim() }));
  };
  const more = (e: MouseEvent) => {
    const cur = s();
    if (!cur) return;
    showMenu(
      e.currentTarget as HTMLElement,
      [...sessionMenu(cur), "sep", { label: st.inspector ? "Hide Inspector" : "Show Inspector", hint: pretty(keyOf("inspector")), run: toggleInspector }],
      "Session",
    );
  };
  return (
    <header class="titlebar">
      <Show when={s()} fallback={<div class="tb-title muted">{currentProject()?.name ?? "Saturn"}</div>}>
        <div class="tb-title">
          <Show
            when={editing()}
            fallback={
              <button class="tb-name" onDblClick={() => setSt("renaming", s()!.id)} title="Double-click to rename">
                {s()!.title}
              </button>
            }
          >
            <input
              ref={input}
              class="tb-rename"
              value={s()!.title}
              aria-label="Session title"
              onKeyDown={(e) => {
                if (e.key === "Enter") void rename(e.currentTarget.value);
                if (e.key === "Escape") {
                  e.stopPropagation();
                  setSt("renaming", null);
                }
              }}
              onBlur={(e) => void rename(e.currentTarget.value)}
            />
          </Show>
          <span class="tb-sub">{[st.projects.find((p) => p.id === s()!.projectId)?.name, s()!.branch, machineOf(s()!.id)].filter(Boolean).join(" · ")}</span>
        </div>
      </Show>
      <div class="tb-tools">
        <Slot name="titlebar" />
        <Show when={canSwitch(s() ?? undefined)}>
          <Segmented<SessionView>
            label="Show as"
            value={s()!.view}
            onChange={(v) => void switchView(s()!.id, v)}
            options={[
              { id: "chat", label: "Chat" },
              { id: "terminal", label: "Terminal" },
            ]}
          />
        </Show>
        <Show when={s()}>
          <button class="icon-btn" onClick={more} title="More" aria-label="Session actions">
            <Icon name="more" />
          </button>
        </Show>
        <Show when={canBrowse()}>
          <button
            classList={{ "icon-btn": true, on: browser.open }}
            onClick={toggleBrowser}
            title={title(browser.open ? "Close the browser" : "Browser", "browser")}
            aria-label="Browser"
            aria-pressed={browser.open}
          >
            <Icon name="globe" />
          </button>
        </Show>
        <button
          classList={{ "icon-btn": true, on: device.open }}
          onClick={toggleDevice}
          title={title(device.open ? "Close the emulator" : "Emulator", "device")}
          aria-label="Emulator"
          aria-pressed={device.open}
        >
          <Icon name="device" />
        </button>
        <Show when={canCapture()}>
          <button
            classList={{ "icon-btn": true, on: !!s() && snap.sid === s()!.id }}
            onClick={() => void toggleSnapshots(s()?.id)}
            title={title("Snapshots", "snapshots")}
            aria-label="Snapshots"
            aria-pressed={!!s() && snap.sid === s()!.id}
            disabled={!s()}
          >
            <Icon name="camera" />
          </button>
        </Show>
        <button
          classList={{ "icon-btn": true, on: st.inspector }}
          onClick={toggleInspector}
          title={title(st.inspector ? "Hide Inspector" : "Show Inspector", "inspector")}
          aria-label={st.inspector ? "Hide Inspector" : "Show Inspector"}
          aria-pressed={st.inspector}
          disabled={!s()}
        >
          <Icon name="inspector" />
        </button>
      </div>
    </header>
  );
}

function TabBar() {
  return (
    <div class="tabbar" role="tablist" aria-label="Open sessions">
      <div class="tabs">
        <For each={st.tabs}>
          {(id, i) => {
            const s = () => st.sessions[id];
            return (
              <Show when={s()}>
                <div classList={{ tab: true, on: st.active === id }} role="tab" aria-selected={st.active === id}>
                  <button class="tab-main" onClick={() => openSession(id)} title={`${s()!.title}: ${statusLabel(s()!)} (Alt+${i() + 1})`}>
                    <span class="tab-n">{i() + 1}</span>
                    <span class={`dot ${statusDot(s()!)}`} role="img" aria-label={statusLabel(s()!)} />
                    <span class="tab-title">{s()!.kind === "shell" ? "shell" : s()!.title}</span>
                  </button>
                  <button
                    class="tab-close"
                    onClick={() => closeTab(id)}
                    aria-label={`Close ${s()!.title}`}
                    title={title("Close tab (keeps running)", "tab.close")}
                  >
                    <Icon name="x" size={11} />
                  </button>
                </div>
              </Show>
            );
          }}
        </For>
      </div>
      <button class="icon-btn small" onClick={() => void newShell()} title={title("New shell", "shell.new")} aria-label="New shell">
        <Icon name="terminal" size={14} />
      </button>
      <button class="icon-btn small" onClick={() => setSt("composer", true)} title={title("New agent session", "composer")} aria-label="New agent session">
        <Icon name="plus" size={14} />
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
    startPlugins();
    startSync();
    watchSounds();
    void init();
  });
  onCleanup(() => window.removeEventListener("keydown", onKey, true));
  createEffect(() => {
    const id = st.active;
    if (connOf(id) === "open" && id && st.sessions[id] && !st.repoCfg[id]) void loadSessionInfo(id);
  });

  return (
    <div class="app" data-sidebar={layout().sidebar} data-inspector={layout().inspector} data-tabs={layout().tabs}>
      <Sidebar />
      <div class="main">
        <Show when={st.error}>
          <div class="banner error">{st.error}</div>
        </Show>
        <Show when={st.conn !== "open" && !st.error}>
          <div class="banner">{st.conn === "connecting" ? "Connecting to saturnd…" : "Lost connection to saturnd. Retrying…"}</div>
        </Show>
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
          <Match when={st.view.startsWith("plugin:")}>
            <PluginPage />
          </Match>
        </Switch>
        <div classList={{ workspace: true, hidden: st.view !== "terminal" }}>
          <TitleBar />
          <SnapBar />
          <div class="ws-body">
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
            <Show when={browser.open}>
              <BrowserPane />
            </Show>
            <Show when={device.open}>
              <DevicePane />
            </Show>
            <Show when={st.inspector && st.view === "terminal" && activeSession()}>
              <Inspector session={activeSession()!} />
            </Show>
          </div>
          <Show when={st.tabs.length}>
            <TabBar />
          </Show>
        </div>
        <Show when={st.composer}>
          <Composer />
        </Show>
        <Slot name="statusbar" />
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
      <Show when={st.machinesOpen}>
        <MachinesSheet />
      </Show>
      <Show when={st.updatesOpen}>
        <UpdatesSheet />
      </Show>
      <Show when={st.adding}>
        <AddProject />
      </Show>
      <Lightbox />
      <MenuHost />
      <ConfirmHost />
      <Show when={st.toast}>
        <div class={`toast toast-${st.toast!.kind}`} role="status">
          {st.toast!.text}
        </div>
      </Show>
    </div>
  );
}
